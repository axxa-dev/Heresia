//! The window: Freya presentation and native window integration for the toolkit-independent workbench (`crate::app`).
use crate::app::lifecycle::{UiEffects, WindowClose};
#[cfg(test)]
use crate::app::sample_feed::Feed as Monitor;
use crate::app::*;
use crate::app::{
    containers, contextual_search, details, plugin_view, preferences, process_actions, shortcuts,
};
use crate::diagnostics::incident;
#[cfg(test)]
use crate::{
    app::lifecycle,
    jobs::{Client, Reply},
};
use crate::{
    config::{BarPosition, Config, Renderer, ToolbarPosition, WindowButtons, Workspace},
    hierarchy,
    jobs::Request,
    view::{self, Sort},
};
use freya_clipboard::prelude::Clipboard;
use freya_components::{
    accordion::Accordion,
    button::{Button, ButtonColorsThemePartialExt, ButtonLayoutThemePartialExt},
    image_viewer::{ImageSource, ImageViewer},
    input::{Input, InputMode, InputValidator},
    popup::PopupBackground,
    scrollviews::{ScrollConfig, ScrollView, VirtualScrollView, use_scroll_controller},
    slider::Slider,
    svg_viewer::SvgViewer,
    switch::Switch,
    table::{Table, TableRow, TableThemePartialExt},
    theming::{
        component_themes::Theme,
        hooks::use_init_theme,
        themes::{ColorRole, dark_theme, light_theme},
    },
};
use freya_core::prelude::*;
use freya_edit::{EditableConfig, TextEditor, TextSelection, UseEditable, use_editable};
use freya_winit::{
    WinitPlatformExt,
    config::{CloseDecision, GpuPreference, LaunchConfig, RendererPreference, WindowConfig},
    plugins::{FreyaPlugin, PluginEvent, PluginHandle},
    renderer::LaunchHandle,
    winit::event::WindowEvent,
};
use heresia_core::{ExecutableReport, ProcessKey, Snapshot};
#[cfg(test)]
use std::collections::{HashSet, VecDeque};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use torin::{
    alignment::Alignment, content::Content, direction::Direction, gaps::Gaps, position::Position,
    size::Size,
};

mod catalog;
mod confirmation;
mod container_view;
mod contributions;
mod device_editor;
mod glyph;
mod hosted_page;
mod inspector;
mod keyboard;
mod notice_panel;
mod notice_view;
mod outside_keys;
mod performance_view;
mod permissions;
mod processes;
mod reorder;
mod search_view;
mod service_menu;
mod settings_view;
mod shell;
mod tools;
mod ui;
mod window_frame;
mod workspace_menu;

#[cfg(test)]
mod sampling_tests;
#[cfg(test)]
mod tests;

use contributions::{plugin_nodes, tone};
use glyph::Glyph;

pub(crate) fn run(
    renderer_override: Option<Renderer>,
    path: PathBuf,
    smoke: Option<u64>,
    started: Instant,
    demo_replay: Option<u32>,
    store_entry: Option<String>,
) -> Result<Option<PathBuf>, String> {
    let demo = demo_replay.is_some();
    let (send, receive) = async_channel::bounded(1);
    let (sample_ready, sampled) = async_channel::bounded(1);
    let wake: heresia_plugins::service::Wake = {
        let send = send.clone();
        Arc::new(move || {
            let _ = send.try_send(());
        })
    };
    let (_workers, services, mut config) = if demo {
        (None, Services::default(), Config::default())
    } else {
        let (workers, services, profile) = start_services(
            &path,
            wake.clone(),
            Arc::new(move || {
                let _ = sample_ready.try_send(());
            }),
        )?;
        (Some(workers), services, profile)
    };
    // Extension settings and approvals arrive as the owner’s display-only catalog.
    config.plugins.clear();
    if let Some(renderer) = renderer_override {
        config.renderer = renderer;
    }
    let panel_renderer = config.renderer;
    let renderer = renderer_preference(config.renderer);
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
        app.start_distribution(
            store_demo,
            Arc::new({
                let send = send.clone();
                move || {
                    let _ = send.try_send(());
                }
            }),
        );
    }
    if !demo {
        // Crash capture as the person wants it (off by default). The helper starts on a thread of its own and a change of
        // how it stands only wakes the window to show it.
        let folder = crate::diagnostics::crash_watch::folder(&app.config_path);
        let wake = send.clone();
        let capture =
            crate::diagnostics::crash_watch::Controller::new("heresia-ui", folder, move |_| {
                let _ = wake.try_send(());
            });
        {
            let capture = capture.clone();
            crate::diagnostics::incident::set_live_dump(Box::new(move || capture.request_dump()));
        }
        {
            let capture = capture.clone();
            crate::diagnostics::incident::set_note_sink(Box::new(move |text| capture.note(text)));
        }
        capture.set(app.config.crash_capture);
        app.crash_capture = Some(capture);
    }
    if demo {
        crate::app::demo::populate(&mut app);
    }
    let owner = Link::new(app, send);
    if !demo {
        // Where a panel can stand, a notice that asks for it is also announced outside the window.
        *owner.0.panel_launch.borrow_mut() = crate::app::notice_panel::Launch::here(panel_renderer);
    }
    if !demo && !store_demo {
        // Reading the desktop's shortcut entry is a read-only `gsettings` call on a worker thread;
        // nothing is written until the person presses the button in Settings.
        owner.start_desktop_query();
    }
    let updates = owner.clone();
    let restart = owner.clone();
    let probe = smoke.map(|_| Rc::new(RefCell::new(WindowProbe::new(started))));
    let spec = WindowSpec {
        title: match (demo, store_demo) {
            (true, _) => "Heresia — Demo",
            (_, true) => "Heresia — Store Demo",
            _ => "Heresia",
        },
        renderer,
    };
    owner.0.window_spec.set(Some(spec));
    let window = owner.window_config(spec, (1180., 760.), false);
    let launched = freya_winit::launch_checked(LaunchConfig::new()
        .with_font(crate::font::FAMILY, crate::font::BYTES)
        .with_default_font(crate::font::FAMILY)
        .with_window(window)
        .with_plugin(Graphics { owner, started, probe: probe.clone() })
        .with_task(move |proxy| updates.run_updates(
            receive, (!demo).then_some(sampled), proxy, demo_replay.filter(|&hz| hz != 0),
        )))
        .map_err(|_| "Desktop startup failed. Check the selected renderer, driver and display. No fallback was used.".to_owned());
    if let Some(probe) = probe {
        println!("{}", probe.borrow().report());
    }
    launched?;
    if restart
        .0
        .app
        .borrow()
        .monitor
        .as_ref()
        .is_some_and(|monitor| !monitor.online())
    {
        return Err("The desktop owner stopped. The window will not collect data locally.".into());
    }
    Ok(restart.0.app.borrow_mut().distribution.restart.take())
}

