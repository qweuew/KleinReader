//! Development aid: `folio --bench <FILE>` times the engine on a document,
//! without a window, and prints what it finds.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Instant;

use crate::engine::{Engine, Event, TILE, TileKey, Wanted, page_pixels};
use crate::trace;

/// Device pixels per point the pages are rendered at: 150 % zoom on a
/// display at 100 % scaling.
const SCALE: f32 = 2.0;
/// Pages rendered, from the first.
const PAGES: u32 = 24;

pub fn run(path: PathBuf) -> i32 {
    let (sender, events) = mpsc::channel();
    let engine = Engine::spawn(move |event| {
        let _ = sender.send(event);
    });

    let started = Instant::now();

    engine.open(path, None);

    let doc = loop {
        match events.recv() {
            Ok(Event::Opened(doc)) => break doc,
            Ok(Event::OpenFailed { error, .. }) => {
                eprintln!("error: {error}");
                return 1;
            }
            Ok(_) => {}
            Err(_) => return 1,
        }
    };

    let pages = doc.pages.len() as u32;

    println!(
        "open            {:8.1} ms   {pages} pages",
        milliseconds(started)
    );
    report("opened");

    // Searches, before anything else has been read: the first reads every
    // page, the second finds all of them ruled out.
    for (id, query) in ["the", "no such phrase anywhere"].into_iter().enumerate() {
        let started = Instant::now();
        let mut found = 0usize;

        engine.search(id as u64 + 100, query.into(), 0);

        wait(&events, 1, |event| match event {
            Event::Matches { matches, .. } => {
                found += matches.len();
                false
            }
            Event::SearchDone { .. } => true,
            _ => false,
        });

        println!(
            "first search    {:8.1} ms   {found} matches of {query:?}",
            milliseconds(started)
        );
    }

    // The engine tidies up once it has nothing to do.
    std::thread::sleep(std::time::Duration::from_millis(100));
    report("searched");

    // Every tile of the first pages.
    let tiles: Vec<TileKey> = (0..pages.min(PAGES))
        .flat_map(|page| {
            let (width, height) = page_pixels(doc.pages[page as usize], SCALE);

            (0..height.div_ceil(TILE)).flat_map(move |row| {
                (0..width.div_ceil(TILE)).map(move |col| TileKey {
                    page,
                    scale: SCALE.to_bits(),
                    col: col as u16,
                    row: row as u16,
                })
            })
        })
        .collect();

    let count = tiles.len();
    let started = Instant::now();
    let mut pixels = 0u64;

    engine.want(
        doc.id,
        Wanted {
            tiles,
            ..Wanted::default()
        },
    );

    wait(&events, count, |event| match event {
        Event::Tile { picture, .. } => {
            pixels += picture.width as u64 * picture.height as u64;
            true
        }
        _ => false,
    });

    let elapsed = milliseconds(started);

    println!(
        "render          {elapsed:8.1} ms   {count} tiles, {:.2} ms each, {:.0} megapixels a second",
        elapsed / count.max(1) as f64,
        pixels as f64 / 1e6 / (elapsed / 1000.0),
    );
    report("rendered");

    let started = Instant::now();

    engine.want(
        doc.id,
        Wanted {
            texts: (0..pages).collect(),
            ..Wanted::default()
        },
    );

    let mut glyphs = 0usize;
    let mut links = 0usize;

    wait(&events, pages as usize, |event| match event {
        Event::Text { text, .. } => {
            glyphs += text.glyphs.len();
            links += text.links.len();
            true
        }
        _ => false,
    });

    let elapsed = milliseconds(started);

    println!(
        "text            {elapsed:8.1} ms   {glyphs} glyphs and {links} links, {:.2} ms a page",
        elapsed / pages.max(1) as f64,
    );
    report("text read");

    for (id, query) in ["the", "rebase"].into_iter().enumerate() {
        let started = Instant::now();
        let mut found = 0usize;

        engine.search(id as u64 + 1, query.into(), 0);

        wait(&events, 1, |event| match event {
            Event::Matches { matches, .. } => {
                found += matches.len();
                false
            }
            Event::SearchDone { .. } => true,
            _ => false,
        });

        println!(
            "search          {:8.1} ms   {found} matches of {query:?}",
            milliseconds(started)
        );
    }

    std::thread::sleep(std::time::Duration::from_millis(100));
    report("searched again");

    0
}

