//! Application state and the message loop.

mod slides;
mod shortcuts;
mod updates;

use std::ops::Range;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::futures::StreamExt;
use iced::futures::channel::{mpsc, oneshot};
use iced::keyboard::{self, Key, key::Named};
use iced::widget::scrollable;
use iced::window;
use iced::{Element, Size, Subscription, Task};

use crate::engine::{self, DocInfo, Engine, JobKind, Target, print};
use crate::instance;
use crate::store::{Settings, Store};
use crate::trace;
use crate::ui::theme::{Accent, Appearance, Palette};
use crate::ui::viewer::{Fit, Interaction, Place, Viewer};
use crate::ui::{self, icon, sidebar};
use crate::update::Found;
use crate::web;
use updates::Updates;

/// Options taken from the command line.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub file: Option<PathBuf>,
    pub additional_files: Vec<PathBuf>,
    pub light: bool,
    pub theme: Option<Appearance>,
    pub glass_probe: Option<PathBuf>,
    pub show_settings: bool,
    pub qa_window: bool,
    /// Development aid: once the first view has rendered, save it as a PNG
    /// and quit.
    pub screenshot: Option<PathBuf>,
    pub page: Option<u32>,
    pub zoom: Option<f32>,
    /// `outline`, `pages` or `hidden`.
    pub sidebar: Option<String>,
    /// Development aid: start with the whole document selected.
    pub select_all: bool,
    /// Show the print dialog as soon as the document has loaded.
    pub print: bool,
    /// Development aid: start with the find bar open on this query.
    pub find: Option<String>,
    /// Development aid: once the first view has rendered, scroll down for
    /// this many frames, report how they went to the trace, and quit.
    pub scroll_test: Option<u32>,
    /// Device pixels per logical pixel on the display the window is likely
    /// to open on, when that can be told before there is a window.
    pub scale_factor: Option<f32>,
    /// Development aid: start with the document shown as slides.
    pub slides: bool,
    /// Where settings and places are kept; by default, nowhere.
    pub store: Store,
    /// Whether new versions may be looked for, should the settings agree.
    pub updates: bool,
}

/// Carries a value that cannot be cloned through a message, which must be.
pub struct Once<T>(Arc<Mutex<Option<T>>>);

impl<T> Once<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(Mutex::new(Some(value))))
    }

    pub fn take(&self) -> Option<T> {
        self.0.lock().ok()?.take()
    }
}

impl<T> Clone for Once<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> std::fmt::Debug for Once<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Once")
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    /// The engine has events waiting.
    Engine,
    Viewer(Interaction),
    OpenDialog,
    Open(Option<PathBuf>),
    SwitchDocument(usize),
    CloseDocument(usize),
    ToggleSidebar,
    ShowTab(sidebar::Tab),
    ToggleOutline(usize),
    GoTo(u32),
    SidebarScrolled(scrollable::Viewport),
    PageInput(String),
    PageSubmit,
    Zoom(i8),
    ZoomReset,
    Fit(Fit),
    Export,
    ExportTo(Option<PathBuf>),
    Print,
    PrintOwner(isize),
    PrintTarget(Once<Result<Option<print::Target>, String>>),
    ToggleTheme,
    SelectTheme(Appearance),
    SelectAccent(Accent),
    AccentInput(String),
    ApplyAccent,
    PollAccent,
    BackdropApplied(u64, crate::glass::Status),
    RefreshBackdrop,
    ToggleTwoUp,
    /// Shows the document as slides, from the first page.
    StartSlides,
    ToggleSettings,
    OverlayBlocked,
    RememberPlaces(bool),
    ForgetPlaces,
    SaveMemory(bool),
    SavePower(bool),
    CheckForUpdates(bool),
    /// It is time to look for a new version, if it has been a while.
    UpdatesDue,
    CheckNow,
    UpdateFound {
        found: Found,
        asked: bool,
    },
    InstallUpdate,
    OpenReleasePage,
    DismissUpdate,
    Find,
    FindInput(String),
    /// Enter in the find field.
    FindSubmit,
    FindStep(i8),
    Escape,
    Key(keyboard::Event),
    FileDropped(PathBuf),
    /// The window is there.
    WindowOpened,
    WindowMinimize,
    WindowMaximize,
    WindowDrag,
    WindowResized,
    WindowMaximized(bool),
    /// The user asked for the window to close.
    Close,
    ScaleFactor(f32),
    Tick(Instant),
    /// A frame of the scroll test.
    Frame(Instant),
    DismissToast,
    Screenshot(Once<window::Screenshot>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Error,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub tone: Tone,
    /// `None` while the work it reports on is still running.
    pub expires: Option<Instant>,
    pub progress: Option<f32>,
}

/// The find bar.
#[derive(Debug, Default)]
pub struct Find {
    pub open: bool,
    pub query: String,
    /// Identifies the latest search, so results of earlier ones are dropped.
    id: u64,
    pub searching: bool,
    /// The search stopped at the engine's limit: there are more matches.
    pub capped: bool,
}

impl Find {
    /// Identifies the find field for focus operations.
    pub const FIELD: &'static str = "find";
}

pub struct App {
    engine: Engine,
    events: std::sync::mpsc::Receiver<engine::Event>,
    /// Set by the engine when it adds to `events`; while it is set, a
    /// [`Message::Engine`] is on its way.
    pending: Arc<AtomicBool>,
    pub viewer: Viewer,
    pub sidebar: sidebar::State,
    pub palette: Palette,
    pub system_accent: Option<u32>,
    pub accent_input: String,
    pub backdrop_detail: Option<String>,
    backdrop_epoch: Arc<std::sync::atomic::AtomicU64>,
    pub(crate) glass_handle:isize,
    pub page_input: String,
    pub find: Find,
    pub toast: Option<Toast>,
    pub opening: Option<PathBuf>,
    pub documents: Vec<PathBuf>,
    store: Store,
    /// The settings when last read: other windows may have changed them.
    pub settings: Settings,
    pub settings_open: bool,
    pub maximized: bool,
    pub updates: Updates,
    /// The document that was open when the places were cleared, which is not
    /// to be remembered after all.
    forgotten: Option<u64>,
    /// How far the wheel has been turned towards another slide, in notches.
    turned: f32,
    modifiers: keyboard::Modifiers,
    options: Options,
    /// Frames to wait before taking the requested screenshot.
    screenshot_countdown: Option<u8>,
    scroll_test: Option<ScrollTest>,
    /// When the scroll test finished scrolling.
    resting_since: Option<Instant>,
}

/// The size the window opens at, in logical pixels.
const WINDOW: Size = Size::new(1180.0, 840.0);

/// The smallest it can be made, which the whole toolbar fits in.
const MIN_WINDOW: Size = Size::new(640.0, 380.0);

/// Distance the scroll test moves per frame, in logical pixels.
const SCROLL_TEST_STEP: f32 = 30.0;

/// How long the scroll test waits after scrolling before it reports the
/// memory in use at rest.
const SCROLL_TEST_REST: Duration = Duration::from_secs(5);

/// A scroll test in progress.
struct ScrollTest {
    last: Instant,
    /// Milliseconds between frames.
    intervals: Vec<f32>,
    /// Whether tiles in view are missing right now.
    missing: bool,
    /// Frames drawn while they were.
    incomplete: u32,
}

impl App {
    pub fn boot(options: Options) -> (Self, Task<Message>) {
        // Events are queued here and taken in a batch; the stream only
        // carries the news that there are some. A burst of tiles is then one
        // update of the interface rather than one each.
        let (sender, events) = std::sync::mpsc::channel();
        let (waker, woken) = mpsc::unbounded();
        let pending = Arc::new(AtomicBool::new(false));

        let engine = Engine::spawn({
            let pending = pending.clone();

            move |event| {
                let _ = sender.send(event);

                if !pending.swap(true, Ordering::AcqRel) {
                    let _ = waker.unbounded_send(());
                }
            }
        });

        let store = options.store.clone();
        let settings = store.settings();
        let look_for_updates = options.updates;
        let system_accent=if settings.accent==Accent::Windows{ui::theme::windows_accent()}else{None};

        let mut app = Self {
            engine,
            events,
            pending,
            viewer: Viewer::default(),
            sidebar: sidebar::State::default(),
            palette: options.theme.or_else(|| options.light.then_some(Appearance::Light))
                .or(settings.theme).unwrap_or(if settings.light { Appearance::Light } else { Appearance::Dark }).palette().with_accent(settings.accent,system_accent),
            system_accent,
            accent_input: settings.accent.color(system_accent).map(Accent::hex).unwrap_or_default(),
            backdrop_detail: None,
            glass_handle:0,
            backdrop_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            page_input: String::new(),
            find: Find::default(),
            toast: None,
            opening: None,
            documents: Vec::new(),
            store,
            settings,
            settings_open: options.show_settings,
            maximized: false,
            updates: Updates::default(),
            forgotten: None,
            turned: 0.0,
            modifiers: keyboard::Modifiers::default(),
            options,
            screenshot_countdown: None,
            scroll_test: None,
            resting_since: None,
        };

        app.apply_savings();

        trace::mark("boot");

        // The window does not exist yet, but where the page view will be in
        // it is known. Assuming that much lets the engine render the first
        // screen while the graphics device is still starting; if the guess
        // is off, the view corrects it when it is first laid out.
        if let Some(scale_factor) = app.options.scale_factor {
            app.viewer.set_scale_factor(scale_factor);
            icon::set_scale_factor(scale_factor);
        }

        // Hidden unless the command line asks for one of its lists.
        app.sidebar.open = matches!(app.options.sidebar.as_deref(), Some("outline" | "pages"));

        let view = ui::page_view_size(WINDOW, app.sidebar.open);

        app.viewer.set_viewport(view);
        // The sidebar's list reports its height only once it is scrolled.
        app.sidebar.height = view.height - sidebar::HEADER;

        if let Some(path) = app.options.file.clone() {
            for file in std::iter::once(path.clone()).chain(app.options.additional_files.iter().cloned()) {
                if !app.documents.contains(&file) { app.documents.push(file); }
            }
            app.open(path);
        } else if app.options.screenshot.is_some() {
            app.screenshot_countdown = Some(3);
        }

        let events = Task::stream(woken.map(|()| Message::Engine));
        let scale = window::oldest()
            .and_then(window::scale_factor)
            .map(Message::ScaleFactor);

        let updates = if look_for_updates {
            updates::schedule()
        } else {
            Task::none()
        };

        (app, Task::batch([events, scale, updates]))
    }

    pub fn title(&self) -> String {
        match self.viewer.document() {
            Some(doc) if !doc.title.is_empty() => format!("{} — Klein Reader", doc.title),
            _ => "Klein Reader".into(),
        }
    }

    pub fn theme(&self) -> iced::Theme {
        self.palette.iced()
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subscriptions = vec![
            keyboard::listen().map(Message::Key),
            iced::event::listen_with(escape),
            iced::event::listen_with(window_event),
        ];

        if self.toast.is_some()
            || self.screenshot_countdown.is_some()
            || self.resting_since.is_some()
        {
            subscriptions.push(iced::time::every(Duration::from_millis(200)).map(Message::Tick));
        }

        if self.settings.accent==Accent::Windows {
            subscriptions.push(iced::time::every(Duration::from_secs(2)).with(self.system_accent).filter_map(|(known,_)|(ui::theme::windows_accent()!=known).then_some(Message::PollAccent)));
        }
        if self.scroll_test.is_some() {
            subscriptions.push(window::frames().map(Message::Frame));
        }

        Subscription::batch(subscriptions)
    }