fn renderer_preference(renderer: Renderer) -> RendererPreference {
    match renderer {
        Renderer::Vulkan => RendererPreference::Vulkan {
            gpu_preference: GpuPreference::Discrete,
        },
        Renderer::OpenGl => RendererPreference::OpenGl,
        Renderer::Metal => RendererPreference::Metal,
        Renderer::Software => RendererPreference::Software,
    }
}

/// Be the notification panel of the window that started this program, and nothing else.
///
/// # Errors
/// Returns a fixed sentence when no panel can be shown here or nobody tells it what to show.
pub(crate) fn run_notice_panel(renderer: Option<Renderer>) -> Result<(), String> {
    notice_panel::run(renderer)
}

/// What the native window is made of besides its size.
#[derive(Clone, Copy)]
struct WindowSpec {
    title: &'static str,
    renderer: RendererPreference,
}

impl Link {
    /// The native window, as first opened and as opened again in place of the old one
    /// (`outside_keys::raise_window`). `size` is in the desktop's logical pixels.
    fn window_config(&self, spec: WindowSpec, size: (f64, f64), maximized: bool) -> WindowConfig {
        let scale = f64::from(self.0.app.borrow().config.scale);
        let minimum = window_frame::minimum_size(scale);
        let closing = self.clone();
        WindowConfig::new_app(Root(self.clone()))
            .with_title(spec.title)
            .with_app_id(outside_keys::APPLICATION_ID)
            .with_icon_bytes(glyph::APP_ICON_PNG)
            .with_size(size.0, size.1)
            .with_min_size(minimum.width, minimum.height)
            .with_custom_scale_factor(scale)
            .with_decorations(false)
            .with_transparency(true)
            .with_background(Color::TRANSPARENT)
            .with_client_resize_border(true)
            .with_required_renderer(spec.renderer)
            .with_on_close(move |_, _| closing.close_decision())
            .with_window_attributes(move |attributes, event_loop| {
                activation_token(attributes.with_maximized(maximized), event_loop)
            })
    }
}

/// A launch that passes a desktop activation token (a desktop entry, a key that starts the
/// program) may focus its window straight away instead of waiting for a click. The token joins
/// the platform attributes already set: replacing them would drop the application ID, and the
/// desktop could no longer match the window to its launcher. The token is used once.
#[cfg(target_os = "linux")]
fn activation_token(
    mut attributes: freya_winit::winit::window::WindowAttributes,
    event_loop: &dyn freya_winit::winit::event_loop::ActiveEventLoop,
) -> freya_winit::winit::window::WindowAttributes {
    use freya_winit::winit::platform::{
        startup_notify::{EventLoopExtStartupNotify, reset_activation_token_env},
        wayland::{ActiveEventLoopExtWayland, WindowAttributesWayland},
        x11::WindowAttributesX11,
    };
    let Some(token) = event_loop.read_token_from_env() else {
        return attributes;
    };
    reset_activation_token_env();
    let platform = attributes.platform.take();
    if event_loop.is_wayland() {
        let wayland = platform
            .and_then(|platform| platform.cast::<WindowAttributesWayland>().ok())
            .map_or_else(WindowAttributesWayland::default, |wayland| *wayland);
        attributes.with_platform_attributes(Box::new(wayland.with_activation_token(token)))
    } else {
        let x11 = platform
            .and_then(|platform| platform.cast::<WindowAttributesX11>().ok())
            .map_or_else(WindowAttributesX11::default, |x11| *x11);
        attributes.with_platform_attributes(Box::new(x11.with_activation_token(token)))
    }
}

#[cfg(not(target_os = "linux"))]
fn activation_token(
    attributes: freya_winit::winit::window::WindowAttributes,
    _: &dyn freya_winit::winit::event_loop::ActiveEventLoop,
) -> freya_winit::winit::window::WindowAttributes {
    attributes
}

pub(crate) struct HeadlessLayout {
    runner: freya_testing::TestingRunner,
    owner: Link,
}

impl HeadlessLayout {
    pub(crate) fn new(snapshot: Arc<Snapshot>) -> Self {
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            "Benchmark: no GPU".into(),
            Services::default(),
            None,
        );
        app.project_snapshot(snapshot);
        let (send, _) = async_channel::bounded(1);
        let owner = Link::new(app, send);
        let mut runner = headless_runner(&owner, (1180., 780.));
        runner.animation_clock().disable();
        Self { runner, owner }
    }

    pub(crate) fn measure_layout(&mut self) {
        self.owner.invalidate();
        // Process the same UI tree and layout as the window, without drawing or presenting.
        std::hint::black_box(self.runner.sync_and_update());
    }
}

fn headless_runner(owner: &Link, size: (f32, f32)) -> freya_testing::TestingRunner {
    let root = Root(owner.clone());
    let mut runner = freya_testing::TestingRunner::new(
        move || root.render().into_element(),
        size.into(),
        |_| (),
        1.,
    )
    .0;
    // The same typeface the window launches with, so layout in tests and in the benchmark measures the real glyphs.
    runner.set_fonts(std::collections::HashMap::from([(
        crate::font::FAMILY,
        crate::font::BYTES,
    )]));
    runner.set_default_fonts(&[std::borrow::Cow::Borrowed(crate::font::FAMILY)]);
    runner
}

#[derive(Clone)]
struct Link(Rc<Window>);

