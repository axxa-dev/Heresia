//! The pinned measurements as small graphs: a bar of their own over or under the header, or, when that bar would be
//! on the header's edge, the tiles that fit in the header itself. Each opens its measurement on the Performance page;
//! dragging one along the row puts the pins in another order, and the menu beside them chooses what is pinned.
//!
//! A tile that is dragged follows the pointer, held where it was grabbed, and the others make room for it: where it
//! would land is an empty slot. The same tiles are the cards of the page's graph panel, above and below what the page
//! shows, and a tile goes from one to the other, or out of the window to one of its sides, as `crate::window::carry`
//! says. Let go, it takes that place and the order is saved as a pin is. Press Escape, it goes back to where it was
//! and nothing is saved.
use super::{Action, Cx, Window, axis_range_for, device_color};
use crate::app::Workbench;
use crate::config::ToolbarPosition;
use crate::locale::{t, tr};
use crate::window::{
    Ui, carry, graph_tile,
    paint::{Rgb, ink, mixed},
    panel,
    shell::identity,
    ui,
    workspace_menu::{self, Item, Target},
};
use heresia_api::layout::PanelKind;
use heresia_core::performance::{ByteUnit, Command, DeviceKind, Sample};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use xen::{Description, DragOffer, Event, KeyValue, Keystroke, NamedKey, Rect, Role, ScrollAxis};

pub(in crate::window) use crate::app::performance_control::GraphZone as Zone;

pub(in crate::window) const HEIGHT: f32 = 38.;
/// Half the height of the graph bar: its quick graphs button has its middle this far from the bar's outer edge.
pub(in crate::window) const BAR_HALF: f32 = HEIGHT / 2.;
const WIDTH: f32 = 124.;
/// The size of a tile of the bar.
pub(in crate::window) const TILE: (f32, f32) = (WIDTH, HEIGHT);
const GAP: f32 = 8.;
/// The narrowest a card of the panel is before its row slides instead.
const LEAST: f32 = 76.;
/// One tile's distance to the next along the row.
const PITCH: f32 = WIDTH + GAP;
/// The height of a card of the panel: what the person pulled the edge of a zone to, larger than a tile of the bar.
fn card_height(app: &Workbench) -> f32 {
    let (least, _, most) = crate::config::GRAPH_CARD_HEIGHT;
    f32::from(app.config.graph_card_height.clamp(least, most))
}

/// The height of the handle that resizes the cards of a zone.
const HANDLE: f32 = 8.;
/// The room the graph bar keeps above and below its tiles.
const BAR_PADDING: f32 = 4.;
/// How far above or below the bar's row one of its tiles can stray and still be arranged in it.
const STRAY: f32 = 24.;
pub(in crate::window) const MENU_WIDTH: f32 = 360.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::window) enum Act {
    /// The button that opens the menu of the quick graphs.
    Options,
    /// A tile, by the identity of its measurement.
    Tile(u64),
    /// The row of tiles of a zone, which slides sideways when they do not all fit.
    Row(Zone),
    /// The handle on the edge of a zone toward the page: it makes the cards of the graph panel taller or shorter.
    Taller(Zone),
}

fn action(act: Act) -> Action {
    Action::Performance(super::Act::QuickGraphs(act))
}

/// The target of the tile of the measurement `metric`, wherever it is.
pub(in crate::window) fn target(metric: &str) -> Action {
    action(Act::Tile(identity(("quick-graph", metric))))
}

#[derive(Default)]
pub(in crate::window) struct State {
    /// The zone and the measurement of the tiles by the identity of each.
    ids: HashMap<u64, (Zone, String)>,
    /// The strip of each zone as last painted.
    strips: [Strip; 3],
    /// Whether a place for what is carried is shown in this frame.
    opened: bool,
    /// The bar the options button was last painted in, half that bar's height and the button: the menu hangs from it.
    pub(in crate::window) button: Option<(ToolbarPosition, f32, Rect)>,
}