    pub fn view(&self) -> Element<'_, Message> {
        trace::mark("first view");
        ui::view(self)
    }

    fn open(&mut self, path: PathBuf) {
        // It may be the same document, to be read from where it is now.
        self.remember_place();

        let plan = self.plan(self.store.place(&path));

        self.opening = Some(path.clone());
        self.engine.open(path, Some(plan));
    }

    /// Remembers where the reader is, for when they open the document again.
    /// If that cannot be saved, there is nothing for them to do about it.
    pub fn active_document(&self) -> Option<usize> {
        let path = self.opening.as_ref().or_else(|| self.document().map(|d| &d.path))?;
        self.documents.iter().position(|p| p == path)
    }

    fn switch_document(&mut self, index: usize) {
        if Some(index) != self.active_document() {
            if let Some(path) = self.documents.get(index).cloned() {
                self.open(path);
            }
        }
    }

    fn remember_place(&self) {
        if let Some(doc) = self.document()
            && self.forgotten != Some(doc.id)
        {
            let _ = self.store.remember(&doc.path, self.viewer.place());
        }
    }

    fn set_theme(&mut self, theme: Appearance) -> Task<Message> {
        self.palette = theme.palette().with_accent(self.settings.accent,self.system_accent);
        self.change_settings(|settings| {
            settings.theme = Some(theme);
            settings.light = !theme.palette().is_dark;
        });
        self.apply_backdrop()
    }

    fn apply_backdrop(&self) -> Task<Message> {
        let appearance=self.palette.appearance;
        let epoch=self.backdrop_epoch.fetch_add(1,Ordering::AcqRel)+1;
        let latest=self.backdrop_epoch.clone();
        let probe=self.options.glass_probe.clone();
        let qa=self.options.qa_window;
        window::oldest().and_then(move |id| {
            let latest=latest.clone(); let probe=probe.clone();
            window::run(id,move |win| {
            if latest.load(Ordering::Acquire)!=epoch{
                return Message::BackdropApplied(epoch,crate::glass::Status{active:false,detail:"Superseded".into(),readback:None,handle:0,pending:false});
            }
            let handle=window_handle(win);
            crate::chrome::install(handle);
            if qa {crate::chrome::show_qa(handle); }
            let status=if let Some(path)=probe {
                let (status,report)=crate::glass::probe(handle);
                let _=std::fs::write(path,report);
                status
            }else{
                crate::glass::apply(handle,appearance)
            };
            Message::BackdropApplied(epoch,status)
        })})
    }

    fn change_settings(&mut self, change: impl Fn(&mut Settings)) {
        change(&mut self.settings);

        if let Err(error) = self.store.change(change) {
            self.notify(
                format!("The settings could not be saved. {error}"),
                Tone::Error,
            );
        }
    }

    fn apply_savings(&mut self) {
        self.viewer.set_save_memory(self.settings.save_memory);
        crate::glass::set_save_power(self.settings.save_power);
    }

    /// Lets other processes find the window by the document in it.
    fn mark_window(&self) -> Task<Message> {
        let file = self.document().and_then(|doc| doc.file);

        window::oldest()
            .and_then(move |id| {
                window::run(id, move |window| {
                    instance::mark(window_handle(window), file);
                })
            })
            .discard()
    }

    /// Works out what a document about to be opened will be asked for
    /// first, by laying it out in a view the shape of this one, at the place
    /// it will be shown from.
    fn plan(&self, place: Option<Place>) -> engine::Plan {
        let mut options = self.options.clone();
        let viewport = self.viewer.viewport();
        let scale_factor = self.viewer.scale_factor();
        let (open, height) = (self.sidebar.open, self.sidebar.height);

        Box::new(move |doc| {
            let mut viewer = Viewer::default();
            let mut sidebar = sidebar::State::default();

            viewer.set_scale_factor(scale_factor);
            viewer.set_viewport(viewport);
            sidebar.open = open;
            sidebar.height = height;

            present(&mut viewer, &mut sidebar, &mut options, doc.clone(), place);

            let thumbnails = sidebar_thumbnails(&sidebar, &viewer);

            viewer.wanted(thumbnails)
        })
    }

    /// Takes in everything the engine has produced since last asked.
    fn drain(&mut self) -> Task<Message> {
        self.pending.store(false, Ordering::Release);

        let mut tasks = Vec::new();

        while let Ok(event) = self.events.try_recv() {
            tasks.push(self.engine_event(event));
        }

        Task::batch(tasks)
    }

    fn notify(&mut self, text: impl Into<String>, tone: Tone) {
        self.toast = Some(Toast {
            text: text.into(),
            tone,
            expires: Some(
                Instant::now()
                    + Duration::from_millis(if tone == Tone::Error { 6000 } else { 2600 }),
            ),
            progress: None,
        });
    }

    /// Goes where a link leads.
    fn follow(&mut self, target: Target) {
        // What the press that clicked the link began to select.
        self.viewer.clear_selection();

        match target {
            Target::Page { page, top } => self.viewer.go_to(page, top),
            Target::Uri(uri) => match web::Address::parse(&uri) {
                Some(address) => {
                    self.notify(format!("Opening {}", address.place()), Tone::Info);
                    address.open();
                }
                None => self.notify(
                    "Folio only opens links to web pages and mail addresses.",
                    Tone::Error,
                ),
            },
        }
    }

    fn document(&self) -> Option<&Arc<DocInfo>> {
        self.viewer.document()
    }

    fn set_scale_factor(&mut self, scale_factor: f32) {
        self.viewer.set_scale_factor(scale_factor);
        icon::set_scale_factor(scale_factor);
    }

    /// Tells the engine what the current view is missing. Called after
    /// anything that changes what is on screen.
    fn sync(&mut self) {
        let wanted = self
            .viewer
            .wanted(sidebar_thumbnails(&self.sidebar, &self.viewer));

        if self.document().is_some() && self.viewer.has_viewport() && self.viewer.is_complete() {
            trace::mark("view complete");
        }

        if let Some(test) = self.scroll_test.as_mut() {
            test.missing = !self.viewer.is_complete();
        }

        let settled = self.opening.is_none()
            && !self.find.searching
            && self.viewer.has_viewport()
            && wanted.previews.is_empty()
            && wanted.tiles.is_empty()
            && wanted.texts.is_empty()
            && wanted.thumbnails.is_empty();

        if settled && self.screenshot_countdown.is_none() && self.options.screenshot.is_some() {
            self.screenshot_countdown = Some(2);
        }

        if settled
            && self.document().is_some()
            && self.scroll_test.is_none()
            && self.options.scroll_test.is_some()
        {
            trace::memory("before scrolling");
            self.scroll_test = Some(ScrollTest {
                last: Instant::now(),
                intervals: Vec::new(),
                missing: false,
                incomplete: 0,
            });
        }

        let page = self.viewer.current_page();

        if let Some(doc) = self.document().cloned() {
            self.engine.want(doc.id, wanted);
            self.sidebar.follow(Some(&doc), page);
        }
    }

    /// Searches the document for the find bar's query, from where the reader
    /// is. A blank query only clears the last search.
    fn search(&mut self) {
        let from = self.viewer.begin_search();

        self.find.id += 1;
        self.find.searching = !self.find.query.trim().is_empty();
        self.find.capped = false;
        trace::note(|| format!("search for {:?}", self.find.query));
        self.engine
            .search(self.find.id, self.find.query.clone(), from);
    }

    fn open_find(&mut self) -> Task<Message> {
        if self.document().is_none() {
            return Task::none();
        }

        // Reopening brings the last query's matches back.
        if !self.find.open {
            self.find.open = true;
            self.search();
        }

        Task::batch([
            iced::widget::operation::focus(Find::FIELD),
            iced::widget::operation::select_all(Find::FIELD),
        ])
    }

    fn close_find(&mut self) -> Task<Message> {
        self.find.open = false;
        self.find.id += 1;
        self.find.searching = false;
        self.engine.search(self.find.id, String::new(), 0);
        self.viewer.clear_matches();

        // Hand the keyboard back to the document: focusing an id nothing
        // carries takes focus away from the field.
        iced::widget::operation::focus(iced::widget::Id::new("document"))
    }

    fn refresh_page_input(&mut self) {
        self.page_input = if self.document().is_some() {
            (self.viewer.current_page() + 1).to_string()
        } else {
            String::new()
        };
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let page_before = self.viewer.current_page();
        let produced = self.drain();
        let task = self.handle(message);
        if !self.settings_open || !self.palette.native_glass {ui::popup_glass::clear(self.glass_handle,5);}
        if !self.find.open || !self.palette.native_glass || self.viewer.slide().is_some() {ui::popup_glass::clear(self.glass_handle,6);}

        // The page view says what it covers whenever it is drawn, but not when it goes.
        if self.document().is_none() || self.opening.is_some() {crate::glass::set_opaque(self.glass_handle,&[]);}

        self.sync();

        let page = self.viewer.current_page();

        if page != page_before {
            self.refresh_page_input();

            // After what the engine's events asked for: a new document
            // sends the sidebar to the top first, then to the page.
            return Task::batch([produced.chain(self.sidebar.reveal_page(page)), task]);
        }

        Task::batch([produced, task])
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            // Every update takes in what the engine has produced.
            Message::Engine | Message::OverlayBlocked => {}
            Message::Viewer(interaction) => match interaction {
                Interaction::Resized(size) => {
                    // Published while the first frame was being drawn.
                    trace::mark("first frame drawn");
                    self.viewer.set_viewport(size);
                }
                // Nothing else can be done to a slide.
                Interaction::Turned { notches } => self.slide_turned(notches),
                Interaction::Pressed { at, .. } if self.viewer.slide().is_some() => {
                    self.slide_pressed(at);
                }
                _ if self.viewer.slide().is_some() => {}
                Interaction::Scrolled { dx, dy } => self.viewer.scroll_by(dx, dy),
                Interaction::Zoomed { factor, at } => self.viewer.zoom_by(factor, Some(at)),
                Interaction::Pressed {
                    at,
                    granularity,
                    extend,
                } => self.viewer.press(at, granularity, extend),
                Interaction::Dragged { at } => self.viewer.drag(at),
                Interaction::Released => {}
                Interaction::Clicked { at } => {
                    if let Some(target) = self.viewer.link_at(at).map(|link| link.target.clone()) {
                        self.follow(target);
                    }
                }
                Interaction::ScrolledTo { fraction } => self.viewer.scroll_to_fraction(fraction),
            },
            Message::OpenDialog => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Open document")
                            .add_filter("PDF and Word documents", &["pdf", "doc", "docx"])
                            .add_filter("PDF", &["pdf"])
                            .add_filter("Word", &["doc", "docx"])
                            .add_filter("All files", &["*"])
                            .pick_file()
                            .await
                            .map(|file| file.path().to_path_buf())
                    },
                    Message::Open,
                );
            }
            Message::Open(path) => {
                if let Some(path) = path {
                    self.open(path);
                }
            }
            Message::SwitchDocument(index) => self.switch_document(index),
            Message::CloseDocument(index) => {
                if index < self.documents.len() {
                    let was_active = Some(index) == self.active_document();
                    self.documents.remove(index);
                    if self.documents.is_empty() {
                        self.remember_place();
                        return iced::exit();
                    }
                    if was_active {
                        if let Some(path) = self.documents.get(index.min(self.documents.len() - 1)).cloned() {
                            self.open(path);
                        }
                    }
                }
            }
            Message::ToggleSidebar => self.sidebar.open = !self.sidebar.open,
            Message::ShowTab(tab) => {
                self.sidebar.show(tab);
                return self.sidebar.reveal_page(self.viewer.current_page());
            }
            Message::ToggleOutline(index) => {
                let doc = self.document().cloned();
                self.sidebar.toggle(doc.as_deref(), index);
            }
            Message::GoTo(page) => self.viewer.go_to_page(page),
            Message::SidebarScrolled(viewport) => {
                self.sidebar.offset = viewport.absolute_offset().y;
                self.sidebar.height = viewport.bounds().height;
            }
            Message::PageInput(value) => {
                self.page_input = value.chars().filter(char::is_ascii_digit).take(7).collect();
            }
            Message::PageSubmit => {
                if let Ok(page) = self.page_input.parse::<u32>() {
                    self.viewer.go_to_page(page.saturating_sub(1));
                }
                self.refresh_page_input();

                // Hand the keyboard back to the document, as closing the
                // find bar does.
                return iced::widget::operation::focus(iced::widget::Id::new("document"));
            }
            Message::Zoom(direction) => self.viewer.zoom_step(direction),
            Message::ZoomReset => self.viewer.zoom_to(1.0, None),
            Message::Fit(fit) => {
                // Pressing the active mode again releases it.
                let fit = if self.viewer.fit() == fit {
                    Fit::Manual
                } else {
                    fit
                };
                self.viewer.set_fit(fit);
            }
            Message::Export => {
                let Some(doc) = self.document() else {
                    return Task::none();
                };

                let name = doc
                    .path
                    .file_stem()
                    .map(|stem| format!("{}.md", stem.to_string_lossy()))
                    .unwrap_or_else(|| "document.md".into());
                let directory = doc.path.parent().map(PathBuf::from);

                return Task::perform(
                    async move {
                        let mut dialog = rfd::AsyncFileDialog::new()
                            .set_title("Export as Markdown")
                            .set_file_name(name)
                            .add_filter("Markdown", &["md"]);

                        if let Some(directory) = directory {
                            dialog = dialog.set_directory(directory);
                        }

                        dialog
                            .save_file()
                            .await
                            .map(|file| file.path().to_path_buf())
                    },
                    Message::ExportTo,
                );
            }
            Message::ExportTo(dest) => {
                if let Some(dest) = dest {
                    self.toast = Some(Toast {
                        text: "Exporting to Markdown…".into(),
                        tone: Tone::Info,
                        expires: None,
                        progress: Some(0.0),
                    });
                    self.engine.export_markdown(dest);
                }
            }
            Message::Print => {
                if self.document().is_some() {
                    return window::oldest()
                        .and_then(|id| window::run(id, |window| window_handle(window)))
                        .map(Message::PrintOwner);
                }
            }
            Message::PrintOwner(owner) => {
                let pages = self.viewer.page_count();
                let current = self.viewer.current_page();

                // The system dialog is modal and blocks its thread.
                let (sender, receiver) = oneshot::channel();

                std::thread::spawn(move || {
                    let _ = sender.send(print::prompt(owner, pages, current));
                });

                return Task::perform(receiver, |target| {
                    Message::PrintTarget(Once::new(target.unwrap_or(Ok(None))))
                });
            }
            Message::PrintTarget(target) => match target.take() {
                Some(Ok(Some(target))) => {
                    self.toast = Some(Toast {
                        text: "Printing…".into(),
                        tone: Tone::Info,
                        expires: None,
                        progress: Some(0.0),
                    });
                    self.engine.print(target);
                }
                Some(Err(error)) => self.notify(error, Tone::Error),
                _ => {}
            },
            Message::ToggleTheme => {
                let next = self.palette.appearance.next();
                return self.set_theme(next);
            }
            Message::SelectTheme(theme) => return self.set_theme(theme),
            Message::SelectAccent(choice) => {
                if choice==Accent::Windows{self.system_accent=ui::theme::windows_accent();}
                self.accent_input=choice.color(self.system_accent).map(Accent::hex).unwrap_or_default();
                self.change_settings(|settings|settings.accent=choice);
                self.palette=self.palette.appearance.palette().native(self.palette.native_glass).with_accent(choice,self.system_accent);
            }
            Message::AccentInput(value) => self.accent_input=value.chars().take(16).collect(),
            Message::ApplyAccent => {
                if let Some(color)=Accent::parse_hex(&self.accent_input){
                    return self.handle(Message::SelectAccent(Accent::Custom(color)));
                }
            }
            Message::PollAccent => {
                if self.settings.accent==Accent::Windows {
                    let value=ui::theme::windows_accent();
                    if value!=self.system_accent{
                        self.system_accent=value;
                        self.palette=self.palette.appearance.palette().native(self.palette.native_glass).with_accent(Accent::Windows,value);
                    }
                }
            }
            Message::RefreshBackdrop => {
                if self.palette.appearance==Appearance::Glass && self.glass_handle==0 {return self.apply_backdrop();}
            }
            Message::BackdropApplied(epoch,status) => {
                if self.backdrop_epoch.load(Ordering::Acquire)==epoch{
                    self.glass_handle=status.handle;
                    self.palette=self.palette.appearance.palette().native(status.active).with_accent(self.settings.accent,self.system_accent);
                    self.backdrop_detail=Some(status.detail.clone());
                    if self.options.glass_probe.is_some(){return window::oldest().and_then(window::close);}
                    if status.pending || status.active {
                        // Every message draws the window again, so only a change of the glass is one.
                        let latest=self.backdrop_epoch.clone();
                        return Task::perform(async move {
                            let delay=Duration::from_millis(if status.pending{50}else{500});
                            loop {
                                tokio::time::sleep(delay).await;
                                if latest.load(Ordering::Acquire)!=epoch{return status;}
                                let now=crate::glass::poll(status.handle);
                                if let Some(path)=std::env::var_os("KLEIN_GLASS_QA_REPORT"){let _=std::fs::write(path,&now.detail);}
                                if (now.active,now.pending)!=(status.active,status.pending){return now;}
                            }
                        },move |status| Message::BackdropApplied(epoch,status));
                    }
                }
            }
            Message::ToggleTwoUp => self.viewer.set_two_up(!self.viewer.is_two_up()),
            Message::StartSlides => return self.start_slides(0),
            Message::ToggleSettings => {
                self.settings_open = !self.settings_open;

                // Another window may have changed them.
                if self.settings_open {
                    self.settings = self.store.settings();
                    self.apply_savings();
                    self.updates.status = None;
                }
            }
            Message::RememberPlaces(remember) => {
                self.change_settings(|settings| settings.remember_places = remember);
            }
            Message::ForgetPlaces => match self.store.forget_places() {
                Ok(()) => {
                    self.forgotten = self.document().map(|doc| doc.id);
                    self.notify("Reading positions cleared", Tone::Info);
                }
                Err(error) => self.notify(
                    format!("The reading positions could not be cleared. {error}"),
                    Tone::Error,
                ),
            },
            Message::SaveMemory(save) => {
                self.change_settings(|settings| settings.save_memory = save);
                self.apply_savings();
            }
            Message::SavePower(save) => {
                self.change_settings(|settings| settings.save_power = save);
                self.apply_savings();
            }
            Message::CheckForUpdates(check) => {
                self.change_settings(|settings| settings.check_for_updates = check);
            }
            Message::UpdatesDue => return self.updates_due(),
            Message::CheckNow => return self.check_for_updates(true),
            Message::UpdateFound { found, asked } => self.update_found(found, asked),
            Message::InstallUpdate => return self.install_update(),
            Message::OpenReleasePage => self.open_release_page(),
            Message::DismissUpdate => self.dismiss_update(),
            Message::Find => return self.open_find(),
            Message::FindInput(query) => {
                self.find.query = query;
                self.search();
            }
            Message::FindSubmit => {
                self.viewer
                    .step_match(if self.modifiers.shift() { -1 } else { 1 });
            }
            Message::FindStep(direction) => self.viewer.step_match(direction),
            Message::Escape => {
                if self.viewer.slide().is_some() {
                    return self.end_slides();
                }

                if self.settings_open {
                    self.settings_open = false;
                    return Task::none();
                }

                if self.find.open {
                    return self.close_find();
                }

                self.viewer.clear_selection();
            }
            Message::Key(keyboard::Event::KeyPressed { key, physical_key, modifiers, .. }) => {
                // keyboard::listen only delivers events the focused widgets ignored.
                return self.key_pressed(shortcuts::command_key(key, physical_key, modifiers), modifiers);
            }
            Message::Key(keyboard::Event::ModifiersChanged(modifiers)) => {
                self.modifiers = modifiers;
            }
            Message::Key(_) => {}
            Message::FileDropped(path) => self.open(path),
            Message::WindowOpened => return Task::batch([self.mark_window(),self.apply_backdrop(),window::oldest().and_then(window::is_maximized).map(Message::WindowMaximized)]),
            Message::WindowMinimize => return window::oldest().and_then(|id|window::minimize(id,true)),
            Message::WindowMaximize => return window::oldest().and_then(window::toggle_maximize),
            Message::WindowDrag => return window::oldest().and_then(window::drag),
            Message::WindowResized => return window::oldest().and_then(window::is_maximized).map(Message::WindowMaximized),
            Message::WindowMaximized(state) => self.maximized=state,
            Message::Close => {
                crate::glass::detach(self.glass_handle);
                self.remember_place();
                return iced::exit();
            }
            Message::ScaleFactor(scale_factor) => self.set_scale_factor(scale_factor),
            Message::Tick(now) => {
                if self
                    .toast
                    .as_ref()
                    .and_then(|toast| toast.expires)
                    .is_some_and(|expires| now >= expires)
                {
                    self.toast = None;
                }

                if self
                    .resting_since
                    .is_some_and(|since| now.duration_since(since) >= SCROLL_TEST_REST)
                {
                    trace::memory("at rest");
                    return iced::exit();
                }

                match self.screenshot_countdown {
                    Some(0) => {
                        self.screenshot_countdown = Some(u8::MAX);
                        trace::memory("settled");
                        trace::note(|| self.viewer.cache_report());

                        return window::oldest()
                            .and_then(window::screenshot)
                            .map(|shot| Message::Screenshot(Once::new(shot)));
                    }
                    Some(u8::MAX) => {}
                    Some(frames) => self.screenshot_countdown = Some(frames - 1),
                    None => {}
                }
            }
            Message::Frame(now) => return self.scroll_test_frame(now),
            Message::DismissToast => self.toast = None,
            Message::Screenshot(shot) => {
                if let (Some(shot), Some(path)) = (shot.take(), self.options.screenshot.clone()) {
                    let saved = image::save_buffer(
                        &path,
                        &shot.rgba,
                        shot.size.width,
                        shot.size.height,
                        image::ColorType::Rgba8,
                    );

                    if let Err(error) = saved {
                        eprintln!("screenshot failed: {error}");
                    }
                }

                return iced::exit();
            }
        }

        Task::none()
    }

    fn engine_event(&mut self, event: engine::Event) -> Task<Message> {
        let current = self.document().map(|doc| doc.id);

        match event {
            engine::Event::Opened(doc) => {
                trace::mark("opened received");
                if !self.documents.iter().any(|p| p == &doc.path) {
                    self.documents.push(doc.path.clone());
                }

                // Unless the user has gone on to open another.
                if self.opening.as_ref() == Some(&doc.path) {
                    self.opening = None;
                }

                // The reader may have moved on while it was being opened.
                if self.document().is_some_and(|old| old.path != doc.path) {
                    self.remember_place();
                }

                // What was being done with the last document was dropped
                // along with it, and will not be heard of again.
                if self.is_working() {
                    self.toast = None;
                }

                let window = if self.viewer.slide().is_some() {
                    slides::leave_full_screen()
                } else {
                    Task::none()
                };

                let place = self.store.place(&doc.path);

                present(
                    &mut self.viewer,
                    &mut self.sidebar,
                    &mut self.options,
                    doc,
                    place,
                );

                self.refresh_page_input();

                if let Some(query) = self.options.find.take() {
                    self.find.open = true;
                    self.find.query = query;
                }

                // The find bar stays open across documents, on its query.
                if self.find.open {
                    self.search();
                }

                let print = if std::mem::take(&mut self.options.print) {
                    Task::done(Message::Print)
                } else {
                    Task::none()
                };

                let slides = if std::mem::take(&mut self.options.slides) {
                    self.start_slides(self.viewer.current_page())
                } else {
                    Task::none()
                };

                return Task::batch([
                    sidebar::reset_scroll(),
                    print,
                    window.chain(slides),
                    self.mark_window(),
                ]);
            }
            engine::Event::OpenFailed { path, error } => {
                if self.opening.as_ref() == Some(&path) {
                    self.opening = None;
                }

                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();

                self.notify(format!("Could not open {name}. {error}"), Tone::Error);
            }
            engine::Event::Tile { doc, key, picture } if Some(doc) == current => {
                trace::mark("first tile received");
                self.viewer.insert_tile(key, picture);
            }
            engine::Event::Preview { doc, page, picture } if Some(doc) == current => {
                self.viewer.insert_preview(page, picture);
            }
            engine::Event::Thumbnail { doc, page, bitmap } if Some(doc) == current => {
                self.viewer.insert_thumbnail(page, bitmap);
            }
            engine::Event::Text { doc, page, text } if Some(doc) == current => {
                self.viewer.insert_text(page, text);
            }
            engine::Event::Matches {
                doc,
                search,
                matches,
            } if Some(doc) == current && search == self.find.id => {
                self.viewer.add_matches(matches);
            }
            engine::Event::SearchDone {
                doc,
                search,
                capped,
            } if Some(doc) == current && search == self.find.id => {
                trace::note(|| format!("search done: {} matches", self.viewer.match_count()));
                self.find.searching = false;
                self.find.capped = capped;
                self.viewer.finish_search();
            }
            engine::Event::Tile { .. }
            | engine::Event::Preview { .. }
            | engine::Event::Thumbnail { .. }
            | engine::Event::Text { .. }
            | engine::Event::Matches { .. }
            | engine::Event::SearchDone { .. } => {}
            engine::Event::Progress { kind, done, total } => {
                let label = match kind {
                    JobKind::Export => "Exporting to Markdown…",
                    JobKind::Print => "Printing…",
                };

                self.toast = Some(Toast {
                    text: label.into(),
                    tone: Tone::Info,
                    expires: None,
                    progress: Some(done as f32 / total.max(1) as f32),
                });
            }
            engine::Event::Copied(text) => {
                if !text.is_empty() {
                    self.notify("Copied to clipboard", Tone::Info);
                    return iced::clipboard::write(text);
                }
            }
            engine::Event::Exported(path) => {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();

                self.notify(format!("Exported {name}"), Tone::Info);
            }
            engine::Event::Printed => self.notify("Sent to printer", Tone::Info),
            engine::Event::JobFailed { kind, error } => {
                let what = match kind {
                    JobKind::Export => "Export failed",
                    JobKind::Print => "Printing failed",
                };

                self.notify(format!("{what}. {error}"), Tone::Error);
            }
        }

        Task::none()
    }

    /// Advances the scroll test by a frame; at its end, reports and quits.
    fn scroll_test_frame(&mut self, now: Instant) -> Task<Message> {
        let frames = self.options.scroll_test.unwrap_or(0) as usize;

        let Some(test) = self.scroll_test.as_mut() else {
            return Task::none();
        };

        test.intervals
            .push(now.duration_since(test.last).as_secs_f32() * 1000.0);
        test.last = now;
        test.incomplete += test.missing as u32;

        if test.intervals.len() <= frames {
            self.viewer.scroll_by(0.0, SCROLL_TEST_STEP);
            return Task::none();
        }

        // The first interval runs from the end of loading, not from a frame.
        let mut intervals = test.intervals.split_off(1);
        let incomplete = test.incomplete;
        let slowest = intervals
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map_or(0, |(frame, _)| frame + 1);

        intervals.sort_by(f32::total_cmp);

        let at =
            |quantile: f32| intervals[((intervals.len() - 1) as f32 * quantile).round() as usize];

        trace::note(|| {
            format!(
                "scroll test: {} frames, interval p50 {:.2} ms, p95 {:.2} ms, p99 {:.2} ms, \
                 max {:.2} ms at frame {slowest}; {incomplete} frames with tiles in view missing",
                intervals.len(),
                at(0.5),
                at(0.95),
                at(0.99),
                at(1.0),
            )
        });
        trace::memory("after scrolling");
        trace::note(|| self.viewer.cache_report());

        // Stay a while, to see what is still held once things have settled.
        self.scroll_test = None;
        self.options.scroll_test = None;
        self.resting_since = Some(Instant::now());

        Task::none()
    }

    fn key_pressed(&mut self, key: Key, modifiers: keyboard::Modifiers) -> Task<Message> {
        // AltGr appears as Ctrl+Alt on Windows. Do not claim text/OS chords.
        if shortcuts::reserved_modifiers(modifiers) { return Task::none(); }
        if self.viewer.slide().is_some() {
            return self.slide_key_pressed(key, modifiers);
        }

        let command = modifiers.command();
        let step = if modifiers.shift() { -1 } else { 1 };

        match key.as_ref() {
            Key::Character("f") if command => return self.open_find(),
            Key::Character("g") if command && self.find.open => self.viewer.step_match(step),
            Key::Named(Named::F3) if self.find.open => self.viewer.step_match(step),
            Key::Named(Named::F3) => return self.open_find(),
            Key::Named(Named::Enter) if self.find.open => self.viewer.step_match(step),
            Key::Character("o") if command => return self.handle(Message::OpenDialog),
            Key::Character("w") if command => {
                if let Some(index) = self.active_document() { return self.handle(Message::CloseDocument(index)); }
            }
            Key::Named(Named::Tab) if command => {
                let n = self.documents.len();
                if n > 1 {
                    let current = self.active_document().unwrap_or(0);
                    let next = if modifiers.shift() { (current + n - 1) % n } else { (current + 1) % n };
                    self.switch_document(next);
                }
            }
            Key::Character("p") if command => return self.handle(Message::Print),
            Key::Character("e") if command => return self.handle(Message::Export),
            Key::Character("b") if command => self.sidebar.open = !self.sidebar.open,
            Key::Character("c") if command => {
                if let Some((from, to, granularity)) = self.viewer.selection() {
                    self.engine.copy(from, to, granularity);
                }
            }
            Key::Character("a") if command => self.viewer.select_all(),
            Key::Character("=" | "+") if command => self.viewer.zoom_step(1),
            Key::Character("-") if command => self.viewer.zoom_step(-1),
            Key::Character("0") if command => self.viewer.zoom_to(1.0, None),
            Key::Character("1") if command => self.viewer.set_fit(Fit::Width),
            Key::Character("2") if command => self.viewer.set_fit(Fit::Page),
            Key::Character("3") if command => return self.handle(Message::ToggleTwoUp),
            Key::Character(",") if command => return self.handle(Message::ToggleSettings),
            Key::Named(Named::F5) if modifiers.shift() => {
                return self.start_slides(self.viewer.current_page());
            }
            Key::Named(Named::F5) => return self.start_slides(0),
            Key::Named(Named::ArrowDown) => self.viewer.scroll_by(0.0, 56.0),
            Key::Named(Named::ArrowUp) => self.viewer.scroll_by(0.0, -56.0),
            Key::Named(Named::ArrowRight) => self.viewer.scroll_by(56.0, 0.0),
            Key::Named(Named::ArrowLeft) => self.viewer.scroll_by(-56.0, 0.0),
            Key::Named(Named::PageDown) => self.viewer.scroll_by_viewport(1.0),
            Key::Named(Named::PageUp) => self.viewer.scroll_by_viewport(-1.0),
            Key::Named(Named::Space) if modifiers.shift() => self.viewer.scroll_by_viewport(-1.0),
            Key::Named(Named::Space) => self.viewer.scroll_by_viewport(1.0),
            Key::Named(Named::Home) => self.viewer.go_to_start(),
            Key::Named(Named::End) => self.viewer.go_to_end(),
            _ => {}
        }

        Task::none()
    }
}

