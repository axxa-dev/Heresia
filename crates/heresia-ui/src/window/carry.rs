//! A graph carried by a pointer, whatever it was taken as: a tile of the graph bar, a card of the page's graph panel,
//! a card of a widget, or a whole widget by the strip at its top. Where it is let go is what it becomes, and the
//! window is made of what `heresia_api::layout` says:
//!
//! - over the graph bar, a tile of the bar;
//! - over the page, a card of the page's graph panel: in its top zone over the upper half of the page, in its bottom
//!   zone over the lower half. The page makes room for it. Nothing is ever put over what the page shows;
//! - outside the window, near a side of it, a widget: a window of its own attached to that side, at its own size, slid
//!   to where the pointer is and clear of the widgets already there;
//! - over a widget, a card of its stack;
//! - further out, a window of the desktop's own over the other windows, where one can stand.
//!
//! What is seen while it is carried is what letting go does: the graph is already in the bar, in the page's panel, in
//! the stack or in the widget against the window, in the accent's edge. It is under the pointer only while it is
//! arranged in its own row or stack, or would go back. Out of the window nothing can be drawn there: a window beside it
//! says that letting go makes a window over the others. Escape puts it back.
use super::{
    Cx, Ui, Window,
    attached::{self, Placed, Who},
    graph_widget::layout,
    inspector,
    performance_view::{self, GraphStrip, GraphZone},
    settings_view,
};
use crate::{app::Workbench, config::InspectorPlacement};
use heresia_api::layout::{ATTACHED_REACH, Area, Attached};
use heresia_core::performance::{Command, MOST_IN_WIDGET};
use std::time::{Duration, Instant};
use xen::{DragPhase, Rect};

/// How far the pointer must move before a press is a drag and not a press.
const SLOP: f32 = 5.;
/// How near an edge of the window the pointer was last seen for it to have left through that edge: as far as a quick
/// pointer travels between two reports.
const EDGE: f32 = 40.;

/// How near the window a widget carried on the desktop has to be to be attached to it, in points: near enough to say
/// that it belongs there, since such a widget stands anywhere else as well.
const SNAP: f32 = 32.;
/// How long a widget carried on the desktop can say nothing and still be carried.
const SILENCE: Duration = Duration::from_secs(1);

/// What is carried, and where it was taken from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum What {
    /// A graph of the bar or of the page's graph panel, by its place in that zone.
    Tile(GraphZone, usize),
    /// A card of a widget that holds others too, by its place in the stack.
    Card(u32, usize),
    /// A whole widget.
    Widget(u32),
    /// The attached window of an extension, by its identity: it goes along the sides of the window and nowhere else.
    Item(u64),
    /// The Properties window: along the sides of the window, and into it.
    Properties,
}

/// What letting go would do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Landing {
    /// It goes back to where it was taken from: nothing changes.
    Back,
    /// Into the bar or a zone of the page's graph panel, at this place among the graphs there.
    Zone(GraphZone, usize),
    /// Among the cards of its own stack, at this place.
    Arrange(usize),
    /// To the end of the stack of another widget.
    Join(u32),
    /// A widget of its own, attached to the window like this.
    Attach(Attached),
    /// The Properties window into this one: docked at a side of the list, or in the middle.
    Dock(InspectorPlacement),
    /// A window of the desktop's own, over the other windows.
    Float,
}

/// What a pointer took hold of: which it is, the measurements in it, and where it was painted.
pub(super) struct Taken {
    pub what: What,
    pub graphs: Vec<String>,
    pub rect: Rect,
}

/// What a pointer holds, from the press on.
pub(super) struct Held {
    pub(super) what: What,
    pub(super) graphs: Vec<String>,
    size: (f32, f32),
    /// Where in it the pointer took hold.
    grab: (f32, f32),
    start: (f32, f32),
    pointer: (f32, f32),
    /// The pointer went further than [`SLOP`]: it is carried.
    active: bool,
    /// It is carried on the desktop, not by a pointer this window holds: a widget over the other windows. When it was
    /// last heard of.
    on_desktop: Option<Instant>,
    landing: Landing,
}

impl Held {
    pub(super) fn landing(&self) -> Landing {
        self.landing
    }

    pub(super) fn pointer(&self) -> (f32, f32) {
        self.pointer
    }

