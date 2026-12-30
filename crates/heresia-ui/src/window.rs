//! The window: Xen presentation and native window integration for the toolkit-independent workbench (`crate::app`).
//!
//! One value owns the workbench and every piece of state that belongs only to its presentation. Each frame is
//! composed from them as a scene; input comes back addressed to an [`Action`], and work that finishes on another
//! thread wakes the window through [`Wake`]. Nothing here collects data or touches files.
use crate::app::lifecycle::{UiEffects, WindowClose};
use crate::app::*;
use crate::config::{Config, Renderer, Workspace};
use crate::diagnostics::incident;
use std::{
    cell::Cell,
    collections::VecDeque,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use xen::{
    Backend, Event, Keystroke, Modifiers, Rect, Redraw, Render, RendererStatus, Scene,
    WindowCommand, WindowOptions, WindowState,
};

mod apps_heads;
mod attached;
mod carry;
mod catalog;
mod charts;
mod confirmation;
mod container_view;
mod contributions;
mod device_view;
mod field;
mod file_pick;
mod flow;
mod fonts;
mod glyph;
mod graph_tile;
mod graph_widget;
mod hero;
mod icons;
mod inspector;
mod installed_sheet;
mod installed_view;
mod inventory;
mod keyboard;
mod menu;
mod notice_panel;
mod notice_view;
mod outside_keys;
mod pages;
mod paint;
mod panel;
#[cfg(target_os = "linux")]
mod panel_host;
mod past_view;
mod performance_view;
mod permissions;
mod phone;
mod pick_view;
mod processes;
mod profile_mark;
mod reorder;
mod search;
mod service_menu;
mod settings_view;
mod shell;
mod signs;
mod sparks;
#[cfg(test)]
mod tests;
mod tools;
mod ui;
mod water;
mod whereabouts;
mod window_frame;
mod workspace_menu;

/// The application id the desktop knows this window by. It must be the dotted form: the portal refuses a bare
/// name, and the window, the portal session and the installed desktop entry all use the same id.
pub(crate) const APPLICATION_ID: &str = "dev.axxa.Heresia";

use paint::{Faces, Palette};

/// What a target of the window means. Each part of the window names its own targets; the stable identity of the
/// data a target acts on travels in it, never a row index or a position.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Frame(window_frame::Act),
    Shell(shell::Act),
    Processes(processes::Act),
    Menu(menu::Act),
    WorkspaceMenu(workspace_menu::Act),
    Search(search::Act),
    Confirm(confirmation::Act),
    Launch(processes::launch::Act),
    Contribution(contributions::Act),
    Performance(performance_view::Act),
    Inspector(inspector::Act),
    Inventory(inventory::Act),
    Tools(tools::Act),
    Device(device_view::Act),
    Containers(container_view::Act),
    Installed(installed_view::Act),
    Past(past_view::Act),
    Settings(settings_view::Act),
    Catalog(catalog::agreement::Act),
    Notices(notice_view::Act),
    Attached(attached::Act),
    Pick(pick_view::Act),
    Phone(phone::Act),
}

/// The window's own notifications from other threads: the owner's state changed, a sample arrived. Each sets a
/// flag and asks for a frame; the frame takes the flags and does the work on the window's thread.
#[derive(Default)]
struct Wake {
    redraw: Mutex<Option<Redraw>>,
    general: AtomicBool,
    sample: AtomicBool,
}

impl Wake {
    fn request(&self) {
        if let Some(redraw) = self
            .redraw
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            redraw.request();
        }
    }
    /// The owner, a worker or a timer has something for the window.
    pub(super) fn general(&self) {
        self.general.store(true, Ordering::Release);
        self.request();
    }
    /// A sample is ready to read.
    fn sample(&self) {
        self.sample.store(true, Ordering::Release);
        self.request();
    }
    fn mounted(&self, redraw: Redraw) {
        *self.redraw.lock().unwrap_or_else(|e| e.into_inner()) = Some(redraw);
        // Whatever arrived before the window existed is read by its first frame.
        self.request();
    }
    /// A callback for the workbench's services.
    pub(super) fn callback(self: &Arc<Self>) -> Arc<dyn Fn() + Send + Sync> {
        let wake = Arc::clone(self);
        Arc::new(move || wake.general())
    }
}

/// What the workbench asks of the window while it runs a command (`crate::app::lifecycle::UiEffects`).
#[derive(Default)]
struct Effects {
    demo: bool,
    deadline: Cell<Option<Instant>>,
    now: Cell<bool>,
    close_popups: Cell<bool>,
    clear_scale: Cell<bool>,
}

impl UiEffects for Effects {
    fn request_repaint_after(&self, delay: Duration) {
        if delay.is_zero() {
            self.now.set(true);
        } else {
            let deadline = Instant::now() + delay;
            if self.deadline.get().is_none_or(|at| deadline < at) {
                self.deadline.set(Some(deadline));
            }
        }
    }
    fn close_popups(&self) {
        self.close_popups.set(true);
    }
    fn clear_scale_edit(&self) {
        self.clear_scale.set(true);
    }
    fn copy_text(&self, text: String) {
        if !self.demo {
            xen::clipboard::write(&text);
        }
    }
}