/// One zone's row of tiles as last painted.
#[derive(Default)]
pub(in crate::window) struct Strip {
    /// The measurements of the zone in their order, one that is carried included.
    order: Vec<String>,
    /// The row, how far it is slid and whether it slides at all.
    row: Rect,
    offset: f32,
    scrolling: bool,
    /// Where a tile let go is taken into this zone; empty while nothing of it is shown.
    area: Rect,
    /// The size of one tile or card here; zero until painted, when it is a tile of the bar.
    size: (f32, f32),
}

impl Strip {
    #[cfg(test)]
    pub(in crate::window) fn fixture(
        area: Rect,
        row: Rect,
        size: (f32, f32),
        graphs: usize,
    ) -> Self {
        Self {
            order: (0..graphs).map(|graph| graph.to_string()).collect(),
            row,
            scrolling: true,
            area,
            size,
            ..Self::default()
        }
    }

    fn tile(&self) -> (f32, f32) {
        if self.size.0 > 0. { self.size } else { TILE }
    }

    fn pitch(&self) -> f32 {
        self.tile().0 + GAP
    }

    /// How many graphs the zone holds.
    pub(in crate::window) fn graphs(&self) -> usize {
        self.order.len()
    }

    /// The place of the row that `x` is over, however many graphs there are.
    pub(in crate::window) fn place(&self, x: f32) -> usize {
        ((x - self.row.x + self.offset) / self.pitch())
            .floor()
            .max(0.) as usize
    }

    /// Whether something let go at the point is taken into the zone.
    pub(in crate::window) fn takes(&self, (x, y): (f32, f32)) -> bool {
        self.area.w > 0. && self.area.contains(x, y)
    }

    /// Whether the point is on the row or strayed from it no further than one of its own tiles can.
    pub(in crate::window) fn along(&self, (x, y): (f32, f32)) -> bool {
        let half = self.tile().0 / 2.;
        let beside =
            !self.scrolling && (x < self.row.x - half || x > self.row.x + self.row.w + half);
        !beside && y >= self.row.y - STRAY && y <= self.row.y + self.row.h + STRAY
    }
}

impl State {
    pub(in crate::window) fn begin_frame(&mut self) {
        self.ids.clear();
        self.opened = false;
        self.button = None;
        for strip in &mut self.strips {
            strip.order.clear();
            strip.area = Rect::default();
        }
    }

    fn strip(&self, zone: Zone) -> &Strip {
        &self.strips[zone as usize]
    }

    fn strip_mut(&mut self, zone: Zone) -> &mut Strip {
        &mut self.strips[zone as usize]
    }

    /// The bar and the two zones of the page's graph panel, in the order of [`Zone`].
    pub(in crate::window) fn strips(&self) -> &[Strip; 3] {
        &self.strips
    }

    /// Whether a zone shows the place of what is carried, once the frame has painted them: a header with no room for
    /// one more tile does not.
    pub(in crate::window) fn shows_a_place(&self) -> bool {
        self.opened
    }

    /// How far the row is slid: the first tile is this far left of the row's start.
    #[cfg(test)]
    pub(in crate::window) fn offset(&self) -> f32 {
        self.strips[Zone::Quick as usize].offset
    }
}

/// Whether the graphs have a bar of their own: not when it would be on the header's edge, where they join the header.
fn own_bar(app: &Workbench) -> bool {
    app.config.toolbar_position != app.config.header_position
}

/// The height of the graph bar, or `None` when the graphs are in the header.
pub(in crate::window) fn bar_height(app: &Workbench, ui: &Ui) -> Option<f32> {
    let height = if places(app, ui, Zone::Quick) == 0 {
        HEIGHT
    } else {
        HEIGHT + 2. * BAR_PADDING
    };
    own_bar(app).then_some(height)
}