    /// Whether it is a window of the desktop's own while it is carried, and so is seen under the pointer already.
    pub(super) fn on_desktop(&self) -> bool {
        self.on_desktop.is_some()
    }

    /// Where it is, under the pointer that holds it, at the size it was taken with.
    fn rect(&self) -> Rect {
        Rect::new(
            self.pointer.0 - self.grab.0,
            self.pointer.1 - self.grab.1,
            self.size.0,
            self.size.1,
        )
    }

    /// Whether the pointer is further than [`SLOP`] from where it was pressed.
    fn moved(&self, to: (f32, f32)) -> bool {
        (to.0 - self.start.0).hypot(to.1 - self.start.1) >= SLOP
    }

    /// The place in `zone` it was taken from, if it was taken from there.
    pub(super) fn lifted(&self, zone: GraphZone) -> Option<usize> {
        match self.what {
            What::Tile(from, index) if from == zone => Some(index),
            _ => None,
        }
    }

    /// The place `zone` opens for it, and the graphs that would be there.
    pub(super) fn opens(&self, zone: GraphZone) -> Option<(usize, &[String])> {
        match (self.landing, self.what) {
            (Landing::Zone(at, index), _) if at == zone => Some((index, &self.graphs)),
            // Let go here it goes back to its place, which is kept for it.
            (Landing::Back, What::Tile(from, index)) if from == zone => Some((index, &self.graphs)),
            _ => None,
        }
    }

    /// Whether it is seen under the pointer: not while it is seen where it would go, but for a tile arranged in the bar.
    pub(super) fn in_hand(&self) -> bool {
        !self.on_desktop()
            && match self.landing {
                Landing::Back | Landing::Arrange(_) | Landing::Dock(_) | Landing::Float => true,
                Landing::Zone(zone, _) => {
                    zone == GraphZone::Quick && self.lifted(GraphZone::Quick).is_some()
                }
                Landing::Join(_) | Landing::Attach(_) => false,
            }
    }

    /// Where the picture of it is while it is seen under the pointer. A card of the page's panel is as wide as the page
    /// allows, which is for its place there: in the hand it is a tile.
    fn picture(&self) -> Rect {
        if let What::Tile(GraphZone::PanelTop | GraphZone::PanelBottom, _) = self.what {
            self.tile()
        } else {
            self.rect()
        }
    }

    /// A tile of the bar under the pointer, held as far along as it was taken.
    fn tile(&self) -> Rect {
        let (width, height) = performance_view::TILE;
        let along = |at: f32, size: f32| (at / size.max(1.)).clamp(0., 1.);
        Rect::new(
            self.pointer.0 - width * along(self.grab.0, self.size.0),
            self.pointer.1 - height * along(self.grab.1, self.size.1),
            width,
            height,
        )
    }

    /// The attached window that is carried as a whole.
    fn whole(&self) -> Option<Who> {
        match self.what {
            What::Widget(id) => Some(Who::Widget(id)),
            What::Item(key) => Some(Who::Item(key)),
            What::Properties => Some(Who::Properties),
            What::Tile(..) | What::Card(..) => None,
        }
    }

    /// Whether it is the whole of the attached window `who`, on its way to somewhere else.
    pub(super) fn takes_away(&self, who: Who) -> bool {
        self.whole() == Some(who) && self.landing != Landing::Back
    }

    /// How large the window would be that it becomes beside this one.
    pub(super) fn beside(&self) -> (f32, f32) {
        match self.what {
            What::Item(_) | What::Properties => self.size,
            _ => attached::size_of(self.graphs.len()),
        }
    }

    /// The card of `widget` that is carried, and the place in that stack kept or opened for it.
    pub(super) fn lifted_card(&self, widget: u32) -> Option<(usize, usize)> {
        match (self.what, self.landing) {
            (What::Card(from, card), Landing::Arrange(to)) if from == widget => Some((card, to)),
            (What::Card(from, card), _) if from == widget => Some((card, card)),
            _ => None,
        }
    }

