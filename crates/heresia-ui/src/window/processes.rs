//! The process list: groups, applications, their process forests and windows, with sortable, sized columns.
use super::{
    Action, Cx, Window,
    glyph::{self, Glyph},
    icons,
    paint::{Rgb, Text, ink, mixed},
    shell::identity,
    ui::{self, TipSide},
};
use crate::app::demand::Viewport;
use crate::app::process_view::{self, Column as GridColumn, HeaderAction};
use crate::config::{PROCESS_COLUMNS, Workspace};
use crate::locale::{t, tr};
use crate::{hierarchy, view};
use heresia_api::api::ProcessRef;
use heresia_core::{Application, ApplicationIcon, ProcessKey, ProcessRow};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use xen::{
    Description, DragPhase, Element, Event, KeyValue, Keystroke, ListState, NamedKey, Rect, Role,
    ScrollAxis,
};
use xen_kit::{Scrollbar, ScrollbarState};

pub(super) mod app_menu;
pub(super) mod context_actions;
pub(super) mod launch;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// A sortable column heading, by its core index.
    Sort(usize),
    /// The heading of a column, for its menu.
    Heading(usize),
    /// The heading of an extension's column, by the identity of its title.
    PluginHeading(u64),
    Group(hierarchy::Category),
    /// An application row, by the identity of its application id.
    /// The arrow of an application's row, where the row itself opens its page.
    Unfold(u64),
    Application(u64),
    Process(ProcessKey),
    /// The state sign at a process's icon, which names the state in its tooltip and is otherwise its row.
    State(ProcessKey),
    /// The same sign at an application's icon, for its main process, by the identity of its application id.
    ApplicationState(u64),
    Expand(ProcessKey),
    /// A chip of an application row, which shows its whole text as a tooltip.
    Badge(u64, u8),
    /// The list itself: scrolling, and the menu of the table.
    List,
    Bar,
    /// The list's sideways scrolling, and its bar.
    Columns,
    ColumnsBar,
    /// The handle at the end of a column, by its core index.
    Resize(usize),
    ClearFilters,
}

/// A process row being moved among its siblings.
#[derive(Clone, Copy)]
struct RowDrag {
    source: ProcessKey,
    pointer: (f32, f32),
}

/// What the list keeps between frames.
#[derive(Default)]
pub(super) struct State {
    list: ListState,
    extent: f32,
    bar: ScrollbarState,
    /// The last press on a process row, to tell a second press from a first.
    row_press: Option<(ProcessKey, Instant)>,
    /// The rows reported on screen, so the sampler reads those only.
    viewport: Option<Viewport>,
    /// A row a jump landed on, selected once the frame is composed.
    pub(super) select_after: Option<super::search::RowId>,
    /// The row the keyboard is on while a row has the keyboard: the arrows move it, the engine's focus stays.
    cursor: Option<ProcessKey>,
    /// The row the engine's focus was last seen on.
    focus_seen: Option<ProcessKey>,
    /// The cursor was set by pressing a row: the arrows go on from it although the engine shows no keyboard focus.
    pub(super) pressed: bool,
    /// A row to bring into view on the next frame, by its index.
    reveal: Option<usize>,
    drag: Option<RowDrag>,
    /// The list's body, row height and core column widths as last painted.
    body: Rect,
    row_height: f32,
    widths: [f32; PROCESS_COLUMNS],
    /// How far the columns are scrolled sideways.
    x: f32,
    /// The width of all the columns shown.
    total: f32,
    columns_bar: ScrollbarState,
}

impl State {
    /// Whether a row is being carried.
    #[cfg(test)]
    pub(super) fn carries(&self) -> bool {
        self.drag.is_some()
    }
}

#[cfg(test)]
impl State {
    /// Whether a process row is held for moving.
    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// How far the list is scrolled down.
    pub(super) fn scroll_offset(&self) -> f32 {
        self.list.offset()
    }
}

/// The process whose Properties panel is docked beside the list, if it is docked.
fn docked_selection(app: &crate::app::Workbench) -> Option<ProcessKey> {
    super::inspector::docked(app)
}

/// Whether the docked panel shows the lifecycle actions: they sit at the bottom of its Overview, where the notices
/// of the table would otherwise cover them.
pub(super) fn lifecycle_visible(app: &crate::app::Workbench) -> bool {
    app.config.last_workspace == Workspace::Processes
        && app.details.tab == crate::app::details::Tab::Overview
        && docked_selection(app).is_some()
}

fn numeric_column(index: usize) -> bool {
    matches!(index, 1..=4 | 8..=crate::config::THREADS_COLUMN)
}

/// The columns shown, in order, with their widths.
struct Columns {
    widths: [f32; PROCESS_COLUMNS],
    total: f32,
    order: Vec<GridColumn>,
}

impl Columns {
    fn visible(&self) -> impl Iterator<Item = &GridColumn> {
        self.order.iter().filter(|column| match column {
            GridColumn::Core(index) => self.widths[*index] > 0.,
            GridColumn::Plugin(_) => true,
        })
    }
    fn width(&self, column: &GridColumn) -> f32 {
        match column {
            GridColumn::Core(index) => self.widths[*index],
            GridColumn::Plugin(item) => item.width,
        }
    }
}

pub(super) fn screen(cx: &mut Cx, area: Rect) {
    let theme = cx.t;
    if let Some(moment) = cx.app.past.moment
        && cx.app.config.last_workspace == Workspace::Processes
    {
        // The page as it was: the recorded processes of that time take the place of the live list.
        report_viewport(cx, None);
        return super::past_view::screen(cx, area, moment);
    }
    let area = super::apps_heads::strip(cx, area);
    // The docked Properties panel takes the right of the page; the list has the rest.
    let area = super::inspector::dock(cx, area);
    if lifecycle_visible(cx.app) {
        // The docked panel's lifecycle actions sit in the page's corner: the notices float over the table instead.
        cx.ui.notices.area = Some(area);
    }
    let (widths, plugin) = cx.app.process_columns(area.w);
    let total = widths.iter().sum::<f32>();
    let order = cx.app.ordered_columns(plugin);
    let columns = Columns {
        widths,
        total,
        order,
    };
    cx.s.quad(area, 0., ink(theme.background));
    let focused_row = match cx.ui.focus {
        Some(Action::Processes(Act::Process(key))) => Some(key),
        _ => None,
    };
    let state = &mut cx.ui.processes;
    if focused_row != state.focus_seen {
        state.focus_seen = focused_row;
        if focused_row.is_some() {
            state.pressed = false;
            state.cursor = focused_row;
        }
    }
    if focused_row.is_none() && !state.pressed {
        state.cursor = None;
    }
    state.widths = columns.widths;
    state.total = columns.total;
    if cx.app.snapshot.sequence == 0 {
        ui::notice(
            cx,
            area,
            t!("Collecting process data"),
            t!("The process list will appear after the first system sample."),
        );
        report_viewport(cx, None);
        return;
    }
    if cx.app.display_rows.is_empty() {
        let title = t!("No matching processes");
        let button = t!("Clear filters");
        let button_w = ui::button_width(cx.f, button, 13.);
        let y = area.y + area.h / 2. - 30.;
        super::hero::emblem(cx, area, y);
        Text::new(title, 19., theme.text).title().center().paint(
            cx.s,
            cx.f,
            Rect::new(area.x, y, area.w, 22.),
        );
        let rect = Rect::new(area.x + (area.w - button_w) / 2., y + 30., button_w, 30.);
        ui::button(
            cx,
            Action::Processes(Act::ClearFilters),
            rect,
            button,
            false,
            true,
            theme.background,
        );
        report_viewport(cx, None);
        return;
    }
    let scale = cx.app.config.page_scale(Workspace::Processes);
    let header_height = 32. * scale;
    let header = Rect::new(area.x, area.y, area.w, header_height);
    let overflow = columns.total > area.w + 0.5;
    let lane_h = if overflow { 12. } else { 0. };
    let body = Rect::new(
        area.x,
        area.y + header_height,
        area.w,
        (area.h - header_height - lane_h).max(0.),
    );
    let reach = (columns.total - area.w).max(0.);
    let state = &mut cx.ui.processes;
    state.x = state.x.clamp(0., reach);
    let scrolled = super::reorder::edge_scroll(cx, super::reorder::Strip::Columns);
    if scrolled != 0. {
        let state = &mut cx.ui.processes;
        let before = state.x;
        state.x = (state.x + scrolled).clamp(0., reach);
        if state.x != before {
            cx.s.request_frame_in(Duration::from_millis(16));
        }
    }
    paint_header(cx, header, &columns, scale);
    let row_height = cx.app.config.row_density.height() * scale;
    paint_rows(cx, body, &columns, row_height, scale);
    if overflow {
        let lane = Rect::new(area.x, body.y + body.h, area.w, lane_h);
        let offset = cx.ui.processes.x;
        let kit = cx.kit;
        Scrollbar::new(
            Action::Processes(Act::ColumnsBar),
            &mut cx.ui.processes.columns_bar,
            area.w,
            columns.total,
            offset,
            kit,
        )
        .named(t!("Columns position"))
        .axis(ScrollAxis::Horizontal)
        .line_step(40.)
        .paint(cx.s, lane);
    }
}

