//! The window on a phone. It fills the screen and is touched: the bar at the top names the page and holds its actions,
//! the pages are chosen at the bottom under the thumb, there are no window buttons, and holding a finger on something
//! opens the menu a right click opens on a desktop.
use super::{
    Action, Cx, Window,
    glyph::Glyph,
    hero, pages,
    paint::{Text, ink, mixed},
    performance_view, search, settings_view, shell,
    ui::{self, TipSide},
    window_frame,
};
use crate::locale::{t, tr};
use crate::{
    app::{Workbench, plugin_view},
    config::{ToolbarPosition, Workspace},
};
use heresia_api::layout::Attachment;
use heresia_app::phone::Access;
use languages::title;
use std::time::{Duration, Instant};
use xen::{Description, Event, Rect, Role, ScrollAxis};

/// How long what moves by itself goes on after the last touch.
const LIVELY: Duration = Duration::from_secs(3);
const BAR: f32 = 52.;
const TABS: f32 = 60.;
/// The least width and height a finger finds.
const TOUCH: f32 = 44.;
/// The least width of a tab; what does not fit then is reached by moving the row of them.
const TAB: f32 = 72.;
const PADDING: f32 = 8.;
const LABEL: f32 = 12.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// The row of tabs, moved sideways.
    Tabs,
    /// Asks again to see the other programs of the phone.
    Rights,
    /// The whole window, for a finger that stays on something.
    Screen,
    /// The way back of Android, while something here can be left.
    Back,
    /// The circle: what it shows is chosen there.
    Circle,
}

/// A stroke that takes longer is a finger that looks for something.
const TURN: Duration = Duration::from_millis(600);

#[derive(Default)]
pub(super) struct State {
    pub(super) on: bool,
    tabs: f32,
    tabs_hidden: f32,
    /// What can be pressed, in the order it was drawn.
    targets: Vec<(Rect, Action)>,
    /// The finger that came down first, while it is.
    finger: Option<usize>,
    /// Where and when it came down.
    began: Option<((f32, f32), Instant)>,
    /// What it picked up by staying on it.
    picked: Option<Picked>,
    /// When a finger was last on the window, or the window came to the screen.
    touched: Option<Instant>,
}

/// What a finger that stayed took hold of: it is carried once the finger moves, and its menu opens where it is let go
/// without having moved.
#[derive(Clone, Copy)]
struct Picked {
    target: Action,
    from: (f32, f32),
    moved: bool,
}

/// How far a finger that holds something goes before it carries it.
const CARRIES: f32 = 8.;

/// What is carried by its own surface, which a finger that only passes over it scrolls.
fn carried(target: Action) -> bool {
    use performance_view::{Act as Page, devices, quick_graphs};
    match target {
        Action::Processes(act) => {
            use super::processes::Act;
            matches!(
                act,
                Act::Process(_)
                    | Act::State(_)
                    | Act::Sort(_)
                    | Act::Heading(_)
                    | Act::PluginHeading(_)
                    | Act::Resize(_)
            )
        }
        Action::Inventory(act) => {
            use super::inventory::Act;
            matches!(act, Act::Heading(..) | Act::Resize(..))
        }
        Action::Performance(act) => matches!(
            act,
            Page::Devices(devices::Act::Device(_) | devices::Act::Grip(_))
                | Page::QuickGraphs(quick_graphs::Act::Tile(_) | quick_graphs::Act::Taller(_))
        ),
        Action::Shell(act) => matches!(
            act,
            super::shell::Act::Tab(_) | super::shell::Act::ResizeTab(_)
        ),
        Action::Attached(_) => true,
        _ => false,
    }
}

/// Whether the drag a finger began at once is refused, so that it scrolls: things are carried after the finger stayed
/// on them, or while the devices are being edited.
pub(super) fn scrolls_instead(window: &Window, target: Action, drag: &xen::Drag) -> bool {
    let editing = window.app.edit_devices
        && matches!(
            target,
            Action::Performance(performance_view::Act::Devices(_))
        );
    window.ui.phone.on
        && drag.phase == xen::DragPhase::Start
        && window.ui.phone.picked.is_none()
        && !editing
        && carried(target)
}