    /// The graphs that would be at the end of the stack of `widget`.
    pub(super) fn joins(&self, widget: u32) -> &[String] {
        if self.landing == Landing::Join(widget) {
            &self.graphs
        } else {
            &[]
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    held: Option<Held>,
}

impl State {
    /// What is carried, once the pointer has moved with it.
    pub(super) fn carried(&self) -> Option<&Held> {
        self.held.as_ref().filter(|held| held.active)
    }

    /// Escape: what is carried goes back to where it was.
    pub(super) fn cancel(&mut self) -> bool {
        self.held.take().is_some()
    }
}

/// What there is to let something go on, as it was last laid out.
struct Ground<'a> {
    window: (f32, f32),
    /// The page between the bars; empty while Settings covers it.
    page: Rect,
    /// The bar and the two zones of the page's graph panel.
    strips: &'a [GraphStrip; 3],
    widgets: &'a [Placed],
    /// Whether windows can stand against this one, and whether they can stand over the others.
    attaches: bool,
    floats: bool,
    /// Where in the window Properties go from under the pointer.
    dock: InspectorPlacement,
}

impl Ground<'_> {
    fn landing(&self, held: &Held) -> Landing {
        let at = held.pointer;
        let over = |widget: &&Placed| widget.rect.contains(at.0, at.1);
        // Over its own stack a card is put among the others by its middle.
        if let What::Card(id, from) = held.what
            && let Some(own) = self
                .widgets
                .iter()
                .find(|w| w.who == Who::Widget(id))
                .filter(over)
        {
            let middle = held.rect().y + held.size.1 / 2. - own.rect.y;
            let place = layout::landing(middle, own.cards.saturating_sub(1));
            return if place == from {
                Landing::Back
            } else {
                Landing::Arrange(place)
            };
        }
        let whole = held.whole();
        let sides_only = matches!(held.what, What::Item(_) | What::Properties);
        let others = self.widgets.iter().filter(|w| Some(w.who) != whole);
        // A graph goes into the stack it is over; the window of an extension holds no graphs and goes into none.
        let stack = others
            .clone()
            .rev()
            .find(over)
            .and_then(|other| match other.who {
                Who::Widget(id) if !sides_only => Some((id, other.cards)),
                _ => None,
            });
        if let Some((id, cards)) = stack {
            return if cards + held.graphs.len() <= MOST_IN_WIDGET {
                Landing::Join(id)
            } else {
                Landing::Back
            };
        }
        // Where nothing can stand beside the window, its last line is out of it: the window then fills the screen,
        // and the pointer goes no further.
        let line = if self.attaches { 0. } else { 1. };
        let (width, height) = self.window;
        if at.0 >= line && at.1 >= line && at.0 < width - line && at.1 < height - line {
            return match held.what {
                What::Item(_) => Landing::Back,
                What::Properties => Landing::Dock(self.dock),
                _ => self.inside(held),
            };
        }
        let host = attached::host(self.window);
        let size = held.beside();
        // A widget keeps its place under the pointer; a graph becomes one with the pointer at its middle.
        let middle = match held.what {
            What::Widget(_) | What::Item(_) | What::Properties => {
                let rect = held.rect();
                (rect.x + size.0 / 2., rect.y + size.1 / 2.)
            }
            _ => at,
        };
        let (from, near) = if held.on_desktop() {
            // How far the widget's own edge is from the window, not the pointer that holds its strip.
            let past = |middle: f32, own: f32, length: f32| {
                (-middle).max(middle - length).max(0.) - own / 2.
            };
            let gap =
                past(middle.0, size.0, self.window.0).max(past(middle.1, size.1, self.window.1));
            (middle, gap <= SNAP)
        } else {
            (at, host.area.distance(at) <= ATTACHED_REACH)
        };
        if self.attaches && (near || !self.floats) {
            let side = Attached::nearest(host, size, from).side;
            let taken: Vec<Area> = others.map(Placed::area).collect();
            return Landing::Attach(
                Attached::to(host, side, size, middle).clear(host, size, &taken),
            );
        }
        if self.floats && !sides_only {
            Landing::Float
        } else {
            Landing::Back
        }
    }