impl PartialEq for Link {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Link {
    fn relative_text_scale(&self, config: &Config, interface_scale: f32) -> f32 {
        if config.scale_text_separately {
            self.0.text_scale_draft.get().unwrap_or(config.text_scale) / interface_scale
        } else {
            1.
        }
    }
}

struct Window {
    demo: bool,
    app: RefCell<Workbench>,
    wake: async_channel::Sender<()>,
    deadline: Cell<Option<Instant>>,
    updating: Cell<bool>,
    invalidate: Cell<Option<State<u64>>>,
    scale_draft: Cell<Option<f32>>,
    text_scale_draft: Cell<Option<f32>>,
    search_focus: Cell<Option<AccessibilityId>>,
    search_active: RefCell<Option<(contextual_search::Scope, Instant)>>,
    process_search: RefCell<search_view::ProcessSearch>,
    process_scroll: Cell<Option<search_view::ProcessScroll>>,
    device_drag: Cell<Option<State<Option<device_editor::Drag>>>>,
    process_drag: Cell<Option<State<Option<processes::RowDrag>>>>,
    tile_drag: Cell<Option<State<Option<performance_view::TileDrag>>>>,
    reorder: Cell<Option<State<Option<reorder::Drag>>>>,
    reorder_released: Cell<bool>,
    /// When a drag of a graph tile last ended, so that the press that ended it is not taken for a press on it.
    tile_released: Cell<Option<Instant>>,
    dock_active: Cell<Option<(Workspace, heresia_api::api::Side)>>,
    inspector_row_focus: Cell<Option<AccessibilityId>>,
    minimize_requested: Cell<Option<Instant>>,
    occluded: Cell<bool>,
    focus_epoch: Cell<u64>,
    maximized: Cell<bool>,
    workspace_menu: RefCell<Option<(workspace_menu::Target, [f32; 2])>>,
    scoped_menu: Cell<Option<State<ui::MenuState>>>,
    row_press: Cell<Option<(ProcessKey, Instant)>>,
    /// On approach: the batch of Settings and window discs is out.
    window_batch_open: Cell<bool>,
    /// On approach: a press on the Window controls button keeps the batch out after the pointer leaves.
    window_batch_pinned: Cell<bool>,
    /// When the batch last appeared, so a press that was already on its way is ignored.
    window_batch_shown_at: Cell<Option<Instant>>,
    /// The next frame should move keyboard focus onto the Settings disc.
    window_batch_focus: Cell<bool>,
    /// The pending close after the pointer left the batch.
    window_batch_close: RefCell<Option<TaskHandle>>,
    /// Measured areas of the Window controls button and of the batch, in window coordinates.
    batch_trigger_area: Cell<Option<[f32; 4]>>,
    batch_area: Cell<Option<[f32; 4]>>,
    /// Measured area of the page's actions button, in window coordinates: its menu hangs from the button, not from the pointer.
    actions_trigger_area: Cell<Option<[f32; 4]>>,
    /// The edge of the bar the quick graphs button is on and its middle, in window coordinates: its menu hangs from it.
    graphs_button: Cell<Option<(ToolbarPosition, f32, [f32; 2])>>,
    /// The native window's raw id, recorded as soon as the window exists.
    window_id: Cell<Option<usize>>,
    /// What the native window is made of, kept so it can be opened again in place of the old one.
    window_spec: Cell<Option<WindowSpec>>,
    /// The window is being opened again in place of the old one; the old one's disposal must
    /// not stop the updates.
    reopening: Cell<bool>,
    /// Keys that work while the window is not in front, and the desktop shortcut worker.
    keys: outside_keys::Keys,
    /// Whether the desktop says this window has its focus.
    focused: Cell<bool>,
    /// The panel that announces notices outside the window while it is not in front.
    notice_panel: RefCell<crate::app::notice_panel::Follower>,
    /// How that panel is started; none in the demo and where no panel can stand.
    panel_launch: RefCell<Option<crate::app::notice_panel::Launch>>,
}

/// How long an open batch survives after the pointer has left it.
const BATCH_CLOSE_GRACE: Duration = if cfg!(test) {
    Duration::from_millis(60)
} else {
    Duration::from_millis(420)
};
/// A press this soon after the batch appeared was aimed at whatever was there before it.
const BATCH_PRESS_GUARD: Duration = Duration::from_millis(250);

impl Link {
    fn window_buttons_on_approach(&self) -> bool {
        self.0.app.borrow().config.window_buttons == WindowButtons::OnApproach
    }

    /// Whether a disc may act yet: on approach, the batch ignores presses for a moment after it appears.
    pub(super) fn window_batch_press_allowed(&self) -> bool {
        if !self.window_buttons_on_approach() {
            return true;
        }
        self.0
            .window_batch_shown_at
            .get()
            .is_none_or(|at| at.elapsed() >= BATCH_PRESS_GUARD)
    }

    pub(super) fn window_batch_open(&self) -> bool {
        self.0.window_batch_open.get()
    }

    pub(super) fn set_window_batch_open(&self, open: bool) {
        if self.0.window_batch_open.replace(open) == open {
            return;
        }
        if open {
            self.0.window_batch_shown_at.set(Some(Instant::now()));
            self.0.batch_area.set(None);
        } else {
            self.0.window_batch_shown_at.set(None);
            self.0.window_batch_pinned.set(false);
            self.0.window_batch_focus.set(false);
            self.0.batch_area.set(None);
            self.cancel_window_batch_close();
        }
        self.invalidate();
        self.request_repaint();
    }

    fn cancel_window_batch_close(&self) {
        if let Some(task) = self.0.window_batch_close.borrow_mut().take() {
            task.cancel();
        }
    }

    fn schedule_window_batch_close(&self) {
        if self.0.window_batch_pinned.get() || self.0.window_batch_close.borrow().is_some() {
            return;
        }
        let link = self.clone();
        let task = spawn(async move {
            timer(BATCH_CLOSE_GRACE).await;
            link.0.window_batch_close.borrow_mut().take();
            // A batch that has keyboard focus is being used, whatever the pointer does.
            if !link.0.window_batch_pinned.get() && !link.window_batch_focus_inside() {
                link.set_window_batch_open(false);
            }
        });
        *self.0.window_batch_close.borrow_mut() = Some(task);
    }