fn carry(window: &mut Window, target: Action, phase: xen::DragPhase, touch: &xen::Touch) -> bool {
    let scale = window.scale();
    let point = (touch.point.0 * scale, touch.point.1 * scale);
    let mut drag = xen::Drag::new(phase, point, Rect::default());
    drag.pointer = xen::Pointer::Touch(touch.id);
    drag.time = touch.time;
    xen::Render::event(window, target, Event::Drag(drag))
}

/// A finger came down, moved or left. It is only watched here: what it holds follows it.
pub(super) fn touch(window: &mut Window, touch: &xen::Touch) -> bool {
    use xen::{DragPhase, TouchPhase};
    let now = window.now();
    let state = &mut window.ui.phone;
    if !state.on {
        return false;
    }
    state.touched = Some(now);
    if touch.phase == TouchPhase::Start {
        if state.finger.is_none() {
            state.finger = Some(touch.id);
            state.began = Some((touch.point, now));
        }
        window.follow_rhythm(now);
        return false;
    }
    if state.finger != Some(touch.id) {
        return false;
    }
    let ends = touch.phase != TouchPhase::Move;
    if ends {
        state.finger = None;
    }
    let began = if ends { state.began.take() } else { None };
    let Some(picked) = &mut state.picked else {
        if touch.phase == TouchPhase::End
            && let Some((from, since)) = began
        {
            turn(
                window,
                from,
                touch.point,
                now.saturating_duration_since(since),
            );
        }
        return false;
    };
    let away = (touch.point.0 - picked.from.0).hypot(touch.point.1 - picked.from.1);
    picked.moved |= away > CARRIES;
    let Picked {
        target,
        from,
        moved,
    } = *picked;
    match (touch.phase, moved) {
        (TouchPhase::Move, false) => return false,
        (TouchPhase::Move, true) => carry(window, target, DragPhase::Move, touch),
        (TouchPhase::End, true) => carry(window, target, DragPhase::End, touch),
        _ => carry(window, target, DragPhase::Cancel, touch),
    };
    if ends {
        window.ui.phone.picked = None;
        if !moved && touch.phase == TouchPhase::End {
            xen::Render::event(window, target, Event::Secondary { point: from });
        }
    }
    true
}

/// A quick stroke sideways goes from one half of the Apps page to the other. A finger that also goes up or down scrolls.
fn turn(window: &mut Window, from: (f32, f32), to: (f32, f32), took: Duration) {
    let scale = window.scale();
    let (x, y) = ((to.0 - from.0) * scale, (to.1 - from.1) * scale);
    let app = &window.app;
    let over = app.settings_open || matches!(back(app, &window.ui), Some(Layer::Open));
    let sheet = app.installed.selected.is_some();
    if x.abs() < 90. || y.abs() * 3. > x.abs() || took > TURN || over || sheet {
        return;
    }
    let left = x < 0.;
    let open = match app.config.last_workspace {
        Workspace::Processes if left && crate::app::installed::offered(app) => true,
        Workspace::Installed if !left => false,
        _ => return,
    };
    super::apps_heads::open(window, open);
}

impl State {
    pub(super) fn here() -> Self {
        Self {
            on: cfg!(target_os = "android"),
            ..Self::default()
        }
    }

    /// Whether what moves by itself moves now. On a phone it does while the person is at it and [`LIVELY`] longer: her
    /// heart beats with every measurement, and one that lies there open would draw for its battery alone.
    pub(super) fn lively(&mut self, now: Instant) -> bool {
        !self.on || now.saturating_duration_since(*self.touched.get_or_insert(now)) < LIVELY
    }

    /// Whether a finger is on the window now.
    pub(super) fn held(&self) -> bool {
        self.finger.is_some()
    }

    /// The window came to the screen: it moves again.
    pub(super) fn wake(&mut self) {
        self.touched = None;
    }
}

/// What stands between the person and the processes of the whole phone, and the button that does something about it.
fn rights(access: Access) -> Option<(&'static str, Option<&'static str>)> {
    match access {
        Access::Athena | Access::Shizuku => None,
        Access::Asked => Some((
            title!("Waiting for your answer about the other apps."),
            None,
        )),
        Access::NotAllowed => Some((
            title!("Only Heresia itself is shown. The other apps need your permission."),
            Some(title!("Allow")),
        )),
        Access::NoService => Some((
            title!("Only Heresia itself is shown. Start Athena or Shizuku to see the other apps."),
            Some(title!("Try again")),
        )),
    }
}