    /// Where it goes when it is let go in the window: the bar, or the page's graph panel.
    fn inside(&self, held: &Held) -> Landing {
        let at = held.pointer;
        let into = |zone: GraphZone| {
            let strip = &self.strips[zone as usize];
            // In its own row a tile takes the place its middle is over; one from elsewhere can be of another size, and
            // takes the place the pointer is over.
            let (x, others) = if held.lifted(zone).is_some() {
                let middle = held.rect().x + held.size.0 / 2.;
                (middle, strip.graphs().saturating_sub(1))
            } else {
                (at.0, strip.graphs())
            };
            Landing::Zone(zone, strip.place(x).min(others))
        };
        let bar = &self.strips[GraphZone::Quick as usize];
        if bar.takes(at) || (held.lifted(GraphZone::Quick).is_some() && bar.along(at)) {
            return into(GraphZone::Quick);
        }
        if !self.page.contains(at.0, at.1) {
            return Landing::Back;
        }
        into(if at.1 < self.page.y + self.page.h / 2. {
            GraphZone::PanelTop
        } else {
            GraphZone::PanelBottom
        })
    }
}

/// Says again where what is carried would go: the pointer moved, or what is under it did.
pub(super) fn follow(ui: &mut Ui, app: &Workbench) {
    let Some(mut held) = ui.carry.held.take() else {
        return;
    };
    if held.active {
        held.landing = Ground {
            window: ui.size,
            page: if settings_view::showing(app) {
                Rect::default()
            } else {
                ui.pages.body
            },
            strips: ui.performance.graph_strips(),
            widgets: &ui.attached.placed,
            attaches: app.beside.stands(),
            floats: app.graphs_widget,
            dock: inspector::landing(ui, app, held.pointer.0),
        }
        .landing(&held);
    }
    ui.carry.held = Some(held);
}

/// The point outside the window a pointer last seen at `at` was on its way to, if it left through an edge: it was near
/// one, and had been carried toward it from `start`.
fn left_through(size: (f32, f32), start: (f32, f32), at: (f32, f32)) -> Option<(f32, f32)> {
    let (dx, dy) = (at.0 - start.0, at.1 - start.1);
    [
        (at.0, dx <= -SLOP, (-1., at.1)),
        (size.0 - at.0, dx >= SLOP, (size.0 + 1., at.1)),
        (at.1, dy <= -SLOP, (at.0, -1.)),
        (size.1 - at.1, dy >= SLOP, (at.0, size.1 + 1.)),
    ]
    .into_iter()
    .filter(|(near, toward, _)| *toward && *near <= EDGE)
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .map(|(.., out)| out)
}

/// One report of a drag that began on something that can be carried, which `take` names. One let go where it was
/// pressed is a press, answered by `pressed`.
pub(super) fn drag(
    window: &mut Window,
    drag: xen::Drag,
    take: impl FnOnce(&Window) -> Option<Taken>,
    pressed: impl FnOnce(&mut Window) -> bool,
) -> bool {
    let scale = window.scale();
    let pointer = (drag.point.0 / scale, drag.point.1 / scale);
    if drag.phase == DragPhase::Start {
        let Some(Taken { what, graphs, rect }) = take(window) else {
            return false;
        };
        window.ui.carry.held = Some(Held {
            what,
            graphs,
            size: (rect.w, rect.h),
            grab: (pointer.0 - rect.x, pointer.1 - rect.y),
            start: pointer,
            pointer,
            active: false,
            on_desktop: None,
            landing: Landing::Back,
        });
        return true;
    }
    let size = window.ui.size;
    let Some(held) = &mut window.ui.carry.held else {
        return false;
    };
    match drag.phase {
        DragPhase::Cancel => {
            // Not every desktop follows a pointer out of the window: there the drag ends as it leaves.
            match left_through(size, held.start, held.pointer) {
                Some(out) if held.active => held.pointer = out,
                _ => return window.ui.carry.cancel(),
            }
        }
        _ => {
            held.active |= held.moved(pointer);
            held.pointer = pointer;
        }
    }
    follow(&mut window.ui, &window.app);
    if drag.phase == DragPhase::Move {
        return true;
    }
    let Some(held) = window.ui.carry.held.take() else {
        return false;
    };
    if held.active {
        settle(window, held);
        true
    } else {
        pressed(window)
    }
}

