//! The windows attached to the Heresia window (`heresia_api::layout`, "Attached windows"): each a window of its own, at
//! a size of its own, outside this one against one of its sides, and moved by the desktop together with it. There are
//! two kinds: the graph widgets, each a stack of the cards of the graphs the person took out of the window, and the
//! windows extensions offer (`Placement::AttachedWindow`), each shown once the person chose it.
//!
//! The strip at the top of a widget slides it along its side, takes it to another side, into the window's page or out
//! over the other windows; a card is taken out of it the same way (`super::carry`). While something is carried, the
//! widget it would become stands where it would stand.
//!
//! WHO SHOWS THEM. The desktop, as satellites of the window (`xen::Scene::satellite`): each is composed in a scene of
//! its own, in the coordinates of the window's, so a drag from one over the other needs nothing converted. Where the
//! desktop shows none, and while the window fills the screen and has no room beside it, there are none: nothing is
//! drawn over the page instead.
//!
//! THEY LAST. A window that goes away is an event for the whole desktop: some give the keyboard to whatever is under
//! the pointer then, and raise it. While something is carried that is another program's window, which would come over
//! this one and end the drag. So none goes away on its own account ([`Stands`]): one that has nothing more to show
//! rests, empty, in the window's corner, shows the next thing there is to show, and goes when the person clicks in the
//! window, which is under the pointer and in front by that.
use super::{
    Action, Cx, Window, carry, confirmation, contributions,
    glyph::Glyph,
    graph_tile,
    graph_widget::layout,
    inspector, menu,
    paint::{Rgb, Text, ink},
    performance_view::{device_color, pinned_reading},
    pick_view,
    shell::identity,
    workspace_menu,
};
use crate::app::Workbench;
use crate::locale::t;
use heresia_api::layout::{ATTACHED_GAP, Area, Attached, Host, Side};
use heresia_core::performance::{Command, Widget};
use std::collections::HashMap;
use xen::{Description, DragOffer, Event, Rect, Role};

/// How far the rounded corners of the window reach along its sides, and of the widgets along theirs.
pub(super) const CORNER: f32 = 12.;
/// The buttons in a widget's strip.
const BUTTON: f32 = 16.;
/// How far an arrow key slides a widget along its side, in points.
const STEP: f32 = 16.;
/// The size of the word that says what letting go does where nothing can be shown of it.
const HINT: (f32, f32) = (252., 30.);

/// What a target of the attached widgets means, and which attached window one is. A widget is named by its number and
/// a card by its place in the stack.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// A window beside this one, by its number: what it shows changes ([`Shows`]).
    Stand(u32),
    /// The strip at the top of a widget, which takes the whole of it.
    Grip(u32),
    /// A card: pressed to open its measurement, dragged to arrange the stack or to take the card out of it.
    Card(u32, u8),
    /// The cross of a card: the measurement goes back to the graph bar.
    Return(u32, u8),
    /// The button that makes the widget a window of the desktop's own.
    Float(u32),
    /// The strip at the top of an extension's window, and the cross that takes the window away.
    ItemGrip(u64),
    Hide(u64),
    /// The title bar of the Properties window.
    PropertiesGrip,
}

/// Which attached window one is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Who {
    /// A graph widget, by its number.
    Widget(u32),
    /// The window of an extension, by its identity.
    Item(u64),
    /// The Properties of what is selected.
    Properties,
}

/// What a window beside this one shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Shows {
    /// An attached window.
    One(Who),
    /// What is carried, as it would be if it were let go now.
    Preview,
    /// The word that what is carried would be a window over the others.
    Hint,
}

/// Something to show beside this window, for the frame at hand.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Wanted {
    shows: Shows,
    side: Side,
    rect: Rect,
    /// It is carried to somewhere else, and nothing is seen of it here.
    away: bool,
}

/// A window beside this one, for as long as it lasts.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Stand {
    id: u32,
    /// `None` while it rests.
    shows: Option<Wanted>,
}

/// The windows beside this one, the lowest first. Their order never changes: the desktop would make them again.
#[derive(Default)]
struct Stands {
    list: Vec<Stand>,
    next: u32,
}

/// Where a window rests that has nothing to show: in the corner that is cut from this one.
const RESTING: Rect = Rect::new(0., 0., 1., 1.);