pub(super) fn paint(cx: &mut Cx, view_rect: Rect) {
    let theme = cx.t;
    let view = plugin_view::view_name(
        cx.app.config.last_workspace,
        cx.app.config.plugin_view.as_deref(),
    );
    cx.s.quad(view_rect, 0., ink(theme.background));
    let bar = Rect::new(view_rect.x, view_rect.y, view_rect.w, BAR);
    // The keyboard leaves little of the screen, and nobody changes the page while writing.
    let writing = view_rect.h < 420.;
    let still = ui::instant(cx.app);
    let share = if heads(cx, view_rect, &view) {
        cx.ui.hero.share(cx.s, still)
    } else {
        0.
    };
    let foot = at_foot(cx.app);
    let over = if foot { 0. } else { BAR };
    let head = over + (hero::HEIGHT - over) * share;
    if share > 0. {
        let title = title(cx, &view);
        let area = Rect::new(view_rect.x, view_rect.y, view_rect.w, head);
        let mut held = Some(title);
        cx.s.opacity(share, |s| {
            let mut cx = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            hero::paint(&mut cx, area, &held.take().unwrap_or_default());
        });
    }
    let tabs_height = if writing { 0. } else { TABS };
    let tabs = Rect::new(
        view_rect.x,
        view_rect.y + view_rect.h - tabs_height,
        view_rect.w,
        tabs_height,
    );
    let mut body = Rect::new(
        view_rect.x,
        view_rect.y + head,
        view_rect.w,
        (view_rect.h - head - tabs_height - (BAR - over)).max(0.),
    );
    let bar = if foot {
        Rect::new(bar.x, tabs.y - BAR, bar.w, BAR)
    } else {
        bar
    };
    if !writing
        && !cx.app.demo
        && !cx.app.settings_open
        // Android tells everybody what is installed; the band is about what runs.
        && cx.app.config.last_workspace != Workspace::Installed
        && let Some((words, button)) = rights(heresia_app::phone::access())
    {
        let height = paint_rights(cx, body, words, button);
        body.y += height;
        body.h = (body.h - height).max(0.);
    }
    cx.ui.notices.area = Some(body);
    pages::paint(cx, body, &view);
    if let Some((offset, extent, room)) = reading(cx, &view) {
        cx.ui.hero.read_on(offset, extent, room);
    }
    if search::floats(cx.app) {
        let enabled = shell::can_navigate(cx);
        search::float(cx, body, enabled);
    }
    settings_view::paint(cx, body);
    if !writing {
        paint_tabs(cx, tabs, &view);
    }
    paint_bar(cx, bar, &view, share);
}

/// Whether she stands at the head of this page: the first one, Performance, on a screen with room for both.
fn heads(cx: &Cx, view_rect: Rect, view: &str) -> bool {
    view_rect.h >= 560.
        && !settings_view::showing(cx.app)
        && match cx.app.config.last_workspace {
            Workspace::Resources => covers(cx.app, true, view),
            _ => false,
        }
}

/// How far down the list of the page is read, how tall it is, and the room it has.
fn reading(cx: &Cx, view: &str) -> Option<(f32, f32, f32)> {
    match cx.app.config.last_workspace {
        Workspace::Resources if covers(cx.app, true, view) => {
            Some(cx.ui.performance.devices.reading())
        }
        _ => None,
    }
}

fn title(cx: &Cx, view: &str) -> String {
    match cx.app.config.last_workspace {
        Workspace::Inspect => return t!("Inspect executable").into(),
        Workspace::Device => return t!("Device information").into(),
        _ => {}
    }
    shell::visible_tabs(cx.app)
        .into_iter()
        .find(|tab| tab.view == view)
        .map(|tab| tab.title)
        .unwrap_or_default()
}