/// The widget `widget`, a window of the desktop's own, is carried on the desktop: where the pointer and its corner are
/// in this window's coordinates, and whether it is still `held`. Over the page or beside a side of the window it lands
/// as anything carried does; elsewhere it stays what it is.
pub(super) fn on_desktop(
    window: &mut Window,
    widget: u32,
    pointer: (f32, f32),
    corner: (f32, f32),
    held: bool,
) {
    let graphs = window.app.widget_graphs(widget);
    if graphs.is_empty() || !window.app.floats_widget(widget) {
        return;
    }
    window.ui.carry.held = Some(Held {
        what: What::Widget(widget),
        size: attached::size_of(graphs.len()),
        graphs,
        grab: (pointer.0 - corner.0, pointer.1 - corner.1),
        start: pointer,
        pointer,
        active: true,
        on_desktop: Some(window.now()),
        landing: Landing::Back,
    });
    follow(&mut window.ui, &window.app);
    if held {
        return;
    }
    if let Some(held) = window.ui.carry.held.take()
        && !matches!(held.landing, Landing::Float | Landing::Back)
    {
        settle(window, held);
    }
}

/// Forgets what is carried on the desktop: it is somewhere this window is not seen.
pub(super) fn out_of_sight(ui: &mut Ui) {
    if ui.carry.held.as_ref().is_some_and(Held::on_desktop) {
        ui.carry.held = None;
    }
}

/// Forgets a widget carried on the desktop that no longer says so: its program ended.
pub(super) fn forget_silent(ui: &mut Ui, now: Instant) {
    let silent = |heard: Instant| now.saturating_duration_since(heard) > SILENCE;
    let gone = |held: &Held| held.on_desktop.is_some_and(silent);
    if ui.carry.held.as_ref().is_some_and(gone) {
        ui.carry.held = None;
    }
}

/// It was let go: do what its landing says.
fn settle(window: &mut Window, held: Held) {
    let Held {
        what,
        mut graphs,
        landing,
        ..
    } = held;
    if let What::Item(key) = what {
        if let Landing::Attach(at) = landing {
            attached::keep_item(window, key, at);
        }
        return;
    }
    if what == What::Properties {
        match landing {
            Landing::Attach(at) => attached::keep_properties(window, at),
            Landing::Dock(place) => {
                window.dispatch(move |app, _| app.config.inspector_placement = place);
            }
            _ => {}
        }
        return;
    }
    let Some(metric) = graphs.first().cloned() else {
        return;
    };
    window.dispatch(move |app, ui| match (landing, what) {
        (Landing::Back | Landing::Dock(_), _) => {}
        (Landing::Zone(zone, index), _) => app.place_graphs(ui, &graphs, zone, index),
        (Landing::Arrange(to), What::Card(widget, _)) => {
            graphs = app.widget_graphs(widget);
            graphs.retain(|id| *id != metric);
            graphs.insert(to.min(graphs.len()), metric);
            app.performance_command(ui, Command::ArrangeWidget { widget, graphs });
        }
        (Landing::Arrange(_), _) => {}
        (Landing::Join(to), What::Widget(widget)) => app.join_widget(ui, widget, to),
        (Landing::Join(to), _) => app.join_graph(ui, &metric, to),
        (Landing::Attach(at), What::Widget(widget)) => app.attach_widget(widget, at),
        (Landing::Attach(at), _) => app.attach_graph(ui, &metric, at),
        (Landing::Float, What::Widget(widget)) => app.float_widget(widget),
        (Landing::Float, _) => app.widget_quick_graph(ui, &metric),
    });
}

/// What is carried, under the pointer, in the scene at hand: the window's, or one of a window attached to it.
pub(super) fn paint(cx: &mut Cx) {
    let Some(held) = cx.ui.carry.carried() else {
        return;
    };
    // A bar in the header can have no room for one more tile: what comes to it is seen in the hand then, as that tile.
    let no_place = matches!(held.landing, Landing::Zone(..)) && !cx.ui.performance.shows_a_place();
    let as_tile = no_place && !held.in_hand() && !held.on_desktop();
    if !held.in_hand() && !as_tile {
        return;
    }
    let leaves = held.landing == Landing::Float;
    if leaves && cx.app.beside.stands() {
        // The pointer is far out: all there could be of it here is what reaches back into the window and over the
        // word beside it (`super::attached`), cut at their edges.
        return;
    }
    let what = held.what;
    let rect = if as_tile { held.tile() } else { held.picture() };
    let graphs = held.graphs.clone();
    if let Landing::Dock(place) = held.landing {
        inspector::landing_cue(cx, place);
    }
    match (what, graphs.first()) {
        (_, Some(metric)) if as_tile => performance_view::held_graph(cx, rect, metric, leaves),
        (What::Tile(..), Some(metric)) => performance_view::held_graph(cx, rect, metric, leaves),
        (What::Card(..), Some(metric)) => attached::held_card(cx, rect, metric),
        (What::Widget(_), _) => attached::held_widget(cx, rect, &graphs),
        (What::Item(key), _) => attached::held_item(cx, rect, key),
        (What::Properties, _) => attached::properties_picture(cx, rect, None),
        _ => {}
    }
}