impl Stands {
    /// Gives each thing of `wanted` a window: the one that shows it already, the one that showed it as a preview where
    /// it is let go, one that rests, or a new one. What is seen of a thing never lies under another.
    fn seat(&mut self, wanted: &[Wanted]) {
        let by = |shows: Shows| wanted.iter().find(|one| one.shows == shows);
        // Let go where it was shown: the window that showed it is its window now, and nothing blinks. One that is still
        // carried keeps its own, which the pointer is down on.
        if by(Shows::Preview).is_none()
            && let Some(at) = self.showing(Shows::Preview)
            && let Some(shown) = self.list[at].shows
            && let Some(landed) = wanted
                .iter()
                .find(|one| !one.away && one.rect == shown.rect)
        {
            if let Some(old) = self.showing(landed.shows) {
                self.list[old].shows = None;
            }
            self.list[at].shows = Some(*landed);
        }
        for stand in &mut self.list {
            stand.shows = stand.shows.and_then(|shown| by(shown.shows)).copied();
        }
        for one in wanted {
            if self.showing(one.shows).is_some() {
                continue;
            }
            let over = |stand: &Stand| {
                let shown = stand.shows.filter(|shown| !shown.away);
                shown.is_some_and(|shown| area_of(shown.rect).overlaps(area_of(one.rect)))
            };
            let above = self.list.iter().rposition(over).map_or(0, |at| at + 1);
            let mut higher = self.list.iter_mut().skip(above);
            match higher.find(|stand| stand.shows.is_none()) {
                Some(free) => free.shows = Some(*one),
                None => {
                    let id = self.next;
                    self.next = self.next.wrapping_add(1);
                    let shows = Some(*one);
                    self.list.push(Stand { id, shows });
                }
            }
        }
    }

    fn showing(&self, shows: Shows) -> Option<usize> {
        let shown = |stand: &Stand| stand.shows.is_some_and(|one| one.shows == shows);
        self.list.iter().position(shown)
    }
}

pub(super) fn action(act: Act) -> Action {
    Action::Attached(act)
}

fn rect_of(area: Area) -> Rect {
    Rect::new(area.x, area.y, area.width, area.height)
}

fn area_of(rect: Rect) -> Area {
    Area::new(rect.x, rect.y, rect.w, rect.h)
}

/// The size of a widget with `count` cards: its own, whatever the side it is attached to.
pub(super) fn size_of(count: usize) -> (f32, f32) {
    (layout::WIDTH, layout::height(count))
}

/// A window of `size` points, as what others are attached to.
pub(super) fn host(size: (f32, f32)) -> Host {
    Host::new(Area::new(0., 0., size.0, size.1), CORNER)
}

/// How the corners of a window attached to `side` are cut: the two against the window are square, so that the two
/// windows read as one.
fn radii(side: Side) -> [f32; 4] {
    let r = CORNER;
    match side {
        Side::Top => [r, r, 0., 0.],
        Side::Bottom => [0., 0., r, r],
        Side::Left => [r, 0., 0., r],
        Side::Right => [0., r, r, 0.],
    }
}

/// The widgets the person attached to the window, each with how, in the order the preferences keep them.
fn attached(app: &Workbench) -> impl Iterator<Item = (&Widget, Attached)> {
    let kept = &app.config.graph_widget_attached;
    app.config
        .performance
        .widgets
        .iter()
        .filter_map(|widget| kept.get(&widget.id.to_string()).map(|at| (widget, *at)))
}

/// One attached window as it stood when last laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Placed {
    pub who: Who,
    pub side: Side,
    pub rect: Rect,
    /// How many graphs are in it: none in the window of an extension.
    pub cards: usize,
}

impl Placed {
    pub(super) fn area(&self) -> Area {
        area_of(self.rect)
    }
}

#[derive(Default)]
pub(super) struct State {
    /// Where each stood, as last laid out.
    pub(super) placed: Vec<Placed>,
    /// The windows of extensions among them, by their identity: whose each is and what it shows.
    items: HashMap<u64, (String, heresia_api::api::Item)>,
    stands: Stands,
}

impl State {
    fn placed(&self, who: Who) -> Option<Placed> {
        self.placed.iter().find(|placed| placed.who == who).copied()
    }

    /// The person clicked in the window, which is under the pointer and in front: the windows that rest go.
    pub(super) fn clear_resting(&mut self) {
        self.stands.list.retain(|stand| stand.shows.is_some());
    }

    /// What the desktop calls the window that shows `shows`, if one does.
    #[cfg(test)]
    pub(super) fn window_of(&self, shows: Shows) -> Option<Action> {
        let at = self.stands.showing(shows)?;
        Some(action(Act::Stand(self.stands.list[at].id)))
    }

    /// How many windows beside this one rest.
    #[cfg(test)]
    pub(super) fn resting(&self) -> usize {
        let list = self.stands.list.iter();
        list.filter(|stand| stand.shows.is_none()).count()
    }
}

/// The narrowest a widget is made for the others on its side while another side still has room.
const NARROW: f32 = 100.;