fn paint_rights(cx: &mut Cx, body: Rect, words: &str, button: Option<&str>) -> f32 {
    let words = tr(words);
    let button = button.map(tr);
    let theme = cx.t;
    let button_width = button.map_or(0., |title| {
        ui::button_width(cx.f, title, 14.).max(TOUCH) + PADDING
    });
    let text = Text::new(words, 13., theme.text).wrapped();
    let width = body.w - 4. * PADDING - button_width;
    let height = (text.height(cx.f, width) + 2. * PADDING).max(TOUCH + PADDING);
    let rect = Rect::new(body.x, body.y, body.w, height);
    let ground = theme.accent_at(28, theme.panel);
    cx.s.quad(rect, 0., ink(ground));
    cx.s.describe(Description::new(Role::Group, rect).name(words), |s| {
        text.paint(
            s,
            cx.f,
            Rect::new(rect.x + 2. * PADDING, rect.y, width, rect.h),
        );
    });
    if let Some(title) = button {
        let place = Rect::new(
            rect.x + rect.w - button_width - PADDING,
            rect.y + (rect.h - TOUCH) / 2.,
            button_width,
            TOUCH,
        );
        ui::sized_button(
            cx,
            Action::Phone(Act::Rights),
            place,
            title,
            true,
            true,
            14.,
            ground,
        );
    }
    height
}

/// `head` is how much of her stands under the bar, 0 to 1: she says the title then, and the bar has no ground.
/// Whether the person put the bar at the bottom, over the row of pages.
fn at_foot(app: &Workbench) -> bool {
    app.config.header_position == ToolbarPosition::Bottom
}

fn paint_bar(cx: &mut Cx, bar: Rect, view: &str, head: f32) {
    let theme = cx.t;
    let enabled = shell::can_navigate(cx);
    // At the foot it lies on the page, and she is not behind it.
    let foot = at_foot(cx.app);
    let side = if foot { TipSide::Above } else { TipSide::Below };
    if foot || head <= 0. {
        cx.s.quad(bar, 0., ink(theme.panel));
        ui::hairline(
            cx,
            Rect::new(
                bar.x,
                if foot { bar.y } else { bar.y + bar.h - 1. },
                bar.w,
                1.,
            ),
            theme.muted_at(45, theme.panel),
        );
    }
    let slot = |x: f32| Rect::new(x, bar.y + (bar.h - TOUCH) / 2., TOUCH, TOUCH);
    let face = |slot: Rect| slot.inset(4., 4.);
    let mut left = bar.x + PADDING / 2.;
    let settings = settings_view::showing(cx.app);
    if settings {
        ui::icon_button_in(
            cx,
            Action::Phone(Act::Back),
            slot(left),
            face(slot(left)),
            Glyph::Back,
            t!("Back"),
            false,
            true,
            side,
            theme.panel,
        );
        left += TOUCH;
    } else if cx.app.config.last_workspace == Workspace::Resources {
        let panel = cx.app.side_panel_at(view, Attachment::Left);
        let open = performance_view::sidebar_open(cx.app, panel.as_deref());
        let name = if open {
            t!("Hide hardware selector")
        } else {
            t!("Show hardware selector")
        };
        ui::icon_button_in(
            cx,
            Action::Shell(shell::Act::Devices),
            slot(left),
            face(slot(left)),
            Glyph::Sidebar,
            name,
            open,
            enabled,
            side,
            theme.panel,
        );
        left += TOUCH;
    }
    let mut right = bar.x + bar.w - PADDING / 2.;
    if !settings {
        right -= TOUCH;
        ui::icon_button_in(
            cx,
            Action::Frame(window_frame::Act::Disc(window_frame::Disc::Settings)),
            slot(right),
            face(slot(right)),
            Glyph::Settings,
            t!("Settings"),
            false,
            enabled,
            side,
            theme.panel,
        );
    }
    cx.ui.shell.actions_button = None;
    if let Some((name, _)) = shell::page_actions(cx) {
        right -= TOUCH;
        ui::icon_button_in(
            cx,
            Action::Shell(shell::Act::PageActions),
            slot(right),
            face(slot(right)),
            Glyph::More,
            name,
            false,
            true,
            side,
            theme.panel,
        );
        cx.ui.shell.actions_button = Some(slot(right));
    }
    let searches = !settings && cx.app.search_scope().is_some() && !search::floats(cx.app);
    if searches {
        right -= TOUCH;
    }
    let title = if settings {
        settings_view::section_title(cx)
            .unwrap_or_else(|| t!("Settings"))
            .to_owned()
    } else {
        title(cx, view)
    };
    let place = Rect::new(
        left + PADDING,
        bar.y,
        (right - left - 2. * PADDING).max(0.),
        bar.h,
    );
    if !settings && super::apps_heads::here(cx) {
        super::apps_heads::paint(cx, place, 21.);
    } else if head < 0.5 {
        cx.s.describe(
            Description::new(Role::Text, place).name(title.as_str()),
            |s| {
                Text::new(&title, 21., theme.text)
                    .title()
                    .paint(s, cx.f, place);
            },
        );
    }
    if searches {
        // It grows over the title.
        search::dock(cx, face(slot(right)), enabled);
    }
}