/// State that belongs to the presentation alone: where the pointer is, what is open, how the window stands.
#[derive(Default)]
struct Ui {
    device: device_view::State,
    /// The file being chosen, and what for.
    picking: Option<(std::sync::mpsc::Receiver<file_pick::Answer>, file_pick::For)>,
    /// The size of the scene in logical units, as last composed.
    size: (f32, f32),
    maximized: bool,
    focused: bool,
    occluded: bool,
    minimize_requested: Option<Instant>,
    /// The interface and text scale being edited in Settings, before they are saved.
    scale_draft: Option<f32>,
    text_scale_draft: Option<f32>,
    commands: VecDeque<WindowCommand>,
    tip: ui::Tips,
    signs: signs::Signs,
    hero: hero::State,
    frame: window_frame::State,
    shell: shell::State,
    phone: phone::State,
    processes: processes::State,
    icons: icons::Icons,
    menu: menu::State,
    workspace_menu: workspace_menu::State,
    search: search::State,
    reorder: reorder::State,
    field: field::State,
    charts: charts::Cache,
    contributions: contributions::State,
    performance: performance_view::State,
    carry: carry::State,
    whereabouts: whereabouts::State,
    attached: attached::State,
    pick: pick_view::View,
    past: past_view::State,
    confirmation: confirmation::State,
    launch: processes::launch::State,
    inspector: inspector::State,
    inventory: inventory::State,
    installed: installed_view::State,
    pages: pages::State,
    tools: tools::State,
    settings: settings_view::State,
    catalog: catalog::agreement::State,
    notices: notice_view::State,
    /// How a notification panel outside the window is started here; `None` where none can stand.
    panel_launch: Option<crate::app::notice_panel::Launch>,
    /// How the window of the detached graphs is started here; `None` where none can stand.
    graph_launch: Option<crate::app::panel_link::Launch>,
    /// A resize handle being dragged.
    resizing: Option<ui::Resizing>,
    /// The control the keyboard is on: the one it was shown on when the frame was composed, else the one a press
    /// gave it to without showing it.
    focus: Option<Action>,
    /// How far the frame clock runs ahead of the system's (negative: behind). Nothing apart from a test that drives
    /// the clock itself makes it more than a frame.
    clock_skew: f64,
    /// Where the control with the keyboard was composed, for the menu the context-menu key opens from it.
    focus_bounds: Option<Rect>,
    /// The target the last press reached. The engine gives a pressed control the keyboard without showing it, so its
    /// keys (the arrows on a slider, Alt with an arrow on a heading) still reach it.
    pressed_focus: Option<Action>,
    /// The control that is to have the keyboard next, as a page that asks for one thing gives it to its field.
    focus_next: Option<Action>,
    /// The input time of the last drag that began on its press, which the observation of that press shares.
    drag_began: Option<Duration>,
    /// A pointer went down in this window, not beside it, and nothing came of that yet.
    pressed_inside: bool,
    /// The side of the page last used on a workspace: the hardware selector (left) or the page (right). Escape
    /// closes the selector first when it was the one in use.
    dock_active: Option<(crate::config::Workspace, heresia_api::layout::Attachment)>,
    /// Composing changed what the workbench asks of the owner (the rows on screen): wake the update loop.
    wake: bool,
    /// Where the pointer was last seen over the window.
    pointer: Option<(f32, f32)>,
}

impl Ui {
    pub(super) fn command(&mut self, command: WindowCommand) {
        if self.commands.len() < 8 {
            self.commands.push_back(command);
        }
    }
}

/// One frame being composed: where it draws and with what.
struct Cx<'a> {
    s: &'a mut Scene<Action>,
    app: &'a mut Workbench,
    ui: &'a mut Ui,
    t: Palette,
    f: &'a Faces,
    kit: &'a xen_kit::Theme,
}

/// How the window run ended, read after the event loop returns.
#[derive(Default)]
struct Outcome {
    restart: Option<PathBuf>,
    owner_stopped: bool,
}

struct Window {
    app: Workbench,
    ui: Ui,
    fx: Effects,
    faces: Faces,
    wake: Arc<Wake>,
    outcome: Rc<std::cell::RefCell<Outcome>>,
    replay: Option<(Instant, Duration)>,
    projection_retry: Option<Instant>,
    closing: bool,
    title: Option<String>,
    probe: Option<Probe>,
    keys: outside_keys::Keys,
    /// The panel that announces a notice outside the window while the window is not in front.
    notice_panel: crate::app::notice_panel::Follower,
    /// The graph widgets, one window each, by the widget's number, and what wakes this window when one answers.
    graph_widgets: std::collections::HashMap<u32, crate::app::graph_widget::Follower>,
    /// The ones that are no more, whose windows have not gone yet, the longest resting first.
    graph_resting: Vec<crate::app::graph_widget::Follower>,
    graph_let_go: Option<graph_widget::LetGo>,
    graph_wake: heresia_plugins::service::Wake,
}

