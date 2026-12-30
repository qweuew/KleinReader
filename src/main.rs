// Release builds are a GUI application on Windows: no console window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod bench;
mod engine;
mod file_id;
mod graphics;
mod glass;
mod chrome;
mod instance;
mod store;
mod trace;
mod ui;
mod update;
mod web;
mod word;

use std::path::PathBuf;
use std::sync::mpsc;

use engine::{Engine, Event};
use store::Store;

const USAGE: &str = "\
Klein Reader — PDF and Word

Usage:
  folio [FILE]                               Open the reader
  folio --export-markdown <IN.pdf> <OUT.md>  Convert without opening a window

Options:
  --light                Start in the light theme
  --theme <NAME>         Dark, Light, Glass or Sepia
  --page <N>             Open at page N
  --zoom <PERCENT>       Open at the given zoom
  --sidebar <MODE>       outline, pages or hidden
  --print                Open the print dialog once the file has loaded
  -h, --help             Show this help
";

fn main() -> iced::Result {
    trace::init();

    let mut options = app::Options::default();
    let mut args = std::env::args().skip(1);

    attach_console();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(());
            }
            "--export-markdown" => match (args.next(), args.next()) {
                (Some(input), Some(output)) => {
                    std::process::exit(export(input.into(), output.into()));
                }
                _ => {
                    eprint!("{USAGE}");
                    std::process::exit(2);
                }
            },
            "--light" => options.light = true,
            "--show-settings" => options.show_settings=true,
            "--qa-window" => options.qa_window=true,
            "--theme" => options.theme = args.next().and_then(|value| ui::theme::Appearance::parse(&value)),
            "--glass-probe" => {
                options.glass_probe=args.next().map(PathBuf::from);
                options.theme=Some(ui::theme::Appearance::Glass);
                if options.glass_probe.is_none(){std::process::exit(2);}
            }
            "--page" => options.page = args.next().and_then(|value| value.parse().ok()),
            "--zoom" => {
                options.zoom = args
                    .next()
                    .and_then(|value| value.trim_end_matches('%').parse::<f32>().ok())
                    .map(|percent| percent / 100.0);
            }
            "--sidebar" => options.sidebar = args.next(),
            "--print" => options.print = true,
            // Undocumented development aids: start with everything selected;
            // start with a search made; start with slides; render one frame to a PNG and exit;
            // scroll through the document for a number of frames and exit;
            // time the engine on a document, without a window.
            "--select-all" => options.select_all = true,
            "--find" => options.find = args.next(),
            "--slides" => options.slides = true,
            "--screenshot" => options.screenshot = args.next().map(PathBuf::from),
            "--accent-probe" => {
                let Some(path)=args.next() else{std::process::exit(2)};
                let accent=ui::theme::windows_accent();
                let report=match accent{Some(value)=>format!("Windows accent read-only API: {}\n",ui::theme::Accent::hex(value)),None=>"Windows accent unavailable; Theme fallback\n".into()};
                std::process::exit(if std::fs::write(path,report).is_ok(){0}else{1});
            }
            "--zoom-test" => match (args.next(), args.next()) {
                (Some(input), Some(output)) => std::process::exit(bench::zoom_test(input.into(),output.into())),
                _ => std::process::exit(2),
            },
            "--bench" => match args.next() {
                Some(input) => std::process::exit(bench::run(input.into())),
                None => std::process::exit(2),
            },
            "--scroll-test" => {
                options.scroll_test = args.next().and_then(|value| value.parse().ok());
            }
            _ => {
                let path=PathBuf::from(arg);
                if options.file.is_none() { options.file=Some(path); }
                else { options.additional_files.push(path); }
            }
        }
    }

    // The development aids are to come out the same every time, and leave
    // nothing behind.
    if options.screenshot.is_none() && options.scroll_test.is_none() && options.glass_probe.is_none() && !options.qa_window {
        options.store = Store::of_user();
        options.updates = false; // Fork: never download or install upstream updates.

        // Asked for nothing but a file that is open already, go to it.
        if let Some(file) = &options.file
            && std::env::args_os().len() == 2
            && instance::show(file)
        {
            return Ok(());
        }

        if options.file.is_none() {
            options.file = std::env::var_os(update::REOPEN).map(PathBuf::from);
        }
    }

    options.scale_factor = display_scale_factor();

    graphics::select(options.store.directory().map(|folder| folder.join("shader-cache")));
    discover_fonts();

    app::run(options)
}

/// The text renderer reads the name of every installed font the first time
/// anything is laid out, then picks out and loads the ones the interface is
/// set in, all of which holds up the first frame. Have that done on another
/// thread while the main one is starting the graphics device.
fn discover_fonts() {
    let _ = std::thread::Builder::new().name("fonts".into()).spawn(|| {
        let _ = iced::advanced::graphics::text::font_system();
        trace::mark("fonts discovered");

        ui::warm_fonts();
        trace::mark("fonts loaded");
    });
}

/// A release build is a GUI program on Windows and starts without a
/// console, so anything printed would vanish. When launched from a terminal,
/// borrow the terminal's console for the command-line modes that print.
fn attach_console() {
    #[cfg(windows)]
    {
        use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};

        let prints = std::env::args().skip(1).any(|arg| {
            matches!(
                arg.as_str(),
                "-h" | "--help" | "--export-markdown" | "--bench"
            )
        });

        if prints {
            // Fails harmlessly when there is no parent console, or when
            // output is already redirected to a file or pipe.
            unsafe {
                let _ = AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
    }
}

/// Device pixels per logical pixel on the main display, where a new window
/// usually opens.
fn display_scale_factor() -> Option<f32> {
    #[cfg(windows)]
    {
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem,
            SetProcessDpiAwarenessContext,
        };

        // The windowing library asks for the same awareness when it starts;
        // until someone has, Windows reports 96 dpi whatever the display.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

            Some(GetDpiForSystem() as f32 / 96.0)
        }
    }

    #[cfg(not(windows))]
    None
}

/// Converts a document to Markdown without opening a window.
fn export(input: PathBuf, output: PathBuf) -> i32 {
    let (sender, receiver) = mpsc::channel();
    let engine = Engine::spawn(move |event| {
        let _ = sender.send(event);
    });

    engine.open(input, None);

    for event in receiver {
        match event {
            Event::Opened(_) => engine.export_markdown(output.clone()),
            Event::Exported(path) => {
                trace::mark("exported");
                trace::memory("exported");
                println!("{}", path.display());
                return 0;
            }
            Event::OpenFailed { error, .. } | Event::JobFailed { error, .. } => {
                eprintln!("error: {error}");
                return 1;
            }
            _ => {}
        }
    }

    1
}