/// The graph bar at `bar`: the options button, then the tiles in a row that slides when they do not all fit.
pub(in crate::window) fn bar(cx: &mut Cx, bar: Rect) {
    let theme = cx.t;
    let edge = cx.app.config.toolbar_position;
    cx.ui.performance.quick.strip_mut(Zone::Quick).area = bar;
    cx.s.quad(bar, 0., ink(theme.panel));
    let line_y = match edge {
        ToolbarPosition::Top => bar.y + bar.h - 1.,
        ToolbarPosition::Bottom => bar.y,
    };
    ui::hairline(
        cx,
        Rect::new(bar.x, line_y, bar.w, 1.),
        theme.muted_at(48, theme.panel),
    );
    let icon = ui::ICON_BUTTON_SIZE;
    let count = places(cx.app, cx.ui, Zone::Quick);
    if count == 0 {
        let button = Rect::new(
            bar.x + (bar.w - icon) / 2.,
            bar.y + (bar.h - icon) / 2.,
            icon,
            icon,
        );
        options(cx, button, edge, BAR_HALF);
        return;
    }
    let inner = bar.inset(10., BAR_PADDING);
    let width = (PITCH * count as f32 + icon).min(inner.w);
    let left = inner.x + (inner.w - width) / 2.;
    options(
        cx,
        Rect::new(left, inner.y + (inner.h - icon) / 2., icon, icon),
        edge,
        BAR_HALF,
    );
    let row = Rect::new(
        left + icon + GAP,
        inner.y,
        (width - icon - GAP).max(0.),
        HEIGHT,
    );
    tiles(cx, row, Zone::Quick, count, true);
}

/// How many places `zone` shows: one for each graph in it but the one carried out of it, and those it opens for what
/// is carried over it.
fn places(app: &Workbench, ui: &Ui, zone: Zone) -> usize {
    let own = pins(app, zone).len();
    ui.carry.carried().map_or(own, |held| {
        let out = usize::from(held.lifted(zone).is_some());
        own.saturating_sub(out) + held.opens(zone).map_or(0, |(_, graphs)| graphs.len())
    })
}

/// The height of a zone of the graph panel, border included: none while the zone shows nothing. It shows a place for
/// what is carried over it, so that the page makes room for that before it is let go. The page puts the room between
/// it and the panel beside it (`pages::graph_zones`).
pub(in crate::window) fn panel_height(app: &Workbench, ui: &Ui, zone: Zone) -> Option<f32> {
    (places(app, ui, zone) > 0).then_some(card_height(app) + 2. * BAR_PADDING + 2.)
}

/// A zone of the graph panel at `rect`, a panel of the page: the tiles of the zone, in a row that slides when they
/// do not all fit.
pub(in crate::window) fn panel_bar(cx: &mut Cx, rect: Rect, zone: Zone) {
    let theme = cx.t;
    let held = rect;
    cx.ui.performance.quick.strip_mut(zone).area = held;
    let inside = panel::frame(cx, held, PanelKind::Graphs, theme.background);
    let count = places(cx.app, cx.ui, zone);
    let inner = inside.inset(10., BAR_PADDING);
    // The cards share the width of the page, none narrower than a bar's tile nor wider than a screen's share of them.
    let share = (inner.w - GAP * count.saturating_sub(1) as f32) / count.max(1) as f32;
    let card = share.clamp(LEAST, 640.);
    let tall = card_height(cx.app);
    cx.ui.performance.quick.strip_mut(zone).size = (card, tall);
    let width = (card * count as f32 + GAP * count.saturating_sub(1) as f32).min(inner.w);
    let row = Rect::new(inner.x + (inner.w - width) / 2., inner.y, width, tall);
    tiles(cx, row, zone, count, true);
    // The edge toward the page is a handle: the cards of the panel are as tall as it is pulled to.
    let edge = if zone == Zone::PanelTop {
        Rect::new(held.x, held.y + held.h - HANDLE, held.w, HANDLE)
    } else {
        Rect::new(held.x, held.y, held.w, HANDLE)
    };
    cards_handle(cx, edge, zone);
}

/// The handle on the edge of a zone toward the page: a short line, brighter while it is held.
fn cards_handle(cx: &mut Cx, rect: Rect, zone: Zone) {
    let id = action(Act::Taller(zone));
    let theme = cx.t;
    let held = ui::is_resizing(cx, id);
    let lit = held || cx.s.feedback.focused == Some(id);
    let line = Rect::new(
        rect.x + (rect.w - 36.) / 2.,
        rect.y + (rect.h / 2.).floor(),
        36.,
        1.,
    );
    cx.s.describe(
        xen::Description::new(xen::Role::Slider, rect)
            .target(id)
            .name(t!("Resize graph cards")),
        |s| {
            s.quad(
                line,
                0.,
                ink(mixed(
                    theme.muted,
                    theme.background,
                    if lit { 220. / 255. } else { 65. / 255. },
                )),
            );
            s.control(rect, id);
            s.cursor(rect, xen::Cursor::ResizeVertical);
        },
    );
}