fn paint_tabs(cx: &mut Cx, rect: Rect, view: &str) {
    let theme = cx.t;
    let enabled = shell::can_navigate(cx);
    cx.s.quad(rect, 0., ink(theme.panel));
    ui::hairline(
        cx,
        Rect::new(rect.x, rect.y, rect.w, 1.),
        theme.muted_at(45, theme.panel),
    );
    let tabs = shell::visible_tabs(cx.app);
    let width = (rect.w / tabs.len().max(1) as f32).max(TAB);
    let hidden = (width * tabs.len() as f32 - rect.w).max(0.);
    cx.ui.phone.tabs_hidden = hidden;
    cx.ui.phone.tabs = cx.ui.phone.tabs.clamp(0., hidden);
    let offset = cx.ui.phone.tabs;
    if hidden > 0. {
        cx.s.on_scroll_axis(rect, Action::Phone(Act::Tabs), ScrollAxis::Horizontal);
    }
    cx.s.clip(rect, |s| {
        for (index, tab) in tabs.iter().enumerate() {
            let place = Rect::new(
                rect.x + index as f32 * width - offset,
                rect.y + 1.,
                width,
                rect.h - 1.,
            );
            let target = Action::Shell(shell::Act::Tab(shell::identity(&tab.view)));
            let selected = tab.view == view && !settings_view::showing(cx.app);
            s.describe(
                Description::new(Role::Tab, place)
                    .target(target)
                    .value(xen::Value::Selected(selected))
                    .name(tab.title.as_str()),
                |s| {
                    let size = 24.;
                    let mark =
                        Rect::new(place.x + (place.w - 56.) / 2., place.y + 6., 56., size + 6.);
                    if selected || s.feedback.pressed == Some(target) {
                        s.quad(
                            mark,
                            mark.h / 2.,
                            ink(mixed(theme.accent, theme.panel, 0.24)),
                        );
                    }
                    let picture = Rect::new(
                        place.x + (place.w - size) / 2.,
                        mark.y + (mark.h - size) / 2.,
                        size,
                        size,
                    );
                    let still = cx.app.config.reduce_motion;
                    let step = cx.ui.signs.step(s, target, still);
                    Glyph::workspace(tab.core().unwrap_or(Workspace::PluginView))
                        .paint_navigation(s, picture, theme, selected, step);
                    let color = if selected { theme.text } else { theme.muted };
                    let label = Text::new(&tab.title, LABEL, color).center();
                    let label = if selected { label.semibold() } else { label };
                    label.paint(
                        s,
                        cx.f,
                        Rect::new(
                            place.x + 2.,
                            mark.y + mark.h,
                            place.w - 4.,
                            place.y + place.h - mark.y - mark.h,
                        ),
                    );
                    if enabled {
                        s.control(place, target);
                    }
                },
            );
        }
    });
}

/// After everything else of the frame: what a finger that stays somewhere can be on.
pub(super) fn end_frame(
    app: &Workbench,
    ui: &mut super::Ui,
    scene: &mut xen::Scene<Action>,
    bounds: Rect,
) {
    if !ui.phone.on {
        return;
    }
    if back(app, ui).is_some() {
        scene.on_key(xen::Key::Back, Action::Phone(Act::Back));
    }
    let state = &mut ui.phone;
    state.targets.clear();
    state.targets.extend(
        scene
            .described()
            .iter()
            .filter_map(|region| Some((region.bounds, region.target?))),
    );
    scene.on_hold(bounds, Action::Phone(Act::Screen));
}

