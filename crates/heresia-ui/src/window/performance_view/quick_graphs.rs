//! The pinned measurements as small graphs: a bar of their own over or under the header, or, when that bar would be
//! on the header's edge, the tiles that fit in the header itself. Each opens its measurement on the Performance page;
//! dragging one along the row puts the pins in another order, and the menu beside them chooses what is pinned.
//!
//! The tile being dragged follows the pointer, held where it was grabbed, and the others make room for it: where it
//! would land is an empty slot. Let go, it takes that place and the order is saved as a pin is. Let go away from the
//! row, or press Escape, it goes back to where it was and nothing is saved.
use super::{Action, Cx, Window, axis_range_for, device_color};
use crate::app::Workbench;
use crate::config::ToolbarPosition;
use crate::window::{
    charts,
    paint::{Rgb, Text, ink, mixed},
    shell::identity,
    ui,
    workspace_menu::{self, Item, Target},
};
use heresia_core::performance::{ByteUnit, Command, Metric};
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use xen::{
    Description, DragOffer, DragPhase, Event, KeyValue, Keystroke, NamedKey, Rect, Role, ScrollAxis,
};

pub(in crate::window) const HEIGHT: f32 = 38.;
/// Half the height of the graph bar: its quick graphs button has its middle this far from the bar's outer edge.
pub(in crate::window) const BAR_HALF: f32 = HEIGHT / 2.;
const WIDTH: f32 = 124.;
const GAP: f32 = 8.;
/// One tile's distance to the next along the row.
const PITCH: f32 = WIDTH + GAP;
/// The room the graph bar keeps above and below its tiles.
const BAR_PADDING: f32 = 4.;
/// How far above or below its row a tile can be let go and still be put in the row.
const AWAY: f32 = HEIGHT * 1.5;
/// How far the pointer must move before a press is a drag and not a click.
const SLOP: f32 = 5.;
pub(in crate::window) const MENU_WIDTH: f32 = 360.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::window) enum Act {
    /// The button that opens the menu of the quick graphs.
    Options,
    /// A tile, by the identity of its measurement.
    Tile(u64),
    /// The row of tiles, which slides sideways when they do not all fit.
    Row,
}

fn action(act: Act) -> Action {
    Action::Performance(super::Act::QuickGraphs(act))
}

/// A tile held by a pointer.
struct Moving {
    metric: String,
    /// Where in the tile the pointer took hold of it.
    grab: (f32, f32),
    start: (f32, f32),
    pointer: (f32, f32),
    from: usize,
    index: usize,
    active: bool,
}

#[derive(Default)]
pub(in crate::window) struct State {
    /// The measurements of the tiles by the identity of each, and the order they were painted in.
    ids: HashMap<u64, String>,
    order: Vec<String>,
    /// The row as last painted, how far it is slid and whether it slides at all.
    row: Rect,
    offset: f32,
    scrolling: bool,
    moving: Option<Moving>,
    /// The bar the options button was last painted in, half that bar's height and the button: the menu hangs from it.
    pub(in crate::window) button: Option<(ToolbarPosition, f32, Rect)>,
}

impl State {
    pub(in crate::window) fn begin_frame(&mut self) {
        self.ids.clear();
        self.button = None;
    }

    pub(in crate::window) fn cancel_drag(&mut self) -> bool {
        self.moving.take().is_some()
    }

    /// How far the row is slid: the first tile is this far left of the row's start.
    #[cfg(test)]
    pub(in crate::window) fn offset(&self) -> f32 {
        self.offset
    }
}

/// Whether the graphs have a bar of their own: not when it would be on the header's edge, where they join the header.
fn own_bar(app: &Workbench) -> bool {
    app.config.toolbar_position != app.config.header_position
}