pub(crate) fn run(
    renderer_override: Option<Renderer>,
    path: PathBuf,
    smoke: Option<u64>,
    started: Instant,
    demo_replay: Option<u32>,
    store_entry: Option<String>,
    #[cfg(target_os = "android")] activity: xen::AndroidApp,
) -> Result<Option<PathBuf>, String> {
    let demo = demo_replay.is_some();
    let wake = Arc::new(Wake::default());
    let (_workers, services, mut config) = if demo {
        (None, Services::default(), Config::default())
    } else {
        let sample = Arc::clone(&wake);
        let (workers, services, profile) =
            start_services(&path, wake.callback(), Arc::new(move || sample.sample()))?;
        (Some(workers), services, profile)
    };
    // Extension settings and approvals arrive as the owner’s display-only catalog.
    config.plugins.clear();
    let required = renderer_override.is_some();
    if let Some(renderer) = renderer_override {
        config.renderer = renderer;
    }
    let renderer = config.renderer;
    if !demo {
        config.last_workspace = config.page_at_start();
    }
    let mut app = Workbench::new(
        config,
        path,
        String::new(),
        services,
        smoke.map(Duration::from_secs),
    );
    #[cfg(all(feature = "store-demo", target_os = "linux"))]
    let store_demo = !demo && heresia_app::store::demo::requested();
    #[cfg(not(all(feature = "store-demo", target_os = "linux")))]
    let store_demo = false;
    if store_demo {
        app.settings_open = true;
        app.settings_section = crate::app::preferences::Section::Plugins;
    }
    if let Some(id) = store_entry {
        app.show_store_entry(id);
    }
    if !demo && smoke.is_none() {
        app.start_distribution(store_demo, wake.callback());
    }
    if !demo {
        app.start_languages(wake.callback());
    }
    if !demo {
        // Crash capture as the person wants it (off by default). The helper starts on a thread of its own and a
        // change of how it stands only wakes the window to show it.
        let folder = crate::diagnostics::crash_watch::folder(&app.config_path);
        let notify = Arc::clone(&wake);
        let capture =
            crate::diagnostics::crash_watch::Controller::new("heresia-ui", folder, move |_| {
                notify.general();
            });
        {
            let capture = capture.clone();
            incident::set_live_dump(Box::new(move || capture.request_dump()));
        }
        {
            let capture = capture.clone();
            incident::set_note_sink(Box::new(move |text| capture.note(text)));
        }
        capture.set(app.config.crash_capture);
        app.crash_capture = Some(capture);
    }
    if demo {
        crate::app::demo::populate(&mut app);
    }
    let title = match (demo, store_demo) {
        (true, _) => "Heresia — Demo",
        (_, true) => "Heresia — Store Demo",
        _ => "Heresia",
    };
    let scale = app.config.scale;
    let outcome = Rc::new(std::cell::RefCell::new(Outcome::default()));
    fonts::prepare();
    let replay = demo_replay
        .filter(|&hz| hz != 0)
        .map(|hz| (Instant::now(), Duration::from_secs_f64(1. / f64::from(hz))));
    #[cfg(target_os = "android")]
    heresia_app::phone::on_change(wake.callback());
    let mut window = Window::new(app, wake, Rc::clone(&outcome))?;
    if !demo && !store_demo {
        // Reading the desktop's shortcut entry is a read-only `gsettings` call on a worker thread; nothing is
        // written until the person presses the button in Settings.
        window.desktop_keys(outside_keys::DesktopAction::Query);
        // The same for the piece of GNOME Shell that lets every window be picked; asked only on GNOME.
        window.shell_picker(outside_keys::PickerAction::Query);
    }
    if !demo {
        // Where a panel can stand, a notice that asks for it is also announced outside the window.
        window.ui.panel_launch =
            crate::app::notice_panel::Launch::here(renderer, heresia_app::NOTICE_PANEL);
        // The detached graphs are a small picture drawn once a sample, for as long as they are detached: drawn
        // by the processor, their program holds no graphics memory and loads no driver.
        window.ui.graph_launch =
            crate::app::panel_link::Launch::here(Renderer::Software, heresia_app::GRAPH_WIDGET);
        window.app.graphs_widget = window.ui.graph_launch.is_some();
    }
    window.replay = replay;
    window.probe = smoke.map(|_| Probe::new(started));
    let minimum = window_frame::minimum_size(scale);
    let options = WindowOptions::new(title)
        .app_id(APPLICATION_ID)
        .size(1180., 760.)
        .min_size(Some(minimum))
        .decorations(false)
        // The screen of a phone has nothing behind the window.
        .transparent(!cfg!(target_os = "android"))
        .renderer(asked(renderer, required));
    xen::run_with_options(
        options,
        window,
        #[cfg(target_os = "android")]
        activity,
    )
    .map_err(|error| {
        format!("Desktop startup failed ({error}). Check the renderer, driver and display.")
    })?;
    let outcome = outcome.take();
    if outcome.owner_stopped {
        return Err("The desktop owner stopped. The window will not collect data locally.".into());
    }
    Ok(outcome.restart)
}

impl Window {
    fn new(
        app: Workbench,
        wake: Arc<Wake>,
        outcome: Rc<std::cell::RefCell<Outcome>>,
    ) -> Result<Self, String> {
        let keys = outside_keys::Keys::new(app.demo, app.config_path.clone(), wake.callback());
        Ok(Self {
            keys,
            notice_panel: crate::app::notice_panel::Follower::new(wake.callback()),
            graph_widgets: std::collections::HashMap::new(),
            graph_resting: Vec::new(),
            graph_let_go: None,
            graph_wake: wake.callback(),
            fx: Effects {
                demo: app.demo,
                ..Effects::default()
            },
            app,
            ui: Ui {
                phone: phone::State::here(),
                ..Ui::default()
            },
            faces: Faces::load()?,
            wake,
            outcome,
            replay: None,
            projection_retry: None,
            closing: false,
            title: None,
            probe: None,
        })
    }
}

/// The window composed without a display, for the benchmark: the same scene work a frame does.
#[cfg(not(target_os = "android"))]
pub(crate) struct HeadlessLayout {
    window: xen::Headless<Window>,
}