fn paint_header(cx: &mut Cx, header: Rect, columns: &Columns, scale: f32) {
    use super::reorder::{self, KeyId, Strip};
    use crate::app::layout::Id;
    let theme = cx.t;
    cx.s.quad(header, 0., ink(theme.panel));
    let line = Rect::new(header.x, header.y + header.h - 1., header.w, 1.);
    let sort = cx.app.sort;
    let descending = cx.app.descending;
    let visible: Vec<&GridColumn> = columns.visible().collect();
    let items = visible
        .iter()
        .map(|column| match column {
            GridColumn::Core(index) => reorder::Item {
                id: KeyId::Column(Id::Core(*index)),
                action: Action::Processes(heading_act(*index)),
                title: process_view::column(*index).0.to_owned(),
                width: columns.width(column),
            },
            GridColumn::Plugin(item) => reorder::Item {
                id: KeyId::Column(Id::Plugin(item.reference())),
                action: Action::Processes(Act::PluginHeading(identity(&item.title))),
                title: item.title.clone(),
                width: item.width,
            },
        })
        .collect();
    let height = header.h - 1.;
    let order = reorder::register(
        cx,
        reorder::Layout {
            strip: Strip::Columns,
            items,
            left: header.x - cx.ui.processes.x,
            top: header.y,
            height,
            gap: 0.,
            viewport: (header.x, header.w),
            end: None,
        },
    );
    let placeholder = reorder::placeholder(cx, Strip::Columns);
    let mut x = header.x - cx.ui.processes.x;
    let mut cells = Vec::with_capacity(order.len());
    for index in order {
        let column = visible[index];
        let width = columns.width(column);
        cells.push((index, column, Rect::new(x, header.y, width, height)));
        x += width;
    }
    let faces = cx.f;
    cx.s.clip(header, |s| {
        let mut cx = Cx {
            s,
            app: cx.app,
            ui: cx.ui,
            t: cx.t,
            f: cx.f,
            kit: cx.kit,
        };
        for (index, column, cell) in cells {
            if placeholder == Some(index) {
                let title = match column {
                    GridColumn::Core(core) => process_view::column(*core).0.to_owned(),
                    GridColumn::Plugin(item) => item.title.clone(),
                };
                reorder::paint_placeholder(&mut cx, cell.inset(1., 2.), &title);
                continue;
            }
            match column {
                GridColumn::Plugin(item) => {
                    let id = Action::Processes(Act::PluginHeading(identity(&item.title)));
                    let focused = cx.s.feedback.focused == Some(id);
                    cx.s.describe(
                        Description::new(Role::Text, cell)
                            .target(id)
                            .name(&item.title),
                        |s| {
                            if focused {
                                s.quad(cell, 6., ink(theme.accent));
                                s.quad(cell.inset(1., 1.), 5., ink(theme.panel));
                            }
                            Text::new(&item.title, 12. * scale, theme.muted).paint(
                                s,
                                faces,
                                cell.inset(8., 0.),
                            );
                            s.control_with_drag(
                                cell,
                                id,
                                xen::DragOffer::Axis(ScrollAxis::Horizontal),
                            );
                        },
                    );
                }
                GridColumn::Core(index) => {
                    let index = *index;
                    let (title, action) = process_view::column(index);
                    let selected = action == Some(sort);
                    let id = Action::Processes(heading_act(index));
                    let face = Rect::new(cell.x, cell.y, (cell.w - 8.).max(0.), cell.h);
                    let hovered = action.is_some() && cx.s.feedback.hovered == Some(id);
                    let focused = cx.s.feedback.focused == Some(id);
                    cx.s.describe(
                        Description::new(Role::Button, face)
                            .target(id)
                            .value(xen::Value::Selected(selected))
                            .name(title),
                        |s| {
                            if hovered {
                                s.quad(face, 6., ink(theme.fill));
                            }
                            if focused {
                                s.quad(face, 6., ink(theme.accent));
                                s.quad(face.inset(1., 1.), 5., ink(theme.panel));
                            }
                            let arrow = if selected { 14. } else { 0. };
                            let label = Text::new(
                                title,
                                12. * scale,
                                if selected { theme.accent } else { theme.muted },
                            );
                            let label = if numeric_column(index) {
                                label.end()
                            } else {
                                label
                            };
                            label.paint(
                                s,
                                faces,
                                Rect::new(
                                    face.x + 8.,
                                    face.y,
                                    (face.w - 8. - arrow).max(0.),
                                    face.h,
                                ),
                            );
                            if selected {
                                Text::new(
                                    if descending { "▼" } else { "▲" },
                                    9. * scale,
                                    theme.accent,
                                )
                                .paint(
                                    s,
                                    faces,
                                    Rect::new(face.x + face.w - arrow, face.y, arrow, face.h),
                                );
                            }
                            s.control_with_drag(
                                face,
                                id,
                                xen::DragOffer::Axis(ScrollAxis::Horizontal),
                            );
                            if action.is_some() {
                                s.cursor(face, xen::Cursor::Pointer);
                            }
                        },
                    );
                    let handle = Rect::new(cell.x + cell.w - 8., cell.y, 8., cell.h);
                    ui::splitter(
                        &mut cx,
                        handle,
                        Action::Processes(Act::Resize(index)),
                        &t!("Resize {title} column", title = title),
                        theme.muted,
                    );
                }
            }
        }
    });
    ui::hairline(cx, line, theme.accent_at(78, theme.panel));
}

/// The target of a core column's heading: sortable headings sort, the others only open the menu.
fn heading_act(index: usize) -> Act {
    if process_view::column(index).1.is_some() {
        Act::Sort(index)
    } else {
        Act::Heading(index)
    }
}

/// Report which rows are on screen; a change wakes the update loop, which publishes the new demand.
fn report_viewport(cx: &mut Cx, viewport: Option<Viewport>) {
    if cx.ui.processes.viewport != viewport {
        cx.ui.processes.viewport = viewport;
        if cx.app.set_list_viewport(viewport) {
            cx.ui.wake = true;
        }
    }
}