/// Where the graph widgets stand, each for the side, the offset and the size it asks for. Those of one side keep the
/// order of their offsets and move only as far as they must to stand apart. Where they do not fit along the top or the
/// bottom they grow narrower together; where that is not enough, the later ones go to a side that has room. None ever
/// stands over another.
fn arrange(host: Host, wants: &[(Attached, (f32, f32))]) -> Vec<(Side, Area)> {
    let ends = |side: Side| {
        let length = if side.along_width() {
            host.area.width
        } else {
            host.area.height
        };
        (host.corner, (length - host.corner).max(host.corner))
    };
    let along = |side: Side, size: (f32, f32)| if side.along_width() { size.0 } else { size.1 };
    let gaps = |count: usize| ATTACHED_GAP * count.saturating_sub(1) as f32;
    let mut sides: Vec<Side> = Vec::with_capacity(wants.len());
    for (at, size) in wants {
        let fits = |side: Side| {
            let least = |size: (f32, f32)| {
                let own = along(side, size);
                if side.along_width() {
                    own.min(NARROW)
                } else {
                    own
                }
            };
            let there = || (sides.iter().zip(wants)).filter(|(taken, _)| **taken == side);
            let used: f32 = there().map(|(_, (_, size))| least(*size)).sum();
            let (start, end) = ends(side);
            used + least(*size) + gaps(there().count() + 1) <= end - start + 0.01
        };
        let others = Side::ALL.into_iter().filter(|side| *side != at.side);
        let narrows = if at.side.along_width() {
            at.side
        } else {
            Side::Top
        };
        let side = std::iter::once(at.side)
            .chain(others)
            .find(|side| fits(*side))
            .unwrap_or(narrows);
        sides.push(side);
    }
    let mut stands: Vec<(Side, Area)> = sides.iter().map(|side| (*side, Area::default())).collect();
    for side in Side::ALL {
        let mut there: Vec<usize> = (0..wants.len()).filter(|at| sides[*at] == side).collect();
        there.sort_by(|a, b| wants[*a].0.offset.total_cmp(&wants[*b].0.offset));
        let (start, end) = ends(side);
        let room = (end - start - gaps(there.len())).max(0.);
        let asked: f32 = there.iter().map(|at| along(side, wants[*at].1)).sum();
        let scale = if side.along_width() && asked > room {
            room / asked
        } else {
            1.
        };
        let long = |at: usize| along(side, wants[at].1) * scale;
        let mut offsets = Vec::with_capacity(there.len());
        let mut free = start;
        for at in &there {
            let offset = wants[*at].0.offset.max(free);
            free = offset + long(*at) + ATTACHED_GAP;
            offsets.push(offset);
        }
        let mut last = end;
        for (at, offset) in there.iter().zip(&mut offsets).rev() {
            *offset = offset.min(last - long(*at));
            last = *offset - ATTACHED_GAP;
        }
        for (at, offset) in there.into_iter().zip(offsets) {
            let mut size = wants[at].1;
            if side.along_width() {
                size.0 = long(at);
            }
            stands[at].1 = Attached { side, offset }.place(host, size);
        }
    }
    stands
}

/// `at`, slid clear of `taken`, or on another side where its own has no room.
fn beside_all(at: Attached, host: Host, size: (f32, f32), taken: &[Area]) -> Attached {
    let others = Side::ALL.into_iter().filter(|side| *side != at.side);
    std::iter::once(at.side)
        .chain(others)
        .map(|side| Attached { side, ..at }.clear(host, size, taken))
        .find(|at| {
            let area = at.place(host, size);
            !taken.iter().any(|other| area.overlaps(*other))
        })
        .unwrap_or(at)
}

/// Names the windows attached to this one for the frame: every one the person attached, each clear of the ones before it
/// on its side, and where what is carried would go. The desktop shows what is named and closes what no longer is.
pub(super) fn name(cx: &mut Cx) {
    let host = host(cx.ui.size);
    cx.ui.attached.placed.clear();
    cx.ui.attached.items.clear();
    if !cx.app.beside.stands() {
        cx.ui.attached.stands.list.clear();
        return;
    }
    let mut taken: Vec<Area> = Vec::new();
    let mut placed = Vec::new();
    let held = cx.ui.carry.carried();
    let widgets: Vec<_> = attached(cx.app)
        .map(|(widget, at)| {
            let cards = widget.graphs.len();
            // A stack something is held over opens for it at its end.
            let joins = held.map_or(0, |held| held.joins(widget.id).len());
            (widget.id, cards, at, size_of(cards + joins))
        })
        .collect();
    let wants: Vec<_> = widgets
        .iter()
        .map(|(_, _, at, size)| (*at, *size))
        .collect();
    for ((id, cards, ..), (side, area)) in widgets.iter().zip(arrange(host, &wants)) {
        taken.push(area);
        placed.push(Placed {
            who: Who::Widget(*id),
            side,
            rect: rect_of(area),
            cards: *cards,
        });
    }
    if inspector::attached_subject(cx.app).is_some() {
        let size = inspector::attached_size(cx.app, cx.ui.size);
        let at = beside_all(inspector::attached_at(cx.app), host, size, &taken);
        let area = at.place(host, size);
        taken.push(area);
        placed.push(Placed {
            who: Who::Properties,
            side: at.side,
            rect: rect_of(area),
            cards: 0,
        });
    }
    let mut items = HashMap::new();
    for (plugin, item, at) in cx.app.attached_items() {
        let Some(size) = item.attached_size() else {
            continue;
        };
        let at = beside_all(at, host, size, &taken);
        let area = at.place(host, size);
        taken.push(area);
        let key = identity(("attached-window", &plugin, &item.id));
        placed.push(Placed {
            who: Who::Item(key),
            side: at.side,
            rect: rect_of(area),
            cards: 0,
        });
        items.insert(key, (plugin, item));
    }
    let mut wanted: Vec<Wanted> = placed
        .iter()
        .map(|one| Wanted {
            shows: Shows::One(one.who),
            side: one.side,
            rect: one.rect,
            away: held.is_some_and(|held| held.takes_away(one.who)),
        })
        .collect();
    let carried = held
        // One that is over the other windows already needs no word that it would be.
        .filter(|held| !(held.on_desktop() && held.landing() == carry::Landing::Float))
        .map(|held| (held.landing(), held.beside(), held.pointer()));
    let shown = match carried {
        Some((carry::Landing::Attach(at), size, _)) => {
            Some((Shows::Preview, at.side, at.place(host, size)))
        }
        Some((carry::Landing::Float, _, pointer)) => {
            let side = Attached::nearest(host, HINT, pointer).side;
            let at = Attached::to(host, side, HINT, pointer);
            Some((Shows::Hint, side, at.place(host, HINT)))
        }
        _ => inspector::dragged_beside(&cx.ui.inspector, cx.app, cx.ui.size).map(|at| {
            let size = inspector::attached_size(cx.app, cx.ui.size);
            (Shows::Preview, at.side, at.place(host, size))
        }),
    };
    wanted.extend(shown.map(|(shows, side, area)| Wanted {
        shows,
        side,
        rect: rect_of(area),
        away: false,
    }));
    cx.ui.attached.placed = placed;
    cx.ui.attached.items = items;
    cx.ui.attached.stands.seat(&wanted);
    for stand in &cx.ui.attached.stands.list {
        let (rect, radii) = match stand.shows {
            Some(one) => (one.rect, radii(one.side)),
            None => (RESTING, [0.; 4]),
        };
        cx.s.satellite(action(Act::Stand(stand.id)), rect, radii);
    }
}