fn milliseconds(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

/// Takes events until `counts` has accepted `count` of them.
fn wait(events: &Receiver<Event>, count: usize, mut counts: impl FnMut(Event) -> bool) {
    let mut seen = 0;

    while seen < count {
        match events.recv() {
            Ok(event) => seen += counts(event) as usize,
            Err(_) => return,
        }
    }
}

fn report(stage: &str) {
    println!("                {}", trace::usage_line(stage));
}

/// Exercise the same viewer/worker pipeline as the app, without opening any
/// native window, on an arbitrary user-selected PDF. The only output is a
/// report file passed on the command line; no settings or document writes.
pub fn zoom_test(path: PathBuf, report: PathBuf) -> i32 {
    use crate::ui::viewer::Viewer;
    use iced::{Point, Size};
    use std::time::Duration;
    let result = (|| -> Result<String,String> {
        let (sender, events) = mpsc::channel();
        let engine = Engine::spawn(move |event| { let _ = sender.send(event); });
        let start = Instant::now();
        engine.open(path, None);
        let doc = loop {
            match events.recv_timeout(Duration::from_secs(20)).map_err(|err| err.to_string())? {
                Event::Opened(doc) => break doc,
                Event::OpenFailed { error, .. } => return Err(error),
                _ => {}
            }
        };
        let mut out = format!("Opened {} pages in {:.1} ms\n", doc.pages.len(), milliseconds(start));
        let mut viewer = Viewer::default();
        viewer.set_viewport(Size::new(1100.0, 710.0));
        viewer.set_scale_factor(1.25);
        viewer.set_document(doc.clone());
        for (index, zoom) in [0.9f32, 2.4, 0.6, 4.0, 0.75, 3.1, 1.0, 1.18, 1.39, 1.62, 1.9, 2.2, 0.9].into_iter().enumerate() {
            let x = if index % 2 == 0 { 415.0 } else { 740.0 };
            viewer.zoom_to(zoom, Some(Point::new(x, 355.0)));
            let started = Instant::now();
            let target = zoom * (96.0 / 72.0) * 1.25;
            let mut want = viewer.wanted(0..0);
            engine.want(doc.id, want);
            let mut received = 0;
            let mut preview_ms = None;
            let mut partial_frames = 0;
            loop {
                // Actual policy used by the page renderer: a whole prior scale
                // or full preview, never some newly sharp rectangles on top.
                let display = viewer.display_scale(0);
                if viewer.has_preview(0) || display.is_some() {
                    if display.is_some_and(|scale| scale.to_bits() == target.to_bits()) {
                        break;
                    }
                } else if index > 0 {
                    partial_frames += 1;
                }
                if started.elapsed() > Duration::from_secs(15) {
                    return Err(format!("Zoom {zoom:.2} did not settle. {}", viewer.cache_report()));
                }
                match events.recv_timeout(Duration::from_secs(3)).map_err(|err| err.to_string())? {
                    Event::Tile { doc: id, key, picture } if id == doc.id => { viewer.insert_tile(key, picture); received += 1; }
                    Event::Preview { doc: id, page, picture } if id == doc.id => { viewer.insert_preview(page, picture); preview_ms = Some(milliseconds(started)); }
                    Event::Thumbnail { doc: id, page, bitmap } if id == doc.id => viewer.insert_thumbnail(page, bitmap),
                    Event::Text { doc: id, page, text } if id == doc.id => viewer.insert_text(page, text),
                    _ => {}
                }
                want = viewer.wanted(0..0);
                engine.want(doc.id, want);
            }
            if partial_frames > 0 || !viewer.has_preview(0) {
                return Err(format!("Fallback was not present at zoom {zoom:.2}"));
            }
            out.push_str(&format!("{:>5.0}%: crisp complete {:>7.1} ms, tiles received {:>3}, preview {:?}, cache {}\n", zoom*100.0, milliseconds(started), received, preview_ms, viewer.cache_report()));
        }
        // Several superseded zoom requests arrive without giving the UI a
        // chance to take the intervening events. A full overview must remain.
        for n in 0..24 {
            viewer.zoom_to(0.45 + (n % 9) as f32 * 0.35, Some(Point::new(530.0,360.0)));
            engine.want(doc.id, viewer.wanted(0..0));
            if !viewer.has_preview(0) && viewer.display_scale(0).is_none() {
                return Err("Blank after rapid zoom".to_owned());
            }
        }
        out.push_str("PASS: coherent full-page fallback and full visible-scale replacement; 13 settled zooms and 24 superseded zooms.\n");
        Ok(out)
    })();
    match result {
        Ok(text) => { if std::fs::write(report,text).is_ok(){0}else{1} }
        Err(error) => { let _=std::fs::write(report,format!("FAIL: {error}\n")); 1 }
    }
}