#[cfg(not(target_os = "android"))]
impl HeadlessLayout {
    pub(crate) fn new(snapshot: Arc<heresia_core::Snapshot>) -> Self {
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            "Benchmark: no GPU".into(),
            Services::default(),
            None,
        );
        app.project_snapshot(snapshot);
        let window = Window::new(app, Arc::default(), Rc::default())
            .expect("the embedded typeface is a font");
        Self {
            window: xen::Headless::new(window, 1180, 780),
        }
    }

    pub(crate) fn measure_layout(&mut self) {
        std::hint::black_box(self.window.frame());
    }
}

/// What was chosen is tried first, and then the next one that can draw: Vulkan, OpenGL, the processor. The usual one is
/// taken only where a graphics chip gives it. A launch that names a renderer requires it, and says why it cannot start; on
/// a phone nobody would read that.
fn asked(renderer: Renderer, required: bool) -> xen::Renderer {
    if required && !cfg!(target_os = "android") {
        xen::Renderer::Exact(backend(renderer))
    } else if renderer == Renderer::default() {
        xen::Renderer::Auto
    } else {
        xen::Renderer::Prefer(backend(renderer))
    }
}

fn backend(renderer: Renderer) -> Backend {
    match renderer {
        Renderer::Vulkan => Backend::Vulkan,
        Renderer::OpenGl => Backend::OpenGl,
        Renderer::Metal => Backend::Metal,
        Renderer::Software => Backend::Software,
    }
}

fn backend_name(backend: Backend) -> &'static str {
    match backend {
        Backend::Vulkan => "Vulkan",
        Backend::OpenGl => "OpenGL",
        Backend::Metal => "Metal",
        Backend::Software => "Software",
    }
}

/// Be the notification panel of the window that started this program, and nothing else.
///
/// # Errors
/// Returns a fixed sentence when no panel can be shown here or nobody tells it what to show.
#[cfg(not(target_os = "android"))]
pub(crate) fn run_notice_panel(renderer: Option<Renderer>) -> Result<(), String> {
    notice_panel::run(renderer)
}

/// Be the window of the detached graphs of the window that started this program, and nothing else.
///
/// # Errors
/// Returns a fixed sentence when no panel can be shown here or nobody tells it what to show.
#[cfg(not(target_os = "android"))]
pub(crate) fn run_graph_widget(renderer: Option<Renderer>) -> Result<(), String> {
    graph_widget::run(renderer)
}

/// Whether a notification panel can be shown outside the window here.
fn notice_panel_available(ui: &Ui) -> bool {
    ui.panel_launch.is_some()
}

/// The text scale relative to the interface scale: the engine scales text with the interface, so text with a
/// scale of its own is divided by the interface's.
fn relative_text_scale(config: &Config, scale: f32, text: Option<f32>) -> f32 {
    if config.scale_text_separately {
        text.unwrap_or(config.text_scale) / scale
    } else {
        1.
    }
}

impl Window {
    fn theme(&self) -> Palette {
        Palette::of(&self.app.config)
    }

    /// The interface scale in effect: the one being edited, else the saved one.
    fn scale(&self) -> f32 {
        self.ui.scale_draft.unwrap_or(self.app.config.scale)
    }

    /// Run a command of the workbench and apply what it asked of the window.
    pub(super) fn dispatch(&mut self, command: impl FnOnce(&mut Workbench, &Effects)) {
        command(&mut self.app, &self.fx);
        self.app.sync_extension_page();
        self.apply_effects();
    }

    fn apply_effects(&mut self) {
        if self.fx.close_popups.take() {
            workspace_menu::close(self);
        }
        if self.fx.clear_scale.take() {
            self.ui.scale_draft = None;
            self.ui.text_scale_draft = None;
        }
    }

    fn update_window_visibility(&mut self, hidden: bool) {
        if self.app.set_window_hidden(hidden) {
            self.ui.phone.wake();
        }
    }

    /// Tells the owner how often to measure now. The same answer again costs a comparison.
    fn follow_rhythm(&mut self, now: Instant) {
        if self.ui.phone.on {
            let rhythm = self.app.rhythm(self.ui.phone.lively(now));
            if let Some(monitor) = &self.app.monitor {
                monitor.set_interval(rhythm);
            }
        }
    }

    /// The window's own button asked to close: the workbench may ask to wait for saves still on their way.
    pub(super) fn request_close(&mut self) {
        match self.app.update(&self.fx, true) {
            WindowClose::Cancel => {}
            _ => self.close(),
        }
        self.apply_effects();
    }

    fn close(&mut self) {
        if !self.closing {
            self.closing = true;
            self.ui.command(WindowCommand::Close);
        }
    }

    /// What arrived since the last frame: the owner's state, a sample, a timer. The same work the update loop did
    /// beside the window, on the window's thread.
    fn pump(&mut self) {
        #[cfg(target_os = "android")]
        self.update_window_visibility(!heresia_app::phone::shown());
        let general = self.wake.general.swap(false, Ordering::AcqRel) || self.fx.now.take();
        let sample = self.wake.sample.swap(false, Ordering::AcqRel);
        let now = Instant::now();
        let timer_ready = self.fx.deadline.get().is_some_and(|at| at <= now);
        if timer_ready {
            self.fx.deadline.set(None);
        }
        let retry = self.projection_retry.is_some_and(|at| at <= now);
        if retry {
            self.projection_retry = None;
        }
        if !general && !timer_ready {
            if !sample && !retry {
                return;
            }
            let changed = self.app.poll_sample();
            // Hidden system ticks still extend history; full inventories take the update path so plugin process
            // events keep flowing.
            if !changed {
                // The detached graphs are looked at while the window is hidden: they follow those ticks.
                self.graph_widget_tick();
                self.projection_retry = self
                    .app
                    .pending_projection
                    .is_some()
                    .then(|| now + Duration::from_millis(5));
                return;
            }
        }
        self.update(now);
    }