/// Shows a newly loaded document: from `place`, or else the top. The first
/// time, what the command line asked for comes before either.
fn present(
    viewer: &mut Viewer,
    sidebar: &mut sidebar::State,
    options: &mut Options,
    doc: Arc<DocInfo>,
    place: Option<Place>,
) {
    sidebar.set_document(&doc);
    viewer.set_document(doc);

    if let Some(place) = place {
        viewer.restore(place);
    }

    match options.sidebar.take().as_deref() {
        Some("pages") => sidebar.show(sidebar::Tab::Pages),
        Some("outline") => sidebar.show(sidebar::Tab::Outline),
        _ => {}
    }

    if options.select_all {
        viewer.select_all();
    }

    if let Some(zoom) = options.zoom.take() {
        viewer.zoom_to(zoom, None);
    }

    if let Some(page) = options.page.take() {
        viewer.go_to_page(page.saturating_sub(1));
    }
}

/// Pages whose thumbnails the sidebar is showing.
fn sidebar_thumbnails(sidebar: &sidebar::State, viewer: &Viewer) -> Range<u32> {
    if sidebar.open && sidebar.tab == sidebar::Tab::Pages && viewer.slide().is_none() {
        let rows = sidebar.visible_rows(viewer.page_count() as usize);
        rows.start as u32..rows.end as u32
    } else {
        0..0
    }
}

