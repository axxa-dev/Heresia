//! Native window chrome, view routing and overlays.
use super::{
    Action, Cx, Window,
    glyph::{self, Glyph},
    paint::{Palette, Rgb, Text, ink},
    performance_view,
    ui::{self, TipSide},
    window_frame,
    workspace_menu::{self, Target},
};
use crate::app::{layout::Id, plugin_view};
use crate::config::{BarPosition, ToolbarPosition, WindowButtons, Workspace};
use crate::locale::{t, tr};
use languages::title;
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    time::{Duration, Instant},
};
use xen::{Description, Event, Rect, Role};

/// The bar's height and the room it keeps around its controls.
pub(super) const HEADER_HEIGHT: f32 = 54.;
/// Between the window batch and the notification button floating under it.
const BATCH_CLEARANCE: f32 = 6.;
const STATUS_HEIGHT: f32 = 26.;
/// The bar with only extension items, where the built-in status is hidden.
const STATUS_ITEMS_HEIGHT: f32 = 32.;
const TAB_TEXT_SIZE: f32 = 14.;
const TAB_ICON_GAP: f32 = 8.;
const TAB_SIDE_PADDING: f32 = 8.;
const TAB_RESIZE_WIDTH: f32 = 8.;
const TAB_STRIP_HEIGHT: f32 = 39.;
const TAB_HEIGHT: f32 = 33.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// A tab of the navigation, by the identity of the view it opens.
    Tab(u64),
    /// The handle at the end of a built-in tab that resizes it.
    ResizeTab(Workspace),
    /// The actions menu of the page shown.
    PageActions,
    /// The button that opens or closes the hardware selector.
    Devices,
    /// The button that makes the screen a target: the window that is pressed is shown by its process.
    Identify,
}