    /// Write in the language that is wanted, as soon as its file is here.
    fn follow_language(&mut self) {
        if let Some(languages) = &self.app.languages {
            languages.choose(self.app.config.language);
            crate::locale::write_in(languages.words());
        }
    }

    fn update(&mut self, now: Instant) {
        if self.closing {
            return;
        }
        self.follow_rhythm(now);
        self.keys_tick();
        self.notice_panel_tick();
        self.graph_widget_tick();
        file_pick::take_picked(self);
        device_view::tick(self);
        self.follow_language();
        incident::frame_started();
        let _finished = incident::FrameGuard;
        incident::set_stage("workbench update");
        if let Some((next, interval)) = &mut self.replay {
            if now >= *next {
                self.app.replay_demo();
                *next = now + *interval;
            }
            self.fx
                .request_repaint_after(next.saturating_duration_since(now));
        }
        let app = &mut self.app;
        let fx = &self.fx;
        app.distribution_tick(fx);
        let restarting = app.distribution.restart.is_some();
        let close = match app.update(fx, restarting) {
            WindowClose::Unchanged if restarting => WindowClose::Request,
            close => close,
        };
        if !matches!(close, WindowClose::Request) {
            incident::set_stage("plugin and sampler updates");
            app.poll_package_change(fx);
            if !app.demo {
                app.plugin_frame(fx);
                if let Some(ticket) = app.extensions.activation.take() {
                    self.ui.command(WindowCommand::Focus);
                    let _ = app.send_extension(
                        heresia_app::desktop::extensions::Intent::ActivationAnswered {
                            ticket,
                            raised: true,
                        },
                    );
                }
            }
            // What is installed says which of it runs a service.
            if !app.settings_open
                && matches!(
                    app.config.last_workspace,
                    Workspace::Services | Workspace::Installed
                )
            {
                app.service_tick(fx);
            }
            app.service_link_tick(fx);
            app.control_next_service();
            if !app.settings_open
                && app.config.last_workspace == Workspace::Processes
                && app.config.show_details
                && !app.inspector_suppressed
                && let Some(key) = app.selected
                && app
                    .snapshot
                    .processes
                    .iter()
                    .any(|process| process.key == key)
            {
                app.process_detail_tick(fx, key);
            }
            app.publisher_tick();
        }
        self.window_picked();
        self.projection_retry = self
            .app
            .pending_projection
            .is_some()
            .then(|| now + Duration::from_millis(5));
        self.apply_effects();
        if matches!(close, WindowClose::Request) {
            self.close();
        }
    }

    /// What the person pressed on the screen: the window comes forward with that window's process shown in Apps,
    /// or with the question about ending it.
    pub(super) fn window_picked(&mut self) {
        if std::mem::take(&mut self.app.window_target.raise) {
            self.raise_window();
        }
        // What this window shows itself, the target or the question, is said outside it only while it is not in front.
        if let Some(said) = self.app.window_target.outside.take()
            && !self.ui.focused
            && notice_panel_available(&self.ui)
        {
            self.app.say_target(said, heresia_api::api::Severity::Info);
        }
        if let Some(key) = self.app.window_target.show.take() {
            // Showing a process says nothing of its own; what was said about the window stays.
            let status = std::mem::take(&mut self.app.status);
            self.show_process(key);
            self.app.status = status;
        }
    }

    /// When the next frame is owed without any input: a timer the workbench set, a projection still on its way.
    fn next_frame(&self) -> Option<Duration> {
        let now = Instant::now();
        [self.fx.deadline.get(), self.projection_retry]
            .into_iter()
            .flatten()
            .min()
            .map(|at| at.saturating_duration_since(now))
    }
}

impl Window {
    /// The time on the frame clock: what the timers of the window (the batch's grace, a minimize request) read
    /// between frames.
    pub(super) fn now(&self) -> Instant {
        let real = Instant::now();
        let skew = Duration::from_secs_f64(self.ui.clock_skew.abs());
        if self.ui.clock_skew >= 0. {
            real + skew
        } else {
            real.checked_sub(skew).unwrap_or(real)
        }
    }
}

impl Window {
    /// The context-menu key, or Shift+F10, on the control with the keyboard: what a secondary press in its middle
    /// does. Tables that move a row cursor of their own answer it first.
    fn context_menu_key(&mut self, key: &Keystroke) -> bool {
        use xen::{KeyValue, NamedKey};
        let modifiers = key.modifiers;
        let menu_key = (key.key == KeyValue::Named(NamedKey::ContextMenu) && modifiers.is_empty())
            || (key.key == KeyValue::Named(NamedKey::F10)
                && modifiers.shift()
                && !modifiers.control()
                && !modifiers.alt()
                && !modifiers.meta());
        let (Some(target), Some(bounds)) = (self.ui.focus, self.ui.focus_bounds) else {
            return false;
        };
        if !menu_key {
            return false;
        }
        let point = (bounds.x + bounds.w / 2., bounds.y + bounds.h / 2.);
        xen::Render::event(self, target, Event::Secondary { point })
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // The window is gone, however it was closed: what is not saved yet is saved now.
        if !self.closing {
            let _ = self.app.update(&self.fx, true);
        }
        let mut outcome = self.outcome.borrow_mut();
        outcome.restart = self.app.distribution.restart.take();
        outcome.owner_stopped = self
            .app
            .monitor
            .as_ref()
            .is_some_and(|monitor| !monitor.online());
        if let Some(probe) = &self.probe {
            println!("{}", probe.report());
        }
    }
}