/// One of the windows beside this one, at `rect` in the window's coordinates, in a scene of its own. One that rests
/// paints nothing, and is not seen.
pub(super) fn paint(cx: &mut Cx, act: Act, rect: Rect) {
    let stands = cx.ui.attached.stands.list.iter();
    let shown = stands
        .filter(|stand| act == Act::Stand(stand.id))
        .find_map(|stand| stand.shows);
    let Some(Wanted { shows, side, .. }) = shown else {
        return;
    };
    match shows {
        Shows::One(Who::Widget(id)) => {
            let graphs = cx.app.widget_graphs(id);
            paint_widget(cx, id, &graphs, rect, side);
        }
        Shows::One(Who::Item(key)) => paint_item(cx, key, rect, side),
        Shows::One(Who::Properties) => paint_properties(cx, rect),
        Shows::Preview => {
            let carried = cx.ui.carry.carried();
            match carried.map(|held| (held.what, held.graphs.clone())) {
                Some((carry::What::Item(key), _)) => item_picture(cx, key, rect, Some(side)),
                Some((carry::What::Properties, _)) | None => {
                    properties_picture(cx, rect, Some(side));
                }
                Some((_, graphs)) => paint_picture(cx, &graphs, rect, Some(side)),
            }
        }
        Shows::Hint => paint_hint(cx, rect, side),
    }
    carry::paint(cx);
}

/// The ground of a widget: the window's own, so that the two are one surface. `marked` gives it the accent's edge, but
/// not on the side against the window, where the widget goes over into it; `None` is one that stands against nothing.
fn ground(cx: &mut Cx, rect: Rect, side: Option<Side>, marked: bool) {
    ground_of(cx, rect, side, marked, cx.t.background);
}

/// The same, filled with `fill`.
pub(super) fn ground_of(cx: &mut Cx, rect: Rect, side: Option<Side>, marked: bool, fill: Rgb) {
    let theme = cx.t;
    let edge = if marked { theme.accent } else { fill };
    let (corners, line) = side.map_or(([CORNER; 4], [1.; 4]), |side| {
        let mut line = [1.; 4];
        line[match side {
            Side::Top => 3,
            Side::Bottom => 1,
            Side::Left => 2,
            Side::Right => 0,
        }] = 0.;
        (radii(side), line)
    });
    let [left, top, right, bottom] = line;
    cx.s.quad(rect, corners, ink(edge));
    let inner = Rect::new(
        rect.x + left,
        rect.y + top,
        rect.w - left - right,
        rect.h - top - bottom,
    );
    let corners = corners.map(|radius| (radius - 1.).max(0.));
    cx.s.quad(inner, corners, ink(fill));
}

/// The strip at the top of a widget and the short bar to take it by.
fn strip(rect: Rect) -> (Rect, Rect) {
    let grip = Rect::new(rect.x, rect.y, rect.w, layout::GRIP);
    let bar = Rect::new(grip.x + (grip.w - 30.) / 2., grip.y + 7., 30., 4.);
    (grip, bar)
}

fn slot(rect: Rect, index: usize) -> Rect {
    let at = layout::slot(index);
    // A widget that shares its side with others may be narrower than one that stands alone.
    let width = (at.w + rect.w - layout::WIDTH).max(1.);
    Rect::new(rect.x + at.x, rect.y + at.y, width, at.h)
}