fn paint_rows(cx: &mut Cx, body: Rect, columns: &Columns, row_height: f32, scale: f32) {
    let count = cx.app.display_rows.len();
    let list_id = Action::Processes(Act::List);
    // The bar overlays the right edge of the list, over its last column.
    let lane = Rect::new(body.x + body.w - 14., body.y, 14., body.h);
    cx.ui.processes.body = body;
    cx.ui.processes.row_height = row_height;
    let mut state = std::mem::take(&mut cx.ui.processes.list);
    let geometry = super::search::ListGeometry {
        offset: state.offset(),
        height: body.h,
        row_height,
    };
    if let Some((offset, select)) = super::search::apply_process_scroll(cx, geometry) {
        state.fit(body.h, count as f32 * row_height, row_height);
        state.scroll_to(offset);
        if select.is_some() {
            cx.ui.processes.select_after = select;
        }
    }
    if let Some(index) = cx.ui.processes.reveal.take() {
        state.fit(body.h, count as f32 * row_height, row_height);
        let top = index as f32 * row_height;
        state.reveal(top..top + row_height);
    }
    // A moved row scrolls the list while it is held near either end.
    let mut drop = None;
    if let Some(drag) = cx.ui.processes.drag {
        let (x, y) = drag.pointer;
        if (body.x..body.x + body.w).contains(&x)
            && (body.y - 24.0..body.y + body.h + 24.).contains(&y)
        {
            let edge = (body.h / 5.).min(28.);
            let speed = if y < body.y + edge {
                -8.
            } else if y > body.y + body.h - edge {
                8.
            } else {
                0.
            };
            if speed != 0. {
                state.fit(body.h, count as f32 * row_height, row_height);
                if state.scroll(xen::Scroll::Pixels(speed)) {
                    cx.s.request_frame_in(Duration::from_millis(16));
                }
            }
        }
        drop = row_slot(drag.pointer, body, state.offset(), row_height)
            .and_then(|slot| RowDrop::at(cx.app, drag.source, slot));
    }
    cx.ui.search.process.list = Some(super::search::ListGeometry {
        offset: state.offset(),
        ..geometry
    });
    let shift = cx.ui.processes.x;
    cx.s.on_scroll_axis(
        body,
        Action::Processes(Act::Columns),
        ScrollAxis::Horizontal,
    );
    state.paint(
        cx.s,
        body,
        count,
        row_height,
        list_id,
        |s, index, bounds| {
            let mut inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            let index = drop.map_or(index, |drop: RowDrop| drop.preview_index(index));
            let bounds = Rect::new(bounds.x - shift, bounds.y, bounds.w + shift, bounds.h);
            paint_row(&mut inner, index, bounds, columns, scale);
        },
    );
    let offset = state.offset();
    cx.ui.processes.list = state;
    let first = (offset.max(0.) / row_height) as usize;
    let rows = (body.h / row_height).ceil() as usize + 1;
    report_viewport(cx, Some(Viewport { first, rows }));
    let extent = count as f32 * row_height;
    cx.ui.processes.extent = extent;
    let kit = cx.kit;
    Scrollbar::new(
        Action::Processes(Act::Bar),
        &mut cx.ui.processes.bar,
        body.h,
        extent,
        offset,
        kit,
    )
    .named(t!("Processes position"))
    .line_step(row_height)
    .paint(cx.s, lane);
    if let Some(drag) = cx.ui.processes.drag {
        paint_moving_row(cx, drag);
    }
}

/// The name of the moved process beside the pointer.
fn paint_moving_row(cx: &mut Cx, drag: RowDrag) {
    let Some(process) = cx
        .app
        .snapshot
        .processes
        .iter()
        .find(|row| row.key == drag.source)
    else {
        return;
    };
    let theme = cx.t;
    let rect = Rect::new(drag.pointer.0 + 12., drag.pointer.1 + 12., 230., 34.);
    let name = process.name.clone();
    let faces = cx.f;
    cx.s.describe(
        Description::new(Role::Text, rect).name(&t!("Moving process {name}", name = name)),
        |s| {
            s.quad(rect, 8., ink(theme.accent_at(90, theme.panel)));
            s.quad(rect.inset(1., 1.), 7., ink(theme.panel));
            Text::new(&name, 13., theme.text)
                .semibold()
                .paint(s, faces, rect.inset(12., 0.));
        },
    );
}

/// A pointer over the body of the list, as a fractional row of the whole list.
fn row_slot((x, y): (f32, f32), body: Rect, offset: f32, row_height: f32) -> Option<f32> {
    ((body.x..body.x + body.w).contains(&x) && (body.y..body.y + body.h).contains(&y))
        .then(|| (y - body.y + offset) / row_height)
}

/// Where a moved row would land: before or after a sibling, with the moved subtree's span in the display list.
#[derive(Clone, Copy, PartialEq, Debug)]
struct RowDrop {
    target: ProcessKey,
    after: bool,
    from: usize,
    len: usize,
    boundary: usize,
}

impl RowDrop {
    fn at(app: &crate::app::Workbench, source: ProcessKey, slot: f32) -> Option<Self> {
        if slot < 0. {
            return None;
        }
        let display = &app.display_rows;
        let hierarchy::DisplayRow::Process(target) = *display.get(slot as usize)? else {
            return None;
        };
        let target_key = app.snapshot.processes[app.rows[target]].key;
        if target_key == source {
            return None;
        }
        let (from, source_row) = display.iter().enumerate().find_map(|(i, row)| match row {
            hierarchy::DisplayRow::Process(row)
                if app.snapshot.processes[app.rows[*row]].key == source =>
            {
                Some((i, *row))
            }
            _ => None,
        })?;
        if app.siblings[source_row] != app.siblings[target] {
            return None;
        }
        let end = |index: usize, row: usize| {
            index
                + 1
                + display[index + 1..]
                    .iter()
                    .take_while(|entry| match entry {
                        hierarchy::DisplayRow::Process(child) => {
                            app.depths[*child] > app.depths[row]
                        }
                        hierarchy::DisplayRow::Window { process, .. } => {
                            app.depths[*process] >= app.depths[row]
                        }
                        _ => false,
                    })
                    .count()
        };
        let after = slot.fract() >= 0.5;
        let target_index = slot as usize;
        let boundary = if after {
            end(target_index, target)
        } else {
            target_index
        };
        let len = end(from, source_row) - from;
        (boundary != from && boundary != from + len).then_some(Self {
            target: target_key,
            after,
            from,
            len,
            boundary,
        })
    }

    /// The display row painted at `index` while the moved rows are shown where they would land.
    fn preview_index(self, index: usize) -> usize {
        let Self {
            from,
            len,
            boundary,
            ..
        } = self;
        if boundary < from {
            if (boundary..boundary + len).contains(&index) {
                return from + index - boundary;
            }
            if (boundary + len..from + len).contains(&index) {
                return index - len;
            }
        } else {
            if (from..boundary - len).contains(&index) {
                return index + len;
            }
            if (boundary - len..boundary).contains(&index) {
                return from + index - (boundary - len);
            }
        }
        index
    }
}

/// The fill of a row, inset and rounded: the accent wash of a selection, a subtler neutral
/// for hover, nothing at rest. A small accent bar is the second cue.
pub(super) fn row_highlight(cx: &mut Cx, row: Rect, selected: bool, hovered: bool) {
    let theme = cx.t;
    let fill = if selected {
        theme.selected
    } else if hovered {
        theme.hover
    } else {
        return;
    };
    let highlight = Rect::new(
        row.x + 4.,
        row.y + 1.,
        (row.w - 8.).max(0.),
        (row.h - 2.).max(0.),
    );
    cx.s.quad(highlight, 8., ink(fill));
    if selected {
        cx.s.quad(
            Rect::new(highlight.x, highlight.y, 3., highlight.h),
            2.,
            ink(theme.accent),
        );
    }
}

pub(super) fn divider(cx: &mut Cx, row: Rect, alpha: u8) {
    let theme = cx.t;
    let line = Rect::new(row.x, row.y + row.h - 1., row.w, 1.);
    cx.s.quad(line, 0., ink(theme.muted_at(alpha, theme.background)));
}

pub(super) fn cell(cx: &mut Cx, rect: Rect, text: &str, color: Rgb, numeric: bool, scale: f32) {
    let mut label = Text::new(text, 12. * scale, color);
    if numeric {
        label = label.end();
    }
    let inner = Rect::new(rect.x + 8., rect.y, (rect.w - 16.).max(0.), rect.h);
    if numeric && let Some(mono) = super::fonts::system().and_then(|system| system.mono.as_ref()) {
        let fitted =
            cx.f.clamp(text, 12. * scale, super::paint::Weight::Normal, inner.w, 1);
        mono.label(&fitted, 12. * scale, ink(color))
            .align(xen::Align::End)
            .paint(cx.s, inner);
        return;
    }
    label.paint(cx.s, cx.f, inner);
}