impl Render for Window {
    type Action = Action;

    fn mounted(&mut self, redraw: Redraw) {
        self.ui.icons.mounted(redraw.clone());
        self.wake.mounted(redraw);
    }

    /// A window that left the screen of a phone is drawn no more, so what ends the sampling for it cannot wait for a
    /// frame: this is called without one, too.
    #[cfg(target_os = "android")]
    fn woken(&mut self) -> xen::Changed<Action> {
        self.update_window_visibility(!heresia_app::phone::shown());
        xen::Changed::All
    }

    fn renderer_changed(&mut self, status: RendererStatus) {
        let backend = backend_name(status.active);
        self.app.renderer = if status.software_adapter {
            format!("{backend} · software adapter")
        } else {
            backend.to_owned()
        };
        self.app.renderer_backend = Some(backend);
        self.app
            .debug_trail
            .record(crate::diagnostics::trail::Event::WindowReady);
        if let Some(probe) = &self.probe {
            println!(
                "{}",
                serde_json::json!({
                    "window_context_ready_ms": probe.started.elapsed().as_secs_f64() * 1000.,
                    "graphics_driver": backend,
                })
            );
        }
    }

    fn frame_started(&mut self) {
        incident::frame_started();
        incident::set_stage("native redraw");
        self.pump();
    }

    fn frame_finished(&mut self) {
        incident::frame_finished();
        if let Some(probe) = &mut self.probe {
            probe.frame();
        }
    }

    fn ui_scale(&self, _width: f32, _height: f32) -> f32 {
        self.scale()
    }

    fn native_ime(&self) -> bool {
        // On Android the keyboard, the way back and closing go through the activity.
        cfg!(target_os = "android")
    }

    fn caption_height(&self) -> Option<f32> {
        // The window paints its own bar; its free space moves the window (`Scene::window_drag`).
        Some(0.)
    }

    fn take_window_command(&mut self) -> Option<WindowCommand> {
        self.ui.commands.pop_front()
    }

    fn take_focus(&mut self) -> Option<Option<Action>> {
        self.ui.focus_next.take().map(Some)
    }

    fn take_window_title(&mut self) -> Option<String> {
        self.title.take()
    }

    fn window_changed(&mut self, state: &WindowState) -> bool {
        let mut changed = false;
        if self.ui.maximized != state.maximized {
            self.ui.maximized = state.maximized;
            changed = true;
        }
        self.ui.whereabouts.window_changed(state);
        let beside = crate::app::Beside {
            hosted: state.satellites,
            room: !state.maximized && !state.fullscreen,
        };
        if self.app.beside != beside {
            // What stands beside the window is the window's to show from now on, or no longer; its extensions are told.
            self.app.beside = beside;
            self.wake.general();
            changed = true;
        }
        let occluded = !state.visible || state.minimized;
        if self.ui.occluded != occluded {
            self.ui.occluded = occluded;
            self.update_window_visibility(occluded);
            // Whether this window is in front decides who announces a notice.
            self.wake.general();
            changed = true;
        }
        changed
    }

    fn focus_changed(&mut self, focused: bool) -> bool {
        self.ui.focused = focused;
        if !focused {
            // A hold of the install agreement counts only while the window keeps the keyboard.
            self.ui.catalog.disarm();
        }
        self.wake.general();
        // Wayland does not expose minimized state to the client. A focus loss just after our request is its
        // fallback; ordinary focus loss is not.
        let now = self.now();
        let minimizing = self
            .ui
            .minimize_requested
            .take()
            .is_some_and(|when| now.saturating_duration_since(when) <= Duration::from_secs(1));
        if focused {
            self.update_window_visibility(self.ui.occluded);
        } else if minimizing {
            self.update_window_visibility(true);
        }
        if let Some(probe) = &self.probe {
            // A smoke run reports focus changes, so bringing the window forward can be checked from outside.
            println!(
                "{}",
                serde_json::json!({
                    "window_focused": focused,
                    "at_ms": probe.started.elapsed().as_secs_f64() * 1000.,
                })
            );
        }
        true
    }