/// An empty place for a card, in the accent's edge: where one that is carried would go, or was.
fn paint_empty(cx: &mut Cx, rect: Rect) {
    let theme = cx.t;
    let place = graph_tile::card(rect, graph_tile::PANEL);
    cx.s.quad(place, 7., ink(theme.accent_at(120, theme.background)));
    cx.s.quad(place.inset(1., 1.), 6., ink(theme.background));
}

/// One widget at `rect`: its strip and its cards.
fn paint_widget(cx: &mut Cx, id: u32, graphs: &[String], rect: Rect, side: Side) {
    let theme = cx.t;
    let (grip, bar) = strip(rect);
    let target = action(Act::Grip(id));
    let held = cx.ui.carry.carried();
    if held.is_some_and(|held| held.takes_away(Who::Widget(id))) {
        // It is seen where it would go. The place it was taken from paints nothing, and so is not seen; it keeps the
        // targets the pointer is down on.
        cx.s.control_with_drag(grip, target, DragOffer::Any);
        let card = action(Act::Card(id, 0));
        cx.s.control_with_drag(slot(rect, 0), card, DragOffer::Any);
        return;
    }
    let lifted = held.and_then(|held| held.lifted_card(id));
    let joins = held.map_or_else(Vec::new, |held| held.joins(id).to_vec());
    ground(cx, rect, Some(side), !joins.is_empty());
    let lit = cx.s.feedback.hovered == Some(target);
    cx.s.describe(
        Description::new(Role::Button, grip)
            .target(target)
            .name(t!("Move the graph widget")),
        |s| {
            let ink_of = theme.muted_at(if lit { 200 } else { 90 }, theme.background);
            s.quad(bar, 2., ink(ink_of));
            s.control_with_drag(grip, target, DragOffer::Any);
            s.cursor(grip, xen::Cursor::Grab);
        },
    );
    if cx.app.graphs_widget {
        paint_float(cx, id, grip);
    }
    // The cards. While one of them is carried the others keep a place open: where it would go among them, else where
    // it was taken from.
    let mut place = 0;
    for (index, graph) in graphs.iter().enumerate() {
        if let Some((from, to)) = lifted {
            if from == index {
                continue;
            }
            place += usize::from(place == to);
        }
        paint_card(cx, slot(rect, place), id, index, graph);
        place += 1;
    }
    if let Some((from, to)) = lifted {
        let open = slot(rect, to);
        paint_empty(cx, open);
        let target = action(Act::Card(id, from as u8));
        cx.s.describe(
            Description::new(Role::Group, open).name(t!("Card carried")),
            |s| {
                s.control_with_drag(open, target, DragOffer::Any);
            },
        );
    }
    for (index, graph) in joins.iter().enumerate() {
        let open = slot(rect, graphs.len() + index);
        let name = Description::new(Role::Group, open).name(t!("Join preview"));
        cx.s.describe(name, |_| {});
        held_card(cx, open, graph);
    }
}

/// The button of a widget's strip that makes it a window of the desktop's own.
fn paint_float(cx: &mut Cx, id: u32, grip: Rect) {
    let name = t!("Make a window of its own over the other windows");
    strip_button(cx, grip, Act::Float(id), Glyph::Float, name);
}

/// The button at the end of a strip.
fn strip_button(cx: &mut Cx, grip: Rect, act: Act, glyph: Glyph, name: &str) {
    let theme = cx.t;
    let button = Rect::new(
        grip.x + grip.w - BUTTON - 10.,
        grip.y + (grip.h - BUTTON) / 2. + 1.,
        BUTTON,
        BUTTON,
    );
    let target = action(act);
    let hovered = cx.s.feedback.hovered == Some(target);
    let description = Description::new(Role::Button, button)
        .target(target)
        .name(name);
    cx.s.describe(description, |s| {
        let ground = theme.background;
        if hovered {
            s.quad(button, 5., ink(theme.muted_at(70, ground)));
        }
        glyph.paint(s, button.inset(2., 2.), theme, theme.text, ground);
        s.control(button, target);
        s.cursor(button, xen::Cursor::Pointer);
    });
}

/// The window of an extension at `rect`: the strip that slides it, the cross that takes it away, and what the extension
/// shows, drawn as in its side panels.
fn paint_item(cx: &mut Cx, key: u64, rect: Rect, side: Side) {
    let Some((plugin, item)) = cx.ui.attached.items.get(&key).cloned() else {
        return;
    };
    let theme = cx.t;
    let (grip, bar) = strip(rect);
    let target = action(Act::ItemGrip(key));
    let away = cx.ui.carry.carried();
    if away.is_some_and(|held| held.takes_away(Who::Item(key))) {
        cx.s.control_with_drag(grip, target, DragOffer::Any);
        return;
    }
    ground(cx, rect, Some(side), false);
    let room = Rect::new(
        rect.x + 10.,
        rect.y + layout::GRIP,
        rect.w - 20.,
        rect.h - layout::GRIP - 8.,
    );
    contributions::attached_window(cx, room, key, &plugin, &item);
    let lit = cx.s.feedback.hovered == Some(target);
    let name = t!("Move {title}", title = item.title);
    let description = Description::new(Role::Button, grip)
        .target(target)
        .name(&name);
    cx.s.describe(description, |s| {
        let ink_of = theme.muted_at(if lit { 200 } else { 90 }, theme.background);
        s.quad(bar, 2., ink(ink_of));
        s.control_with_drag(grip, target, DragOffer::Any);
        s.cursor(grip, xen::Cursor::Grab);
    });
    let name = t!("Hide {title}", title = item.title);
    strip_button(cx, grip, Act::Hide(key), Glyph::Close, &name);
}