    fn window_batch_focus_inside(&self) -> bool {
        let window = Platform::get().current_window();
        let node = window.focused_accessibility_node.peek();
        node.class_name() == Some(window_frame::DISC_CLASS) || self.window_batch_trigger_focused()
    }

    /// Whether the focused element is the Window controls button that summons the batch.
    pub(super) fn window_batch_trigger_focused(&self) -> bool {
        let window = Platform::get().current_window();
        let node = window.focused_accessibility_node.peek();
        node.label() == Some(window_frame::ANCHOR_NAME)
    }

    fn window_batch_modal(&self) -> bool {
        let app = self.0.app.borrow();
        app.settings_open || app.plugin_permissions.review.is_some() || confirmation::showing(&app)
    }

    /// The pointer moved over the window: near the Window controls button the batch comes out; away
    /// from it (and from the batch) it closes after a short grace.
    pub(super) fn window_batch_pointer_moved(&self, x: f32, y: f32) {
        if !self.window_buttons_on_approach() {
            return;
        }
        // A dialog covers the header: the batch would come out behind it and take the first Escape.
        if self.window_batch_modal() {
            if self.window_batch_open() {
                self.set_window_batch_open(false);
            }
            return;
        }
        let Some(trigger) = self.0.batch_trigger_area.get() else {
            return;
        };
        if window_frame::near_trigger(trigger, x, y) {
            self.cancel_window_batch_close();
            if !self.window_batch_open() {
                self.set_window_batch_open(true);
            }
        } else if self.window_batch_open() {
            let keeps = self
                .0
                .batch_area
                .get()
                .is_some_and(|batch| window_frame::keeps_batch_open(trigger, batch, x, y));
            if keeps || self.0.window_batch_pinned.get() {
                self.cancel_window_batch_close();
            } else {
                self.schedule_window_batch_close();
            }
        }
    }

    /// A press anywhere: one outside the Window controls button and the batch closes it.
    pub(super) fn window_batch_pointer_pressed(&self, x: f32, y: f32) {
        if !self.window_batch_open() || !self.window_buttons_on_approach() {
            return;
        }
        let Some(trigger) = self.0.batch_trigger_area.get() else {
            return;
        };
        let keeps = window_frame::near_trigger(trigger, x, y)
            || self
                .0
                .batch_area
                .get()
                .is_some_and(|batch| window_frame::keeps_batch_open(trigger, batch, x, y));
        if !keeps {
            self.set_window_batch_open(false);
        }
    }

    /// A press on the Window controls button: pin the batch out, or close a pinned one.
    pub(super) fn toggle_window_batch(&self) {
        if self.window_batch_open() {
            if self.0.window_batch_pinned.get() {
                self.set_window_batch_open(false);
            } else {
                self.0.window_batch_pinned.set(true);
                self.cancel_window_batch_close();
            }
        } else {
            self.0.window_batch_pinned.set(true);
            self.set_window_batch_open(true);
        }
        // The button shows whether the batch is pinned.
        self.invalidate();
        self.request_repaint();
    }

    /// An arrow or Tab on the focused Window controls button: open the batch, and on an arrow move focus into it.
    pub(super) fn open_window_batch_from_keyboard(&self, focus: bool) {
        self.cancel_window_batch_close();
        if !self.window_batch_open() {
            self.set_window_batch_open(true);
        }
        if focus {
            self.0.window_batch_focus.set(true);
        }
        self.invalidate();
        self.request_repaint();
    }

    fn new(app: Workbench, wake: async_channel::Sender<()>) -> Self {
        let keys = {
            let wake: heresia_plugins::service::Wake = {
                let send = wake.clone();
                Arc::new(move || {
                    let _ = send.try_send(());
                })
            };
            outside_keys::Keys::new(app.demo, app.config_path.clone(), wake)
        };
        let notice_panel = {
            let send = wake.clone();
            crate::app::notice_panel::Follower::new(Arc::new(move || {
                let _ = send.try_send(());
            }))
        };
        Self(Rc::new(Window {
            demo: app.demo,
            app: RefCell::new(app),
            wake,
            deadline: Cell::new(None),
            updating: Cell::new(false),
            invalidate: Cell::new(None),
            scale_draft: Cell::new(None),
            text_scale_draft: Cell::new(None),
            search_focus: Cell::new(None),
            device_drag: Cell::new(None),
            process_drag: Cell::new(None),
            tile_drag: Cell::new(None),
            reorder: Cell::new(None),
            reorder_released: Cell::new(false),
            tile_released: Cell::new(None),
            dock_active: Cell::new(None),
            inspector_row_focus: Cell::new(None),
            minimize_requested: Cell::new(None),
            occluded: Cell::new(false),
            focus_epoch: Cell::new(0),
            search_active: RefCell::new(None),
            process_search: RefCell::new(search_view::ProcessSearch::default()),
            process_scroll: Cell::new(None),
            maximized: Cell::new(false),
            workspace_menu: RefCell::new(None),
            scoped_menu: Cell::new(None),
            row_press: Cell::new(None),
            window_batch_open: Cell::new(false),
            window_batch_pinned: Cell::new(false),
            window_batch_shown_at: Cell::new(None),
            window_batch_focus: Cell::new(false),
            window_batch_close: RefCell::new(None),
            batch_trigger_area: Cell::new(None),
            batch_area: Cell::new(None),
            actions_trigger_area: Cell::new(None),
            graphs_button: Cell::new(None),
            window_id: Cell::new(None),
            window_spec: Cell::new(None),
            reopening: Cell::new(false),
            keys,
            focused: Cell::new(false),
            notice_panel: RefCell::new(notice_panel),
            panel_launch: RefCell::new(None),
        }))
    }

    fn dispatch(&self, command: impl FnOnce(&mut Workbench, &Self)) {
        {
            let mut app = self.0.app.borrow_mut();
            command(&mut app, self);
            app.sync_extension_page();
            if self
                .0
                .search_active
                .borrow()
                .as_ref()
                .is_some_and(|(scope, _)| app.search_scope().as_ref() != Some(scope))
            {
                self.hide_search();
            }
        }
        self.request_repaint();
    }

    fn invalidate(&self) {
        if let Some(mut state) = self.0.invalidate.get()
            && let Some(mut revision) = state.try_write()
        {
            *revision = revision.wrapping_add(1);
        }
    }