    fn key(&mut self, key: &Keystroke) -> bool {
        let escape = key.key == xen::KeyValue::Named(xen::NamedKey::Escape);
        // What a key presses says nothing of where the pointer is.
        self.ui.pressed_inside = false;
        let menu_before = menu::open(&self.app).is_some();
        // A dialog over the page owns the keyboard: nothing behind it may act on a key.
        let dialog = pick_view::showing(&self.app)
            || confirmation::showing(&self.app)
            || self.app.launch_process.is_some();
        let handled = if escape && self.app.give_up_window() {
            // The screen is a target: Escape in the window calls that off, before anything of its own.
            true
        } else if dialog {
            keyboard::key(self, key)
        } else if settings_view::showing(&self.app) {
            // Settings covers the page: only its own keys, its menus and the window's shortcuts act.
            settings_view::key(self, key)
                || menu::key(self, key)
                || workspace_menu::key(self, key)
                || keyboard::key(self, key)
        } else {
            (escape
                && (self.ui.reorder.cancel()
                    || self.ui.performance.cancel_drag()
                    || self.ui.carry.cancel()
                    || self.ui.inspector.cancel_drag()))
                || window_frame::key(self, key)
                || menu::key(self, key)
                || workspace_menu::key(self, key)
                || past_view::key(self, key)
                || processes::key(self, key)
                || performance_view::key(self, key)
                || attached::key(self, key)
                || inspector::key(self, key)
                || inventory::key(self, key)
                || shell::resize_key(self, key)
                || reorder::key(self, key)
                || self.context_menu_key(key)
                || shell::key(self, key)
        };
        if handled {
            self.app.sync_extension_page();
            self.apply_effects();
            // A menu a key opened starts with the keyboard on its first entry.
            if !menu_before && menu::open(&self.app).is_some() {
                self.ui.menu.from_keyboard = true;
            }
        }
        handled
    }

    fn observe_press(&mut self, _pointer: xen::Pointer, point: (f32, f32), time: Duration) -> bool {
        // Where a menu opened by the press that follows hangs from, and whether the press closes the window batch.
        self.ui.pointer = Some(point);
        let (width, height) = self.ui.size;
        self.ui.pressed_inside = Rect::new(0., 0., width, height).contains(point.0, point.1);
        // A press takes the keyboard from the control that had it, unless a drag began on it at this press; one that
        // ends where it began reaches its target as a press when it is let go.
        if self.ui.drag_began.take() != Some(time) {
            self.ui.pressed_focus = None;
            self.ui.focus = None;
        }
        let open = self.batch_open();
        self.batch_pointer_pressed(point.0, point.1);
        open != self.batch_open()
    }

    fn editor(&mut self) -> Option<(Action, &mut xen::Editor)> {
        if self.ui.field.is_active() {
            return self.ui.field.editor();
        }
        self.ui.search.editor()
    }

    fn modifiers_changed(&mut self, _mods: Modifiers) -> bool {
        false
    }

    fn touch(&mut self, touch: &xen::Touch) -> bool {
        phone::touch(self, touch)
    }

    fn event(&mut self, target: Action, event: Event) -> bool {
        if let Event::Drag(drag) = event
            && phone::scrolls_instead(self, target, &drag)
        {
            return false;
        }
        if let Event::Hover { phase, .. } = event
            && self.ui.tip.hover(target, phase)
        {
            return true;
        }
        if matches!(event, Event::Press | Event::Hold { .. }) {
            self.ui.tip.dismiss();
        }
        match event {
            Event::Press => {
                self.ui.pressed_focus = Some(target);
                self.ui.focus = Some(target);
                if std::mem::take(&mut self.ui.pressed_inside) {
                    // A click: this window is under the pointer and in front, and windows that go now change nothing
                    // else. A press alone may be the beginning of a way out of it.
                    self.ui.attached.clear_resting();
                    self.end_resting_widgets();
                }
            }
            Event::Drag(drag) if drag.phase == xen::DragPhase::Start => {
                self.ui.pressed_inside = false;
                self.ui.pressed_focus = Some(target);
                self.ui.focus = Some(target);
                self.ui.drag_began = Some(drag.time);
            }
            _ => {}
        }
        if matches!(event, Event::Press | Event::Secondary { .. }) {
            if !matches!(target, Action::Inventory(inventory::Act::Row(..))) {
                self.ui.inventory.pressed_elsewhere();
            }
            if !matches!(target, Action::Processes(processes::Act::Process(_))) {
                self.ui.processes.pressed = false;
            }
        }
        if matches!(
            event,
            Event::Press | Event::Drag(_) | Event::Secondary { .. }
        ) {
            use heresia_api::layout::Attachment::{Left, Right};
            let side = match target {
                Action::Performance(performance_view::Act::Devices(_)) => Some(Left),
                Action::Processes(_)
                | Action::Performance(_)
                | Action::Contribution(_)
                | Action::Inspector(_)
                | Action::Inventory(_)
                | Action::Tools(_)
                | Action::Device(_)
                | Action::Containers(_)
                | Action::Installed(_) => Some(Right),
                _ => None,
            };
            if let Some(side) = side {
                self.ui.dock_active = Some((self.app.config.last_workspace, side));
            }
        }
        let handled = match target {
            Action::Frame(act) => window_frame::event(self, act, event),
            Action::Shell(act) => shell::event(self, act, event),
            Action::Processes(act) => processes::event(self, act, event),
            Action::Menu(act) => menu::event(self, act, event),
            Action::WorkspaceMenu(act) => workspace_menu::event(self, act, event),
            Action::Search(act) => search::event(self, act, event),
            Action::Confirm(act) => confirmation::event(self, act, event),
            Action::Launch(act) => processes::launch::event(self, act, event),
            Action::Contribution(act) => contributions::event(self, act, event),
            Action::Performance(act) => performance_view::event(self, act, event),
            Action::Inspector(act) => inspector::event(self, act, event),
            Action::Inventory(act) => inventory::event(self, act, event),
            Action::Tools(act) => tools::event(self, act, event),
            Action::Device(act) => device_view::event(self, act, &event),
            Action::Containers(act) => container_view::event(self, act, event),
            Action::Installed(act) => installed_view::event(self, act, event),
            Action::Past(act) => past_view::event(self, act, event),
            Action::Settings(act) => settings_view::event(self, act, event),
            Action::Catalog(act) => catalog::agreement::event(self, act, event),
            Action::Notices(act) => notice_view::event(self, act, event),
            Action::Attached(act) => attached::event(self, act, event),
            Action::Pick(act) => pick_view::event(self, act, event),
            Action::Phone(act) => phone::event(self, act, event),
        };
        if handled {
            self.app.sync_extension_page();
            self.apply_effects();
        }
        handled
    }