/// The window of an extension as it would stand at `rect`, or as it is carried: its title alone, which takes nothing.
fn item_picture(cx: &mut Cx, key: u64, rect: Rect, side: Option<Side>) {
    let theme = cx.t;
    ground(cx, rect, side, true);
    let (_, bar) = strip(rect);
    let title = match cx.ui.attached.items.get(&key) {
        Some((_, item)) => item.title.clone(),
        None => return,
    };
    let name = Description::new(Role::Group, rect).name(t!("Attach preview"));
    cx.s.describe(name, |s| s.quad(bar, 2., ink(theme.accent)));
    Text::new(&title, 14., theme.text)
        .center()
        .paint(cx.s, cx.f, rect.inset(10., 0.));
}

/// The Properties window, or only what the pointer holds it by while it is carried and seen where it would go.
fn paint_properties(cx: &mut Cx, rect: Rect) {
    let held = cx.ui.carry.carried();
    if held.is_some_and(|held| held.takes_away(Who::Properties)) {
        let grip = Rect::new(rect.x, rect.y, rect.w, inspector::GRIP);
        cx.s.control_with_drag(grip, action(Act::PropertiesGrip), DragOffer::Any);
        return;
    }
    inspector::paint_attached(cx, rect);
}

/// The Properties window as it would stand at `rect`, or as it is carried: its title alone.
pub(super) fn properties_picture(cx: &mut Cx, rect: Rect, side: Option<Side>) {
    let theme = cx.t;
    ground(cx, rect, side, true);
    let name = Description::new(Role::Group, rect).name(t!("Attach preview"));
    cx.s.describe(name, |_| {});
    Text::new(t!("Properties"), 17., theme.text)
        .title()
        .center()
        .paint(cx.s, cx.f, rect.inset(10., 0.));
}

/// The person let the Properties window go at a side: it is kept there.
pub(super) fn keep_properties(window: &mut Window, at: Attached) {
    window.dispatch(move |app, _| app.config.inspector_attached = Some(at));
}

/// The window of an extension held by a pointer.
pub(super) fn held_item(cx: &mut Cx, rect: Rect, key: u64) {
    item_picture(cx, key, rect, None);
}

/// The person let the window `key` of an extension go at a side: it is kept there.
pub(super) fn keep_item(window: &mut Window, key: u64, at: Attached) {
    if let Some((plugin, item)) = window.ui.attached.items.get(&key) {
        let reference = crate::plugin_host::reference(plugin, &item.id);
        window.dispatch(move |app, _| app.set_attached_item(&reference, Some(at)));
    }
}

/// A widget with `graphs` as it would stand at `rect`, or as it is carried: a picture, which takes nothing.
fn paint_picture(cx: &mut Cx, graphs: &[String], rect: Rect, side: Option<Side>) {
    let theme = cx.t;
    ground(cx, rect, side, true);
    let (_, bar) = strip(rect);
    let name = if side.is_some() {
        t!("Attach preview")
    } else {
        t!("Moving the graph widget")
    };
    cx.s.describe(Description::new(Role::Group, rect).name(name), |s| {
        s.quad(bar, 2., ink(theme.accent));
    });
    for (index, graph) in graphs.iter().enumerate() {
        held_card(cx, slot(rect, index), graph);
    }
}

/// The word shown at the window's side while letting go would put what is carried over the other windows.
fn paint_hint(cx: &mut Cx, rect: Rect, side: Side) {
    ground(cx, rect, Some(side), true);
    let theme = cx.t;
    let text = t!("Let go: a window over the others");
    cx.s.describe(Description::new(Role::Text, rect).name(text), |_| {});
    Text::new(text, 12.5, theme.text)
        .center()
        .paint(cx.s, cx.f, rect.inset(8., 0.));
}

/// A whole widget held by a pointer.
pub(super) fn held_widget(cx: &mut Cx, rect: Rect, graphs: &[String]) {
    paint_picture(cx, graphs, rect, None);
}

/// A card held by a pointer, or in a picture of a widget: it takes nothing.
pub(super) fn held_card(cx: &mut Cx, rect: Rect, id: &str) {
    draw_card(cx, rect, id, None);
}