    fn update_window_visibility(&self, hidden: bool) {
        if self.0.app.borrow_mut().set_window_hidden(hidden) && !hidden {
            self.request_repaint();
        }
    }

    fn window_occlusion_changed(&self, occluded: bool) {
        self.0.occluded.set(occluded);
        self.update_window_visibility(occluded);
        // Whether this window is in front decides who announces a notice.
        let _ = self.0.wake.try_send(());
    }

    fn window_focus_changed(&self, focused: bool, now: Instant) {
        self.0.focused.set(focused);
        let _ = self.0.wake.try_send(());
        if !focused {
            self.0
                .focus_epoch
                .set(self.0.focus_epoch.get().wrapping_add(1));
        }
        // Wayland does not expose minimized state to the client. A focus loss
        // just after our request is its fallback; ordinary focus loss is not.
        let minimizing = self
            .0
            .minimize_requested
            .take()
            .is_some_and(|when| now.duration_since(when) <= Duration::from_secs(1));
        if focused {
            self.update_window_visibility(self.0.occluded.get());
        } else if minimizing {
            self.update_window_visibility(true);
        }
    }

    fn close_decision(&self) -> CloseDecision {
        if matches!(
            self.0.app.borrow_mut().update(self, true),
            WindowClose::Cancel
        ) {
            CloseDecision::KeepOpen
        } else {
            self.retire_view();
            CloseDecision::Close
        }
    }

    fn retire_view(&self) {
        #[cfg(test)]
        self.0.app.borrow_mut().plugins.host.set_page(None);
        self.0.invalidate.set(None);
        self.0.search_focus.set(None);
        self.0.search_active.borrow_mut().take();
        // A window opened again in place of this one keeps the updates going.
        if !self.0.reopening.get() {
            self.0.wake.close();
        }
    }

    async fn run_updates(
        self,
        receive: async_channel::Receiver<()>,
        sampled: Option<async_channel::Receiver<()>>,
        proxy: LaunchHandle,
        replay: Option<u32>,
    ) {
        let mut replay =
            replay.map(|hz| (Instant::now(), Duration::from_secs_f64(1. / f64::from(hz))));
        if let Some((_, interval)) = replay {
            self.request_repaint_after(interval);
        }
        let mut projection_retry: Option<Instant> = None;
        let retry_at = |pending: bool| pending.then(|| Instant::now() + Duration::from_millis(5));
        loop {
            let general_wake = async {
                let _ = receive.recv().await;
                true
            };
            let sample_wake = async {
                if let Some(sampled) = &sampled
                    && sampled.recv().await.is_ok()
                {
                    false
                } else {
                    std::future::pending().await
                }
            };
            let retry_wake = async {
                let Some(at) = projection_retry else {
                    return std::future::pending().await;
                };
                let delay = at.saturating_duration_since(Instant::now());
                if !delay.is_zero() {
                    timer(delay).await;
                }
                false
            };
            let wake = futures_lite::future::race(
                general_wake,
                futures_lite::future::race(sample_wake, retry_wake),
            );
            let redraw = match self.0.deadline.get() {
                Some(deadline) => {
                    futures_lite::future::race(wake, async {
                        let delay = deadline.saturating_duration_since(Instant::now());
                        if !delay.is_zero() {
                            timer(delay).await;
                        }
                        true
                    })
                    .await
                }
                None => wake.await,
            };
            if receive.is_closed() {
                return;
            }
            let timer_ready = self.0.deadline.get().is_some_and(|at| at <= Instant::now());
            if timer_ready {
                self.0.deadline.set(None);
            }
            let queued_update = receive.try_recv().is_ok();
            if !redraw && !timer_ready && !queued_update {
                let (changed, pending) = {
                    let mut app = self.0.app.borrow_mut();
                    let changed = app.poll_sample();
                    (changed, app.pending_projection.is_some())
                };
                // Hidden system ticks still extend history; full inventories
                // take the update path so plugin process events keep flowing.
                if !changed {
                    projection_retry = retry_at(pending);
                    continue;
                }
            }
            self.0.updating.set(true);
            self.keys_tick();
            self.search_tick_at(Instant::now());
            let (close, pending, hidden) = {
                incident::frame_started();
                let _finished = incident::FrameGuard;
                incident::set_stage("workbench update");
                let mut app = self.0.app.borrow_mut();
                if let Some((next, interval)) = &mut replay {
                    let now = Instant::now();
                    if now >= *next {
                        app.replay_demo();
                        *next = now + *interval;
                    }
                    self.request_repaint_after(next.saturating_duration_since(now));
                }
                app.distribution_tick(&self);
                let restarting = app.distribution.restart.is_some();
                let close = match app.update(&self, restarting) {
                    WindowClose::Unchanged if restarting => WindowClose::Request,
                    close => close,
                };
                if !matches!(close, WindowClose::Request) {
                    incident::set_stage("plugin and sampler updates");
                    app.poll_package_change(&self);
                    if !app.demo {
                        app.plugin_frame(&self);
                        if let Some(ticket) = app.extensions.activation.take() {
                            let raised = self.raise_window();
                            let _ = app.send_extension(
                                heresia_app::desktop::extensions::Intent::ActivationAnswered {
                                    ticket,
                                    raised,
                                },
                            );
                        }
                    }
                    if !app.settings_open && app.config.last_workspace == Workspace::Services {
                        app.service_tick(&self);
                    }
                    app.service_link_tick(&self);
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
                        app.process_detail_tick(&self, key);
                    }
                    app.publisher_tick();
                }
                (close, app.pending_projection.is_some(), app.window_hidden)
            };
            if !matches!(close, WindowClose::Request) {
                self.notice_panel_tick();
            }
            self.0.updating.set(false);
            projection_retry = retry_at(pending);
            if matches!(close, WindowClose::Request) {
                self.retire_view();
                drop(proxy.post_callback(|context| context.exit()));
                return;
            }
            if !hidden {
                self.invalidate();
            }
        }
    }
}