/// The quick graphs are in the bar, or inside the header when the bar is not apart: with none of its own shown there,
/// the whole header takes one, also while it shows the place it opened for it.
pub(in crate::window) fn header_takes(cx: &mut Cx, header: Rect) {
    let apart = own_bar(cx.app);
    let quick = cx.ui.performance.quick.strip_mut(Zone::Quick);
    if quick.area.w <= 0. || (!apart && quick.order.is_empty()) {
        quick.area = header;
    }
}

/// The width the header gives the tiles that fit in `available`, in the order they are pinned.
pub(in crate::window) fn inline_width(app: &Workbench, ui: &Ui, available: f32) -> f32 {
    let count = inline_count(app, ui, available);
    if count == 0 {
        0.
    } else {
        WIDTH * count as f32 + GAP * (count - 1) as f32
    }
}

fn inline_count(app: &Workbench, ui: &Ui, available: f32) -> usize {
    (((available + GAP) / PITCH).floor().max(0.) as usize).min(places(app, ui, Zone::Quick))
}

/// The measurements pinned in `zone`, in order.
fn pins(app: &Workbench, zone: Zone) -> &[String] {
    let preferences = &app.config.performance;
    match zone {
        Zone::Quick => &preferences.quick_graphs,
        Zone::PanelTop => &preferences.panel.top,
        Zone::PanelBottom => &preferences.panel.bottom,
    }
}

/// The tiles that fit in `row` of the header, which never slides: what does not fit is left out.
pub(in crate::window) fn inline(cx: &mut Cx, row: Rect) {
    let count = inline_count(cx.app, cx.ui, row.w);
    if count > 0 {
        let row = Rect::new(row.x, row.y + (row.h - HEIGHT) / 2., row.w, HEIGHT);
        cx.ui.performance.quick.strip_mut(Zone::Quick).area = row.inset(-4., -6.);
        tiles(cx, row, Zone::Quick, count, false);
    }
}

/// The options button at `rect`, in a bar at `edge` that is `2 * half` high.
pub(in crate::window) fn options(cx: &mut Cx, rect: Rect, edge: ToolbarPosition, half: f32) {
    let side = match edge {
        ToolbarPosition::Top => ui::TipSide::Below,
        ToolbarPosition::Bottom => ui::TipSide::Above,
    };
    let ground = cx.t.panel;
    ui::icon_button(
        cx,
        action(Act::Options),
        rect,
        crate::window::glyph::Glyph::Graph,
        t!("Quick graphs"),
        false,
        true,
        side,
        ground,
    );
    cx.ui.performance.quick.button = Some((edge, half, rect));
}

/// Where the menu of the quick graphs opens: from the options button where it was painted, else at the edge the graphs
/// are on.
pub(in crate::window) fn menu_at(window: &Window) -> (Target, [f32; 2]) {
    let (edge, half, button) = window.ui.performance.quick.button.unwrap_or_else(|| {
        let edge = window.app.config.toolbar_position;
        let y = match edge {
            ToolbarPosition::Top => 0.,
            ToolbarPosition::Bottom => window.ui.size.1 - HEIGHT,
        };
        (edge, BAR_HALF, Rect::new(36. - BAR_HALF, y, HEIGHT, HEIGHT))
    });
    workspace_menu::hung_from(
        edge,
        half,
        Target::QuickGraphs,
        [button.x + button.w / 2., button.y + button.h / 2.],
        -16.,
    )
}