/// One card in its place at `rect`: it takes presses and drags, and shows its cross while the pointer is on it.
fn paint_card(cx: &mut Cx, rect: Rect, widget: u32, index: usize, id: &str) {
    let theme = cx.t;
    let target = action(Act::Card(widget, index as u8));
    let back = action(Act::Return(widget, index as u8));
    let over_cross = cx.s.feedback.hovered == Some(back);
    let hovered = over_cross || cx.s.feedback.hovered == Some(target);
    draw_card(cx, rect, id, Some((target, hovered)));
    if !hovered || cx.ui.carry.carried().is_some() {
        return;
    }
    let inner = graph_tile::card(rect, graph_tile::PANEL);
    let cross = Rect::new(inner.x + inner.w - 22., inner.y + 4., 18., 18.);
    cx.s.describe(
        Description::new(Role::Button, cross)
            .target(back)
            .name(t!("Put back in the graph bar")),
        |s| {
            if over_cross {
                s.quad(cross, 6., ink(theme.muted_at(70, theme.background)));
            }
            Glyph::Close.paint(s, cross.inset(3., 3.), theme, theme.text, theme.background);
            s.control(cross, back);
            s.cursor(cross, xen::Cursor::Pointer);
        },
    );
}

/// The measurement's history behind its value now, its device and name on the edge. `live` is the target of a card in
/// its place and whether the pointer is on it.
fn draw_card(cx: &mut Cx, rect: Rect, id: &str, live: Option<(Action, bool)>) {
    let theme = cx.t;
    let reading = pinned_reading(cx.app, id);
    let color = reading.kind.map_or(theme.muted, |kind| {
        device_color(theme, kind, cx.app.config.dark)
    });
    let name = format!("{}: {}", reading.legend, reading.value);
    let description = match live {
        Some((target, _)) => Description::new(Role::Button, rect).target(target),
        None => Description::new(Role::Text, rect),
    };
    let (charts, faces) = (&mut cx.ui.charts, cx.f);
    cx.s.describe(description.name(&name), |s| {
        graph_tile::paint(
            s,
            faces,
            theme,
            charts,
            rect,
            identity(("attached-graph", id)),
            &graph_tile::Tile {
                legend: &reading.legend,
                value: &reading.value,
                color,
                available: reading.available,
                history: &reading.history,
                bounds: reading.bounds,
            },
            graph_tile::PANEL,
            theme.background,
            graph_tile::Face {
                hovered: live.is_some_and(|(_, hovered)| hovered),
                focused: live.is_some_and(|(target, _)| s.feedback.focused == Some(target)),
                marked: live.is_none(),
            },
        );
        if let Some((target, _)) = live {
            s.control_with_drag(rect, target, DragOffer::Any);
            s.cursor(rect, xen::Cursor::Pointer);
        }
    });
}

/// Open the measurement of a card on the Performance page.
fn open(window: &mut Window, widget: u32, card: u8) -> bool {
    let graphs = window.app.widget_graphs(widget);
    let Some(metric) = graphs.get(usize::from(card)).cloned() else {
        return false;
    };
    if window.app.performance_state.model.metric(&metric).is_some() {
        window.dispatch(move |app, ui| {
            app.performance_command(ui, Command::SelectMetric { metric });
            app.switch_workspace(ui, crate::config::Workspace::Resources);
        });
    }
    true
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    let begins = match event {
        Event::Press | Event::Secondary { .. } => true,
        Event::Drag(drag) => drag.phase == xen::DragPhase::Start,
        _ => false,
    };
    if begins {
        // A dialog over the page is answered first, and a menu open in the window closes as it does for a press there.
        if confirmation::showing(&window.app)
            || window.app.launch_process.is_some()
            || pick_view::showing(&window.app)
        {
            return false;
        }
        menu::dismiss(window);
        workspace_menu::close(window);
    }
    match (act, event) {
        (Act::Card(widget, card), Event::Press) => open(window, widget, card),
        (Act::Return(widget, card), Event::Press) => {
            let graphs = window.app.widget_graphs(widget);
            let Some(metric) = graphs.get(usize::from(card)).cloned() else {
                return false;
            };
            window.dispatch(move |app, ui| {
                let command = Command::SetQuickGraph {
                    metric,
                    enabled: true,
                };
                app.performance_command(ui, command);
            });
            true
        }
        (Act::Float(widget), Event::Press) => {
            window.dispatch(move |app, _| app.float_widget(widget));
            true
        }
        (Act::Grip(widget), Event::Drag(drag)) => {
            carry::drag(window, drag, |window| take(window, widget, None), |_| true)
        }
        (Act::ItemGrip(key), Event::Drag(drag)) => carry::drag(
            window,
            drag,
            |window| {
                let own = window.ui.attached.placed(Who::Item(key))?;
                Some(carry::Taken {
                    what: carry::What::Item(key),
                    graphs: Vec::new(),
                    rect: own.rect,
                })
            },
            |_| true,
        ),
        (Act::PropertiesGrip, Event::Drag(drag)) => carry::drag(
            window,
            drag,
            |window| {
                let own = window.ui.attached.placed(Who::Properties)?;
                Some(carry::Taken {
                    what: carry::What::Properties,
                    graphs: Vec::new(),
                    rect: own.rect,
                })
            },
            |_| true,
        ),
        (Act::Hide(key), Event::Press) => {
            let Some((plugin, item)) = window.ui.attached.items.get(&key) else {
                return false;
            };
            let reference = crate::plugin_host::reference(plugin, &item.id);
            window.dispatch(move |app, _| app.set_attached_item(&reference, None));
            true
        }
        (Act::Card(widget, card), Event::Drag(drag)) => carry::drag(
            window,
            drag,
            |window| take(window, widget, Some(usize::from(card))),
            |window| open(window, widget, card),
        ),
        _ => false,
    }
}