impl UiEffects for Link {
    fn request_repaint_after(&self, delay: Duration) {
        if delay.is_zero() {
            let _ = self.0.wake.try_send(());
        } else {
            let deadline = Instant::now() + delay;
            if self.0.deadline.get().is_none_or(|at| deadline < at) {
                self.0.deadline.set(Some(deadline));
                if !self.0.updating.get() {
                    let _ = self.0.wake.try_send(());
                }
            }
        }
    }
    fn close_popups(&self) {
        self.0.workspace_menu.borrow_mut().take();
    }
    fn clear_scale_edit(&self) {
        self.0.scale_draft.set(None);
        self.0.text_scale_draft.set(None);
    }

    fn copy_text(&self, text: String) {
        if !self.0.demo {
            Clipboard::set_text_deferred(text);
        }
    }
}

#[derive(Default)]
struct StageProbe {
    started: Option<Instant>,
    count: u32,
    total: Duration,
    max: Duration,
}

impl StageProbe {
    fn begin(&mut self, at: Instant) {
        self.started = Some(at);
    }

    fn end(&mut self, at: Instant) {
        if let Some(started) = self.started.take() {
            let elapsed = at.duration_since(started);
            self.count += 1;
            self.total += elapsed;
            self.max = self.max.max(elapsed);
        }
    }

    fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "count": self.count,
            "total_ms": self.total.as_secs_f64() * 1000.,
            "max_ms": self.max.as_secs_f64() * 1000.,
        })
    }
}

struct WindowProbe {
    started: Instant,
    first: Option<Duration>,
    frames: u32,
    gpu_resource_cache: Option<(usize, usize)>,
    tree: StageProbe,
    layout: StageProbe,
    render: StageProbe,
    present: StageProbe,
}

impl WindowProbe {
    fn new(started: Instant) -> Self {
        Self {
            started,
            first: None,
            frames: 0,
            gpu_resource_cache: None,
            tree: StageProbe::default(),
            layout: StageProbe::default(),
            render: StageProbe::default(),
            present: StageProbe::default(),
        }
    }

    fn observe(&mut self, event: &PluginEvent<'_>) {
        let at = Instant::now();
        match event {
            PluginEvent::StartedUpdatingTree { .. } => self.tree.begin(at),
            PluginEvent::FinishedUpdatingTree { .. } => self.tree.end(at),
            PluginEvent::StartedMeasuringLayout { .. } => self.layout.begin(at),
            PluginEvent::FinishedMeasuringLayout { .. } => self.layout.end(at),
            PluginEvent::BeforeRender { .. } => self.render.begin(at),
            PluginEvent::AfterRender { metrics, .. } => {
                self.render.end(at);
                if let Some((used, limit)) = metrics.resource_cache {
                    let peak = self
                        .gpu_resource_cache
                        .map_or(used, |(peak, _)| peak.max(used));
                    self.gpu_resource_cache = Some((peak, limit));
                }
            }
            PluginEvent::BeforePresenting { .. } => self.present.begin(at),
            PluginEvent::AfterPresenting { .. } => {
                self.present.end(at);
                self.first.get_or_insert(at.duration_since(self.started));
                self.frames += 1;
            }
            _ => {}
        }
    }

    fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "first_presented_frame_ms": self.first.map(|duration| duration.as_secs_f64() * 1000.),
            "presented_frames": self.frames,
            "elapsed_ms": self.started.elapsed().as_secs_f64() * 1000.,
            "gpu_resource_cache": self.gpu_resource_cache.map(|(peak, limit)| serde_json::json!({
                "peak_bytes": peak,
                "limit_bytes": limit,
            })),
            "stages": {
                "tree": self.tree.report(),
                "layout": self.layout.report(),
                "render": self.render.report(),
                "present": self.present.report(),
            },
        })
    }
}

struct Graphics {
    owner: Link,
    started: Instant,
    probe: Option<Rc<RefCell<WindowProbe>>>,
}
impl FreyaPlugin for Graphics {
    fn plugin_id(&self) -> &'static str {
        "workbench-window"
    }
    fn on_event(&mut self, event: &mut PluginEvent, _: PluginHandle) {
        if let Some(probe) = &self.probe {
            probe.borrow_mut().observe(event);
        }
        match event {
            PluginEvent::WindowOccluded { occluded } => {
                self.owner.window_occlusion_changed(*occluded);
            }
            PluginEvent::WindowEvent {
                window,
                raw: WindowEvent::Focused(false),
                ..
            } if window.is_minimized() == Some(true) => {
                self.owner.update_window_visibility(true);
            }
            PluginEvent::WindowFocused { focused } => {
                self.owner.window_focus_changed(*focused, Instant::now());
                if self.probe.is_some() {
                    // A smoke run reports focus changes, so bringing the window forward can be
                    // checked from outside.
                    println!(
                        "{}",
                        serde_json::json!({
                            "window_focused": *focused,
                            "at_ms": self.started.elapsed().as_secs_f64() * 1000.,
                        })
                    );
                }
            }
            PluginEvent::BeforeRedraw { window } => {
                let maximized = window.is_maximized();
                if self.owner.0.maximized.replace(maximized) != maximized {
                    self.owner.invalidate();
                }
                incident::frame_started();
                incident::set_stage("native redraw");
            }
            PluginEvent::BeforeRender { .. } => incident::set_stage("Skia rendering"),
            PluginEvent::AfterRender { window, canvas, .. } => {
                let size = window.surface_size();
                let scale = window.scale_factor() as f32;
                search_view::draw_effect(&self.owner, canvas, size.width, size.height, scale);
                if !self.owner.0.maximized.get() {
                    window_frame::mask_corners(canvas, size.width, size.height, 12. * scale);
                }
            }
            PluginEvent::BeforePresenting { .. } => incident::set_stage("GPU presentation"),
            PluginEvent::AfterRedraw { .. } => incident::frame_finished(),
            _ => {}
        }
        if let PluginEvent::WindowCreated {
            window,
            graphics_driver,
            gpu_name,
            ..
        } = event
        {
            self.owner.0.window_id.set(Some(window.id().into_raw()));
            self.owner.0.focused.set(window.has_focus());
            let description = gpu_name.map_or_else(
                || graphics_driver.to_string(),
                |name| format!("{graphics_driver} · {name}"),
            );
            let backend: &'static str = graphics_driver;
            self.owner.dispatch(|app, _| {
                app.renderer = description;
                app.renderer_backend = Some(backend);
                app.debug_trail
                    .record(crate::diagnostics::trail::Event::WindowReady);
            });
            if self.probe.is_some() {
                println!(
                    "{}",
                    serde_json::json!({
                        "window_context_ready_ms": self.started.elapsed().as_secs_f64() * 1000.,
                        "graphics_driver": graphics_driver,
                    })
                );
            }
        }
    }
}