/// The place the graph `id`, which is carried, would take in a row, in the accent's edge: the graph itself, unless it is
/// in the person's hand, which leaves the place empty.
fn landing(cx: &mut Cx, rect: Rect, id: &str, zone: Zone) {
    let theme = cx.t;
    cx.ui.performance.quick.opened = true;
    let place = Rect::new(rect.x, rect.y + 5., rect.w, rect.h - 6.);
    let slot = Description::new(Role::Group, place).name(t!("The graph goes here"));
    if !cx.ui.carry.carried().is_some_and(carry::Held::in_hand) {
        let reading = reading(cx.app, id);
        let face = graph_tile::Face {
            hovered: false,
            focused: false,
            marked: true,
        };
        draw(cx, rect, id, &reading, zone, face, slot);
        return;
    }
    cx.s.describe(slot, |s| {
        s.quad(place, 7., ink(theme.accent_at(120, theme.panel)));
        s.quad(
            place.inset(1., 1.),
            6.,
            ink(mixed(theme.fill, theme.panel, 60. / 255.)),
        );
    });
}

/// The first `count` places of `zone` along `row`; `scrolling` lets the row slide when they do not all fit.
fn tiles(cx: &mut Cx, row: Rect, zone: Zone, count: usize, scrolling: bool) {
    let graphs = pins(cx.app, zone).to_vec();
    let lifted = |ui: &Ui| ui.carry.carried().and_then(|held| held.lifted(zone));
    let own = count + usize::from(lifted(cx.ui).is_some());
    let strip = cx.ui.performance.quick.strip_mut(zone);
    strip.order = graphs.iter().take(own).cloned().collect();
    (strip.row, strip.scrolling) = (row, scrolling);
    let ((card_w, card_h), pitch) = (strip.tile(), strip.pitch());
    let total = card_w * count as f32 + GAP * count.saturating_sub(1) as f32;
    let reach = if scrolling {
        (total - row.w).max(0.)
    } else {
        0.
    };
    strip.offset = strip.offset.clamp(0., reach);
    // Held near either end, a row that slides moves toward that end.
    let over = cx
        .ui
        .carry
        .carried()
        .filter(|held| held.opens(zone).is_some());
    if let Some(x) = over.map(|held| held.pointer().0).filter(|_| scrolling) {
        let edge = (row.w / 5.).min(40.);
        let distance = if x < row.x + edge {
            x - row.x - edge
        } else if x > row.x + row.w - edge {
            x - (row.x + row.w - edge)
        } else {
            0.
        };
        let strip = cx.ui.performance.quick.strip_mut(zone);
        let before = strip.offset;
        strip.offset = (before + (distance / 3.).clamp(-14., 14.).round()).clamp(0., reach);
        if strip.offset != before {
            carry::follow(cx.ui, cx.app);
            cx.s.request_frame_in(Duration::from_millis(16));
        }
    }
    let offset = cx.ui.performance.quick.strip(zone).offset;
    // What each place shows: a graph that is there, or one that is carried and would be.
    let out = lifted(cx.ui);
    let mut shown: Vec<(String, bool)> = graphs
        .into_iter()
        .enumerate()
        .filter(|(index, _)| Some(*index) != out)
        .map(|(_, graph)| (graph, true))
        .collect();
    if let Some((at, coming)) = cx.ui.carry.carried().and_then(|held| held.opens(zone)) {
        let at = at.min(shown.len());
        shown.splice(at..at, coming.iter().map(|graph| (graph.clone(), false)));
    }
    shown.truncate(count);
    if scrolling {
        cx.s.on_scroll_axis(row, action(Act::Row(zone)), ScrollAxis::Horizontal);
    }
    let theme = cx.t;
    cx.s.clip(row, |s| {
        let mut cx = Cx {
            s,
            app: &mut *cx.app,
            ui: &mut *cx.ui,
            t: theme,
            f: cx.f,
            kit: cx.kit,
        };
        for (slot, (graph, there)) in shown.iter().enumerate() {
            let rect = Rect::new(row.x - offset + slot as f32 * pitch, row.y, card_w, card_h);
            if *there {
                tile(&mut cx, rect, graph, zone);
            } else {
                landing(&mut cx, rect, graph, zone);
            }
        }
    });
}

/// A pinned measurement as a tile reads it, in the bar and in the window of the detached graphs.
pub(in crate::window) struct Reading {
    /// Its device and its name.
    pub legend: String,
    /// Its name alone, or what it is called when nobody measures it now.
    pub name: String,
    /// Its value now.
    pub value: String,
    /// The kind of its device, which gives it its colour.
    pub kind: Option<DeviceKind>,
    /// Whether somebody measures it now, and whether it has a reading.
    pub measured: bool,
    pub available: bool,
    pub history: Vec<Sample>,
    pub bounds: Option<(f64, f64)>,
}