/// Escape, whether or not a widget took it: a focused text field does, to
/// drop its focus, and the key should still close the find bar.
fn escape(
    event: iced::Event,
    _status: iced::event::Status,
    _window: window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            ..
        }) => Some(Message::Escape),
        _ => None,
    }
}

/// The window events the app acts on. The rest are left out on purpose:
/// every message rebuilds the view and redraws, and Windows reports a move
/// for each step of dragging the window, which made the drag stutter.
fn window_event(
    event: iced::Event,
    _status: iced::event::Status,
    _window: window::Id,
) -> Option<Message> {
    match event {
        iced::Event::Window(window::Event::FileDropped(path)) => Some(Message::FileDropped(path)),
        iced::Event::Window(window::Event::Opened { .. }) => Some(Message::WindowOpened),
        iced::Event::Window(window::Event::Focused) => Some(Message::RefreshBackdrop),
        iced::Event::Window(window::Event::Resized(_)) => Some(Message::WindowResized),
        iced::Event::Window(window::Event::CloseRequested) => Some(Message::Close),
        iced::Event::Window(window::Event::Rescaled(scale_factor)) => {
            Some(Message::ScaleFactor(scale_factor))
        }
        _ => None,
    }
}

/// The native handle the print dialog should be owned by.
fn window_handle(window: &dyn window::Window) -> isize {
    use window::raw_window_handle::RawWindowHandle;

    match window.window_handle().map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
        _ => 0,
    }
}

/// The default executor starts a thread per core. All that runs on it here
/// is a timer and the wait for a dialog to close, so one thread will do.
struct Executor(tokio::runtime::Runtime);

impl iced::Executor for Executor {
    fn new() -> Result<Self, std::io::Error> {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map(Self)
    }

    fn spawn(&self, future: impl Future<Output = ()> + Send + 'static) {
        drop(self.0.spawn(future));
    }

    fn block_on<T>(&self, future: impl Future<Output = T>) -> T {
        self.0.block_on(future)
    }

    fn enter<R>(&self, f: impl FnOnce() -> R) -> R {
        let _guard = self.0.enter();
        f()
    }
}