struct Root(Link);
impl App for Root {
    fn render(&self) -> impl IntoElement {
        let began = Instant::now();
        let version = use_state(|| 0_u64);
        let reorder = use_state(|| None::<reorder::Drag>);
        use_hook(|| self.0.0.reorder.set(Some(reorder)));
        let search_id = use_a11y();
        use_hook(|| self.0.0.invalidate.set(Some(version)));
        use_hook(|| self.0.0.search_focus.set(Some(search_id)));
        let lifetime = self.0.clone();
        use_drop(move || lifetime.retire_view());
        let revision = *version.read();
        let link = self.0.clone();
        let app = link.0.app.borrow();
        let theme = Palette::of(&app.config);
        let mut native_theme = use_init_theme(|| theme.native(app.config.dark));
        let palette_changed = {
            let current = native_theme.peek();
            current.color(ColorRole::Background) != theme.background
                || current.color(ColorRole::Primary) != theme.accent
        };
        if palette_changed {
            native_theme.set(theme.native(app.config.dark));
        }
        let scale = link.0.scale_draft.get().unwrap_or(app.config.scale);
        let window = Platform::get().current_window();
        if (*window.custom_scale_factor.peek() - f64::from(scale)).abs() > f64::EPSILON {
            window.set_custom_scale_factor(f64::from(scale));
        }
        // Text follows the interface scale unless it has its own; the toolkit's text factor is
        // relative to the scale factor, so a separate text size is divided by the interface scale.
        use_side_effect_with_deps(&link.relative_text_scale(&app.config, scale), |factor| {
            Platform::get().current_window().set_text_scale(*factor);
        });
        let saved_text = if app.config.scale_text_separately {
            app.config.text_scale
        } else {
            app.config.scale
        };
        use_side_effect_with_deps(&(app.config.scale, saved_text), |(scale, text)| {
            // Larger text needs a larger smallest window, so the larger of the two decides.
            let size = window_frame::minimum_size(f64::from(scale.max(*text)));
            Platform::get().with_window(Platform::window_id(), move |window| {
                window.set_min_surface_size(Some(size.into()));
            });
        });
        // Reduce motion also makes the toolkit's own animations (switches, buttons) finish at once.
        // Only a clock this switch disabled is enabled again, so a clock disabled by someone else
        // (the headless test runner) stays as it was.
        let disabled_here = use_hook(|| Rc::new(Cell::new(false)));
        use_side_effect_with_deps(&app.config.reduce_motion, move |reduced| {
            let clock = AnimationClock::get();
            if *reduced {
                if clock.speed() < AnimationClock::DISABLED_SPEED {
                    clock.disable();
                    disabled_here.set(true);
                }
            } else if disabled_here.replace(false) {
                clock.enable();
            }
        });
        let result = shell::render(&link, &app, theme, revision);
        drop(app);
        let mut app = link.0.app.borrow_mut();
        if app.first_ui_ms.is_none() {
            app.first_ui_ms = Some(app.started.elapsed().as_secs_f64() * 1000.);
        }
        app.ui_builds += 1;
        if app.frame_times.len() == 240 {
            app.frame_times.pop_front();
        }
        app.frame_times
            .push_back(began.elapsed().as_secs_f64() * 1000.);
        result
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Palette {
    background: Color,
    panel: Color,
    text: Color,
    muted: Color,
    fill: Color,
    accent: Color,
    /// The background of a selected row: the accent laid over the page, visible on black.
    selected: Color,
    /// The background of a hovered row, one step subtler than a selection.
    hover: Color,
}
impl Palette {
    fn of(config: &Config) -> Self {
        Self::with(config.dark, config.accent)
    }

    /// The colours of the dark or the light look around the person's accent.
    fn with(dark: bool, [r, g, b]: [u8; 3]) -> Self {
        let accent = Color::from_rgb(r, g, b);
        if dark {
            Self {
                background: Color::BLACK,
                panel: Color::BLACK,
                fill: Color::BLACK,
                text: Color::WHITE,
                muted: Color::WHITE.with_a(166),
                accent,
                selected: accent.with_a(58),
                hover: Color::WHITE.with_a(14),
            }
        } else {
            Self {
                background: Color::from_rgb(242, 248, 255),
                panel: Color::WHITE,
                text: Color::from_rgb(30, 38, 45),
                muted: Color::from_rgb(81, 92, 106),
                fill: Color::from_rgb(219, 232, 242),
                accent,
                selected: accent.with_a(64),
                hover: Color::from_rgb(81, 92, 106).with_a(20),
            }
        }
    }

    fn navigation_ink(self, selected: bool) -> Color {
        if selected {
            return self.accent;
        }
        // Use the muted theme tone as opaque ink, not a translucent coat over the SVG fills.
        let alpha = u16::from(self.muted.a());
        let channel = |ink, background| {
            ((u16::from(ink) * alpha + u16::from(background) * (255 - alpha) + 127) / 255) as u8
        };
        Color::from_rgb(
            channel(self.muted.r(), self.background.r()),
            channel(self.muted.g(), self.background.g()),
            channel(self.muted.b(), self.background.b()),
        )
    }

    fn native(self, dark: bool) -> Theme {
        let mut theme = if dark { dark_theme() } else { light_theme() };
        let mut roles = vec![
            (ColorRole::Primary, self.accent),
            (ColorRole::Secondary, self.fill),
            (ColorRole::Tertiary, self.panel),
            (ColorRole::Background, self.background),
            (ColorRole::SurfacePrimary, self.panel),
            (ColorRole::SurfaceSecondary, self.background),
            (ColorRole::SurfaceTertiary, self.fill),
            (ColorRole::SurfaceInverse, self.muted),
            (ColorRole::SurfaceInverseSecondary, self.text),
            (ColorRole::SurfaceInverseTertiary, self.accent),
            (
                ColorRole::Border,
                self.muted.with_a(if dark { 78 } else { 106 }),
            ),
            (ColorRole::BorderDisabled, self.muted.with_a(38)),
            (ColorRole::Active, self.fill),
            (ColorRole::Disabled, self.panel),
            (ColorRole::Focus, self.accent),
            (ColorRole::TextPlaceholder, self.muted),
            (ColorRole::TextPrimary, self.text),
            (ColorRole::TextSecondary, self.muted),
            (ColorRole::BorderFocus, self.accent),
            (ColorRole::TextHighlight, self.accent),
        ];
        if dark {
            roles.push((ColorRole::Overlay, Color::BLACK.with_a(180)));
            use freya_components::{
                scrollviews::ScrollBarThemePreference, theming::macros::Preference,
            };
            if let Some(mut scrollbar) = theme
                .get_theme::<ScrollBarThemePreference>("scrollbar")
                .cloned()
            {
                scrollbar.background = Preference::Specific(Color::BLACK);
                theme.set_theme("scrollbar", scrollbar);
            }
        }
        for (role, color) in roles {
            theme.set_var(role.key(), color);
        }
        theme
    }
}

fn popover(
    name: &'static str,
    position: [f32; 2],
    width: f32,
    height: f32,
    content: Element,
    close: impl Fn() + 'static,
) -> Element {
    placed_popover(name, position, width, height, content, close, false)
}

/// A menu over the control it opens from: `position` is its left edge and the edge it hangs from (the top of a
/// bar at the window's bottom). Its height is that of its content, so it touches that edge whatever it holds.
fn popover_above(
    name: &'static str,
    position: [f32; 2],
    width: f32,
    height: f32,
    content: Element,
    close: impl Fn() + 'static,
) -> Element {
    placed_popover(name, position, width, height, content, close, true)
}

/// [`popover`], or [`popover_above`] for a menu that hangs over the control it opens from.
fn hung_popover(
    above: bool,
    name: &'static str,
    position: [f32; 2],
    width: f32,
    height: f32,
    content: Element,
    close: impl Fn() + 'static,
) -> Element {
    if above {
        popover_above(name, position, width, height, content, close)
    } else {
        popover(name, position, width, height, content, close)
    }
}

fn placed_popover(
    name: &'static str,
    position: [f32; 2],
    width: f32,
    height: f32,
    content: Element,
    close: impl Fn() + 'static,
    above: bool,
) -> Element {
    let size = *Platform::get().current_window().root_size.read();
    let width = width.min((size.width - 16.).max(240.));
    let height = height.min((size.height - 16.).max(120.));
    // Inside the content area: the outermost pixels are the window's resize border.
    let left = position[0].clamp(8., (size.width - width - 8.).max(8.));
    let pane = if above {
        let high = (size.height - 8.).max(8.);
        let bottom = position[1].clamp((8. + height.min(120.)).min(high), high);
        ui::MenuPane::new([left, bottom - height], width, height, content).hanging_from(bottom)
    } else {
        let top = position[1].clamp(8., (size.height - height - 8.).max(8.));
        ui::MenuPane::new([left, top], width, height, content)
    };
    rect()
        .key(name)
        // An absolute level: Settings is an overlay nested in the page and would otherwise cover menus opened over it,
        // such as the notification centre.
        .layer(Layer::OverlayLevel(3))
        .position(Position::new_global())
        .child(
            rect()
                .position(Position::new_global().top(0.).left(0.))
                .width(Size::window_percent(100.))
                .height(Size::window_percent(100.))
                .background(Color::BLACK.with_a(1))
                .on_press(move |event: Event<PressEventData>| {
                    event.stop_propagation();
                    close();
                }),
        )
        .child(pane.animate_opening())
        .into_element()
}

fn button(
    title: impl Into<String>,
    theme: Palette,
    selected: bool,
    enabled: bool,
    action: impl Fn() + 'static,
) -> Element {
    sized_button(title, theme, selected, enabled, 13., action)
}

/// [`button`] with its title at `font_size`, for pages with a size of their own.
fn sized_button(
    title: impl Into<String>,
    theme: Palette,
    selected: bool,
    enabled: bool,
    font_size: f32,
    action: impl Fn() + 'static,
) -> Element {
    let title = title.into();
    control(theme, selected, enabled)
        .on_press(move |_| action())
        // A title is one line at its own width: labels are otherwise held to their box, and a
        // narrow cell or tab broke "Copy" into "Cop" / "y".
        .child(
            label()
                .text(title)
                .font_size(font_size)
                .max_lines(1)
                .max_width(Size::Inner)
                .color(if enabled { theme.text } else { theme.muted }),
        )
        .into()
}

fn control(theme: Palette, selected: bool, enabled: bool) -> Button {
    Button::new()
        .flat()
        .compact()
        .background(if selected {
            theme.fill
        } else {
            Color::TRANSPARENT
        })
        .hover_background(theme.fill)
        .focus_border_fill(theme.accent)
        .border_fill(if selected {
            theme.accent.with_a(150)
        } else {
            Color::TRANSPARENT
        })
        .corner_radius(6.)
        .enabled(enabled)
        .cursor(CursorIcon::Pointer)
}

fn use_model_editor(text: &str) -> UseEditable {
    let mut editor = use_editable(|| text.to_owned(), EditableConfig::new);
    // Preserve live selection and undo while typing; reset only on an external path/search change.
    if editor.editor().peek().committed_text() != text {
        let mut current = editor.editor_mut().write();
        current.clear_preedit();
        current.set(text);
        *current.selection_mut() = TextSelection::new_cursor(text.encode_utf16().count());
        current.editor_history_mut().clear();
    }
    editor
}

fn plain_table(theme: Palette) -> Table {
    Table::new()
        .width(Size::fill())
        .background(theme.background)
        .row_background(Color::TRANSPARENT)
        .hover_row_background(theme.fill)
        .divider_fill(theme.muted.with_a(42))
        .cell_padding(Gaps::new(3., 8., 3., 8.))
        .corner_radius(0.)
}