/// What the measurement `id` reads now.
pub(in crate::window) fn reading(app: &Workbench, id: &str) -> Reading {
    let model = &app.performance_state.model;
    let metric = model.metric(id);
    let device = metric.and_then(|metric| {
        model
            .catalog()
            .devices
            .iter()
            .find(|device| device.id == metric.device_id)
    });
    Reading {
        legend: match (device, metric) {
            (Some(device), Some(metric)) => format!("{} · {}", tr(&device.name), tr(&metric.name)),
            (_, Some(metric)) => tr(&metric.name).to_owned(),
            _ => t!("Pinned measurement").into(),
        },
        name: metric.map_or_else(
            || t!("pinned measurement").into(),
            |metric| tr(&metric.name).to_owned(),
        ),
        value: metric.map_or_else(
            || t!("Unavailable").into(),
            |metric| {
                metric
                    .unit
                    .format(metric.value, app.config.performance.byte_unit)
            },
        ),
        kind: device.map(|device| device.kind),
        measured: metric.is_some(),
        available: metric.is_some_and(|metric| metric.value.is_some()),
        history: model.history(id).into_iter().flatten().copied().collect(),
        bounds: axis_range_for(model, None, std::iter::once(id)),
    }
}

/// One tile of `zone` at `rect`, which takes presses and drags: the measurement's history behind its current value,
/// and its device and name on the edge.
fn tile(cx: &mut Cx, rect: Rect, id: &str, zone: Zone) {
    let reading = reading(cx.app, id);
    let enabled = reading.measured;
    let key = identity(("quick-graph", id));
    cx.ui
        .performance
        .quick
        .ids
        .insert(key, (zone, id.to_owned()));
    let target = action(Act::Tile(key));
    let name = format!("{}: {}", reading.legend, reading.value);
    let feedback = &cx.s.feedback;
    let face = graph_tile::Face {
        hovered: enabled && feedback.hovered == Some(target),
        focused: feedback.focused == Some(target),
        marked: false,
    };
    let description = Description::new(Role::Button, rect)
        .target(target)
        .name(&name);
    draw(cx, rect, id, &reading, zone, face, description);
    if enabled {
        cx.s.control_with_drag(rect, target, DragOffer::Any);
        cx.s.cursor(rect, xen::Cursor::Pointer);
    } else {
        cx.s.hit(rect, target);
    }
}

/// The picture of a graph under the pointer that carries it, a tile of the bar: it takes nothing. `leaves` is whether
/// letting go now makes it a window over the others.
pub(in crate::window) fn held(cx: &mut Cx, rect: Rect, id: &str, leaves: bool) {
    let reading = reading(cx.app, id);
    let doing = if leaves {
        t!("Detaching")
    } else {
        t!("Moving")
    };
    let name = format!("{doing} {}", reading.name);
    let face = graph_tile::Face {
        hovered: false,
        focused: false,
        marked: leaves,
    };
    let description = Description::new(Role::Text, rect).name(&name);
    draw(cx, rect, id, &reading, Zone::Quick, face, description);
}

fn draw(
    cx: &mut Cx,
    rect: Rect,
    id: &str,
    reading: &Reading,
    zone: Zone,
    face: graph_tile::Face,
    description: Description<Action>,
) {
    let theme = cx.t;
    let color = reading.kind.map_or(theme.muted, |kind| {
        device_color(theme, kind, cx.app.config.dark)
    });
    let (charts, faces) = (&mut cx.ui.charts, cx.f);
    cx.s.describe(description, |s| {
        graph_tile::paint(
            s,
            faces,
            theme,
            charts,
            rect,
            identity(("quick-graph-line", id)),
            &graph_tile::Tile {
                legend: &reading.legend,
                value: &reading.value,
                color,
                available: reading.available,
                history: &reading.history,
                bounds: reading.bounds,
            },
            if zone == Zone::Quick {
                graph_tile::BAR
            } else {
                graph_tile::PANEL
            },
            theme.panel,
            face,
        );
    });
}