fn window_icon() -> Option<window::Icon> {
    let icon = image::load_from_memory_with_format(
        include_bytes!("../assets/icon/folio.png"),
        image::ImageFormat::Png,
    )
    .ok()?
    .into_rgba8();

    let (width, height) = icon.dimensions();

    window::icon::from_rgba(icon.into_raw(), width, height).ok()
}

pub fn run(options: Options) -> iced::Result {
    let probe=options.glass_probe.is_some();
    let native_surface=crate::glass::supports_platform().is_ok();
    let mut window_settings=window::Settings{
        size: WINDOW, min_size:Some(MIN_WINDOW), icon:window_icon(),
        transparent:native_surface,visible:!probe && !options.qa_window,decorations:!cfg!(windows),
        ..window::Settings::default()
    };
    #[cfg(windows)]
    if probe{window_settings.platform_specific.skip_taskbar=true;}
    if options.qa_window {
        window_settings.position=window::Position::Specific(iced::Point::new(2270.0,110.0));
        window_settings.platform_specific.skip_taskbar=true;
    }
    iced::application(move || App::boot(options.clone()), App::update, App::view)
        .executor::<Executor>()
        .title(App::title)
        .theme(App::theme)
        .style(|app,_|app.palette.base_style())
        .subscription(App::subscription)
        .settings(iced::Settings {
            default_text_size: ui::theme::TEXT.into(),
            default_font: ui::font(),
            ..iced::Settings::default()
        })
        .window(window_settings)
        // There are things to save first: see `Message::Close`.
        .exit_on_close_request(false)
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::tests::fixture_path;
    use crate::store::tests::Scratch;
    use crate::ui::viewer::tests::on_screen;

    /// Runs updates until `done`, as the engine's wake-ups would.
    fn settle(app: &mut App, done: impl Fn(&App) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);

        while !done(app) {
            assert!(Instant::now() < deadline, "the view never settled");

            std::thread::sleep(Duration::from_millis(2));
            let _ = app.update(Message::Engine);
        }
    }

    #[test]
    fn klein_reader_native_glass_frame() {
        let Some(root)=std::env::var_os("KLEIN_READER_NATIVE_QA") else {return;};
        let path=PathBuf::from(std::env::var_os("KLEIN_READER_TEST_GRAPH").expect("test graph PDF"));
        let root=PathBuf::from(root);
        let (mut app,_) = App::boot(Options {
            file:Some(path),zoom:Some(0.65),theme:Some(Appearance::Glass),..Options::default()
        });
        settle(&mut app,|app|app.document().is_some()&&app.viewer.is_complete()&&app.viewer.has_preview(0));
        // DWM probe separately verifies the native surface. This offscreen WGPU
        // test proves the exact actual widgets draw alpha in chrome but not paper.
        app.palette=Appearance::Glass.palette().native(true);
        let mut ui=iced_test::Simulator::with_size(iced::Settings::default(),Size::new(1180.0,840.0),app.view());
        let snapshot=ui.snapshot(&app.palette.iced()).unwrap();
        assert!(snapshot.matches_image(root.join("NativeGlass.png")).unwrap());
        let image=image::open(root.join("NativeGlass-wgpu.png")).expect("actual GPU renderer snapshot").to_rgba8();
        let (w,h)=image.dimensions();
        let toolbar=image.get_pixel(w-80,12)[3];
        let canvas=image.get_pixel(w-30,h-45)[3];
        let paper=image.get_pixel(w/2,h/2)[3];
        let partial=image.pixels().filter(|p|p[3]>0&&p[3]<255).count();
        let opaque=image.pixels().filter(|p|p[3]==255).count();
        let pass=toolbar>0&&toolbar<255&&canvas>0&&canvas<255&&paper==255&&partial>1000&&opaque>1000;
        std::fs::write(root.join("frame-alpha.txt"),format!("Offscreen WGPU frame {w}x{h}: toolbar alpha={toolbar}, canvas alpha={canvas}, paper alpha={paper}; partial alpha pixels={partial}, opaque pixels={opaque}; PASS={pass}. Not a screenshot of desktop blur.\n")).unwrap();
        assert!(pass,"Native frame alpha: toolbar {toolbar}, canvas {canvas}, paper {paper}, partial {partial}, opaque {opaque}");
    }

    #[test]
    fn klein_reader_optical_popup_edge_ab(){
      let Some(root)=std::env::var_os("KLEIN_READER_EDGE_QA")else{return;};let root=PathBuf::from(root);
      let(w,h)=(600u32,360u32);let mut pixels=Vec::with_capacity((w*h*4)as usize);
      for y in 0..h{for x in 0..w{let v=y as f32-0.65*x as f32;let line=[5.,63.,118.].iter().any(|n|(v-n).abs()<1.6);let c=if line{[244,244,244,255]}else{[24,36,52,255]};pixels.extend_from_slice(&c);}}
      let handle=iced::widget::image::Handle::from_rgba(w,h,pixels);let sz=Size::new(w as f32,h as f32);
      for (name,legacy) in [("Edge-lines-V7",true),("Edge-lines-V8",false)]{
        ui::popup_glass::qa_v7(legacy);
        let base=iced::widget::Image::new(handle.clone()).width(iced::Fill).height(iced::Fill).content_fit(iced::ContentFit::Fill);
        let panel:iced::Element<'_,Message>=iced::widget::container(iced::widget::space()).width(260).height(160).into();let optic=ui::popup_glass::wrap(panel,0,1.,5,true);
        let content:iced::Element<'_,Message>=iced::widget::Stack::new().push(base).push(iced::widget::container(optic).center(iced::Fill)).into();
        let mut sim=iced_test::Simulator::with_size(iced::Settings::default(),sz,content);assert!(sim.snapshot(&iced::Theme::Dark).unwrap().matches_image(root.join(name)).unwrap());
      }
      let old=image::open(root.join("Edge-lines-V7-wgpu.png")).unwrap().to_rgba8();let new=image::open(root.join("Edge-lines-V8-wgpu.png")).unwrap().to_rgba8();
      let scale=old.width()as f32/w as f32;
      let x=(173.*scale).round() as u32;
      let centroid=|im:&image::RgbaImage|{let lum=|y:u32|{let c=im.get_pixel(x,y);(c[0] as f32+c[1] as f32+c[2] as f32)/3.};let dark=lum((215.*scale) as u32);let mut v=0.;let mut k=0.;for y in ((165.*scale) as u32)..((210.*scale) as u32){let weight=(lum(y)-dark).max(0.);v+=weight*y as f32;k+=weight;}assert!(k>10.);v/k/scale};
      let a=centroid(&old);let b=centroid(&new);let change=b-a;
      let mut outside=0;for y in 0..old.height(){for x in 0..(160.*scale) as u32{if old.get_pixel(x,y)!=new.get_pixel(x,y){outside+=1;}}}
      assert_eq!(outside,0);assert!(change>4.,"V8 edge line displacement not sufficiently stronger: {a:.2} -> {b:.2} ({change:+.2}) CSS px");
      let path=PathBuf::from(std::env::var_os("KLEIN_READER_TEST_GRAPH").expect("test graph"));let (mut app,_)=App::boot(Options{file:Some(path),zoom:Some(0.65),theme:Some(Appearance::Glass),..Options::default()});
      settle(&mut app,|a|a.document().is_some()&&a.viewer.is_complete()&&a.viewer.has_preview(0));app.palette=Appearance::Glass.palette().native(true);app.settings_open=true;let before=app.viewer.layout_probe();
      for(name,legacy)in[("PDF-edge-V7",true),("PDF-edge-V8",false)]{ui::popup_glass::qa_v7(legacy);let mut sim=iced_test::Simulator::with_size(iced::Settings::default(),Size::new(1180.,840.),app.view());assert!(sim.snapshot(&app.palette.iced()).unwrap().matches_image(root.join(name)).unwrap());assert_eq!(before,app.viewer.layout_probe());}
      ui::popup_glass::qa_v7(false);
      let pdf7=image::open(root.join("PDF-edge-V7-wgpu.png")).unwrap().to_rgba8();let pdf8=image::open(root.join("PDF-edge-V8-wgpu.png")).unwrap().to_rgba8();let(w,h)=pdf7.dimensions();let mut outside_pdf=0;let mut changed_edge=0;
      for y in h/5..h*3/5{for x in w/5..w/2{if pdf7.get_pixel(x,y)!=pdf8.get_pixel(x,y){outside_pdf+=1;}}}
      // Right popup's left bevel lies around x=1540 physical px at 2x.
      for y in 280..750{for x in 1542..1600{if pdf7.get_pixel(x,y)!=pdf8.get_pixel(x,y){changed_edge+=1;}}}
      assert_eq!(outside_pdf,0);assert!(changed_edge>1000);assert_eq!(pdf8.get_pixel(w/2,h/2)[3],255);
      std::fs::write(root.join("edge-ab.txt"),format!("Actual WGPU same synthetic line crossing left bezel (x=173 CSS, 3 px inside): V7 centroid {:.2}, V8 {:.2}, additional bending {:+.2} CSS px. Outside mismatch={outside}. Exact PDF same geometry/zoom; outside control mismatch={outside_pdf}, changed bevel pixels={changed_edge}, paper alpha 255. PASS.\n",a,b,change)).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn klein_reader_hyperglass_popup_lens_gpu(){
      let Some(root)=std::env::var_os("KLEIN_READER_POPUP_GPU_QA")else{return;};let root=PathBuf::from(root);
      let (w,h)=(700u32,420u32);let mut input=Vec::with_capacity((w*h*4)as usize);
      for y in 0..h{for x in 0..w{let r=if (x/70)%2==0{230}else{40};let b=if(y/60)%2==0{220}else{45};let g=if(x/70)%2==0{30}else{170};input.extend_from_slice(&[b,g,r,255]);}}
      let lens=rf_glass::LensShot{rect:[370.,30.,300.,230.],clip:Some([370.,30.,300.,230.]),radius:8.,opacity:1.};
      let look=rf_glass::LookParams{frost:54.,tint:83.,refraction:60.,saturation:28.};
      let frames=rf_glass::render_offscreen_look((&input,w,h),(0,0,w,h),8.,1.,true,&look,true,&[vec![],vec![lens]]).expect("actual D3D11 shader render");
      let mut altered=0;let mut distant=0;
      for y in 70..220{for x in 400..640{let i=((y*w+x)*4)as usize;if frames[0][i..i+4]!=frames[1][i..i+4]{altered+=1;}}}
      for y in 70..220{for x in 20..210{let i=((y*w+x)*4)as usize;if frames[0][i..i+4]!=frames[1][i..i+4]{distant+=1;}}}
      assert!(altered>10000);assert_eq!(distant,0);
      for (name,bgra) in [("HyperGlass-base",&frames[0]),("HyperGlass-popup-lens",&frames[1])]{let mut rgba=bgra.clone();for c in rgba.chunks_exact_mut(4){c.swap(0,2);}image::save_buffer(root.join(format!("{name}.png")),&rgba,w,h,image::ColorType::Rgba8).unwrap();}
      std::fs::write(root.join("hyperglass-lens-test.txt"),format!("Actual RustyFiles MIT D3D11 HyperGlass offscreen synthetic input: altered lens interior pixels {altered}, altered distant pixels {distant}; PASS. No screen capture.\n")).unwrap();
    }

    #[test]
    fn klein_reader_optical_popup_synthetic(){
      let Some(root)=std::env::var_os("KLEIN_READER_POPUP_GPU_QA")else{return;};let root=PathBuf::from(root);
      let (w,h)=(600u32,360u32);let mut pixels=Vec::with_capacity((w*h*4)as usize);
      for y in 0..h {for x in 0..w {let color=if x<300 {if y%60<5{[250,230,250,255]}else{[240,20,35,255]}}else if y%60<5{[250,230,250,255]}else{[20,210,245,255]};pixels.extend_from_slice(&color);}}
      let handle=iced::widget::image::Handle::from_rgba(w,h,pixels);let sz=Size::new(w as f32,h as f32);
      for (name,glass) in [("Optics-synthetic-input",false),("Optics-synthetic-output",true)]{
        let base=iced::widget::Image::new(handle.clone()).width(iced::Fill).height(iced::Fill).content_fit(iced::ContentFit::Fill);
        let mut content=iced::widget::Stack::new().push(base);
        if glass {let panel:iced::Element<'_,Message>=iced::widget::container(iced::widget::space()).width(260).height(160).into();let optic=ui::popup_glass::wrap(panel,0,1.,5,true);content=content.push(iced::widget::container(optic).center(iced::Fill));}
        let content:iced::Element<'_,Message>=content.into();
        let mut sim=iced_test::Simulator::with_size(iced::Settings::default(),sz,content);
        assert!(sim.snapshot(&iced::Theme::Dark).unwrap().matches_image(root.join(name)).unwrap());
      }
      let raw=image::open(root.join("Optics-synthetic-input-wgpu.png")).unwrap().to_rgba8();let glass=image::open(root.join("Optics-synthetic-output-wgpu.png")).unwrap().to_rgba8();let(w,h)=raw.dimensions();
      let red=raw.get_pixel(w/2-8,h/2+30);let cyan=raw.get_pixel(w/2+8,h/2+30);assert!(red[0]>200&&red[2]<80&&cyan[2]>200&&cyan[0]<80);
      let mixed=glass.get_pixel(w/2-2,h/2+30);assert!(mixed[0]>60&&mixed[2]>60,"Expected real spatial blur to combine red/cyan: {mixed:?}");
      assert_eq!(raw.get_pixel(20,20),glass.get_pixel(20,20));
      std::fs::write(root.join("synthetic-optics.txt"),format!("Source left={red:?}, right={cyan:?}; optical boundary={mixed:?}; colors alone cannot produce new mixed RGB without sampling neighbors. Outside remains identical. PASS.\n")).unwrap();
    }

    #[test]
    fn klein_reader_accent_gpu_visual(){
      let Some(root)=std::env::var_os("KLEIN_READER_ACCENT_QA") else{return;};
      let root=PathBuf::from(root);let path=PathBuf::from(std::env::var_os("KLEIN_READER_TEST_GRAPH").expect("test graph"));
      let (mut app,_)=App::boot(Options{file:Some(path),zoom:Some(0.65),theme:Some(Appearance::Glass),..Options::default()});
      settle(&mut app,|a|a.document().is_some()&&a.viewer.is_complete()&&a.viewer.has_preview(0));
      let before=app.viewer.layout_probe();app.settings_open=true;
      let mut report=String::new();
      for appearance in Appearance::ALL{
        app.palette=appearance.palette().native(appearance==Appearance::Glass);
        for (name,choice) in [("default",Accent::Theme),("violet",Accent::Preset(0x9364df))] {
            let _=app.update(Message::SelectAccent(choice));
            let mut sim=iced_test::Simulator::with_size(iced::Settings::default(),Size::new(1180.,840.),app.view());
            assert!(sim.snapshot(&app.palette.iced()).unwrap().matches_image(root.join(format!("{}-{name}",appearance.label()))).unwrap());
            assert_eq!(before,app.viewer.layout_probe());
        }
        let a=image::open(root.join(format!("{}-default-wgpu.png",appearance.label()))).unwrap().to_rgba8();
        let b=image::open(root.join(format!("{}-violet-wgpu.png",appearance.label()))).unwrap().to_rgba8();
        let(w,h)=a.dimensions();let(mut paper,mut changed)=(0,0);
        for y in h/4..h*3/4{for x in w/4..w/2{if a.get_pixel(x,y)!=b.get_pixel(x,y){paper+=1;}}}
        for y in 0..h{for x in 0..w{if a.get_pixel(x,y)!=b.get_pixel(x,y){changed+=1;}}}
        assert_eq!(paper,0);assert!(changed>2000);
        report.push_str(&format!("{}: {changed} changed UI/overlay pixels, {paper} changed exposed PDF pixels; geometry unchanged.\n",appearance.label()));
      }
      let _=app.update(Message::SelectAccent(Accent::Preset(0x0da99b)));
      let mut sim=iced_test::Simulator::with_size(iced::Settings::default(),Size::new(1180.,840.),app.view());
      assert!(sim.snapshot(&app.palette.iced()).unwrap().matches_image(root.join("Sepia-teal")).unwrap());
      std::fs::write(root.join("accent-gpu.txt"),report).unwrap();
    }

    #[test]
    fn klein_reader_optical_popup_gpu(){
      let Some(root)=std::env::var_os("KLEIN_READER_POPUP_GPU_QA") else{return;};
      let root=PathBuf::from(root);let path=PathBuf::from(std::env::var_os("KLEIN_READER_TEST_GRAPH").expect("test graph"));
      let (mut app,_)=App::boot(Options{file:Some(path),zoom:Some(0.65),theme:Some(Appearance::Glass),..Options::default()});
      settle(&mut app,|a|a.document().is_some()&&a.viewer.is_complete()&&a.viewer.has_preview(0));
      app.palette=Appearance::Glass.palette().native(true);
      let before=app.viewer.layout_probe();
      let draws_before=ui::popup_glass::gpu_draws();
      let window=Size::new(1180.,840.);
      for (name,open) in [("Popup-reference",false),("Popup-optical",true)]{
         app.settings_open=open;
         let mut ui=iced_test::Simulator::with_size(iced::Settings::default(),window,app.view());
         assert!(ui.snapshot(&app.palette.iced()).unwrap().matches_image(root.join(name)).unwrap());
         assert_eq!(app.viewer.layout_probe(),before);
      }
      assert!(ui::popup_glass::gpu_draws()>draws_before,"No actual backdrop shader rendered");
      let closed=image::open(root.join("Popup-reference-wgpu.png")).unwrap().to_rgba8();
      let open=image::open(root.join("Popup-optical-wgpu.png")).unwrap().to_rgba8();
      let(w,h)=closed.dimensions();assert_eq!(open.dimensions(),(w,h));
      let mut outside_diff=0;let mut inside_diff=0;
      for y in h/5..h*3/5 {for x in w/5..w/2{if closed.get_pixel(x,y)!=open.get_pixel(x,y){outside_diff+=1;}}}
      for y in h/5..h*2/5{for x in w*2/3..w*4/5{if closed.get_pixel(x,y)!=open.get_pixel(x,y){inside_diff+=1;}}}
      assert_eq!(outside_diff,0,"GPU popup moved or altered the page outside overlay");assert!(inside_diff>1000,"popup did not render");
      assert_eq!(closed.get_pixel(w/2,h/2)[3],255);assert_eq!(open.get_pixel(w/2,h/2)[3],255);
      std::fs::write(root.join("gpu-popup-test.txt"),format!("Actual WGPU offscreen App render, {w}x{h}, unchanged outside region pixels={outside_diff}, changed inside region pixels={inside_diff}; opaque paper alpha=255; geometry unchanged. PASS. Not a live desktop capture.\n")).unwrap();
    }

    #[test]
    fn klein_reader_floating_overlays_preserve_exact_page_geometry(){
        let path=std::env::var_os("KLEIN_READER_TEST_GRAPH").map(PathBuf::from).unwrap_or_else(fixture_path);
        let (mut app,_)=App::boot(Options{file:Some(path),theme:Some(Appearance::Glass),..Options::default()});
        settle(&mut app,|a|a.document().is_some()&&a.viewer.is_complete()&&a.viewer.has_preview(0));
        fn layout(app:&mut App,window:Size){
            let mut ui=iced_test::Simulator::with_size(iced::Settings::default(),window,app.view());
            ui.simulate([iced::Event::Window(window::Event::RedrawRequested(Instant::now()))]);
            let msgs=ui.into_messages();
            for msg in msgs {if matches!(msg,Message::Viewer(Interaction::Resized(_))){let _=app.update(msg);}}
        }
        for window in [Size::new(650.,600.),Size::new(1180.,840.),Size::new(1600.,900.)] {
          for sidebar in [false,true] {
            app.sidebar.open=sidebar;
            for native in [false,true] {
              app.palette=Appearance::Glass.palette().native(native);
              layout(&mut app,window);
              assert_eq!(app.viewer.viewport(),ui::page_view_size(window,sidebar));
              for fit in [Fit::Width,Fit::Manual] {
                if fit==Fit::Width {let _=app.update(Message::Fit(Fit::Width));}
                else{app.viewer.zoom_to(2.1,None);app.viewer.scroll_by(67.,123.);}
                layout(&mut app,window);
                let before=app.viewer.layout_probe();
                for msg in [Message::ToggleSettings,Message::ToggleSettings,Message::ToggleSettings,Message::Find,Message::Escape,Message::Escape] {
                  let _=app.update(msg);layout(&mut app,window);
                  assert_eq!(app.viewer.layout_probe(),before,"overlay mutated viewport/zoom/paper/scroll at {window:?}, sidebar={sidebar}, native={native}, fit={fit:?}");
                }
                // Zoom while settings are open; closing the overlay must not re-anchor.
                let _=app.update(Message::ToggleSettings);layout(&mut app,window);
                let _=app.update(Message::Viewer(Interaction::Zoomed{factor:1.12,at:iced::Point::new(110.,130.)}));
                layout(&mut app,window);let after_zoom=app.viewer.layout_probe();
                let _=app.update(Message::Escape);layout(&mut app,window);
                assert_eq!(app.viewer.layout_probe(),after_zoom);
              }
            }
          }
        }
        if let Some(root)=std::env::var_os("KLEIN_READER_OVERLAY_QA"){
          let root=PathBuf::from(root); let window=Size::new(1180.,840.); app.sidebar.open=false;
          app.palette=Appearance::Glass.palette().native(true);layout(&mut app,window);app.viewer.zoom_to(0.65,None);
          settle(&mut app,|a|a.viewer.is_complete());
          for (name,opened) in [("Overlay-closed",false),("Overlay-open",true)]{
            app.settings_open=opened;
            let mut ui=iced_test::Simulator::with_size(iced::Settings::default(),window,app.view());
            assert!(ui.snapshot(&app.palette.iced()).unwrap().matches_image(root.join(name)).unwrap());
          }
          app.settings_open=false;
          let window=Size::new(1600.,900.);layout(&mut app,window);app.viewer.zoom_to(0.32,None);settle(&mut app,|a|a.viewer.is_complete());
          assert!(!app.viewer.paper_in_right_band(414.));
          app.settings_open=true;
          let mut ui=iced_test::Simulator::with_size(iced::Settings::default(),window,app.view());
          assert!(ui.snapshot(&app.palette.iced()).unwrap().matches_image(root.join("Overlay-glass-clear")).unwrap());
          std::fs::write(root.join("overlay-test.txt"),"PASS: exact viewport, zoom, fit, scroll and all visible page rectangles invariant across 3 sizes x 2 sidebar states x 2 native modes x 2 fit modes; settings/find repeat and zoom while open.
").unwrap();
        }
    }

    #[test]
    fn klein_reader_graph_zoom_and_theme_snapshots() {
        let Some(path) = std::env::var_os("KLEIN_READER_TEST_GRAPH") else { return; };
        let root = PathBuf::from(std::env::var_os("KLEIN_READER_SNAPSHOT_DIR").expect("snapshot directory"));
        let (mut app, _) = App::boot(Options {
            file: Some(PathBuf::from(path)), additional_files: vec![fixture_path()],
            theme: Some(Appearance::Glass), ..Options::default()
        });
        settle(&mut app, |app| app.document().is_some() && app.viewer.is_complete() && app.viewer.has_preview(0));
        let window = Size::new(1180.0,840.0);
        let save = |app: &App, name: &str| {
            let mut ui = iced_test::Simulator::with_size(iced::Settings::default(), window, app.view());
            let snapshot = ui.snapshot(&app.palette.iced()).unwrap();
            assert!(snapshot.matches_image(root.join(name)).unwrap());
        };
        for theme in Appearance::ALL {
            let _ = app.update(Message::SelectTheme(theme));
            save(&app, theme.label());
        }
        let _ = app.update(Message::SelectTheme(Appearance::Glass));
        app.settings_open=true;
        save(&app, "Glass-settings");
        app.settings_open=false;
        let _=app.update(Message::Viewer(Interaction::Zoomed{factor:2.5, at: iced::Point::new(540.0,340.0)}));
        assert!(app.viewer.has_preview(0));
        save(&app, "Glass-zoom-pending");
        settle(&mut app, |app| app.viewer.is_complete());
        save(&app, "Glass-zoom-sharp");
    }

    #[test]
    fn shows_a_document_given_at_start_up() {
        let (mut app, _) = App::boot(Options {
            file: Some(fixture_path()),
            page: Some(2),
            ..Options::default()
        });

        // There is no window, so no layout: the view is the size assumed.
        assert_eq!(app.viewer.viewport(), ui::page_view_size(WINDOW, false));
        assert!(app.opening.is_some());

        settle(&mut app, |app| {
            app.document().is_some() && app.viewer.is_complete()
        });

        assert!(app.opening.is_none());
        assert_eq!(app.title(), "Sample Document — Klein Reader");
        assert_eq!(app.viewer.current_page(), 1);
        assert_eq!(app.page_input, "2");
    }

    #[test]
    fn opens_another_document_over_the_first() {
        let (mut app, _) = App::boot(Options {
            file: Some(fixture_path()),
            ..Options::default()
        });

        settle(&mut app, |app| app.document().is_some());

        let first = app.document().map(|doc| doc.id);

        app.viewer.go_to_page(2);

        let _ = app.update(Message::Open(Some(fixture_path())));

        settle(&mut app, |app| {
            app.document().map(|doc| doc.id) != first && app.viewer.is_complete()
        });

        // From the top again, and whole.
        assert_eq!(app.viewer.current_page(), 0);
        assert!(app.opening.is_none());
    }

    #[test]
    fn klein_reader_tabs_switch_restore_and_close() {
        let scratch = Scratch::new("klein-tabs");
        let folder = scratch.0.directory().unwrap();
        std::fs::create_dir_all(folder).unwrap();
        let first = fixture_path();
        let second = folder.join("second.pdf");
        std::fs::copy(&first, &second).unwrap();
        let (mut app, _) = App::boot(Options { file: Some(first.clone()), store: scratch.0.clone(), ..Options::default() });
        settle(&mut app, |a| a.document().is_some() && a.opening.is_none());
        assert_eq!(app.documents.len(), 1);
        app.viewer.go_to_page(1);
        let _ = app.update(Message::Open(Some(second.clone())));
        settle(&mut app, |a| a.document().is_some_and(|d| d.path == second) && a.opening.is_none());
        assert_eq!(app.documents.len(),2);
        assert_eq!(app.active_document(),Some(1));
        let _=app.update(Message::Key(shortcut_event(Key::Named(Named::Tab),keyboard::key::Code::Tab,keyboard::Modifiers::COMMAND,None)));
        settle(&mut app, |a| a.document().is_some_and(|d| d.path == first) && a.opening.is_none());
        assert_eq!(app.viewer.current_page(),1);
        let _=app.update(Message::Key(shortcut_event(Key::Named(Named::Tab),keyboard::key::Code::Tab,keyboard::Modifiers::COMMAND|keyboard::Modifiers::SHIFT,None)));
        settle(&mut app, |a| a.document().is_some_and(|d| d.path == second) && a.opening.is_none());
        let _=app.update(Message::Key(shortcut_event(Key::Named(Named::Tab),keyboard::key::Code::Tab,keyboard::Modifiers::COMMAND,None)));
        settle(&mut app, |a| a.document().is_some_and(|d| d.path == first) && a.opening.is_none());
        let _=app.update(Message::Key(shortcut_event(Key::Character("\u{446}".into()),keyboard::key::Code::KeyW,keyboard::Modifiers::COMMAND,None)));
        settle(&mut app, |a| a.document().is_some_and(|d| d.path == second) && a.opening.is_none());
        assert_eq!(app.documents.len(),1);
        assert_eq!(app.active_document(),Some(0));
    }

    #[test]
    fn reports_a_file_it_cannot_open() {
        let (mut app, _) = App::boot(Options {
            file: Some(PathBuf::from("no-such-file.pdf")),
            ..Options::default()
        });

        settle(&mut app, |app| app.toast.is_some());

        let toast = app.toast.as_ref().unwrap();

        assert_eq!(toast.tone, Tone::Error);
        assert!(toast.text.starts_with("Could not open no-such-file.pdf."));
        assert!(app.document().is_none() && app.opening.is_none());
    }

    #[test]
    fn follows_a_link_to_its_place() {
        let (mut app, _) = App::boot(Options {
            file: Some(fixture_path()),
            ..Options::default()
        });

        settle(&mut app, |app| app.document().is_some());

        // The second paragraph of the first page is a link to a place 52pt
        // down the second.
        let link = |app: &App| on_screen(&app.viewer, 0, 100.0, 188.0);

        settle(&mut app, |app| app.viewer.link_at(link(app)).is_some());

        let at = link(&app);
        let _ = app.update(Message::Viewer(Interaction::Clicked { at }));

        assert_eq!(app.viewer.current_page(), 1);
        assert_eq!(app.page_input, "2");

        let place = on_screen(&app.viewer, 1, 0.0, 52.0);

        assert!(place.y > 0.0 && place.y < 30.0, "{place:?}");
    }

    #[test]
    fn a_file_it_cannot_open_leaves_the_document_as_it_was() {
        let (mut app, _) = App::boot(Options {
            file: Some(fixture_path()),
            ..Options::default()
        });

        settle(&mut app, |app| app.document().is_some());

        let _ = app.update(Message::Open(Some("no-such-file.pdf".into())));

        settle(&mut app, |app| app.toast.is_some());
        assert!(app.document().is_some() && app.opening.is_none());

        // Pages not seen before still come.
        app.viewer.go_to_page(2);
        let _ = app.update(Message::Zoom(1));

        settle(&mut app, |app| app.viewer.is_complete());
    }

    #[test]
    fn progress_ends_with_the_document() {
        let (mut app, _) = App::boot(Options {
            file: Some(fixture_path()),
            ..Options::default()
        });

        settle(&mut app, |app| app.document().is_some());

        let first = app.document().map(|doc| doc.id);

        app.toast = Some(Toast {
            text: "Printing…".into(),
            tone: Tone::Info,
            expires: None,
            progress: Some(0.5),
        });

        let _ = app.update(Message::Open(Some(fixture_path())));

        settle(&mut app, |app| app.document().map(|doc| doc.id) != first);
        assert!(app.toast.is_none());
    }

    /// The sample document, open and drawn, with `scratch` to remember it in.
    fn reading(scratch: &Scratch, page: Option<u32>) -> App {
        let (mut app, _) = App::boot(Options {
            file: Some(fixture_path()),
            store: scratch.0.clone(),
            page,
            ..Options::default()
        });

        settle(&mut app, |app| {
            app.document().is_some() && app.viewer.is_complete()
        });
        app
    }

    #[test]
    fn reopens_a_document_where_it_was_left() {
        let scratch = Scratch::new("reopen");
        let mut app = reading(&scratch, None);

        assert_eq!(app.viewer.current_page(), 0);

        app.viewer.zoom_to(1.5, None);
        app.viewer.go_to_page(2);

        let place = app.viewer.place();
        let _ = app.update(Message::Close);

        let mut app = reading(&scratch, None);

        assert_eq!(app.viewer.place().page, place.page);
        assert_eq!(app.viewer.zoom(), 1.5);
        assert_eq!(app.page_input, "3");

        // Opening it once more keeps the place it is at by now.
        app.viewer.go_to_page(1);

        let id = app.document().map(|doc| doc.id);
        let _ = app.update(Message::Open(Some(fixture_path())));

        settle(&mut app, |app| app.document().map(|doc| doc.id) != id);
        assert_eq!(app.viewer.current_page(), 1);

        // The command line comes first.
        assert_eq!(reading(&scratch, Some(1)).viewer.current_page(), 0);
    }

    #[test]
    fn has_the_first_screen_of_the_place_rendered_ahead() {
        let scratch = Scratch::new("ahead");

        scratch
            .0
            .remember(
                &fixture_path(),
                Place {
                    page: 1,
                    top: 0.0,
                    zoom: 0.5,
                    fit: Fit::Manual,
                    two_up: true,
                },
            )
            .unwrap();

        let (app, _) = App::boot(Options {
            file: Some(fixture_path()),
            store: scratch.0.clone(),
            ..Options::default()
        });
        let doc = crate::engine::tests::open_fixture().doc;
        let planned = app.plan(scratch.0.place(&fixture_path()))(&doc);
        let mut viewer = Viewer::default();

        viewer.set_viewport(app.viewer.viewport());
        viewer.set_document(doc);
        viewer.restore(scratch.0.place(&fixture_path()).unwrap());

        assert!(viewer.is_two_up());
        assert_eq!(planned.tiles, viewer.wanted(0..0).tiles);
    }

    #[test]
    fn cleared_places_stay_cleared() {
        let scratch = Scratch::new("cleared");
        let mut app = reading(&scratch, None);

        app.viewer.go_to_page(2);
        app.remember_place();
        assert!(scratch.0.place(&fixture_path()).is_some());

        let _ = app.update(Message::ForgetPlaces);
        let _ = app.update(Message::Close);
        assert_eq!(scratch.0.place(&fixture_path()), None);
    }

    #[test]
    fn remembers_accent_and_keeps_layout() {
        let scratch=Scratch::new("accent");
        let boot=|| App::boot(Options{store:scratch.0.clone(),..Options::default()}).0;
        let mut app=boot();
        assert_eq!(app.settings.accent,Accent::Theme);
        let before=app.viewer.layout_probe();
        let _=app.update(Message::SelectAccent(Accent::Preset(0x9364df)));
        assert_eq!(boot().settings.accent,Accent::Preset(0x9364df));
        assert_eq!(before,app.viewer.layout_probe());
        let _=app.update(Message::AccentInput("#123ABC".into()));
        let _=app.update(Message::ApplyAccent);
        assert_eq!(boot().settings.accent,Accent::Custom(0x123abc));
        let _=app.update(Message::AccentInput("#wrong!".into()));
        let _=app.update(Message::ApplyAccent);
        assert_eq!(boot().settings.accent,Accent::Custom(0x123abc));
        for theme in Appearance::ALL{
            let _=app.update(Message::SelectTheme(theme));
            let a=boot();
            assert_eq!(a.settings.accent,Accent::Custom(0x123abc));
            assert_eq!(a.palette,theme.palette().with_accent(Accent::Custom(0x123abc),a.system_accent));
        }
        let _=app.update(Message::SelectAccent(Accent::Windows));
        assert_eq!(boot().settings.accent,Accent::Windows);
        let _=app.update(Message::SelectAccent(Accent::Theme));
        assert_eq!(boot().settings.accent,Accent::Theme);
    }
    #[test]
    fn remembers_its_theme() {
        let scratch = Scratch::new("theme");
        let boot = || {
            App::boot(Options {
                store: scratch.0.clone(),
                ..Options::default()
            })
            .0
        };

        assert_eq!(boot().palette.appearance, Appearance::Dark);
        for theme in [Appearance::Light, Appearance::Glass, Appearance::Sepia, Appearance::Dark] {
            let _ = boot().update(Message::ToggleTheme);
            assert_eq!(boot().palette.appearance, theme);
        }
        let _ = boot().update(Message::SelectTheme(Appearance::Glass));
        assert_eq!(boot().palette.appearance, Appearance::Glass);
    }

    fn shortcut_event(key: Key, code: keyboard::key::Code, modifiers: keyboard::Modifiers,
                      text: Option<&str>) -> keyboard::Event {
        keyboard::Event::KeyPressed {
            modified_key: key.clone(), key, physical_key: keyboard::key::Physical::Code(code),
            location: keyboard::Location::Standard, modifiers, text: text.map(Into::into),
            repeat: false,
        }
    }

    #[test]
    fn russian_shortcuts_reach_the_application_dispatch() {
        use keyboard::{Modifiers as M, key::Code};
        let scratch=Scratch::new("ru-hotkeys");
        let mut app=reading(&scratch,None);
        let key=|app: &mut App, label: &str, code, modifiers| {
            let _=app.update(Message::Key(shortcut_event(Key::Character(label.into()),code,modifiers,None)));
        };
        let initial=app.sidebar.open;
        key(&mut app,"\u{438}",Code::KeyB,M::NONE);
        key(&mut app,"\u{438}",Code::KeyB,M::COMMAND|M::ALT);
        assert_eq!(app.sidebar.open,initial, "normal typing / AltGr are not commands");
        key(&mut app,"\u{438}",Code::KeyB,M::COMMAND);
        assert_ne!(app.sidebar.open,initial);
        key(&mut app,"b",Code::KeyB,M::COMMAND);
        assert_eq!(app.sidebar.open,initial);

        key(&mut app,"\u{430}",Code::KeyF,M::COMMAND);
        assert!(app.find.open);
        let _=app.update(Message::Escape);
        assert!(!app.find.open);
        key(&mut app,"\u{431}",Code::Comma,M::COMMAND);
        assert!(app.settings_open);
        key(&mut app,",",Code::Comma,M::COMMAND);
        assert!(!app.settings_open);

        key(&mut app,"1",Code::Digit1,M::COMMAND);
        assert_eq!(app.viewer.fit(),Fit::Width);
        key(&mut app,"2",Code::Numpad2,M::COMMAND);
        assert_eq!(app.viewer.fit(),Fit::Page);
        key(&mut app,"0",Code::Digit0,M::COMMAND);
        assert_eq!(app.viewer.zoom(),1.);
        key(&mut app,"=",Code::Equal,M::COMMAND|M::SHIFT);
        assert!(app.viewer.zoom()>1.);
        let zoom=app.viewer.zoom();
        key(&mut app,"-",Code::NumpadSubtract,M::COMMAND);
        assert!(app.viewer.zoom()<zoom);
        let before=app.viewer.is_two_up();
        key(&mut app,"3",Code::Digit3,M::COMMAND);
        assert_ne!(app.viewer.is_two_up(),before);
        key(&mut app,"\u{444}",Code::KeyA,M::COMMAND);
        assert!(app.viewer.selection().is_some());
    }

    #[test]
    fn focused_reader_fields_keep_text_and_editor_shortcuts_first() {
        use iced::{Event, event::Status};
        use keyboard::{Modifiers as M, key::Code};
        let scratch=Scratch::new("ru-focus");
        let mut app=reading(&scratch,None);

        // Exercise the actual Find, page number and accent HEX fields in the
        // application widget tree, not a global keyboard hook or a real clipboard.
        app.find.open=true;
        app.find.query="find-fixture".into();
        app.page_input="777".into();
        app.accent_input="#123ABC".into();
        for (field, settings_open, expected) in [
            ("find-fixture",false,"find"),
            ("777",false,"page"),
            ("#123ABC",true,"accent"),
        ] {
            app.settings_open=settings_open;
            app.find.open=expected=="find";
            let mut sim=iced_test::Simulator::with_size(iced::Settings::default(),Size::new(1180.,840.),app.view());
            let _=sim.click(field).expect("actual reader text field");
            assert!(sim.find(iced_test::selector::is_focused()).is_ok(),"{expected}");
            let _=sim.simulate([Event::Keyboard(keyboard::Event::ModifiersChanged(M::COMMAND))]);
            for (label,code) in [("a",Code::KeyA),("c",Code::KeyC),("v",Code::KeyV),("x",Code::KeyX),
                                 ("\u{444}",Code::KeyA),("\u{441}",Code::KeyC),("\u{43c}",Code::KeyV),("\u{447}",Code::KeyX)] {
                let statuses=sim.simulate([Event::Keyboard(shortcut_event(Key::Character(label.into()),code,M::COMMAND,None))]);
                assert_eq!(statuses,[Status::Captured],"{expected}: editor shortcut {label}");
            }
            // Ctrl+F and Ctrl+Shift+G are not text editing commands, so Iced
            // leaves them ignored for keyboard::listen to dispatch to the reader.
            for (label,code,modifiers) in [("\u{430}",Code::KeyF,M::COMMAND),("\u{41f}",Code::KeyG,M::COMMAND|M::SHIFT)] {
                let _=sim.simulate([Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers))]);
                assert_eq!(sim.simulate([Event::Keyboard(shortcut_event(Key::Character(label.into()),code,modifiers,None))]),
                           [Status::Ignored],"{expected}: app shortcut {label}");
            }
            let altgr=M::COMMAND|M::ALT;
            let _=sim.simulate([Event::Keyboard(keyboard::Event::ModifiersChanged(altgr))]);
            assert_eq!(sim.simulate([Event::Keyboard(shortcut_event(Key::Character("f".into()),Code::KeyF,altgr,Some("@")))]), [Status::Captured]);
            let _=sim.simulate([Event::Keyboard(keyboard::Event::ModifiersChanged(M::NONE))]);
            assert_eq!(sim.simulate([Event::Keyboard(shortcut_event(Key::Character("f".into()),Code::KeyF,M::NONE,Some("f")))]), [Status::Captured]);
            assert_eq!(sim.simulate([Event::Keyboard(shortcut_event(
                Key::Character("\u{44f}".into()),Code::KeyZ,M::NONE,Some("\u{44f}")))]), [Status::Captured]);
            // An IME commit is still a text event and is handled by the focused field.
            assert_eq!(sim.simulate([Event::InputMethod(iced::advanced::input_method::Event::Commit("\u{431}\u{432}".into()))]),
                       [Status::Captured]);
            let messages:Vec<_>=sim.into_messages().collect();
            for character in ['@','f'] {
                assert!(messages.iter().any(|m|match (expected,m) {
                    ("find",Message::FindInput(s))|("page",Message::PageInput(s))|("accent",Message::AccentInput(s))=>s.contains(character),
                    _=>false,
                }),"{expected}: ordinary or AltGr text survived");
            }
            assert!(messages.iter().any(|m|match (expected,m) {
                ("find",Message::FindInput(s))|("page",Message::PageInput(s))|("accent",Message::AccentInput(s))=>s.contains("\u{44f}"),
                _=>false,
            }),"{expected}: original Cyrillic text survived");
            assert!(messages.iter().any(|m|match (expected,m) {
                ("find",Message::FindInput(s))|("page",Message::PageInput(s))|("accent",Message::AccentInput(s))=>s.contains("\u{431}\u{432}"),
                _=>false,
            }),"{expected}: IME commit survived");
        }
    }

    fn press(app: &mut App, key: Named) {
        let _ = app.key_pressed(Key::Named(key), keyboard::Modifiers::default());
        let _ = app.update(Message::Engine);
    }

    #[test]
    fn shows_slides() {
        let scratch = Scratch::new("slides");
        let mut app = reading(&scratch, Some(2));

        let _ = app.update(Message::Find);
        press(&mut app, Named::F5);
        assert_eq!(app.viewer.slide(), Some(0));

        for (key, page) in [
            (Named::ArrowLeft, 0),
            (Named::Space, 1),
            (Named::Enter, 2),
            (Named::ArrowDown, 2),
            (Named::Home, 0),
            (Named::End, 2),
            (Named::Backspace, 1),
        ] {
            press(&mut app, key);
            assert_eq!(app.viewer.slide(), Some(page), "{key:?}");
        }

        // A touchpad turns the wheel a little at a time.
        for (notches, page) in [
            (0.6, 1),
            (0.6, 2),
            (-0.6, 2),
            (0.6, 2),
            (-0.6, 2),
            (-0.6, 1),
        ] {
            let _ = app.update(Message::Viewer(Interaction::Turned { notches }));
            assert_eq!(app.viewer.slide(), Some(page), "{notches}");
        }

        // A click on nothing in particular moves on. Scrolling does nothing.
        let _ = app.update(Message::Viewer(Interaction::Pressed {
            at: iced::Point::ORIGIN,
            granularity: engine::Granularity::Word,
            extend: false,
        }));
        let _ = app.update(Message::Viewer(Interaction::Scrolled { dx: 0.0, dy: 9.0 }));
        assert_eq!(app.viewer.slide(), Some(2));

        // Escape ends the slides first, and only then closes the find bar.
        let _ = app.update(Message::Escape);
        assert_eq!((app.viewer.slide(), app.find.open), (None, true));
        assert_eq!(app.viewer.current_page(), 2);

        let _ = app.update(Message::Escape);
        assert!(!app.find.open);

        // From the page being read.
        app.viewer.go_to_page(1);
        let _ = app.key_pressed(Key::Named(Named::F5), keyboard::Modifiers::SHIFT);
        assert_eq!(app.viewer.slide(), Some(1));
    }

    #[test]
    fn another_document_ends_the_slides() {
        let scratch = Scratch::new("slides-end");
        let mut app = reading(&scratch, None);
        let first = app.document().map(|doc| doc.id);

        press(&mut app, Named::F5);

        let _ = app.update(Message::FileDropped(fixture_path()));

        settle(&mut app, |app| app.document().map(|doc| doc.id) != first);
        assert_eq!(app.viewer.slide(), None);
    }

    #[test]
    fn opens_no_link_but_to_the_web() {
        let (mut app, _) = App::boot(Options::default());

        app.follow(Target::Uri("file:///C:/Windows/System32/calc.exe".into()));

        let toast = app.toast.as_ref().unwrap();

        assert_eq!(toast.tone, Tone::Error);
        assert!(toast.text.contains("web pages"), "{}", toast.text);
    }

    #[test]
    fn finds_as_the_query_is_typed() {
        let (mut app, _) = App::boot(Options {
            file: Some(fixture_path()),
            ..Options::default()
        });

        settle(&mut app, |app| app.document().is_some());

        let _ = app.update(Message::Find);

        for query in ["p", "pa", "paragraph"] {
            let _ = app.update(Message::FindInput(query.into()));
        }

        settle(&mut app, |app| !app.find.searching);

        assert_eq!(app.viewer.match_count(), 2);
        assert_eq!(app.viewer.current_match(), Some(1));
        let _=app.update(Message::Key(shortcut_event(Key::Character("\u{43f}".into()),keyboard::key::Code::KeyG,keyboard::Modifiers::COMMAND,None)));
        assert_eq!(app.viewer.current_match(), Some(2));
        let _=app.update(Message::Key(shortcut_event(Key::Character("\u{41f}".into()),keyboard::key::Code::KeyG,keyboard::Modifiers::COMMAND|keyboard::Modifiers::SHIFT,None)));
        assert_eq!(app.viewer.current_match(), Some(1));
    }
}