    fn render(&mut self, scene: &mut Scene<Action>, bounds: Rect) -> Option<Duration> {
        let began = Instant::now();
        self.ui.size = (bounds.w, bounds.h);
        scene.text_scale =
            relative_text_scale(&self.app.config, self.scale(), self.ui.text_scale_draft);
        let theme = self.theme();
        let kit = ui::kit_theme(theme, &self.faces);
        if let Some(system) = fonts::system() {
            system.fallback.install(scene);
        }
        let real = Instant::now();
        let frame = scene.now();
        self.ui.clock_skew = if frame >= real {
            frame.duration_since(real).as_secs_f64()
        } else {
            -real.duration_since(frame).as_secs_f64()
        };
        self.ui.icons.frame(scene.now());
        // What the last frame drew: in the window, and in the windows attached to it, which are composed after it.
        self.ui.charts.end_frame();
        self.ui.contributions.end_frame();
        self.batch_tick();
        self.ui.focus = scene.feedback.focused.or(self.ui.pressed_focus);
        self.ui.reorder.begin_frame();
        self.ui.field.begin_frame();
        self.ui.contributions.begin_frame();
        self.ui.performance.begin_frame();
        self.ui.inspector.begin_frame();
        self.ui.notices.begin_frame();
        if let Some(left) = search::tick(self, scene.now()) {
            scene.request_frame_in(left);
        }
        {
            let mut cx = Cx {
                s: scene,
                app: &mut self.app,
                ui: &mut self.ui,
                t: theme,
                f: &self.faces,
                kit: &kit,
            };
            if cx.ui.phone.on {
                phone::paint(&mut cx, bounds);
            } else {
                shell::paint(&mut cx, bounds);
            }
            sparks::paint(&mut cx);
            attached::name(&mut cx);
            carry::keep(&mut cx);
            carry::paint(&mut cx);
            inspector::floating_layer(&mut cx, bounds);
            inspector::paint_overlays(&mut cx, bounds);
            reorder::paint_preview(&mut cx);
            notice_view::floating(&mut cx, bounds);
            workspace_menu::paint(&mut cx, bounds);
            menu::paint(&mut cx, bounds);
            processes::launch::paint(&mut cx, bounds);
            confirmation::paint(&mut cx, bounds);
            pick_view::paint(&mut cx, bounds);
            ui::finish_tips(&mut cx, bounds);
        }
        self.ui.focus_bounds = self.ui.focus.and_then(|focus| {
            scene
                .described()
                .iter()
                .rev()
                .find(|region| region.target == Some(focus))
                .map(|region| region.bounds)
        });
        self.ui.field.end_frame();
        phone::end_frame(&self.app, &mut self.ui, scene, bounds);
        if let Some(row) = self.ui.processes.select_after.take() {
            search::select(self, row);
            scene.request_frame_in(Duration::ZERO);
        }
        if !self.ui.maximized && !self.ui.phone.on {
            scene.window_outline(12.);
        }
        if std::mem::take(&mut self.ui.wake) {
            self.wake.general();
        }
        if self.app.first_ui_ms.is_none() {
            self.app.first_ui_ms = Some(self.app.started.elapsed().as_secs_f64() * 1000.);
        }
        self.app.ui_builds += 1;
        if self.app.frame_times.len() == 240 {
            self.app.frame_times.pop_front();
        }
        self.app
            .frame_times
            .push_back(began.elapsed().as_secs_f64() * 1000.);
        self.next_frame()
    }

    fn render_satellite(
        &mut self,
        id: Action,
        scene: &mut Scene<Action>,
        bounds: Rect,
    ) -> Option<Duration> {
        let Action::Attached(act) = id else {
            return None;
        };
        scene.text_scale =
            relative_text_scale(&self.app.config, self.scale(), self.ui.text_scale_draft);
        if let Some(system) = fonts::system() {
            system.fallback.install(scene);
        }
        let theme = self.theme();
        let kit = ui::kit_theme(theme, &self.faces);
        let mut cx = Cx {
            s: scene,
            app: &mut self.app,
            ui: &mut self.ui,
            t: theme,
            f: &self.faces,
            kit: &kit,
        };
        attached::paint(&mut cx, act, bounds);
        None
    }
}

/// What a smoke run reports about the window: when the first frame was presented and how many followed.
struct Probe {
    started: Instant,
    first: Option<Duration>,
    frames: u32,
}

impl Probe {
    fn new(started: Instant) -> Self {
        Self {
            started,
            first: None,
            frames: 0,
        }
    }
    fn frame(&mut self) {
        self.first.get_or_insert(self.started.elapsed());
        self.frames += 1;
    }
    fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "first_presented_frame_ms": self.first.map(|duration| duration.as_secs_f64() * 1000.),
            "presented_frames": self.frames,
            "elapsed_ms": self.started.elapsed().as_secs_f64() * 1000.,
        })
    }
}