pub(in crate::window) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match (act, event) {
        (Act::Options, Event::Press) => {
            let (target, position) = menu_at(window);
            workspace_menu::show_at(window, target, position);
            true
        }
        (Act::Row(zone), Event::Scroll(by)) => {
            let strip = window.ui.performance.quick.strip_mut(zone);
            let count = strip.order.len();
            let total = strip.tile().0 * count as f32 + GAP * count.saturating_sub(1) as f32;
            let reach = (total - strip.row.w).max(0.);
            let offset = match by {
                xen::Scroll::Lines(lines) => strip.offset + lines * 40.,
                xen::Scroll::Pixels(pixels) => strip.offset + pixels,
                xen::Scroll::Pages(pages) => strip.offset + pages * strip.row.w,
                xen::Scroll::Home => 0.,
                xen::Scroll::End => reach,
            }
            .clamp(0., reach);
            let moved = offset != strip.offset;
            strip.offset = offset;
            moved
        }
        (Act::Taller(zone), Event::Drag(drag)) => {
            let value = card_height(&window.app);
            // The top zone is taken by its bottom edge and the bottom zone by its top edge.
            let direction = if zone == Zone::PanelTop { 1. } else { -1. };
            if let Some(height) =
                ui::resize_drag_vertical(window, action(act), drag, value, direction)
            {
                let (least, _, most) = crate::config::GRAPH_CARD_HEIGHT;
                window.app.config.graph_card_height =
                    (height.round() as i32).clamp(i32::from(least), i32::from(most)) as u16;
            }
            true
        }
        (Act::Tile(key), Event::Press) => open(window, key),
        (Act::Tile(_), Event::Secondary { point }) => {
            workspace_menu::show_at(window, Target::QuickGraphs, [point.0, point.1]);
            true
        }
        (Act::Tile(key), Event::Drag(drag)) => carry::drag(
            window,
            drag,
            |window| take(window, key),
            |window| open(window, key),
        ),
        _ => false,
    }
}

/// What a pointer takes hold of on the tile `key`: its measurement, where it is in its row.
fn take(window: &Window, key: u64) -> Option<carry::Taken> {
    let state = &window.ui.performance.quick;
    let (zone, metric) = state.ids.get(&key)?;
    let strip = state.strip(*zone);
    let index = strip.order.iter().position(|id| id == metric)?;
    let (width, height) = strip.tile();
    let left = strip.row.x - strip.offset + index as f32 * strip.pitch();
    Some(carry::Taken {
        what: carry::What::Tile(*zone, index),
        graphs: vec![metric.clone()],
        rect: Rect::new(left, strip.row.y, width, height),
    })
}

/// Open the tile's measurement on the Performance page.
fn open(window: &mut Window, key: u64) -> bool {
    let Some((_, metric)) = window.ui.performance.quick.ids.get(&key).cloned() else {
        return false;
    };
    if window.app.performance_state.model.metric(&metric).is_none() {
        return true;
    }
    window.dispatch(move |app, ui| {
        app.performance_command(ui, Command::SelectMetric { metric });
        app.switch_workspace(ui, crate::config::Workspace::Resources);
    });
    true
}

/// Alt with the Left or Right arrow moves a focused tile one place along the row; Alt with the Up or Down arrow
/// detaches it, where it can be.
pub(in crate::window) fn key(window: &mut Window, key: &Keystroke) -> bool {
    let Some(Action::Performance(super::Act::QuickGraphs(Act::Tile(tile)))) = window.ui.focus
    else {
        return false;
    };
    if !key.modifiers.alt() {
        return false;
    }
    let state = &window.ui.performance.quick;
    let Some((zone, metric)) = state.ids.get(&tile).cloned() else {
        return false;
    };
    let order = &state.strip(zone).order;
    let Some(from) = order.iter().position(|id| *id == metric) else {
        return false;
    };
    let index = match key.key {
        KeyValue::Named(NamedKey::ArrowUp | NamedKey::ArrowDown) if window.app.graphs_widget => {
            window.dispatch(move |app, ui| app.widget_quick_graph(ui, &metric));
            return true;
        }
        KeyValue::Named(NamedKey::ArrowLeft) if from > 0 => from - 1,
        KeyValue::Named(NamedKey::ArrowRight) if from + 1 < order.len() => from + 1,
        KeyValue::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => return true,
        _ => return false,
    };
    window.dispatch(move |app, ui| app.place_graphs(ui, &[metric], zone, index));
    true
}