fn paint_row(cx: &mut Cx, index: usize, bounds: Rect, columns: &Columns, scale: f32) {
    let theme = cx.t;
    // The list may ask for the last visible row of the preceding projection.
    let Some(row) = cx.app.display_rows.get(index).copied() else {
        return;
    };
    let line = Rect::new(bounds.x, bounds.y, columns.total.max(bounds.w), bounds.h);
    match row {
        hierarchy::DisplayRow::Group { category, count } => {
            cx.s.quad(line, 0., ink(theme.panel));
            let collapsed = cx.app.collapsed_groups[category as usize];
            let title = format!(
                "{} {} · {count}",
                if collapsed { "▸" } else { "▾" },
                tr(category.label())
            );
            let width = ui::button_width(cx.f, &title, 13. * scale);
            let rect = Rect::new(line.x + 4., line.y + 2., width, line.h - 4.);
            ui::sized_button(
                cx,
                Action::Processes(Act::Group(category)),
                rect,
                &title,
                false,
                true,
                13. * scale,
                theme.panel,
            );
        }
        hierarchy::DisplayRow::Window { process, index } => {
            let key = cx.app.snapshot.processes[cx.app.rows[process]].key;
            let Some(title) = cx
                .app
                .snapshot
                .applications
                .window_titles
                .get(&key)
                .and_then(|titles| titles.get(index))
            else {
                return;
            };
            let title = if title.is_empty() {
                t!("Window {value}", value = index + 1)
            } else {
                title.clone()
            };
            let depth = (cx.app.depths[process].min(16) as f32 * 17. + 37.)
                .min(columns.widths[0] - 48.)
                .max(0.);
            let name = t!("Window: {title}", title = title);
            let faces = cx.f;
            cx.s.describe(Description::new(Role::Text, line).name(&name), |s| {
                let x = line.x + 8. + depth;
                let size = 14. * scale;
                let picture = Rect::new(x, line.y + (line.h - size) / 2., size, size);
                Glyph::Window.paint_mono(s, picture, theme.muted);
                let room = (columns.widths[0] - 16. - depth - size - 5.).max(0.);
                Text::new(&title, 12. * scale, theme.muted).paint(
                    s,
                    faces,
                    Rect::new(x + size + 5., line.y, room, line.h),
                );
            });
        }
        hierarchy::DisplayRow::Application { entry, .. } => {
            application_row(cx, line, entry, columns, scale);
        }
        hierarchy::DisplayRow::Process(row) => {
            process_row(cx, line, row, columns, scale);
        }
    }
}

fn application_row(cx: &mut Cx, line: Rect, entry: usize, columns: &Columns, scale: f32) {
    let theme = cx.t;
    let application = &cx.app.snapshot.applications.entries[entry];
    let id = Action::Processes(Act::Application(identity(&application.id)));
    let hovered = cx.s.feedback.hovered == Some(id);
    let focused = cx.s.feedback.focused == Some(id);
    let selected = cx.app.selected.is_none()
        && cx.app.selected_app.as_deref() == Some(application.id.as_str());
    cx.s.quad(line, 0., ink(theme.background));
    row_highlight(cx, line, selected, hovered);
    if cx.ui.phone.on {
        memory_thread(cx, line, entry);
    } else {
        divider(cx, line, 36);
    }
    let application = &cx.app.snapshot.applications.entries[entry];
    let state = if cx.app.config.show_process_status_badges {
        cx.app
            .snapshot
            .processes
            .iter()
            .find(|process| process.key == application.root)
            .map(|process| process.status.clone())
    } else {
        None
    };
    let expanded = cx.app.application_expanded(&application.id);
    let name = format!(
        "{} {}",
        if expanded {
            t!("Collapse")
        } else {
            t!("Expand")
        },
        application.name
    );
    let services: Vec<String> = cx
        .app
        .linked_services(entry)
        .into_iter()
        .map(|linked| linked.id.name)
        .collect();
    let tags: Vec<(String, String)> = cx
        .app
        .extension_view()
        .application_tags(&application.id)
        .into_iter()
        .map(|(text, author)| (text.to_owned(), author.to_owned()))
        .collect();
    let application = cx.app.snapshot.applications.entries[entry].clone();
    let cpu_ready = cx.app.snapshot.cpu_ready;
    let mut x = line.x;
    cx.s.describe(
        Description::new(Role::ListItem, line)
            .target(id)
            .name(&name),
        |s| {
            let mut cx = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            cx.s.control(line, id);
            if cx.ui.phone.on && crate::app::installed::offered(cx.app) {
                let arrow = Rect::new(line.x, line.y, 40. * scale, line.h);
                let unfold = Action::Processes(Act::Unfold(identity(&application.id)));
                cx.s.control(arrow, unfold);
            }
            for column in columns.visible() {
                let width = columns.width(column);
                let rect = Rect::new(x, line.y, width, line.h);
                x += width;
                let index = match column {
                    GridColumn::Core(index) => *index,
                    GridColumn::Plugin(_) => {
                        cell(&mut cx, rect, "—", theme.muted, false, scale);
                        continue;
                    }
                };
                if index == 0 {
                    name_of_application(
                        &mut cx,
                        rect,
                        &application,
                        expanded,
                        state.as_deref(),
                        &services,
                        &tags,
                        scale,
                    );
                    continue;
                }
                let value = application_value(&application, index, cpu_ready);
                let text = value.as_deref().unwrap_or("—");
                if let Some(metric) = graphed_metric(cx.app, index) {
                    let history = cx.app.recent.application(&application.id, metric);
                    let current =
                        heresia_core::history::application_readings(&cx.app.snapshot, &application)
                            [metric as usize];
                    let graph = identity(("application-graph", &application.id, metric as u8));
                    let whole = column_whole(&cx.app.snapshot, metric);
                    graph_cell(
                        &mut cx, rect, text, graph, &history, current, whole, metric, scale,
                    );
                    continue;
                }
                cell(
                    &mut cx,
                    rect,
                    text,
                    theme.text,
                    numeric_column(index),
                    scale,
                );
            }
        },
    );
    if focused {
        cx.s.quad(Rect::new(line.x, line.y, 2., line.h), 0., ink(theme.accent));
    }
}

/// On a phone, where there is no room for graphs in the rows: a thread under the application, as long as its memory beside
/// that of the largest one.
fn memory_thread(cx: &mut Cx, line: Rect, entry: usize) {
    let theme = cx.t;
    let memory = |application: &Application| {
        (application.usage.as_ref()).and_then(|usage| usage.memory_bytes)
    };
    let entries = &cx.app.snapshot.applications.entries;
    let most = entries.iter().filter_map(memory).max().unwrap_or(0);
    let share = memory(&entries[entry]).map_or(0., |own| own as f32 / most.max(1) as f32);
    let shown = cx.ui.processes.body.w.min(line.w);
    let track = Rect::new(line.x + 46., line.y + line.h - 3., shown - 58., 2.);
    cx.s.quad(track, 1., ink(theme.muted_at(38, theme.background)));
    let own = Rect::new(track.x, track.y, track.w * share.clamp(0., 1.), track.h);
    if own.w >= 1. {
        cx.s.quad(
            own,
            1.,
            ink(super::paint::mixed(theme.accent, theme.background, 0.75)),
        );
    }
}