/// What the way back leaves.
enum Layer {
    /// Whatever Escape closes on a desktop.
    Open,
    /// The graphs of one device, for the list of devices.
    Device,
    /// A page that a menu opened, for the tab whose menu it was.
    Page(Workspace),
}

/// The innermost thing that can be left; with none, going back leaves the program.
fn back(app: &Workbench, ui: &super::Ui) -> Option<Layer> {
    let searched = app
        .search_scope()
        .is_some_and(|scope| !app.search_query(&scope).is_empty());
    let over = super::pick_view::showing(app)
        || super::confirmation::showing(app)
        || app.launch_process.is_some()
        || super::menu::open(app).is_some()
        || ui.workspace_menu.is_open()
        || ui.notices.open
        || app.plugin_permissions.review.is_some()
        || ui.search.active.is_some()
        || searched
        || app.edit_devices;
    if over {
        return Some(Layer::Open);
    }
    if settings_view::showing(app) {
        return Some(Layer::Open);
    }
    match app.config.last_workspace {
        Workspace::Processes if app.selected.is_some() || app.selected_app.is_some() => {
            Some(Layer::Open)
        }
        Workspace::Services if app.service_state.selected.is_some() => Some(Layer::Open),
        Workspace::Containers if app.containers.selected.is_some() => Some(Layer::Open),
        Workspace::Resources if !covers(app, true, "performance") => Some(Layer::Device),
        Workspace::Inspect => Some(Layer::Page(Workspace::Processes)),
        Workspace::Device => Some(Layer::Page(Workspace::Resources)),
        _ => None,
    }
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match (act, event) {
        (Act::Tabs, Event::Scroll(by)) => {
            let state = &mut window.ui.phone;
            let before = state.tabs;
            state.tabs = match by {
                xen::Scroll::Lines(lines) => state.tabs + lines * TAB / 2.,
                xen::Scroll::Pixels(pixels) => state.tabs + pixels,
                xen::Scroll::Pages(pages) => state.tabs + pages * 4. * TAB,
                xen::Scroll::Home => 0.,
                xen::Scroll::End => state.tabs_hidden,
            }
            .clamp(0., state.tabs_hidden);
            before != state.tabs
        }
        (Act::Back, Event::Press) => match back(&window.app, &window.ui) {
            Some(Layer::Open) => xen::Render::key(
                window,
                &xen::Keystroke::new(xen::KeyValue::Named(xen::NamedKey::Escape)),
            ),
            Some(Layer::Device) => {
                window.dispatch(|app, ui| app.set_device_sidebar(ui, true, false));
                true
            }
            Some(Layer::Page(tab)) => {
                window.dispatch(move |app, ui| app.switch_workspace(ui, tab));
                true
            }
            None => false,
        },
        (Act::Circle, Event::Press) => {
            let at = window.ui.hero.choice;
            super::workspace_menu::show_at(
                window,
                super::workspace_menu::Target::Circle(false),
                at,
            );
            true
        }
        (Act::Rights, Event::Press) => {
            if let Some(around) = heresia_app::phone::around() {
                (around.ask_rights)();
            }
            true
        }
        (Act::Screen, Event::Hold { point }) => {
            let under = window
                .ui
                .phone
                .targets
                .iter()
                .rev()
                .find(|(bounds, _)| bounds.contains(point.0, point.1))
                .map(|(_, target)| *target);
            under.is_some_and(|target| {
                if carried(target) {
                    let state = &mut window.ui.phone;
                    let held = xen::Touch::new(
                        state.finger.unwrap_or_default(),
                        xen::TouchPhase::Start,
                        point,
                        window.ui.drag_began.unwrap_or_default(),
                    );
                    state.picked = Some(Picked {
                        target,
                        from: point,
                        moved: false,
                    });
                    if carry(window, target, xen::DragPhase::Start, &held) {
                        return true;
                    }
                    window.ui.phone.picked = None;
                }
                xen::Render::event(window, target, Event::Secondary { point })
            })
        }
        _ => false,
    }
}

/// On a phone a panel beside the page has no room: it takes the place of the page until it is closed.
pub(super) fn covers(app: &Workbench, on: bool, view: &str) -> bool {
    on && app.config.last_workspace == Workspace::Resources
        && performance_view::sidebar_open(app, app.side_panel_at(view, Attachment::Left).as_deref())
}