/// Keeps the target of a tile that is carried in the window's scene: a target that is gone lets go of the pointer, and
/// the row the tile was taken from closes up.
pub(super) fn keep(cx: &mut Cx) {
    let Some(held) = cx.ui.carry.carried() else {
        return;
    };
    if let (What::Tile(..), Some(metric)) = (held.what, held.graphs.first()) {
        let target = performance_view::graph_target(metric);
        // In the corner that is cut from the window, where nothing else is.
        let corner = Rect::new(0., 0., 1., 1.);
        cx.s.control_with_drag(corner, target, xen::DragOffer::Any);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use heresia_api::layout::Side;

    const WINDOW: (f32, f32) = (1000., 700.);
    const PAGE: Rect = Rect::new(0., 54., 1000., 600.);
    /// The bar at the bottom of the window, with two tiles in its middle.
    const BAR: Rect = Rect::new(0., 654., 1000., 46.);

    fn strips() -> [GraphStrip; 3] {
        let tiles = Rect::new(372., 658., 256., 38.);
        [
            GraphStrip::fixture(BAR, tiles, (124., 38.), 2),
            GraphStrip::fixture(Rect::default(), Rect::default(), (0., 0.), 0),
            GraphStrip::fixture(Rect::default(), Rect::default(), (0., 0.), 0),
        ]
    }

    fn held(what: What, graphs: usize, rect: Rect, at: (f32, f32)) -> Held {
        Held {
            what,
            graphs: (0..graphs).map(|n| n.to_string()).collect(),
            size: (rect.w, rect.h),
            grab: (rect.w / 2., rect.h / 2.),
            start: (0., 0.),
            pointer: at,
            active: true,
            on_desktop: None,
            landing: Landing::Back,
        }
    }

    fn tile(at: (f32, f32)) -> Held {
        held(
            What::Tile(GraphZone::Quick, 0),
            1,
            Rect::new(0., 0., 124., 38.),
            at,
        )
    }

    fn placed(id: u32, x: f32, y: f32, cards: usize) -> Placed {
        let size = attached::size_of(cards);
        Placed {
            who: Who::Widget(id),
            side: Side::Right,
            rect: Rect::new(x, y, size.0, size.1),
            cards,
        }
    }

    fn landing(held: &Held, widgets: &[Placed], attaches: bool, floats: bool) -> Landing {
        Ground {
            window: WINDOW,
            page: PAGE,
            strips: &strips(),
            widgets,
            attaches,
            floats,
            dock: InspectorPlacement::Docked,
        }
        .landing(held)
    }

    #[test]
    fn over_the_page_it_is_for_the_page_s_panel_and_never_for_a_place_over_the_page() {
        for floats in [true, false] {
            for attaches in [true, false] {
                let land = |at| landing(&tile(at), &[], attaches, floats);
                assert_eq!(land((30., 100.)), Landing::Zone(GraphZone::PanelTop, 0));
                assert_eq!(land((980., 300.)), Landing::Zone(GraphZone::PanelTop, 0));
                assert_eq!(land((500., 500.)), Landing::Zone(GraphZone::PanelBottom, 0));
                // Over the header, which takes no graph here, it goes back.
                assert_eq!(land((500., 20.)), Landing::Back);
            }
        }
        // A widget carried into the window goes there with everything in it.
        let widget = held(
            What::Widget(1),
            3,
            Rect::new(0., 0., 232., 200.),
            (500., 100.),
        );
        let land = landing(&widget, &[placed(1, 1000., 100., 3)], true, true);
        assert_eq!(land, Landing::Zone(GraphZone::PanelTop, 0));
    }

    #[test]
    fn in_the_bar_a_tile_is_arranged_by_its_middle_and_one_strays_a_little_and_stays() {
        let land = |at| landing(&tile(at), &[], true, true);
        assert_eq!(land((400., 677.)), Landing::Zone(GraphZone::Quick, 0));
        assert_eq!(land((570., 677.)), Landing::Zone(GraphZone::Quick, 1));
        assert_eq!(land((900., 677.)), Landing::Zone(GraphZone::Quick, 1));
        assert_eq!(land((400., 645.)), Landing::Zone(GraphZone::Quick, 0));
        // A card from elsewhere can also go after the last.
        let card = held(
            What::Card(1, 0),
            1,
            Rect::new(0., 0., 216., 62.),
            (900., 677.),
        );
        assert_eq!(
            landing(&card, &[], true, true),
            Landing::Zone(GraphZone::Quick, 2)
        );
        assert_eq!(
            landing(
                &held(card.what, 1, Rect::new(0., 0., 216., 62.), (900., 645.)),
                &[],
                true,
                true
            ),
            Landing::Zone(GraphZone::PanelBottom, 0),
            "only the bar's own tiles stray"
        );
    }

    #[test]
    fn near_a_side_of_the_window_it_is_attached_there_and_further_out_it_is_on_its_own() {
        let attach = |at| match landing(&tile(at), &[], true, true) {
            Landing::Attach(at) => (at.side, at.offset),
            other => panic!("{at:?}: {other:?}"),
        };
        let (width, height) = attached::size_of(1);
        // With its middle where the pointer is along the side.
        assert_eq!(attach((1040., 350.)), (Side::Right, 350. - height / 2.));
        assert_eq!(attach((-20., 350.)), (Side::Left, 350. - height / 2.));
        assert_eq!(attach((500., 720.)), (Side::Bottom, 500. - width / 2.));
        assert_eq!(attach((500., -20.)), (Side::Top, 500. - width / 2.));
        // At the end of a side it stops where the window's corner begins.
        let corner = attached::host(WINDOW).corner;
        assert_eq!(attach((1010., 2.)).1, corner);
        // Further than a widget reaches, the desktop's own window; where none can stand, still that side.
        let far = tile((1000. + ATTACHED_REACH + 1., 350.));
        assert_eq!(landing(&far, &[], true, true), Landing::Float);
        assert!(matches!(
            landing(&far, &[], true, false),
            Landing::Attach(_)
        ));
        // With no room beside the window its last line is out of it.
        assert_eq!(
            landing(&tile((999.5, 350.)), &[], false, true),
            Landing::Float
        );
        assert_eq!(
            landing(&tile((1040., 350.)), &[], false, false),
            Landing::Back
        );
    }

    #[test]
    fn one_let_go_beside_a_widget_stands_clear_of_it_and_over_it_joins_it() {
        let widgets = [placed(1, 1000., 200., 1)];
        let over = tile((1100., 230.));
        assert_eq!(landing(&over, &widgets, true, true), Landing::Join(1));
        // Just under it, where the two would overlap: past it, with the gap between.
        let under = tile((1100., widgets[0].rect.y + widgets[0].rect.h + 5.));
        let Landing::Attach(at) = landing(&under, &widgets, true, true) else {
            panic!("not attached");
        };
        let size = attached::size_of(1);
        let area = at.place(attached::host(WINDOW), size);
        assert!(!area.overlaps(widgets[0].area()), "{area:?}");
        assert_eq!(
            area.y,
            200. + size.1 + heresia_api::layout::ATTACHED_GAP,
            "right after it"
        );
        // A stack that is full takes no more.
        let full = [placed(1, 1000., 200., MOST_IN_WIDGET)];
        assert_eq!(landing(&over, &full, true, true), Landing::Back);
    }

    #[test]
    fn a_card_is_arranged_inside_its_stack_and_a_widget_slides_with_the_pointer_that_holds_it() {
        let stack = placed(1, 1000., 200., 3);
        let slot = |index: usize| {
            let at = layout::slot(index);
            Rect::new(stack.rect.x + at.x, stack.rect.y + at.y, at.w, at.h)
        };
        let card = |to: usize, below: f32| {
            let at = slot(to);
            let point = (at.x + at.w / 2., at.y + at.h / 2. + below);
            landing(&held(What::Card(1, 0), 1, at, point), &[stack], true, true)
        };
        assert_eq!(card(0, 0.), Landing::Back);
        assert_eq!(card(2, 0.), Landing::Arrange(2));
        // The whole widget, taken by its middle and carried 40 down along the side: exactly 40 further along it.
        let middle = (
            stack.rect.x + stack.rect.w / 2.,
            stack.rect.y + stack.rect.h / 2.,
        );
        let whole = held(What::Widget(1), 3, stack.rect, (middle.0, middle.1 + 40.));
        assert_eq!(
            landing(&whole, &[stack], true, true),
            Landing::Attach(Attached {
                side: Side::Right,
                offset: 240.
            })
        );
    }

    #[test]
    fn the_window_of_an_extension_goes_along_the_sides_and_nowhere_else() {
        let own = Rect::new(1000., 200., 200., 150.);
        let own = Placed {
            who: Who::Item(9),
            side: Side::Right,
            rect: own,
            cards: 0,
        };
        let stack = placed(1, 1000., 420., 2);
        let to = |x: f32, y: f32| {
            let item = held(What::Item(9), 0, own.rect, (x, y));
            landing(&item, &[own, stack], true, true)
        };
        // Down the side it slides, at its own size, and stops above the widget there rather than going into it.
        let Landing::Attach(at) = to(1100., 295.) else {
            panic!("not attached");
        };
        assert_eq!((at.side, at.offset), (Side::Right, 220.));
        let Landing::Attach(at) = to(1100., 450.) else {
            panic!("not attached");
        };
        let area = at.place(attached::host(WINDOW), (200., 150.));
        assert!(!area.overlaps(stack.area()), "{area:?}");
        // Over the page and far from the window it stays where it was.
        assert_eq!(to(500., 300.), Landing::Back);
        assert_eq!(to(1000. + ATTACHED_REACH + 1., 300.), Landing::Back);
        // A graph let go over it is not in it, but beside it.
        let graph = tile((1100., 260.));
        assert!(matches!(
            landing(&graph, &[own], true, true),
            Landing::Attach(_)
        ));
    }

    #[test]
    fn a_widget_carried_on_the_desktop_is_attached_only_when_it_is_brought_to_the_window() {
        let size = attached::size_of(1);
        // Held by its middle, `gap` points from the right side of the window.
        let beside = |gap: f32| {
            let rect = Rect::new(0., 0., size.0, size.1);
            let at = (WINDOW.0 + gap + size.0 / 2., 300.);
            let mut widget = held(What::Widget(1), 1, rect, at);
            widget.on_desktop = Some(Instant::now());
            landing(&widget, &[], true, true)
        };
        let Landing::Attach(at) = beside(SNAP - 1.) else {
            panic!("not attached");
        };
        assert_eq!((at.side, at.offset), (Side::Right, 300. - size.1 / 2.));
        // As far as a graph from the window can be let go, it is only a widget that stands near.
        assert_eq!(beside(SNAP + 1.), Landing::Float);
        // Half over the edge and the pointer still outside, it is brought there all the same.
        assert!(matches!(beside(-size.0 / 2. + 1.), Landing::Attach(_)));
        // Over the page it goes into the page.
        assert_eq!(beside(-400.), Landing::Zone(GraphZone::PanelTop, 0));
    }

    #[test]
    fn a_drag_that_ends_as_the_pointer_leaves_went_through_the_edge_it_was_carried_to() {
        let start = (500., 677.);
        assert_eq!(
            left_through(WINDOW, start, (980., 400.)),
            Some((1001., 400.))
        );
        assert_eq!(left_through(WINDOW, start, (20., 400.)), Some((-1., 400.)));
        assert_eq!(left_through(WINDOW, start, (500., 400.)), None);
        // The bar lies along the bottom edge: along the bar nothing leaves through it.
        assert_eq!(left_through(WINDOW, start, (700., 678.)), None);
        assert_eq!(
            left_through(WINDOW, start, (500., 690.)),
            Some((500., 701.))
        );
    }
}