/// The height of the graph bar, or `None` when the graphs are in the header.
pub(in crate::window) fn bar_height(app: &Workbench) -> Option<f32> {
    let height = if app.config.performance.quick_graphs.is_empty() {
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
    let count = cx.app.config.performance.quick_graphs.len();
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
    tiles(cx, row, count, true);
}

/// The width the header gives the tiles that fit in `available`, in the order they are pinned.
pub(in crate::window) fn inline_width(app: &Workbench, available: f32) -> f32 {
    let count = inline_count(app, available);
    if count == 0 {
        0.
    } else {
        WIDTH * count as f32 + GAP * (count - 1) as f32
    }
}

fn inline_count(app: &Workbench, available: f32) -> usize {
    (((available + GAP) / PITCH).floor().max(0.) as usize)
        .min(app.config.performance.quick_graphs.len())
}

/// The tiles that fit in `row` of the header, which never slides: what does not fit is left out.
pub(in crate::window) fn inline(cx: &mut Cx, row: Rect) {
    let count = inline_count(cx.app, row.w);
    if count > 0 {
        let row = Rect::new(row.x, row.y + (row.h - HEIGHT) / 2., row.w, HEIGHT);
        tiles(cx, row, count, false);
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
        "Quick graphs",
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

/// The first `count` pinned tiles along `row`; `scrolling` lets the row slide when they do not all fit.
fn tiles(cx: &mut Cx, row: Rect, count: usize, scrolling: bool) {
    let pins: Vec<String> = cx
        .app
        .config
        .performance
        .quick_graphs
        .iter()
        .take(count)
        .cloned()
        .collect();
    let total = WIDTH * count as f32 + GAP * count.saturating_sub(1) as f32;
    let reach = if scrolling {
        (total - row.w).max(0.)
    } else {
        0.
    };
    let state = &mut cx.ui.performance.quick;
    state.order = pins.clone();
    state.row = row;
    state.scrolling = scrolling;
    // Held near either end, a row that slides moves toward that end.
    if scrolling && let Some(moving) = state.moving.as_ref().filter(|moving| moving.active) {
        let edge = (row.w / 5.).min(40.);
        let x = moving.pointer.0;
        let distance = if x < row.x + edge {
            x - row.x - edge
        } else if x > row.x + row.w - edge {
            x - (row.x + row.w - edge)
        } else {
            0.
        };
        let before = state.offset;
        state.offset = (state.offset + (distance / 3.).clamp(-14., 14.).round()).clamp(0., reach);
        if state.offset != before {
            let pointer = moving.pointer;
            follow(state, pointer);
            cx.s.request_frame_in(Duration::from_millis(16));
        }
    }
    let state = &mut cx.ui.performance.quick;
    state.offset = state.offset.clamp(0., reach);
    let offset = state.offset;
    // The order as a held tile has it: the tile at the place it would land.
    let mut display: Vec<usize> = (0..pins.len()).collect();
    let lifted = state
        .moving
        .as_ref()
        .filter(|moving| moving.active)
        .and_then(|moving| {
            let from = pins.iter().position(|id| *id == moving.metric)?;
            display.remove(from);
            display.insert(moving.index.min(display.len()), from);
            Some((
                from,
                moving.pointer.0 - moving.grab.0,
                moving.pointer.1 - moving.grab.1,
            ))
        });
    if scrolling {
        cx.s.on_scroll_axis(row, action(Act::Row), ScrollAxis::Horizontal);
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
        for (slot, index) in display.iter().copied().enumerate() {
            let rect = Rect::new(row.x - offset + slot as f32 * PITCH, row.y, WIDTH, HEIGHT);
            let id = &pins[index];
            let key = identity(("quick-graph", id));
            cx.ui.performance.quick.ids.insert(key, id.clone());
            if lifted.is_some_and(|(from, ..)| from == index) {
                // Where the held tile would land: an empty slot, which keeps the drag's target.
                let place = Rect::new(rect.x, rect.y + 5., rect.w, rect.h - 6.);
                cx.s.quad(place, 7., ink(theme.accent_at(120, theme.panel)));
                cx.s.quad(
                    place.inset(1., 1.),
                    6.,
                    ink(mixed(theme.fill, theme.panel, 60. / 255.)),
                );
                cx.s.control_with_drag(rect, action(Act::Tile(key)), DragOffer::Any);
                continue;
            }
            tile(&mut cx, rect, key, id, true);
        }
    });
    if let Some((index, x, y)) = lifted {
        let key = identity(("quick-graph", &pins[index]));
        tile(cx, Rect::new(x, y, WIDTH, HEIGHT), key, &pins[index], false);
    }
}

/// One tile at `rect`: the measurement's history behind its current value, and its device and name on the edge.
/// `live` is the tile in its row, which takes presses; the held one only shows where it is.
fn tile(cx: &mut Cx, rect: Rect, key: u64, id: &str, live: bool) {
    let theme = cx.t;
    let model = &cx.app.performance_state.model;
    let metric: Option<&Metric> = model.metric(id);
    let device = metric.and_then(|metric| {
        model
            .catalog()
            .devices
            .iter()
            .find(|device| device.id == metric.device_id)
    });
    let legend = match (device, metric) {
        (Some(device), Some(metric)) => format!("{} · {}", device.name, metric.name),
        (_, Some(metric)) => metric.name.clone(),
        _ => "Pinned measurement".into(),
    };
    let value = metric.map_or_else(
        || "Unavailable".into(),
        |metric| {
            metric
                .unit
                .format(metric.value, cx.app.config.performance.byte_unit)
        },
    );
    let color = device.map_or(theme.muted, |device| {
        device_color(theme, device.kind, cx.app.config.dark)
    });
    let available = metric.is_some_and(|metric| metric.value.is_some());
    let enabled = metric.is_some();
    let history: Vec<_> = model.history(id).into_iter().flatten().copied().collect();
    let bounds = axis_range_for(model, std::iter::once(id));
    let target = action(Act::Tile(key));
    let card = Rect::new(rect.x, rect.y + 5., rect.w, rect.h - 6.);
    // The held tile is a picture of the one being moved: it is named so and takes nothing.
    let name = if live {
        format!("{legend}: {value}")
    } else {
        format!(
            "Moving {}",
            metric.map_or("pinned measurement", |metric| metric.name.as_str())
        )
    };
    let description = if live {
        Description::new(Role::Button, rect)
            .target(target)
            .name(&name)
    } else {
        Description::new(Role::Text, rect).name(&name)
    };
    let (app, ui_state, faces, kit) = (&mut *cx.app, &mut *cx.ui, cx.f, cx.kit);
    cx.s.describe(description, |s| {
        let cx = Cx {
            s,
            app,
            ui: ui_state,
            t: theme,
            f: faces,
            kit,
        };
        let hovered = live && enabled && cx.s.feedback.hovered == Some(target);
        let focused = live && cx.s.feedback.focused == Some(target);
        let ground = if hovered {
            mixed(theme.fill, theme.panel, 110. / 255.)
        } else {
            theme.panel
        };
        cx.s.quad(
            card,
            7.,
            ink(if focused {
                theme.accent
            } else {
                mixed(color, ground, 150. / 255.)
            }),
        );
        cx.s.quad(card.inset(1., 1.), 6., ink(ground));
        cx.s.clip(card.inset(1., 1.), |s| {
            let mut cx = Cx {
                s,
                app: &mut *cx.app,
                ui: &mut *cx.ui,
                t: theme,
                f: faces,
                kit,
            };
            charts::sparkline(
                &mut cx,
                card.inset(1., 1.),
                identity(("quick-graph-line", id)),
                &history,
                bounds,
                color,
            );
        });
        Text::new(
            &value,
            16.,
            if available { theme.text } else { theme.muted },
        )
        .semibold()
        .center()
        .paint(cx.s, faces, card);
        // The legend sits on the tile's top edge, on a patch of the bar's ground.
        let room = (rect.w - 14.).max(0.);
        let label = Text::new(&legend, 9., theme.muted).center();
        let width = (label.width(faces) + 6.).min(room);
        let chip = Rect::new(rect.x + (rect.w - width) / 2., rect.y, width, 12.);
        cx.s.quad(chip, 0., ink(theme.panel));
        label.paint(cx.s, faces, chip.inset(3., 0.));
        if live {
            if enabled {
                cx.s.control_with_drag(rect, target, DragOffer::Any);
                cx.s.cursor(rect, xen::Cursor::Pointer);
            } else {
                cx.s.hit(rect, target);
            }
        } else {
            // The held tile keeps the drag: the slot it would land in can be slid out of the row's view.
            cx.s.control_with_drag(rect, target, DragOffer::Any);
        }
    });
}

/// Follow the pointer at `pointer`: the place the held tile would take if it were let go now.
fn follow(state: &mut State, pointer: (f32, f32)) {
    let Some(moving) = &mut state.moving else {
        return;
    };
    moving.pointer = pointer;
    let (x, y) = pointer;
    let row = state.row;
    let count = state.order.len();
    let beside = !state.scrolling && (x < row.x - WIDTH / 2. || x > row.x + row.w + WIDTH / 2.);
    moving.index = if beside || y < row.y - AWAY || y > row.y + row.h + AWAY {
        // Away from the row, the tile goes back to where it was.
        moving.from
    } else {
        let middle = x - moving.grab.0 + WIDTH / 2. - row.x + state.offset;
        ((middle / PITCH).floor().max(0.) as usize).min(count.saturating_sub(1))
    };
}

pub(in crate::window) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match (act, event) {
        (Act::Options, Event::Press) => {
            let (target, position) = menu_at(window);
            workspace_menu::show_at(window, target, position);
            true
        }
        (Act::Row, Event::Scroll(by)) => {
            let state = &mut window.ui.performance.quick;
            let count = state.order.len();
            let total = WIDTH * count as f32 + GAP * count.saturating_sub(1) as f32;
            let reach = (total - state.row.w).max(0.);
            let offset = match by {
                xen::Scroll::Lines(lines) => state.offset + lines * 40.,
                xen::Scroll::Pixels(pixels) => state.offset + pixels,
                xen::Scroll::Pages(pages) => state.offset + pages * state.row.w,
                xen::Scroll::Home => 0.,
                xen::Scroll::End => reach,
            }
            .clamp(0., reach);
            let moved = offset != state.offset;
            state.offset = offset;
            moved
        }
        (Act::Tile(key), Event::Press) => open(window, key),
        (Act::Tile(_), Event::Secondary { point }) => {
            workspace_menu::show_at(window, Target::QuickGraphs, [point.0, point.1]);
            true
        }
        (Act::Tile(key), Event::Drag(drag)) => {
            let scale = window.scale();
            let pointer = (drag.point.0 / scale, drag.point.1 / scale);
            let state = &mut window.ui.performance.quick;
            match drag.phase {
                DragPhase::Start => {
                    let Some(metric) = state.ids.get(&key).cloned() else {
                        return false;
                    };
                    let Some(from) = state.order.iter().position(|id| *id == metric) else {
                        return false;
                    };
                    // A single tile has nowhere to go: the drag is a press.
                    if state.order.len() < 2 {
                        return false;
                    }
                    let left = state.row.x - state.offset + from as f32 * PITCH;
                    state.moving = Some(Moving {
                        metric,
                        grab: (pointer.0 - left, pointer.1 - state.row.y),
                        start: pointer,
                        pointer,
                        from,
                        index: from,
                        active: false,
                    });
                    true
                }
                DragPhase::Move => {
                    let Some(moving) = &mut state.moving else {
                        return false;
                    };
                    if !moving.active
                        && (pointer.0 - moving.start.0).hypot(pointer.1 - moving.start.1) < SLOP
                    {
                        return true;
                    }
                    moving.active = true;
                    follow(state, pointer);
                    true
                }
                DragPhase::End => {
                    follow(state, pointer);
                    let Some(moving) = state.moving.take() else {
                        return false;
                    };
                    if moving.active {
                        commit(window, &moving.metric, moving.index);
                        true
                    } else {
                        // Let go where it was pressed: the drag took the press, which opens the tile.
                        open(window, key)
                    }
                }
                DragPhase::Cancel => {
                    state.moving = None;
                    true
                }
            }
        }
        _ => false,
    }
}

/// Open the tile's measurement on the Performance page.
fn open(window: &mut Window, key: u64) -> bool {
    let Some(metric) = window.ui.performance.quick.ids.get(&key).cloned() else {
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

fn commit(window: &mut Window, metric: &str, index: usize) {
    let Some(target) = window
        .ui
        .performance
        .quick
        .order
        .get(index)
        .filter(|target| *target != metric)
        .cloned()
    else {
        return;
    };
    let source = metric.to_owned();
    window.dispatch(move |app, ui| app.move_quick_graph(ui, &source, &target));
}

/// Alt with the Left or Right arrow moves a focused tile one place along the row.
pub(in crate::window) fn key(window: &mut Window, key: &Keystroke) -> bool {
    if key.key == KeyValue::Named(NamedKey::Escape)
        && window.ui.performance.quick.moving.take().is_some()
    {
        return true;
    }
    let Some(Action::Performance(super::Act::QuickGraphs(Act::Tile(tile)))) = window.ui.focus
    else {
        return false;
    };
    if !key.modifiers.alt() {
        return false;
    }
    let state = &window.ui.performance.quick;
    let Some(metric) = state.ids.get(&tile).cloned() else {
        return false;
    };
    let Some(from) = state.order.iter().position(|id| *id == metric) else {
        return false;
    };
    let index = match key.key {
        KeyValue::Named(NamedKey::ArrowLeft) if from > 0 => from - 1,
        KeyValue::Named(NamedKey::ArrowRight) if from + 1 < state.order.len() => from + 1,
        KeyValue::Named(NamedKey::ArrowLeft | NamedKey::ArrowRight) => return true,
        _ => return false,
    };
    commit(window, &metric, index);
    true
}

/// The menu of the quick graphs: the units, clearing them, and every device's measurements to pin, a device's list
/// opened by its heading (`open` holds the opened ones).
pub(in crate::window) fn menu_items(app: &Workbench, open: &HashSet<String>) -> Vec<Item> {
    let model = &app.performance_state.model;
    let theme = crate::window::paint::Palette::of(&app.config);
    let mut items = vec![
        Item::Heading("Apps toolbar graphs".into()),
        Item::Note("Memory and transfer units".into()),
        unit_choices(app),
    ];
    if let Some(error) = &app.performance_control.error {
        items.push(Item::Note(error.clone()));
        items.push(Item::Action {
            title: "Retry saving changes".into(),
            enabled: true,
            run: Box::new(|window| window.dispatch(|app, ui| app.finish_performance_edit(ui))),
        });
    }
    items.push(Item::Action {
        title: "Clear quick graphs".into(),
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
    if model.catalog().devices.is_empty() {
        items.push(Item::Note("Waiting for the first telemetry sample…".into()));
    }
    for device in &model.catalog().devices {
        let color: Rgb = device_color(theme, device.kind, app.config.dark);
        let expanded = open.contains(&device.id);
        let id = device.id.clone();
        items.push(Item::Group {
            title: device.name.clone(),
            description: device.description.clone(),
            color,
            open: expanded,
            run: Box::new(move |window| window.ui.workspace_menu.toggle_group(id)),
        });
        if !expanded {
            continue;
        }
        for metric in device.metrics.iter().filter_map(|id| model.metric(id)) {
            let pinned = app.config.performance.quick_graphs.contains(&metric.id);
            let id = metric.id.clone();
            items.push(Item::Metric {
                title: metric.name.clone(),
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
            (ByteUnit::Auto, "Automatic"),
            (ByteUnit::MiB, "MiB"),
            (ByteUnit::GiB, "GiB"),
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