/// The application's measured usage in a column, `+` where not every process was measured.
fn application_value(application: &Application, index: usize, cpu_ready: bool) -> Option<String> {
    let usage = application.usage.as_ref()?;
    let partial = |measured: usize, mut text: String| {
        if measured < usage.processes {
            text.push('+');
        }
        text
    };
    let io = |value: u64| partial(usage.io_measured_processes, view::bytes(value));
    match index {
        2 if cpu_ready => Some(format!("{:.2}", usage.cpu_percent)),
        3 => usage
            .memory_bytes
            .map(|value| partial(usage.memory_measured_processes, view::bytes(value))),
        4 => usage
            .read_bytes
            .zip(usage.write_bytes)
            .map(|(read, write)| io(read.saturating_add(write))),
        8 => usage
            .gpu_percent
            .map(|value| partial(usage.gpu_measured_processes, format!("{value:.2}"))),
        9 => usage
            .gpu_memory_bytes
            .map(|value| partial(usage.gpu_memory_measured_processes, view::bytes(value))),
        10 => usage.read_bytes.map(io),
        11 => usage.write_bytes.map(io),
        crate::config::THREADS_COLUMN => usage
            .thread_count
            .map(|value| partial(usage.thread_count_measured_processes, value.to_string())),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn name_of_application(
    cx: &mut Cx,
    rect: Rect,
    application: &Application,
    expanded: bool,
    state: Option<&str>,
    services: &[String],
    tags: &[(String, String)],
    scale: f32,
) {
    let theme = cx.t;
    let mut x = rect.x + 6.;
    let arrow = 16. * scale;
    Text::new(if expanded { "▾" } else { "▸" }, 16. * scale, theme.muted).paint(
        cx.s,
        cx.f,
        Rect::new(x, rect.y, arrow, rect.h),
    );
    x += arrow + 4.;
    let icon = RowIcon::new(application.icon.as_ref(), Glyph::Program, scale);
    let sign = Action::Processes(Act::ApplicationState(identity(&application.id)));
    with_state(
        cx,
        Rect::new(x, rect.y, 0., rect.h),
        &icon,
        state,
        (t!("Main process state"), sign),
        scale,
    );
    x += (glyph::ROW_SIZE + STATE_OVERHANG) * scale + 4.;
    let chips = usize::from(!services.is_empty())
        + usize::from(!tags.is_empty())
        + usize::from(application.profile.is_some());
    let chip_width = if chips < 2 {
        (rect.w * 0.4).clamp(32., 170.)
    } else {
        (rect.w * 0.27).clamp(26., 120.)
    };
    let mut badges: Vec<(String, String, Rgb)> = Vec::new();
    if let Some(profile) = &application.profile {
        let full = t!("Runs in another profile: {profile}", profile = profile);
        let number = super::profile_mark::number(&application.id).unwrap_or(0);
        badges.push((
            profile.clone(),
            full,
            super::profile_mark::color(theme, number),
        ));
    }
    if let Some((text, full)) = service_badge(services) {
        badges.push((text, full, theme.accent));
    }
    if let Some((text, full)) = tag_badge(tags) {
        badges.push((text, full, theme.text));
    }
    let badge_widths: Vec<f32> = badges
        .iter()
        .map(|(text, ..)| {
            (cx.f.width(text, 10., super::paint::Weight::Normal) + 12.).min(chip_width)
        })
        .collect();
    let badges_total: f32 = badge_widths.iter().map(|w| w + 4.).sum();
    let right = rect.x + rect.w - 6.;
    let name_w = (right - x - badges_total).max(0.);
    Text::new(&application.name, 13. * scale, theme.text).paint(
        cx.s,
        cx.f,
        Rect::new(x, rect.y, name_w, rect.h),
    );
    let mut bx = x
        + name_w.min(cx.f.width(&application.name, 13. * scale, super::paint::Weight::Normal))
        + 4.;
    for (index, ((text, full, color), width)) in badges.iter().zip(badge_widths).enumerate() {
        let chip = Rect::new(bx, rect.y + (rect.h - 16.) / 2., width, 16.);
        bx += width + 4.;
        cx.s.quad(
            chip,
            8.,
            ink(super::paint::mixed(*color, theme.background, 110. / 255.)),
        );
        cx.s.quad(chip.inset(1., 1.), 7., ink(theme.background));
        Text::new(text, 10., *color).paint(cx.s, cx.f, chip.inset(6., 0.));
        let tip_id = Action::Processes(Act::Badge(identity(&application.id), index as u8));
        cx.s.hit(chip, tip_id);
        ui::pointer_tip(cx, tip_id, chip, full, TipSide::Below, true);
    }
}

/// Show short service names in the chip and full unit names in its tooltip.
fn service_badge(services: &[String]) -> Option<(String, String)> {
    let text = match services {
        [] => return None,
        [one] => short_unit(one).to_owned(),
        many => t!("{many} services", many = many.len()),
    };
    Some((
        text,
        t!("Runs as service: {value}", value = services.join(", ")),
    ))
}

fn tag_badge(tags: &[(String, String)]) -> Option<(String, String)> {
    use std::fmt::Write;
    const MAX_DETAILS: usize = 4;
    let ((first, author), rest) = tags.split_first()?;
    let mut full = t!(
        "Extension tags:\n{first} — {author}",
        first = first,
        author = author
    );
    for (text, author) in rest.iter().take(MAX_DETAILS - 1) {
        let _ = write!(full, "\n{text} — {author}");
    }
    let count = tags.len();
    if count > MAX_DETAILS {
        let _ = write!(full, "\n+{} more", count - MAX_DETAILS);
    }
    let text = if count == 1 {
        first.clone()
    } else {
        t!("{count} tags", count = count)
    };
    Some((text, full))
}

/// A unit name as people read it: without `.service`, without the D-Bus activation prefix
/// (`dbus-:1.3-org.gnome.Nautilus@1` is `org.gnome.Nautilus`) and without a numeric instance.
fn short_unit(name: &str) -> &str {
    let name = name.strip_suffix(".service").unwrap_or(name);
    let name = name
        .strip_prefix("dbus-:")
        .and_then(|rest| rest.split_once('-'))
        .map_or(name, |(_, bus_name)| bus_name);
    // A component of an application on Android: the application is the row itself.
    let name = name
        .split_once('/')
        .map_or(name, |(_, class)| class.rsplit('.').next().unwrap_or(class));
    match name.rsplit_once('@') {
        Some((base, instance))
            if !base.is_empty()
                && !instance.is_empty()
                && instance.bytes().all(|b| b.is_ascii_digit()) =>
        {
            base
        }
        _ => name,
    }
}

fn process_row(cx: &mut Cx, line: Rect, row: usize, columns: &Columns, scale: f32) {
    let theme = cx.t;
    let process_index = cx.app.rows[row];
    let key = cx.app.snapshot.processes[process_index].key;
    let id = Action::Processes(Act::Process(key));
    let hovered = cx.s.feedback.hovered == Some(id);
    // The keyboard's row, which the arrows move without moving the engine's focus.
    let selected = cx.app.selected == Some(key);
    // Marked when the engine shows the keyboard, or when the arrows moved it off the selection.
    let focused = cx.ui.processes.cursor == Some(key) && (!cx.ui.processes.pressed || !selected);
    cx.s.quad(line, 0., ink(theme.background));
    row_highlight(cx, line, selected, hovered);
    divider(cx, line, 22);
    let publisher = (columns.widths[6] > 0.).then(|| {
        let app = &mut *cx.app;
        let available = app.detail_jobs.is_some();
        app.publishers
            .text(&app.snapshot.processes[process_index], available)
    });
    let app = &*cx.app;
    let process = &app.snapshot.processes[process_index];
    let reference = ProcessRef {
        pid: key.pid,
        start: key.start_time,
    };
    let unknown = || "—".to_owned();
    let mut cells: Vec<(Rect, CellValue)> = Vec::new();
    let mut x = line.x;
    let mut publisher = publisher;
    for column in columns.visible() {
        let width = columns.width(column);
        let rect = Rect::new(x, line.y, width, line.h);
        x += width;
        let index = match column {
            GridColumn::Plugin(column) => {
                let value = app
                    .extension_view()
                    .cell(&column.plugin, &column.item, &reference);
                cells.push((
                    rect,
                    CellValue::Text {
                        text: value.map_or_else(unknown, |value| value.text.clone()),
                        color: value
                            .and_then(|value| value.tone)
                            .map_or(theme.muted, |tone| super::paint::tone(theme, tone)),
                        numeric: false,
                    },
                ));
                continue;
            }
            GridColumn::Core(0) => {
                let application = app.apps[row]
                    .entry()
                    .map(|entry| &app.snapshot.applications.entries[entry]);
                cells.push((
                    rect,
                    CellValue::Name {
                        text: process.name.clone(),
                        depth: (app.depths[row].min(16) as f32 * 17.)
                            .min(columns.widths[0] - 85.)
                            .max(0.),
                        expanded: app.branches[row].then(|| !app.process_collapsed(&key)),
                        icon: RowIcon::for_process(
                            process,
                            application,
                            app.snapshot.applications.window_icons.get(&key),
                            scale,
                        ),
                        via_service: app.is_via_service(key),
                        window_count: app
                            .snapshot
                            .applications
                            .window_titles
                            .get(&key)
                            .map_or(0, Vec::len),
                        status: app
                            .config
                            .show_process_status_badges
                            .then(|| process.status.clone()),
                    },
                ));
                continue;
            }
            GridColumn::Core(index) => *index,
        };
        let text = match index {
            1 => key.pid.to_string(),
            2 if app.snapshot.cpu_ready => format!("{:.2}", process.cpu_percent),
            2 => unknown(),
            3 => process.memory_bytes.map_or_else(unknown, view::bytes),
            4 => process
                .read_bytes
                .zip(process.write_bytes)
                .map_or_else(unknown, |(read, write)| {
                    view::bytes(read.saturating_add(write))
                }),
            6 => publisher.take().unwrap_or_default(),
            8 => process
                .gpu
                .percent
                .map_or_else(unknown, |value| format!("{value:.2}")),
            9 => process.gpu.memory_bytes.map_or_else(unknown, view::bytes),
            10 => process.read_bytes.map_or_else(unknown, view::bytes),
            11 => process.write_bytes.map_or_else(unknown, view::bytes),
            12 => process
                .parent_pid
                .map_or_else(unknown, |pid| pid.to_string()),
            13 => view::process_uptime(key.start_time, app.snapshot.unix_millis)
                .unwrap_or_else(unknown),
            crate::config::THREADS_COLUMN => process
                .thread_count
                .map_or_else(unknown, |count| count.to_string()),
            _ => unknown(),
        };
        if let Some(metric) = graphed_metric(app, index) {
            cells.push((
                rect,
                CellValue::Graph {
                    text,
                    id: identity(("process-graph", key.pid, key.start_time, metric as u8)),
                    history: app.recent.process(key, metric),
                    current: heresia_core::history::process_readings(&app.snapshot, process)
                        [metric as usize],
                    whole: column_whole(&app.snapshot, metric),
                    metric,
                },
            ));
            continue;
        }
        cells.push((
            rect,
            CellValue::Text {
                text,
                color: theme.text,
                numeric: numeric_column(index),
            },
        ));
    }
    let name = process.name.clone();
    cx.s.describe(
        Description::new(Role::ListItem, line)
            .target(id)
            .value(xen::Value::Selected(selected))
            .name(&name),
        |s| {
            let mut cx = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            cx.s.control_with_drag(line, id, xen::DragOffer::Axis(ScrollAxis::Vertical));
            for (rect, value) in cells {
                match value {
                    CellValue::Text {
                        text,
                        color,
                        numeric,
                    } => cell(&mut cx, rect, &text, color, numeric, scale),
                    CellValue::Graph {
                        text,
                        id,
                        history,
                        current,
                        whole,
                        metric,
                    } => graph_cell(
                        &mut cx, rect, &text, id, &history, current, whole, metric, scale,
                    ),
                    CellValue::Name {
                        text,
                        depth,
                        expanded,
                        icon,
                        via_service,
                        window_count,
                        status,
                    } => name_cell(
                        &mut cx,
                        rect,
                        key,
                        &text,
                        depth,
                        expanded,
                        &icon,
                        via_service,
                        window_count,
                        status.as_deref(),
                        scale,
                    ),
                }
            }
        },
    );
    if focused {
        cx.s.quad(Rect::new(line.x, line.y, 2., line.h), 0., ink(theme.accent));
    }
}

enum CellValue {
    Name {
        text: String,
        depth: f32,
        expanded: Option<bool>,
        icon: RowIcon,
        via_service: bool,
        window_count: usize,
        status: Option<String>,
    },
    Text {
        text: String,
        color: Rgb,
        numeric: bool,
    },
    /// A measured value over a graph of its last samples.
    Graph {
        text: String,
        id: u64,
        history: Vec<heresia_core::performance::Sample>,
        current: Option<f64>,
        /// What a full graph stands for: see [`column_whole`].
        whole: Option<f64>,
        metric: crate::config::ProcessMetric,
    },
}

/// What a full graph stands for in a column, so that the rows of one column are read against each other and
/// against the machine, not each against its own highest sample: all of the processor or of a graphics card for
/// the two percentages, the machine's memory, the memory of its graphics cards where they say how much they have,
/// and for a measure with no such whole (transfer, threads, graphics memory of a card that does not say) the
/// highest value any process has now.
fn column_whole(
    snapshot: &heresia_core::Snapshot,
    metric: crate::config::ProcessMetric,
) -> Option<f64> {
    use crate::config::ProcessMetric;
    let highest = || {
        snapshot
            .processes
            .iter()
            .filter_map(|row| {
                heresia_core::history::process_readings(snapshot, row)[metric as usize]
            })
            .reduce(f64::max)
    };
    match metric {
        ProcessMetric::Cpu | ProcessMetric::Gpu => Some(100.),
        ProcessMetric::Memory => Some(snapshot.memory_total as f64)
            .filter(|total| *total > 0.)
            .or_else(highest),
        ProcessMetric::GpuMemory => Some(
            snapshot
                .hardware
                .gpus
                .iter()
                .filter_map(|gpu| gpu.vram_total)
                .sum::<u64>() as f64,
        )
        .filter(|total| *total > 0.)
        // A card that does not say how much it has: a quarter of a gibibyte at least, so a few mebibytes are not a
        // full graph.
        .or_else(|| highest().map(|top| top.max(256. * 1024. * 1024.))),
        // Measures with no whole of their own: the highest now, never below a floor that stands for a busy process,
        // so that the one row that leads with a trickle (a kibibyte, a thread or two) does not fill its graph.
        ProcessMetric::Io => highest().map(|top| top.max(1024. * 1024.)),
        ProcessMetric::Threads => highest().map(|top| top.max(64.)),
    }
}

/// The measure the column `index` graphs, when the person chose to see it as a graph.
fn graphed_metric(
    app: &crate::app::Workbench,
    index: usize,
) -> Option<crate::config::ProcessMetric> {
    crate::config::process_column_metric(index).filter(|_| app.config.process_column_graphed(index))
}

/// A cell that shows its value over a graph of the last samples, as a pinned measurement's tile does: the line
/// in the measure's colour on a card, the value read on it.
#[allow(clippy::too_many_arguments)]
fn graph_cell(
    cx: &mut Cx,
    rect: Rect,
    text: &str,
    id: u64,
    history: &[heresia_core::performance::Sample],
    current: Option<f64>,
    whole: Option<f64>,
    metric: crate::config::ProcessMetric,
    scale: f32,
) {
    let theme = cx.t;
    let (_, color) = super::inspector::metric_look(theme, metric);
    // Never below what this row itself reached: a line is not cut off by a whole that fell meanwhile.
    let own = super::charts::bounds(history, current, None);
    let bounds = match (whole, own) {
        (Some(whole), Some((low, high))) => Some((low, high.max(whole))),
        (Some(whole), None) => Some((0., whole.max(1.))),
        (None, own) => own,
    };
    let card = rect.inset(3., (rect.h * 0.12).round().max(2.));
    let ground = theme.background;
    super::charts::card(
        cx.s,
        &mut cx.ui.charts,
        card,
        6.,
        (mixed(color, ground, 110. / 255.), ground),
        id,
        history,
        bounds,
        color,
    );
    cell(cx, card, text, theme.text, true, scale);
}

#[allow(clippy::too_many_arguments)]
fn name_cell(
    cx: &mut Cx,
    rect: Rect,
    key: ProcessKey,
    text: &str,
    depth: f32,
    expanded: Option<bool>,
    icon: &RowIcon,
    via_service: bool,
    window_count: usize,
    status: Option<&str>,
    scale: f32,
) {
    let theme = cx.t;
    cx.s.clip(rect, |s| {
        let mut cx = Cx {
            s,
            app: cx.app,
            ui: cx.ui,
            t: cx.t,
            f: cx.f,
            kit: cx.kit,
        };
        let mut x = rect.x + depth + 6.;
        let toggle = 20. * scale;
        if let Some(expanded) = expanded {
            let button = Rect::new(x, rect.y + (rect.h - toggle) / 2., toggle, toggle);
            let id = Action::Processes(Act::Expand(key));
            if cx.s.feedback.hovered == Some(id) {
                cx.s.quad(button, 6., ink(theme.fill));
            }
            Text::new(if expanded { "▾" } else { "▸" }, 16. * scale, theme.muted)
                .center()
                .paint(cx.s, cx.f, button);
            cx.s.describe(
                Description::new(Role::Button, button)
                    .target(id)
                    .name(if expanded {
                        t!("Collapse")
                    } else {
                        t!("Expand")
                    }),
                |s| s.hit(button, id),
            );
        }
        x += toggle;
        let sign = Action::Processes(Act::State(key));
        with_state(
            &mut cx,
            Rect::new(x, rect.y, 0., rect.h),
            icon,
            status,
            (t!("State"), sign),
            scale,
        );
        x += (glyph::ROW_SIZE + STATE_OVERHANG) * scale;
        let mut trailing: Vec<String> = Vec::new();
        if window_count != 0 {
            trailing.push(t!(
                "{count} window",
                "{count} windows",
                count = window_count
            ));
        }
        if via_service {
            trailing.push(t!("via service").into());
        }
        let trailing_w: f32 = trailing
            .iter()
            .map(|t| cx.f.width(t, 10. * scale, super::paint::Weight::Normal) + 4.)
            .sum();
        let room = (rect.x + rect.w - x - trailing_w).max(0.);
        let name_w = room.min(cx.f.width(text, 13. * scale, super::paint::Weight::Normal) + 1.);
        Text::new(text, 13. * scale, theme.text).paint(
            cx.s,
            cx.f,
            Rect::new(x, rect.y, room, rect.h),
        );
        let mut tx = x + name_w + 4.;
        for label in &trailing {
            let w = cx.f.width(label, 10. * scale, super::paint::Weight::Normal);
            Text::new(label, 10. * scale, theme.muted).paint(
                cx.s,
                cx.f,
                Rect::new(tx, rect.y, w + 1., rect.h),
            );
            tx += w + 4.;
        }
    });
}

/// Room the state sign takes beside an icon, kept on every row so names stay aligned.
const STATE_OVERHANG: f32 = 5.;
const STATE_SIZE: f32 = 9.;

/// An icon with its state sign, when there is one, small at its top right corner. `at` gives the left edge and
/// the row's height; `sign` names the state (`title: state`) and answers as the row.
fn with_state(
    cx: &mut Cx,
    at: Rect,
    icon: &RowIcon,
    status: Option<&str>,
    sign: (&str, Action),
    scale: f32,
) {
    let size = glyph::ROW_SIZE * scale;
    let picture = Rect::new(at.x, at.y + (at.h - size) / 2., size, size);
    icon.paint(cx, picture);
    let Some((glyph, color)) = status.and_then(|status| state_glyph(cx.t, status)) else {
        return;
    };
    let (title, id) = sign;
    let side = STATE_SIZE * scale;
    let place = Rect::new(
        picture.x + (glyph::ROW_SIZE + STATE_OVERHANG) * scale - side,
        picture.y - 3.,
        side,
        side,
    );
    let theme = cx.t;
    let name = format!("{title}: {}", status.unwrap_or_default());
    cx.s.describe(Description::new(Role::Image, place).name(&name), |s| {
        glyph.paint(s, place, theme, color, theme.background);
        // Pressed and dragged, the sign is its row; the row offers the drag along its siblings.
        s.hit_with_drag(place, id, xen::DragOffer::Axis(ScrollAxis::Vertical));
    });
    ui::pointer_tip(cx, id, place, &name, TipSide::Below, false);
}

/// Marks only states the sampler actually reported, without inferring a state from CPU usage.
fn state_glyph(theme: super::paint::Palette, status: &str) -> Option<(Glyph, Rgb)> {
    Some(match status {
        "Running" | "Runnable" | "Waking" => (Glyph::StateRunning, theme.accent),
        "Sleeping" => (Glyph::Moon, theme.text),
        "Idle" | "Parked" | "UninterruptibleDiskSleep" => (Glyph::StateWaiting, theme.text),
        "Paused" | "Suspended" | "Stopped" | "Tracing" => (Glyph::StatePaused, theme.text),
        "Zombie" | "Dead" => (Glyph::Close, theme.text),
        _ => return None,
    })
}

/// The picture of a row: the application's icon when it has one, else the glyph of what kind of process it is.
#[derive(Clone)]
pub(super) struct RowIcon {
    artwork: Option<(u64, Arc<[u8]>, bool)>,
    fallback: Glyph,
    scale: f32,
}

impl RowIcon {
    pub(super) fn new(icon: Option<&ApplicationIcon>, fallback: Glyph, scale: f32) -> Self {
        Self {
            artwork: icon.map(|icon| {
                (
                    icons::identity(&icon.uri),
                    icon.bytes.clone(),
                    icon.uri.ends_with(".svg"),
                )
            }),
            fallback,
            scale,
        }
    }

    pub(super) fn for_process(
        process: &ProcessRow,
        application: Option<&Application>,
        window_icon: Option<&ApplicationIcon>,
        scale: f32,
    ) -> Self {
        let fallback = if application.is_some() {
            Glyph::Program
        } else {
            Glyph::process(process)
        };
        Self::new(
            application
                .and_then(|app| app.icon.as_ref())
                .or(window_icon),
            fallback,
            scale,
        )
    }

    pub(super) fn paint(&self, cx: &mut Cx, rect: Rect) {
        if let Some((id, bytes, svg)) = &self.artwork {
            let pixels = (rect.w * cx.s.system_scale * cx.app.config.scale).ceil() as u32;
            let now = cx.s.now();
            if let Some(picture) = cx.ui.icons.get(*id, bytes, *svg, pixels, now) {
                xen::Element::paint(picture, cx.s, rect);
                return;
            }
        }
        let theme = cx.t;
        self.fallback
            .paint(cx.s, rect, theme, theme.muted, theme.background);
        let _ = self.scale;
    }
}

impl Window {
    fn open_table_menu(&mut self, point: (f32, f32)) -> bool {
        super::workspace_menu::show_at(
            self,
            super::workspace_menu::Target::ProcessTable,
            [point.0, point.1],
        );
        true
    }
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match (act, event) {
        (Act::List, Event::Scroll(by)) => window.ui.processes.list.scroll(by),
        (Act::List, Event::Secondary { point }) => window.open_table_menu(point),
        (Act::Columns, Event::Scroll(by)) => {
            let state = &mut window.ui.processes;
            let reach = (state.total - state.body.w).max(0.);
            let x = match by {
                xen::Scroll::Lines(lines) => state.x + lines * 40.,
                xen::Scroll::Pixels(pixels) => state.x + pixels,
                xen::Scroll::Pages(pages) => state.x + pages * state.body.w,
                xen::Scroll::Home => 0.,
                xen::Scroll::End => reach,
            }
            .clamp(0., reach);
            let moved = x != state.x;
            state.x = x;
            moved
        }
        (Act::ColumnsBar, event) => {
            let state = &mut window.ui.processes;
            let mut offset = state.x;
            let handled = state.columns_bar.handle(&event, &mut offset);
            state.x = offset.clamp(0., (state.total - state.body.w).max(0.));
            handled
        }
        (Act::Resize(column), Event::Drag(drag)) => {
            let width = window.ui.processes.widths[column];
            if let Some(width) = ui::resize_drag(window, Action::Processes(act), drag, width, 1.) {
                set_column_width(window, column, width);
            }
            true
        }
        (Act::Sort(_) | Act::Heading(_) | Act::PluginHeading(_), Event::Drag(drag)) => {
            super::reorder::drag(
                window,
                super::reorder::Strip::Columns,
                Action::Processes(act),
                drag,
            )
        }
        // The state sign answers as its row.
        (Act::State(key), forwarded) => self::event(window, Act::Process(key), forwarded),
        (Act::ApplicationState(hash), forwarded) => {
            self::event(window, Act::Application(hash), forwarded)
        }
        (Act::Process(key), Event::Drag(drag)) => {
            let scale = window.scale();
            let pointer = (drag.point.0 / scale, drag.point.1 / scale);
            let state = &mut window.ui.processes;
            match drag.phase {
                DragPhase::Start => {
                    state.drag = Some(RowDrag {
                        source: key,
                        pointer,
                    });
                }
                DragPhase::Move => {
                    if let Some(drag) = &mut state.drag {
                        drag.pointer = pointer;
                    }
                }
                DragPhase::End => {
                    let Some(drag) = state.drag.take() else {
                        return false;
                    };
                    let slot = row_slot(pointer, state.body, state.list.offset(), state.row_height);
                    window.dispatch(|app, _| {
                        if let Some(drop) =
                            slot.and_then(|slot| RowDrop::at(app, drag.source, slot))
                        {
                            app.move_process_row(drag.source, drop.target, drop.after);
                        }
                    });
                }
                DragPhase::Cancel => state.drag = None,
            }
            true
        }
        (Act::Bar, event) => {
            let mut offset = window.ui.processes.list.offset();
            let handled = window.ui.processes.bar.handle(&event, &mut offset);
            window.ui.processes.list.scroll_to(offset);
            handled
        }
        (Act::Sort(column) | Act::Heading(column), Event::Secondary { point }) => {
            super::workspace_menu::show_at(
                window,
                super::workspace_menu::Target::ProcessColumn(column),
                [point.0, point.1],
            );
            true
        }
        (Act::PluginHeading(hash), Event::Secondary { point }) => {
            let Some(title) = window
                .app
                .plugin_columns()
                .into_iter()
                .map(|column| column.title)
                .find(|title| identity(title) == hash)
            else {
                return false;
            };
            super::workspace_menu::show_at(
                window,
                super::workspace_menu::Target::ProcessPluginColumn(title),
                [point.0, point.1],
            );
            true
        }
        (Act::Sort(column), Event::Press) => {
            let Some(sort) = process_view::column(column).1 else {
                return false;
            };
            window.dispatch(|app, fx| app.apply_process_header(fx, HeaderAction::Sort(sort)));
            true
        }
        (Act::Group(category), Event::Press) => {
            window.dispatch(|app, fx| app.apply_process_header(fx, HeaderAction::Toggle(category)));
            true
        }
        (Act::ClearFilters, Event::Press) => {
            window.dispatch(|app, _| app.clear_process_filters());
            true
        }
        (Act::Expand(key), Event::Press) => {
            window.dispatch(|app, _| app.toggle_process_children(key));
            true
        }
        (Act::Process(key), Event::Press) => {
            let now = Instant::now();
            let second = window.ui.processes.row_press.is_some_and(|(previous, at)| {
                previous == key && now.duration_since(at) < Duration::from_millis(450)
            });
            window.ui.processes.row_press = Some((key, now));
            window.ui.processes.cursor = Some(key);
            window.ui.processes.pressed = true;
            window.dispatch(|app, fx| {
                app.process_menu = None;
                app.select_process_row(fx, key, second);
            });
            true
        }
        (Act::Process(key), Event::Secondary { point }) => {
            window.dispatch(|app, _| app.open_process_menu(key, [point.0, point.1]));
            true
        }
        (Act::Unfold(hash), Event::Press) => {
            let entries = &window.app.snapshot.applications.entries;
            let Some(id) = (entries.iter())
                .find(|application| identity(&application.id) == hash)
                .map(|application| application.id.clone())
            else {
                return false;
            };
            window.dispatch(|app, _| app.toggle_application(&id));
            true
        }
        (Act::Application(hash), event @ (Event::Press | Event::Secondary { .. })) => {
            let Some(id) = window
                .app
                .snapshot
                .applications
                .entries
                .iter()
                .find(|application| identity(&application.id) == hash)
                .map(|application| application.id.clone())
            else {
                return false;
            };
            match event {
                Event::Secondary { point } => {
                    window.dispatch(|app, _| app.open_app_menu(id, [point.0, point.1]));
                }
                // Under a finger the row opens the page of the application, and its arrow what is under it.
                _ if window.ui.phone.on && crate::app::installed::offered(&window.app) => {
                    window.dispatch(|app, fx| app.show_in_installed(fx, id));
                }
                _ => window.dispatch(|app, _| {
                    app.toggle_application(&id);
                    app.select_application_row(id.clone());
                }),
            }
            true
        }
        _ => false,
    }
}

/// Save the width a column was resized to.
fn set_column_width(window: &mut Window, column: usize, width: f32) {
    let floor = if column == 0 { 96. } else { 54. };
    let width = width.round().clamp(floor, 1600.) as u16;
    if window.app.config.column_widths[column] != width {
        window.dispatch(|app, _| app.config.column_widths[column] = width);
    }
}

/// The keyboard over the list: Escape puts a moved row back; the arrows move a focused column's edge; on a row they
/// move the keyboard's row, open and close its branch, and Enter, Space and the menu key act on it.
pub(super) fn key(window: &mut Window, key: &Keystroke) -> bool {
    if key.key == KeyValue::Named(NamedKey::Escape) && window.ui.processes.drag.take().is_some() {
        return true;
    }
    if window.app.config.last_workspace != Workspace::Processes {
        return false;
    }
    if let Some(Action::Processes(Act::Resize(column))) = window.ui.focus {
        let width = window.ui.processes.widths[column];
        return match ui::resize_key(key, width, 1.) {
            Some(width) => {
                set_column_width(window, column, width);
                true
            }
            None => false,
        };
    }
    let pressed = window.ui.focus.is_none() && window.ui.processes.pressed;
    if !pressed && !matches!(window.ui.focus, Some(Action::Processes(Act::Process(_)))) {
        return false;
    }
    let Some(cursor) = window.ui.processes.cursor else {
        return false;
    };
    let app = &window.app;
    let rows = &app.display_rows;
    let row_key = |entry: &hierarchy::DisplayRow| match entry {
        hierarchy::DisplayRow::Process(row) => Some(app.snapshot.processes[app.rows[*row]].key),
        _ => None,
    };
    let Some(index) = rows.iter().position(|entry| row_key(entry) == Some(cursor)) else {
        return false;
    };
    let modifiers = key.modifiers;
    let menu = (key.key == KeyValue::Named(NamedKey::ContextMenu) && modifiers.is_empty())
        || (key.key == KeyValue::Named(NamedKey::F10)
            && modifiers.shift()
            && !modifiers.control()
            && !modifiers.alt()
            && !modifiers.meta());
    if menu {
        let state = &window.ui.processes;
        let y = state.body.y + index as f32 * state.row_height - state.list.offset()
            + state.row_height / 2.;
        let point = [state.body.x + 30., y];
        window.dispatch(|app, _| app.open_process_menu(cursor, point));
        return true;
    }
    if !modifiers.is_empty() {
        return false;
    }
    if matches!(
        key.key,
        KeyValue::Named(NamedKey::Enter) | KeyValue::Character(" ")
    ) {
        if !key.repeat {
            window.dispatch(|app, ui| {
                app.process_menu = None;
                app.open_inspector(ui, cursor, app.opening_tab(), false);
            });
        }
        return true;
    }
    let KeyValue::Named(named) = key.key else {
        return false;
    };
    let is_process =
        |entry: &hierarchy::DisplayRow| matches!(entry, hierarchy::DisplayRow::Process(_));
    let target = match named {
        NamedKey::ArrowUp => rows[..index].iter().rposition(is_process),
        NamedKey::ArrowDown => rows[index + 1..]
            .iter()
            .position(is_process)
            .map(|next| index + 1 + next),
        NamedKey::Home => rows.iter().position(is_process),
        NamedKey::End => rows.iter().rposition(is_process),
        NamedKey::ArrowLeft | NamedKey::ArrowRight => {
            let hierarchy::DisplayRow::Process(row) = rows[index] else {
                return true;
            };
            let expand = named == NamedKey::ArrowRight;
            if app.branches[row] && app.process_collapsed(&cursor) == expand {
                window.dispatch(|app, _| app.toggle_process_children(cursor));
                return true;
            }
            if expand {
                return true;
            }
            let hierarchy::Siblings::Children(parent) = app.siblings[row] else {
                return true;
            };
            rows[..index]
                .iter()
                .rposition(|entry| row_key(entry) == Some(parent))
        }
        _ => return false,
    };
    if let Some(target) = target
        && let Some(key) = rows.get(target).and_then(row_key)
    {
        window.ui.processes.cursor = Some(key);
        window.ui.processes.reveal = Some(target);
    }
    true
}

/// Brings the row of the selected process into view, where it is shown.
pub(super) fn reveal_selected(window: &mut Window) {
    let Some(key) = window.app.selected else {
        return;
    };
    let app = &window.app;
    let at = app.display_rows.iter().position(
        |row| matches!(row, hierarchy::DisplayRow::Process(row) if app.snapshot.processes[app.rows[*row]].key == key),
    );
    if let Some(at) = at {
        window.ui.processes.cursor = Some(key);
        window.ui.processes.reveal = Some(at);
    }
}

#[cfg(test)]
mod chip_tests {
    #[test]
    fn short_unit_names_drop_the_suffix_bus_prefix_and_numeric_instance() {
        for (unit, short) in [
            ("netbird.service", "netbird"),
            (
                "dbus-:1.3-org.gnome.Nautilus@1.service",
                "org.gnome.Nautilus",
            ),
            (
                "dbus-:1.3-io.github.kolunmi.Bazaar.SearchProvider@65.service",
                "io.github.kolunmi.Bazaar.SearchProvider",
            ),
            ("getty@tty1.service", "getty@tty1"),
            ("plain", "plain"),
            ("@5.service", "@5"),
        ] {
            assert_eq!(super::short_unit(unit), short, "{unit}");
        }
    }
}