/// The identity of a value that stays the same across frames, for a target whose data is not `Copy`.
pub(super) fn identity(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

/// What the chrome keeps between frames: which tab was selected and when, for the motion of the change.
#[derive(Default)]
pub(super) struct State {
    selected: Option<(u64, Instant)>,
    previous: Option<(u64, Instant)>,
    /// Where the page's actions button was last composed: its menu hangs from it.
    pub(super) actions_button: Option<Rect>,
    /// The widths the built-in tabs were last painted at, which a resize starts from.
    tab_widths: Vec<(Workspace, f32)>,
}

impl State {
    pub(super) fn tab_width(&self, workspace: Workspace) -> Option<f32> {
        self.tab_widths
            .iter()
            .find(|(tab, _)| *tab == workspace)
            .map(|(_, width)| *width)
    }

    /// How far the tab `id` is selected (0 to 1) after a change that takes `duration`.
    fn amount(&self, id: u64, now: Instant, duration: Duration, instant: bool) -> (f32, bool) {
        let progress = |at: Instant| {
            if instant {
                1.
            } else {
                (now.saturating_duration_since(at).as_secs_f32() / duration.as_secs_f32()).min(1.)
            }
        };
        let ease = |t: f32| 1. - (1. - t).powi(3);
        match (self.selected, self.previous) {
            (Some((selected, at)), _) if selected == id => {
                let t = progress(at);
                (ease(t), t < 1.)
            }
            (_, Some((previous, at))) if previous == id => {
                let t = progress(at);
                (1. - ease(t), t < 1.)
            }
            _ => (0., false),
        }
    }

    fn select(&mut self, id: u64, now: Instant) {
        match self.selected {
            Some((current, _)) if current == id => {}
            Some(current) => {
                self.previous = Some((current.0, now));
                self.selected = Some((id, now));
            }
            // The tab shown when the window opens is already in place.
            None => self.selected = Some((id, now - Duration::from_secs(1))),
        }
    }
}

/// One tab of the navigation as the header shows it.
pub(super) struct Tab {
    pub(super) id: Id<Workspace>,
    pub(super) title: String,
    pub(super) view: String,
}

impl Tab {
    pub(super) fn core(&self) -> Option<Workspace> {
        match self.id {
            Id::Core(key) => Some(key),
            Id::Plugin(_) => None,
        }
    }
}

pub(super) fn visible_tabs(app: &crate::app::Workbench) -> Vec<Tab> {
    use crate::app::layout;
    let mut extensions: std::collections::BTreeMap<_, _> =
        if app.config.hidden_tabs.contains(&Workspace::PluginView) {
            Default::default()
        } else {
            app.plugin_workspaces().into_iter().collect()
        };
    let core: Vec<_> = visible_core_tabs(app).collect();
    layout::order(
        &app.config.tab_order,
        &app.config.plugin_tab_slots,
        None,
        extensions.keys().cloned(),
    )
    .into_iter()
    .filter_map(|id| {
        let (title, view) = match &id {
            Id::Core(key) => {
                let (_, title, view) = core.iter().find(|(ws, _, _)| ws == key)?;
                (title.to_string(), view.to_string())
            }
            Id::Plugin(reference) => (extensions.remove(reference)?, reference.clone()),
        };
        Some(Tab { id, title, view })
    })
    .collect()
}

fn visible_core_tabs(
    app: &crate::app::Workbench,
) -> impl Iterator<Item = (Workspace, &'static str, &'static str)> {
    let tabs = [
        (Workspace::Processes, title!("Apps"), "apps"),
        (Workspace::Resources, title!("Performance"), "performance"),
        (Workspace::Services, title!("Services"), "services"),
        (Workspace::Containers, title!("Containers"), "containers"),
    ];
    // Android has no containers to show.
    let shown = if cfg!(target_os = "android") {
        3
    } else {
        tabs.len()
    };
    tabs.into_iter()
        .take(shown)
        .filter(|(workspace, _, view)| {
            !app.config.hidden_tabs.contains(workspace)
                && app
                    .extension_view()
                    .override_of(&t!("core/view/{view}", view = view))
                    .is_none_or(|(_, with)| with.is_some())
        })
        .map(|(workspace, message, view)| (workspace, tr(message), view))
}

pub(super) fn tab_width(cx: &Cx, workspace: Workspace, title: &str) -> f32 {
    cx.app
        .config
        .tab_widths
        .get(&workspace)
        .copied()
        .map_or_else(|| natural_tab_width(cx, title, true), f32::from)
}

pub(super) fn natural_tab_width(cx: &Cx, title: &str, resizable: bool) -> f32 {
    let text =
        cx.f.width(title, TAB_TEXT_SIZE, super::paint::Weight::Normal)
            .ceil();
    (text
        + glyph::TAB_SIZE
        + TAB_ICON_GAP
        + 2. * TAB_SIDE_PADDING
        + if resizable { TAB_RESIZE_WIDTH } else { 0. })
    .clamp(70., 240.)
}

/// Whether the notification button floats in the page's own corner, not over the Apps table.
fn floats_in_page(app: &crate::app::Workbench) -> bool {
    !(super::processes::lifecycle_visible(app)
        && app.config.last_workspace == Workspace::Processes
        && app.extension_view().override_of("core/view/apps").is_none())
}

/// Whether nothing modal covers the page, so the header's places can be used.
pub(super) fn can_navigate(cx: &Cx) -> bool {
    !super::confirmation::showing(cx.app)
        && cx.app.plugin_permissions.review.is_none()
        && cx.app.launch_process.is_none()
}

pub(super) fn paint(cx: &mut Cx, view_rect: Rect) {
    let view = plugin_view::view_name(
        cx.app.config.last_workspace,
        cx.app.config.plugin_view.as_deref(),
    );
    let theme = cx.t;
    cx.s.quad(view_rect, 0., ink(theme.background));
    let header_edge = cx.app.config.header_position;
    let status_edge = cx.app.config.status_position;
    let segments = status_segments(cx.app, theme, &view);
    let status_height = status_bar_height(cx.app, &segments);
    let graph_edge = cx.app.config.toolbar_position;
    let graph_height = performance_view::graph_bar_height(cx.app, cx.ui);
    let mut body = view_rect;
    let top = |body: &mut Rect, height: f32| {
        let rect = Rect::new(body.x, body.y, body.w, height);
        body.y += height;
        body.h -= height;
        rect
    };
    let bottom = |body: &mut Rect, height: f32| {
        body.h -= height;
        Rect::new(body.x, body.y + body.h, body.w, height)
    };
    // Down from the top: the header, the graphs, the demo's banner and the status bar; up from the bottom the
    // status bar, the graphs and the header.
    let mut header = None;
    let mut graphs = None;
    let mut status = None;
    if header_edge == ToolbarPosition::Top {
        header = Some(top(&mut body, HEADER_HEIGHT));
    }
    if let Some(height) = graph_height.filter(|_| graph_edge == ToolbarPosition::Top) {
        graphs = Some(top(&mut body, height));
    }
    let demo_banner = cx.app.demo.then(|| top(&mut body, 30.));
    if let Some(height) = status_height.filter(|_| status_edge == BarPosition::Top) {
        status = Some(top(&mut body, height));
    }
    if let Some(height) = status_height.filter(|_| status_edge != BarPosition::Top) {
        status = Some(bottom(&mut body, height));
    }
    if let Some(height) = graph_height.filter(|_| graph_edge == ToolbarPosition::Bottom) {
        graphs = Some(bottom(&mut body, height));
    }
    let header = header.unwrap_or_else(|| bottom(&mut body, HEADER_HEIGHT));
    // The notification button floats in the corner of the page; Apps moves it over its table while the docked
    // panel shows the lifecycle actions there.
    cx.ui.notices.area = Some(body);
    super::pages::paint(cx, body, &view);
    if super::search::floats(cx.app) {
        let enabled = can_navigate(cx);
        super::search::float(cx, body, enabled);
    }
    // Settings covers the page between the bars, as a dialog of the page: the bars, painted after it, stay usable.
    super::settings_view::paint(cx, body);
    paint_header(cx, header, &view);
    if let Some(graphs) = graphs {
        performance_view::graph_bar(cx, graphs);
    }
    performance_view::header_takes_graphs(cx, header);
    if let Some(banner) = demo_banner {
        ui::surface(cx, banner);
        Text::new(t!("Demo · read-only example data"), 14., theme.accent).paint(
            cx.s,
            cx.f,
            banner.inset(10., 0.),
        );
    }
    if let Some(status) = status {
        paint_status(cx, status, segments);
    }
    if !cx.ui.maximized {
        window_frame::resize_grip(cx, view_rect);
        cx.s.window_resize(window_frame::RESIZE_BORDER);
    }
    if cx.app.config.window_buttons == WindowButtons::OnApproach {
        let enabled = can_navigate(cx);
        let selected = cx.app.settings_open;
        // The batch opens over the corner the notification button floats in.
        let padding = if view_rect.w < 820. { 6. } else { 8. };
        let inset = if floats_in_page(cx.app)
            && super::notice_view::floating_visible(cx.app, view_rect.w)
        {
            super::notice_view::FLOATING_MARGIN
                + super::notice_view::FLOATING_BUTTON
                + BATCH_CLEARANCE
                - padding
        } else {
            0.
        };
        window_frame::batch(cx, enabled, selected, inset);
        window_frame::approach_zone(cx);
    }
}

fn paint_header(cx: &mut Cx, header: Rect, view: &str) {
    let theme = cx.t;
    let enabled = can_navigate(cx);
    let width = header.w;
    let compact = width < 820.;
    let padding = if compact { 6. } else { 8. };
    let gap = if compact { 4. } else { 8. };
    let icon = ui::ICON_BUTTON_SIZE;
    let actions_gap = 3.;
    let approach = cx.app.config.window_buttons == WindowButtons::OnApproach;
    let bottom = cx.app.config.header_position == ToolbarPosition::Bottom;
    cx.s.quad(header, 0., ink(theme.panel));
    let edge = theme.muted_at(45, theme.panel);
    let line_y = if bottom {
        header.y
    } else {
        header.y + header.h - 1.
    };
    ui::hairline(cx, Rect::new(header.x, line_y, header.w, 1.), edge);
    // The free space of the bar moves the window; the controls painted over it keep their presses.
    cx.s.window_drag(header);
    let row = header.inset(padding, 4.);
    let menu_target = page_actions(cx);
    let has_search = cx.app.search_scope().is_some() && !super::search::floats(cx.app);
    // Beside the list of processes, whose rows it finds by their window.
    let identifies =
        matches!(menu_target, Some((_, Target::AppActions))) && !cx.app.demo && width >= 560.;
    let right_icons = usize::from(menu_target.is_some())
        + usize::from(identifies)
        + usize::from(has_search)
        + usize::from(approach);
    let batch_width = if approach {
        0.
    } else {
        window_frame::CONTROLS_WIDTH
    };
    let right_gaps = if approach {
        right_icons.saturating_sub(1)
    } else {
        right_icons
    };
    let actions_width = right_icons as f32 * icon + batch_width + right_gaps as f32 * actions_gap;
    let leading_gap = 5.;
    let devices = performance_view::devices_available(cx.app);
    let merge_graphs = performance_view::graph_bar_height(cx.app, cx.ui).is_none();
    let left_icons = usize::from(devices) + usize::from(merge_graphs);
    let leading_min = left_icons as f32 * icon + left_icons.saturating_sub(1) as f32 * leading_gap;
    let row_width = width - 2. * padding - 3. * gap;
    // Navigation and its controls claim space before any informational tiles do.
    let nav_limit = (row_width - actions_width - leading_min).max(0.);
    let entries = visible_tabs(cx.app);
    let count = entries.len();
    let tab_gap = f32::from(cx.app.config.tab_gap);
    let gaps = count.saturating_sub(1) as f32 * tab_gap;
    let per_tab = ((nav_limit - gaps) / count.max(1) as f32).max(45.);
    let widths: Vec<f32> = entries
        .iter()
        .map(|entry| {
            let mut width = match entry.core() {
                Some(workspace) => tab_width(cx, workspace, &entry.title),
                None => natural_tab_width(cx, &entry.title, false),
            };
            if compact
                && entry
                    .core()
                    .is_none_or(|key| !cx.app.config.tab_widths.contains_key(&key))
            {
                width = width.min(per_tab);
            }
            width
        })
        .collect();
    let nav_width = (widths.iter().sum::<f32>() + gaps).min(nav_limit);
    let free = nav_limit - nav_width;
    let tiles_width = if merge_graphs {
        performance_view::inline_graphs_width(cx.app, cx.ui, free - leading_gap - icon / 2.)
    } else {
        0.
    };
    // The navigation is centred in the bar while the bar has room for it beside the controls before it.
    let leading_width =
        (leading_min + tiles_width + if tiles_width > 0. { leading_gap } else { 0. })
            .max((width - nav_width) / 2. - padding - gap)
            .min(leading_min + free);
    let nav_x = row.x + leading_width + gap;
    let strip = Rect::new(
        nav_x,
        row.y + (row.h - TAB_STRIP_HEIGHT) / 2.,
        nav_width,
        TAB_STRIP_HEIGHT,
    );
    let now = cx.s.now();
    let instant = cx.app.config.reduce_motion;
    let tab_y = strip.y + (strip.h - TAB_HEIGHT) / 2.;
    // A tab is dragged along the strip to move it; the free bar after the last one takes a drop, the actions do not.
    let order = super::reorder::register(
        cx,
        super::reorder::Layout {
            strip: super::reorder::Strip::Tabs,
            items: entries
                .iter()
                .zip(&widths)
                .map(|(entry, width)| super::reorder::Item {
                    id: super::reorder::KeyId::Tab(entry.id.clone()),
                    action: Action::Shell(Act::Tab(identity(&entry.view))),
                    title: entry.title.clone(),
                    width: *width,
                })
                .collect(),
            left: strip.x,
            top: tab_y,
            height: TAB_HEIGHT,
            gap: tab_gap,
            viewport: (strip.x, strip.w),
            end: Some(row.x + row.w - actions_width),
        },
    );
    let placeholder = super::reorder::placeholder(cx, super::reorder::Strip::Tabs);
    cx.ui.shell.tab_widths = entries
        .iter()
        .zip(&widths)
        .filter_map(|(entry, width)| entry.core().map(|workspace| (workspace, *width)))
        .collect();
    cx.s.clip(strip, |s| {
        let mut inner = Cx {
            s,
            app: cx.app,
            ui: cx.ui,
            t: cx.t,
            f: cx.f,
            kit: cx.kit,
        };
        let mut x = strip.x;
        for index in order {
            let (entry, width) = (&entries[index], widths[index]);
            let selected = entry.view == view;
            let id = identity(&entry.view);
            if selected {
                inner.ui.shell.select(id, now);
            }
            let rect = Rect::new(x, tab_y, width, TAB_HEIGHT);
            x += width + tab_gap;
            if placeholder == Some(index) {
                super::reorder::paint_placeholder(&mut inner, rect, &entry.title);
                continue;
            }
            paint_tab(&mut inner, entry, id, rect, selected, enabled, instant);
            if enabled && let Some(workspace) = entry.core() {
                let handle = Rect::new(
                    rect.x + rect.w - TAB_RESIZE_WIDTH,
                    rect.y,
                    TAB_RESIZE_WIDTH,
                    rect.h,
                );
                ui::splitter(
                    &mut inner,
                    handle,
                    Action::Shell(Act::ResizeTab(workspace)),
                    &t!("Resize {title} tab", title = entry.title),
                    theme.muted,
                );
            }
        }
    });
    let actions = Rect::new(row.x + row.w - actions_width, row.y, actions_width, row.h);
    let tip_side = if bottom {
        TipSide::Above
    } else {
        TipSide::Below
    };
    let mut x = row.x;
    let slot = |x: f32| Rect::new(x, row.y + (row.h - icon) / 2., icon, icon);
    if devices {
        let left = cx
            .app
            .side_panel_at(view, heresia_api::layout::Attachment::Left);
        let open = performance_view::sidebar_open(cx.app, left.as_deref());
        let name = if open {
            t!("Hide hardware selector")
        } else {
            t!("Show hardware selector")
        };
        let id = Action::Shell(Act::Devices);
        ui::icon_button(
            cx,
            id,
            slot(x),
            Glyph::Sidebar,
            name,
            open,
            enabled,
            tip_side,
            theme.panel,
        );
        x += icon + leading_gap;
    }
    if merge_graphs {
        performance_view::quick_graph_options(
            cx,
            slot(x),
            cx.app.config.header_position,
            workspace_menu::HEADER_HALF,
        );
        x += icon + leading_gap;
        if tiles_width > 0. {
            performance_view::inline_graphs(cx, Rect::new(x, row.y, tiles_width, row.h));
        }
    }
    let mut x = actions.x;
    let slot = |x: f32| Rect::new(x, actions.y + (actions.h - icon) / 2., icon, icon);
    if let Some((name, _)) = menu_target {
        ui::icon_button(
            cx,
            Action::Shell(Act::PageActions),
            slot(x),
            Glyph::More,
            name,
            false,
            true,
            tip_side,
            theme.panel,
        );
        cx.ui.shell.actions_button = Some(slot(x));
        x += icon + actions_gap;
    }
    if identifies {
        let waits = cx.app.window_target.picking.is_some();
        let name = if waits {
            t!("Stop identifying")
        } else {
            t!("Identify a window")
        };
        ui::icon_button(
            cx,
            Action::Shell(Act::Identify),
            slot(x),
            Glyph::Target,
            name,
            waits,
            true,
            tip_side,
            theme.panel,
        );
        x += icon + actions_gap;
    }
    if has_search {
        super::search::dock(cx, slot(x), enabled);
    }
    if approach {
        let trigger = Rect::new(
            actions.x + actions.w - icon,
            actions.y + (actions.h - icon) / 2.,
            icon,
            icon,
        );
        window_frame::trigger(cx, trigger, theme.panel);
    } else {
        let controls = Rect::new(
            actions.x + actions.w - window_frame::CONTROLS_WIDTH,
            actions.y,
            window_frame::CONTROLS_WIDTH,
            actions.h,
        );
        let selected = cx.app.settings_open;
        window_frame::controls(cx, controls, enabled, selected);
    }
}

fn paint_tab(
    cx: &mut Cx,
    tab: &Tab,
    id: u64,
    rect: Rect,
    selected: bool,
    enabled: bool,
    instant: bool,
) {
    let theme = cx.t;
    let target = Action::Shell(Act::Tab(id));
    let now = cx.s.now();
    let (tint, tint_moving) = cx
        .ui
        .shell
        .amount(id, now, Duration::from_millis(240), instant);
    let (rise, rise_moving) =
        cx.ui
            .shell
            .amount(id, now, Duration::from_millis(200), instant || !selected);
    let (mark, mark_moving) = cx
        .ui
        .shell
        .amount(id, now, Duration::from_millis(140), instant);
    if tint_moving || rise_moving || mark_moving {
        cx.s.request_frame_in(Duration::from_millis(16));
    }
    let step = cx.ui.signs.step(cx.s, target, !enabled || instant);
    let hovered = enabled && cx.s.feedback.hovered == Some(target);
    let focused = cx.s.feedback.focused == Some(target);
    let name = tab.title.as_str();
    cx.s.describe(
        Description::new(Role::Tab, rect)
            .target(target)
            .value(xen::Value::Selected(selected))
            .name(name),
        |s| {
            let button = rect.inset(0., 0.);
            if selected || hovered {
                s.quad(button, 6., ink(theme.fill));
            }
            if focused {
                s.quad(button, 6., ink(theme.accent));
                s.quad(
                    button.inset(1., 1.),
                    5.,
                    ink(if selected || hovered {
                        theme.fill
                    } else {
                        theme.panel
                    }),
                );
            }
            let inner = Rect::new(rect.x + 4., rect.y + (rect.h - 28.) / 2., rect.w - 8., 28.);
            if tint > 0. {
                let ground = if selected || hovered {
                    theme.fill
                } else {
                    theme.panel
                };
                s.quad(
                    inner,
                    6.,
                    ink(theme.accent_at((tint * 40.).round() as u8, ground)),
                );
            }
            // The picture and the title, centred together; the mark under them.
            let show_glyph = rect.w >= 70.;
            let text_color = if enabled { theme.text } else { theme.muted };
            let label = Text::new(name, TAB_TEXT_SIZE, text_color);
            let glyph_w = if show_glyph {
                glyph::TAB_SIZE + TAB_ICON_GAP
            } else {
                0.
            };
            let room = (inner.w - glyph_w).max(0.);
            let text_w = label.width(cx.f).min(room);
            let content = glyph_w + text_w;
            let start = inner.x + (inner.w - content).max(0.) / 2.;
            let line = Rect::new(inner.x, inner.y, inner.w, 25.);
            if show_glyph {
                let picture = Rect::new(
                    start,
                    line.y + (25. - glyph::TAB_SIZE) / 2.,
                    glyph::TAB_SIZE,
                    glyph::TAB_SIZE,
                );
                let opacity = 0.65 + 0.35 * if selected { rise } else { 1. };
                s.opacity(opacity, |s| {
                    Glyph::workspace(tab.core().unwrap_or(Workspace::PluginView))
                        .paint_navigation(s, picture, theme, selected, step);
                });
            }
            label.paint(
                s,
                cx.f,
                Rect::new(start + glyph_w, line.y, text_w + 1., line.h),
            );
            if mark > 0. {
                let ground = if selected || hovered {
                    theme.fill
                } else {
                    theme.panel
                };
                let indicator = Rect::new(inner.x + (inner.w - 22.) / 2., line.y + 25., 22., 2.);
                s.quad(
                    indicator,
                    0.,
                    ink(super::paint::mixed(theme.accent, ground, mark)),
                );
            }
            if enabled {
                s.control_with_drag(
                    rect,
                    target,
                    xen::DragOffer::Axis(xen::ScrollAxis::Horizontal),
                );
                s.cursor(rect, xen::Cursor::Pointer);
            }
        },
    );
}

/// One entry of the status bar: a built-in field's words, or an extension's item.
enum Segment {
    Text(String, Rgb),
    Item {
        plugin: String,
        name: String,
        item: heresia_api::api::Item,
    },
}

/// What the status bar shows on `view`: the built-in fields the person keeps, each replaced where an extension
/// asked to and the person allows extension content, and the extensions' own items. Empty: no bar.
fn status_segments(app: &crate::app::Workbench, theme: Palette, view: &str) -> Vec<Segment> {
    use crate::config::StatusField;
    use heresia_api::api::Placement;
    if app.config.last_workspace == Workspace::Plugins {
        return Vec::new();
    }
    let builtin = app.config.status_position != BarPosition::Hidden;
    let host = app.extension_view();
    let visible = |field| !app.config.hidden_status_fields.contains(&field);
    let plugins = visible(StatusField::Plugins);
    let matches_view = |item: &heresia_api::api::Item| {
        item.views.is_empty() || item.views.iter().any(|name| name == view)
    };
    let fields = StatusField::ALL.map(|field| {
        let override_by = if builtin && plugins {
            field.host_id().and_then(|id| host.override_of(id))
        } else {
            None
        };
        (field, override_by)
    });
    let hidden_item = |plugin: &str, item: &heresia_api::api::Item| {
        app.config
            .hidden_status_items
            .contains(&format!("{plugin}/{}", item.id))
    };
    let item = |plugin: &str, item: &heresia_api::api::Item| Segment::Item {
        plugin: plugin.to_owned(),
        name: app.plugin_package(plugin).map_or_else(
            || plugin.to_owned(),
            |package| package.manifest.name.clone(),
        ),
        item: item.clone(),
    };
    let mut segments = Vec::new();
    for (field, override_by) in fields {
        if !visible(field) {
            continue;
        }
        if field == StatusField::Plugins {
            segments.extend(
                host.items(Placement::Status)
                    .into_iter()
                    .filter(|(plugin, entry)| {
                        let replacing = fields.iter().any(|(_, value)| {
                            value.is_some_and(|(owner, id)| {
                                owner == plugin && id.as_ref() == Some(&entry.id)
                            })
                        });
                        matches_view(entry) && !replacing && !hidden_item(plugin, entry)
                    })
                    .map(|(plugin, entry)| item(plugin, entry)),
            );
            continue;
        }
        if !builtin {
            continue;
        }
        if let Some((plugin, replacement)) = override_by {
            let Some(id) = replacement else { continue };
            if let Some(entry) = host.item(plugin, id).filter(|entry| {
                entry.placement == Placement::Status
                    && matches_view(entry)
                    && !hidden_item(plugin, entry)
            }) {
                segments.push(item(plugin, entry));
                continue;
            }
        }
        match field {
            StatusField::Summary => {
                let selected = app.selected.and_then(|key| {
                    app.snapshot
                        .processes
                        .iter()
                        .find(|process| process.key == key)
                });
                segments.push(Segment::Text(
                    t!(
                        "{rows} shown / {processes} processes",
                        rows = app.rows.len(),
                        processes = app.snapshot.processes.len()
                    ),
                    theme.muted,
                ));
                segments.push(Segment::Text(
                    selected.map_or_else(
                        || t!("No selection").into(),
                        |process| format!("{} · {}", process.name, process.key.pid),
                    ),
                    theme.muted,
                ));
            }
            StatusField::Refresh => {
                segments.push(if app.paused {
                    Segment::Text(t!("Refresh paused").into(), theme.text)
                } else {
                    Segment::Text(
                        t!(
                            "Refresh · {interval_ms} ms",
                            interval_ms = app.config.interval_ms
                        ),
                        theme.muted,
                    )
                });
            }
            StatusField::Message if !app.status.is_empty() => {
                segments.push(Segment::Text(app.status.clone(), theme.muted));
            }
            StatusField::Renderer if !app.renderer.is_empty() => {
                segments.push(Segment::Text(app.renderer.clone(), theme.muted));
            }
            _ => {}
        }
    }
    segments
}

/// The bar's height: the built-in bar's, or a little taller where it carries only extension items.
fn status_bar_height(app: &crate::app::Workbench, segments: &[Segment]) -> Option<f32> {
    if segments.is_empty() {
        return None;
    }
    Some(if app.config.status_position != BarPosition::Hidden {
        STATUS_HEIGHT
    } else {
        STATUS_ITEMS_HEIGHT
    })
}

fn paint_status(cx: &mut Cx, rect: Rect, segments: Vec<Segment>) {
    let theme = cx.t;
    cx.s.quad(rect, 0., ink(theme.panel));
    let edge = theme.muted_at(48, theme.panel);
    let line_y = if cx.app.config.status_position == BarPosition::Top {
        rect.y + rect.h - 1.
    } else {
        rect.y
    };
    ui::hairline(cx, Rect::new(rect.x, line_y, rect.w, 1.), edge);
    let inner = rect.inset(8., 1.);
    let mut x = inner.x;
    for segment in segments {
        if x >= inner.x + inner.w {
            break;
        }
        let room = inner.x + inner.w - x;
        match segment {
            Segment::Text(text, color) => {
                let label = Text::new(&text, 11., color);
                let width = label.width(cx.f).min(room);
                let faces = cx.f;
                cx.s.clip(Rect::new(x, inner.y, width + 1., inner.h), |s| {
                    label.paint(s, faces, Rect::new(x, inner.y, width + 1., inner.h));
                });
                x += width + 14.;
            }
            Segment::Item { plugin, name, item } => {
                let width = super::contributions::status_width(cx, &item).min(room);
                let area = Rect::new(x, inner.y, width, inner.h);
                super::contributions::status_item(cx, area, &plugin, &name, &item);
                x += width + 14.;
            }
        }
    }
}

/// Save the width a built-in tab was resized to.
fn set_tab_width(window: &mut Window, workspace: Workspace, width: f32) {
    let width = width.round().clamp(70., 240.) as u16;
    if window.app.config.tab_widths.get(&workspace) != Some(&width) {
        window.dispatch(|app, _| {
            app.config.tab_widths.insert(workspace, width);
        });
    }
}

/// The arrows on a focused tab's resize handle move its edge.
pub(super) fn resize_key(window: &mut Window, key: &xen::Keystroke) -> bool {
    let Some(Action::Shell(Act::ResizeTab(workspace))) = window.ui.focus else {
        return false;
    };
    let Some(width) = window.ui.shell.tab_width(workspace) else {
        return false;
    };
    match ui::resize_key(key, width, 1.) {
        Some(width) => {
            set_tab_width(window, workspace, width);
            true
        }
        None => false,
    }
}

/// The actions menu the page shown offers in the header, by its name and its menu.
pub(super) fn page_actions(cx: &Cx) -> Option<(&'static str, Target)> {
    page_actions_of(cx.app, can_navigate(cx))
}

fn page_actions_of(
    app: &crate::app::Workbench,
    can_navigate: bool,
) -> Option<(&'static str, Target)> {
    let can = can_navigate && !app.settings_open;
    if !can {
        return None;
    }
    match app.config.last_workspace {
        Workspace::Processes if app.extension_view().override_of("core/view/apps").is_none() => {
            Some((t!("App actions"), Target::AppActions))
        }
        Workspace::Resources
            if app
                .extension_view()
                .override_of("core/view/performance")
                .is_none() =>
        {
            Some((t!("Performance actions"), Target::PerformanceActions))
        }
        _ => None,
    }
}

pub(super) use super::keyboard::key;

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match (act, event) {
        (Act::Identify, Event::Press) => {
            let purpose = heresia_core::window_target::Purpose::Identify;
            window.dispatch(|app, ui| app.pick_window(ui, purpose));
            true
        }
        (Act::Tab(id), Event::Press) => {
            let Some(view) = visible_tabs(&window.app)
                .into_iter()
                .find(|tab| identity(&tab.view) == id)
                .map(|tab| tab.view)
            else {
                return false;
            };
            window.dispatch(|app, fx| app.open_tab(fx, &view));
            true
        }
        (Act::Tab(_), Event::Drag(drag)) => super::reorder::drag(
            window,
            super::reorder::Strip::Tabs,
            Action::Shell(act),
            drag,
        ),
        (Act::ResizeTab(workspace), Event::Drag(drag)) => {
            let Some(width) = window.ui.shell.tab_width(workspace) else {
                return false;
            };
            if let Some(width) = ui::resize_drag(window, Action::Shell(act), drag, width, 1.) {
                set_tab_width(window, workspace, width);
            }
            true
        }
        (Act::Tab(id), Event::Secondary { point }) => {
            let Some(view) = visible_tabs(&window.app)
                .into_iter()
                .find(|tab| identity(&tab.view) == id)
                .map(|tab| tab.view)
            else {
                return false;
            };
            workspace_menu::show_at(window, Target::Workspace(view), [point.0, point.1]);
            true
        }
        (Act::PageActions, Event::Press) => {
            // The menu hangs from the button's own middle, so a press on its edge opens it where a press on its
            // middle does.
            let Some(button) = window.ui.shell.actions_button else {
                return false;
            };
            let Some((_, target)) = page_actions_of(&window.app, true) else {
                return false;
            };
            let (target, position) = workspace_menu::hung_from(
                window.app.config.header_position,
                workspace_menu::HEADER_HALF,
                target,
                [button.x + button.w / 2., button.y + button.h / 2.],
                button.w / 2. - workspace_menu::ACTIONS_MENU_WIDTH,
            );
            workspace_menu::show_at(window, target, position);
            true
        }
        (Act::Devices, Event::Press) => {
            let workspace = window.app.config.last_workspace;
            let view = plugin_view::view_name(workspace, window.app.config.plugin_view.as_deref());
            let left = window
                .app
                .side_panel_at(&view, heresia_api::layout::Attachment::Left);
            let open = performance_view::sidebar_open(&window.app, left.as_deref());
            use heresia_api::layout::Attachment::{Left, Right};
            window.ui.dock_active = Some((workspace, if open { Right } else { Left }));
            window.dispatch(move |app, ui| app.set_device_sidebar(ui, !open, true));
            true
        }
        _ => false,
    }
}