/// The menu of the quick graphs: the units, clearing them, and every device's measurements to pin, a device's list
/// opened by its heading (`open` holds the opened ones).
pub(in crate::window) fn menu_items(app: &Workbench, open: &HashSet<String>) -> Vec<Item> {
    let model = &app.performance_state.model;
    let theme = crate::window::paint::Palette::of(&app.config);
    let mut items = vec![
        Item::Heading(t!("Apps toolbar graphs").into()),
        Item::Note(t!("Memory and transfer units").into()),
        unit_choices(app),
    ];
    if let Some(error) = &app.performance_control.error {
        items.push(Item::Note(error.clone()));
        items.push(Item::Action {
            title: t!("Retry saving changes").into(),
            enabled: true,
            run: Box::new(|window| window.dispatch(|app, ui| app.finish_performance_edit(ui))),
        });
    }
    items.push(Item::Action {
        title: t!("Clear quick graphs").into(),
        enabled: !app.config.performance.quick_graphs.is_empty(),
        run: Box::new(|window| {
            window.dispatch(|app, ui| {
                app.performance_command(
                    ui,
                    Command::SetQuickGraphs {
                        metrics: Vec::new(),
                    },
                )
            })
        }),
    });
    items.push(Item::Note(
        t!("Drag a graph over the page to keep it in the panel above or below what the page shows, in every view.")
            .into(),
    ));
    if app.beside.hosted {
        items.push(Item::Note(
            t!("Drag it out to a side of the window to attach it there, in a window of its own that moves with this one.")
                .into(),
        ));
    }
    if app.graphs_widget {
        items.push(Item::Note(
            if app.beside.hosted {
                t!("Drag it further out to keep it over the other windows.")
            } else {
                t!("Drag it out of the window to keep it in a window of its own, over the other windows.")
            }
            .into(),
        ));
    }
    if model.catalog().devices.is_empty() {
        items.push(Item::Note(
            t!("Waiting for the first telemetry sample…").into(),
        ));
    }
    for device in &model.catalog().devices {
        let color: Rgb = device_color(theme, device.kind, app.config.dark);
        let expanded = open.contains(&device.id);
        let id = device.id.clone();
        items.push(Item::Group {
            title: tr(&device.name).to_owned(),
            description: device.description.clone(),
            color,
            open: expanded,
            run: Box::new(move |window| window.ui.workspace_menu.toggle_group(id)),
        });
        if !expanded {
            continue;
        }
        for metric in device.metrics.iter().filter_map(|id| model.metric(id)) {
            // Pinned in the bar or detached: pressing it unpins it wherever it is.
            let pinned = app.config.performance.is_pinned(&metric.id);
            let id = metric.id.clone();
            items.push(Item::Metric {
                title: tr(&metric.name).to_owned(),
                detail: metric
                    .unit
                    .format(metric.value, app.config.performance.byte_unit),
                color,
                pinned,
                run: Box::new(move |window| {
                    window.dispatch(move |app, ui| {
                        app.performance_command(
                            ui,
                            Command::SetQuickGraph {
                                metric: id,
                                enabled: !pinned,
                            },
                        )
                    })
                }),
            });
        }
    }
    items
}

/// The units memory and transfers are shown in, the chosen one selected.
pub(in crate::window) fn unit_choices(app: &Workbench) -> Item {
    let chosen = app.config.performance.byte_unit;
    Item::Choices(
        [
            (ByteUnit::Auto, t!("Automatic")),
            (ByteUnit::MiB, t!("MiB")),
            (ByteUnit::GiB, t!("GiB")),
        ]
        .into_iter()
        .map(|(unit, title)| {
            let run: workspace_menu::Run = Box::new(move |window: &mut Window| {
                window.dispatch(move |app, ui| {
                    app.performance_command(ui, Command::SetByteUnit { unit })
                })
            });
            (title.to_owned(), unit == chosen, run)
        })
        .collect(),
    )
}