/// What a pointer takes hold of in `widget`: the card at `card`, or all of it, by its strip or by its only card.
fn take(window: &Window, widget: u32, card: Option<usize>) -> Option<carry::Taken> {
    let own = window.ui.attached.placed(Who::Widget(widget))?;
    let graphs = window.app.widget_graphs(widget);
    Some(match card.filter(|_| graphs.len() > 1) {
        Some(card) => carry::Taken {
            what: carry::What::Card(widget, card),
            graphs: vec![graphs.get(card)?.clone()],
            rect: slot(own.rect, card),
        },
        None => carry::Taken {
            what: carry::What::Widget(widget),
            graphs,
            rect: own.rect,
        },
    })
}

/// The widget `widget`, a window of the desktop's own, is attached to the window by the button of its strip: against
/// the right side, after the widgets already there.
pub(super) fn attach_by_default(window: &mut Window, widget: u32) {
    let host = host(window.ui.size);
    let size = size_of(window.app.widget_graphs(widget).len());
    let taken: Vec<Area> = window.ui.attached.placed.iter().map(Placed::area).collect();
    let first = Attached {
        side: Side::Right,
        offset: CORNER,
    };
    window
        .app
        .attach_widget(widget, first.clear(host, size, &taken));
}

/// An arrow key slides the window whose strip was pressed last along the side it is attached to: left or right on the
/// top and the bottom, up or down on the left and the right.
pub(super) fn key(window: &mut Window, key: &xen::Keystroke) -> bool {
    use xen::{KeyValue, NamedKey};
    let who = match window.ui.focus {
        Some(Action::Attached(Act::Grip(widget))) => Who::Widget(widget),
        Some(Action::Attached(Act::ItemGrip(key))) => Who::Item(key),
        Some(Action::Attached(Act::PropertiesGrip)) => Who::Properties,
        _ => return false,
    };
    let Some(placed) = window.ui.attached.placed(who) else {
        return false;
    };
    let along_width = placed.side.along_width();
    let step = match key.key {
        KeyValue::Named(NamedKey::ArrowLeft) if along_width => -STEP,
        KeyValue::Named(NamedKey::ArrowRight) if along_width => STEP,
        KeyValue::Named(NamedKey::ArrowUp) if !along_width => -STEP,
        KeyValue::Named(NamedKey::ArrowDown) if !along_width => STEP,
        _ => return false,
    };
    // Slid from where it stands, which keeps it on its side.
    let from = if along_width {
        placed.rect.x
    } else {
        placed.rect.y
    };
    let slid = Attached {
        side: placed.side,
        offset: (from + step).max(0.),
    };
    match who {
        Who::Widget(widget) => window.dispatch(move |app, _| app.attach_widget(widget, slid)),
        Who::Item(key) => keep_item(window, key, slid),
        Who::Properties => keep_properties(window, slid),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stand(width: f32, side: Side, offsets: &[f32]) -> Vec<(Side, Area)> {
        let wants: Vec<_> = offsets
            .iter()
            .map(|&offset| (Attached { side, offset }, size_of(1)))
            .collect();
        let stands = arrange(host((width, 700.)), &wants);
        for (at, (_, one)) in stands.iter().enumerate() {
            assert!(
                stands[at + 1..].iter().all(|(_, two)| !one.overlaps(*two)),
                "{width} {side:?} {stands:?}"
            );
        }
        stands
    }

    #[test]
    fn graphs_that_do_not_fit_beside_each_other_grow_narrower_together() {
        let wide = stand(1600., Side::Top, &[20., 260., 500., 740.]);
        assert!(wide.iter().all(|(_, area)| area.width == layout::WIDTH));
        let tight = stand(780., Side::Top, &[20., 260., 500., 560.]);
        assert!(tight.iter().all(|(side, _)| *side == Side::Top));
        assert!(
            tight
                .iter()
                .all(|(_, area)| (NARROW..layout::WIDTH).contains(&area.width))
        );
        assert!(tight.windows(2).all(|two| two[0].1.x < two[1].1.x));
    }

    #[test]
    fn a_side_that_is_full_sends_the_rest_to_another_and_none_is_covered() {
        let stands = stand(420., Side::Top, &[0., 10., 20., 30., 40.]);
        assert_eq!(stands[0].0, Side::Top);
        assert!(stands.iter().any(|(side, _)| *side != Side::Top));
        stand(420., Side::Right, &[0.; 6]);
        stand(420., Side::Top, &[0.; 40]);
    }

    #[test]
    fn a_graph_with_room_stays_where_it_was_put() {
        let stands = stand(1600., Side::Top, &[900., 300.]);
        assert_eq!((stands[0].1.x, stands[1].1.x), (900., 300.));
    }
}
