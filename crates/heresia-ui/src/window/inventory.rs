//! The tables of the Services and Containers pages: four columns the person sorts, orders, sizes and hides, and
//! rows selected with the pointer or the keyboard. Each page says what its rows hold; the table keeps only how it
//! is scrolled and where the keyboard is.
use super::{
    Action, Cx, Window,
    paint::{Rgb, Text, ink},
    processes::{self, RowIcon},
    reorder::{self, KeyId, Strip},
    shell::identity,
    ui, workspace_menu,
};
use crate::app::Workbench;
use crate::config::Workspace;
use crate::locale::t;
use std::time::Duration;
use xen::{
    Description, Element, Event, KeyValue, Keystroke, ListState, NamedKey, Rect, Role, ScrollAxis,
};
use xen_kit::{Scrollbar, ScrollbarState};

/// Which page's table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Services,
    Containers,
}

impl Kind {
    pub(super) fn workspace(self) -> Workspace {
        match self {
            Self::Services => Workspace::Services,
            Self::Containers => Workspace::Containers,
        }
    }

    fn columns(self) -> [(&'static str, f32); 4] {
        match self {
            Self::Services => [
                (t!("Name"), 3.),
                ("PID", 1.),
                (t!("State"), 2.),
                (t!("Description"), 4.),
            ],
            Self::Containers => [
                (t!("Name"), 2.),
                (t!("Image"), 2.),
                (t!("Engine"), 1.),
                (t!("State"), 1.),
            ],
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Services => t!("Services"),
            Self::Containers => t!("Containers"),
        }
    }
}

/// The titles of a page's columns, by their core index.
pub(super) fn column_names(workspace: Workspace) -> [&'static str; 4] {
    let kind = if workspace == Workspace::Containers {
        Kind::Containers
    } else {
        Kind::Services
    };
    kind.columns().map(|(name, _)| name)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// A column's heading, by its core index.
    Heading(Kind, u8),
    /// The handle at the end of a column.
    Resize(Kind, u8),
    /// A row, by the identity of its key.
    Row(Kind, u64),
    List(Kind),
    Bar(Kind),
    Columns(Kind),
    ColumnsBar(Kind),
}

/// One table between frames.
#[derive(Default)]
struct Table {
    list: ListState,
    bar: ScrollbarState,
    columns_bar: ScrollbarState,
    /// How far the columns are scrolled sideways, and the width of all of them.
    x: f32,
    total: f32,
    widths: [f32; 4],
    body: Rect,
    row_height: f32,
    /// The row the arrows move while a row has the keyboard, and the row the engine's focus was last seen on.
    cursor: Option<u64>,
    focus_seen: Option<u64>,
    /// The cursor was set by pressing a row: the arrows go on from it although the engine shows no keyboard focus.
    pressed: bool,
    /// The last reveal request carried out.
    revealed: u64,
    /// A row to bring into view on the next frame, by its index.
    reveal: Option<usize>,
}

#[derive(Default)]
pub(super) struct State {
    services: Table,
    containers: Table,
}

impl State {
    /// A press landed somewhere other than a row: the arrows no longer belong to the row pressed last.
    pub(super) fn pressed_elsewhere(&mut self) {
        self.services.pressed = false;
        self.containers.pressed = false;
    }

    /// The widths the table of `workspace` was last laid with, by core column; zeros for a table not shown yet.
    pub(super) fn widths(&self, workspace: Workspace) -> [f32; 4] {
        match workspace {
            Workspace::Services => self.services.widths,
            Workspace::Containers => self.containers.widths,
            _ => [0.; 4],
        }
    }

    fn table(&mut self, kind: Kind) -> &mut Table {
        match kind {
            Kind::Services => &mut self.services,
            Kind::Containers => &mut self.containers,
        }
    }
}

/// One row as the page shows it.
pub(super) struct Row {
    /// The identity of the row's key: what the row is selected and addressed by.
    pub id: u64,
    pub cells: [String; 4],
    pub colors: [Rgb; 4],
    /// A small mark before the first column's text.
    pub lead: Option<RowIcon>,
    /// The profile of a phone it runs in, where it is another one.
    pub profile: Option<super::profile_mark::Mark>,
}

/// What a page puts in its table.
pub(super) struct Rows<'a> {
    pub count: usize,
    pub selected: Option<u64>,
    /// A row to bring into view whenever the request number is new: its index and the request.
    pub reveal: Option<(usize, u64)>,
    /// Shown instead of rows when there are none: a title and a line.
    pub empty: (&'a str, &'a str),
    pub row: &'a dyn Fn(&Workbench, usize) -> Option<Row>,
}

/// The columns shown, in order, with their widths: a saved width is kept, the others share the rest by weight.
struct Layout {
    order: [usize; 4],
    widths: [f32; 4],
    total: f32,
    scale: f32,
}

impl Layout {
    fn new(app: &Workbench, kind: Kind, available: f32, phone: bool) -> Self {
        let columns = kind.columns();
        let prefs = app.config.inventory_columns(kind.workspace());
        // On a phone the name and the state have room, unless the person chose the columns.
        let hidden = if phone && prefs.hidden == [false; 4] {
            match kind {
                Kind::Services => [false, true, false, true],
                Kind::Containers => [false, true, true, false],
            }
        } else {
            prefs.hidden
        };
        let (fixed, weights, count) =
            (0..4)
                .filter(|&i| !hidden[i])
                .fold((0., 0., 0), |(fixed, weights, count), i| {
                    if prefs.widths[i] == 0 {
                        (fixed, weights + columns[i].1, count + 1)
                    } else {
                        (fixed + f32::from(prefs.widths[i]), weights, count)
                    }
                });
        let extra = (available - fixed - count as f32 * 54.).max(0.);
        let widths = std::array::from_fn(|i| {
            if hidden[i] {
                0.
            } else if prefs.widths[i] != 0 {
                f32::from(prefs.widths[i])
            } else {
                54. + extra * columns[i].1 / weights
            }
        });
        Self {
            order: prefs.order,
            widths,
            total: widths.iter().sum(),
            scale: app.config.page_scale(kind.workspace()),
        }
    }

    fn visible(&self) -> impl Iterator<Item = usize> + '_ {
        self.order
            .into_iter()
            .filter(|&column| self.widths[column] > 0.)
    }
}

fn act(act: Act) -> Action {
    Action::Inventory(act)
}

/// Paint a page's table in `area`: the headings, the rows and the bars.
pub(super) fn table(cx: &mut Cx, area: Rect, kind: Kind, rows: Rows) {
    let layout = Layout::new(cx.app, kind, area.w, cx.ui.phone.on);
    let focused = match cx.ui.focus {
        Some(Action::Inventory(Act::Row(of, id))) if of == kind => Some(id),
        _ => None,
    };
    let state = cx.ui.inventory.table(kind);
    if focused != state.focus_seen {
        state.focus_seen = focused;
        if focused.is_some() {
            state.pressed = false;
            state.cursor = focused;
        }
    }
    if focused.is_none() && !state.pressed {
        state.cursor = None;
    }
    state.widths = layout.widths;
    state.total = layout.total;
    let header_height = 32. * layout.scale;
    let overflow = layout.total > area.w + 0.5;
    let lane_h = if overflow { 12. } else { 0. };
    let header = Rect::new(area.x, area.y, area.w, header_height);
    let body = Rect::new(
        area.x,
        area.y + header_height,
        area.w,
        (area.h - header_height - lane_h).max(0.),
    );
    let reach = (layout.total - area.w).max(0.);
    state.x = state.x.clamp(0., reach);
    let scrolled = reorder::edge_scroll(cx, Strip::Inventory);
    if scrolled != 0. {
        let state = cx.ui.inventory.table(kind);
        let before = state.x;
        state.x = (state.x + scrolled).clamp(0., reach);
        if state.x != before {
            cx.s.request_frame_in(Duration::from_millis(16));
        }
    }
    paint_header(cx, header, kind, &layout);
    if rows.count == 0 {
        // The table's menu still opens over the empty body.
        cx.s.describe(Description::new(Role::Group, body).name(kind.name()), |s| {
            s.hit(body, act(Act::List(kind)))
        });
        let (title, detail) = rows.empty;
        ui::notice(cx, body, title, detail);
    } else {
        paint_rows(cx, body, kind, &layout, &rows);
    }
    if overflow {
        let lane = Rect::new(area.x, body.y + body.h, area.w, lane_h);
        let offset = cx.ui.inventory.table(kind).x;
        let kit = cx.kit;
        Scrollbar::new(
            act(Act::ColumnsBar(kind)),
            &mut cx.ui.inventory.table(kind).columns_bar,
            area.w,
            layout.total,
            offset,
            kit,
        )
        .named(t!("Columns position"))
        .axis(ScrollAxis::Horizontal)
        .line_step(40.)
        .paint(cx.s, lane);
    }
}

fn paint_header(cx: &mut Cx, header: Rect, kind: Kind, layout: &Layout) {
    let theme = cx.t;
    let names = kind.columns();
    cx.s.quad(header, 0., ink(theme.panel));
    let shift = cx.ui.inventory.table(kind).x;
    let visible: Vec<usize> = layout.visible().collect();
    let items = visible
        .iter()
        .map(|&column| reorder::Item {
            id: KeyId::Inventory(kind.workspace(), column),
            action: act(Act::Heading(kind, column as u8)),
            title: names[column].0.to_owned(),
            width: layout.widths[column],
        })
        .collect();
    let height = header.h - 1.;
    let order = reorder::register(
        cx,
        reorder::Layout {
            strip: Strip::Inventory,
            items,
            left: header.x - shift,
            top: header.y,
            height,
            gap: 0.,
            viewport: (header.x, header.w),
            end: None,
        },
    );
    let placeholder = reorder::placeholder(cx, Strip::Inventory);
    let sort = match kind {
        Kind::Services => cx.app.service_state.grid.sort,
        Kind::Containers => cx.app.containers.grid.sort,
    };
    let mut x = header.x - shift;
    let mut cells = Vec::with_capacity(order.len());
    for index in order {
        let column = visible[index];
        let width = layout.widths[column];
        cells.push((index, column, Rect::new(x, header.y, width, height)));
        x += width;
    }
    let scale = layout.scale;
    cx.s.clip(header, |s| {
        let mut cx = Cx {
            s,
            app: cx.app,
            ui: cx.ui,
            t: cx.t,
            f: cx.f,
            kit: cx.kit,
        };
        let faces = cx.f;
        for (index, column, cell) in cells {
            let title = names[column].0;
            if placeholder == Some(index) {
                reorder::paint_placeholder(&mut cx, cell.inset(1., 2.), title);
                continue;
            }
            let id = act(Act::Heading(kind, column as u8));
            let direction = sort
                .filter(|(sorted, _)| *sorted == column)
                .map(|(_, descending)| descending);
            let face = Rect::new(cell.x, cell.y, (cell.w - 8.).max(0.), cell.h);
            let hovered = cx.s.feedback.hovered == Some(id);
            let focused = cx.s.feedback.focused == Some(id);
            cx.s.describe(
                Description::new(Role::Button, face)
                    .target(id)
                    .value(xen::Value::Selected(direction.is_some()))
                    .name(title),
                |s| {
                    if hovered {
                        s.quad(face, 6., ink(theme.fill));
                    }
                    if focused {
                        s.quad(face, 6., ink(theme.accent));
                        s.quad(face.inset(1., 1.), 5., ink(theme.panel));
                    }
                    let arrow = if direction.is_some() { 14. } else { 0. };
                    let color = if direction.is_some() {
                        theme.accent
                    } else {
                        theme.muted
                    };
                    Text::new(title, 12. * scale, color).paint(
                        s,
                        faces,
                        Rect::new(face.x + 8., face.y, (face.w - 8. - arrow).max(0.), face.h),
                    );
                    if let Some(descending) = direction {
                        Text::new(if descending { "▼" } else { "▲" }, 9. * scale, theme.accent)
                            .paint(
                                s,
                                faces,
                                Rect::new(face.x + face.w - arrow, face.y, arrow, face.h),
                            );
                    }
                    s.control_with_drag(face, id, xen::DragOffer::Axis(ScrollAxis::Horizontal));
                    s.cursor(face, xen::Cursor::Pointer);
                },
            );
            let handle = Rect::new(cell.x + cell.w - 8., cell.y, 8., cell.h);
            ui::splitter(
                &mut cx,
                handle,
                act(Act::Resize(kind, column as u8)),
                &t!("Resize {title} column", title = title),
                theme.muted,
            );
        }
    });
    let line = Rect::new(header.x, header.y + header.h - 1., header.w, 1.);
    ui::hairline(cx, line, theme.accent_at(78, theme.panel));
}

fn paint_rows(cx: &mut Cx, body: Rect, kind: Kind, layout: &Layout, rows: &Rows) {
    let row_height = cx.app.config.row_density.height() * layout.scale;
    let count = rows.count;
    let table = cx.ui.inventory.table(kind);
    table.body = body;
    table.row_height = row_height;
    let mut list = std::mem::take(&mut table.list);
    if let Some((index, request)) = rows.reveal
        && request != table.revealed
    {
        table.revealed = request;
        // A row shown from elsewhere comes to the middle of the list.
        list.fit(body.h, count as f32 * row_height, row_height);
        let top = index as f32 * row_height - ((body.h - row_height) / 2.).max(0.);
        list.scroll_to(top.max(0.));
    }
    if let Some(index) = table.reveal.take() {
        list.fit(body.h, count as f32 * row_height, row_height);
        let top = index as f32 * row_height;
        list.reveal(top..top + row_height);
    }
    let shift = table.x;
    // The keyboard's row is marked when the engine shows the keyboard, or when the arrows moved it off the selection.
    let cursor = table
        .cursor
        .filter(|&id| !table.pressed || rows.selected != Some(id));
    cx.s.on_scroll_axis(body, act(Act::Columns(kind)), ScrollAxis::Horizontal);
    list.paint(
        cx.s,
        body,
        count,
        row_height,
        act(Act::List(kind)),
        |s, index, bounds| {
            let mut inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            let Some(row) = (rows.row)(inner.app, index) else {
                return;
            };
            let bounds = Rect::new(bounds.x - shift, bounds.y, bounds.w + shift, bounds.h);
            paint_row(
                &mut inner,
                bounds,
                kind,
                layout,
                &row,
                rows.selected == Some(row.id),
                cursor == Some(row.id),
            );
        },
    );
    let offset = list.offset();
    cx.ui.inventory.table(kind).list = list;
    let lane = Rect::new(body.x + body.w - 14., body.y, 14., body.h);
    let kit = cx.kit;
    Scrollbar::new(
        act(Act::Bar(kind)),
        &mut cx.ui.inventory.table(kind).bar,
        body.h,
        count as f32 * row_height,
        offset,
        kit,
    )
    .named(&t!("{kind} position", kind = kind.name()))
    .line_step(row_height)
    .paint(cx.s, lane);
}

fn paint_row(
    cx: &mut Cx,
    line: Rect,
    kind: Kind,
    layout: &Layout,
    row: &Row,
    selected: bool,
    cursor: bool,
) {
    let theme = cx.t;
    let id = act(Act::Row(kind, row.id));
    let hovered = cx.s.feedback.hovered == Some(id);
    cx.s.quad(line, 0., ink(theme.background));
    processes::row_highlight(cx, line, selected, hovered);
    processes::divider(cx, line, 38);
    let scale = layout.scale;
    cx.s.describe(
        Description::new(Role::ListItem, line)
            .target(id)
            .value(xen::Value::Selected(selected))
            .name(&row.cells[0]),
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
            let mut x = line.x;
            for column in layout.visible() {
                let width = layout.widths[column];
                let mut rect = Rect::new(x, line.y, width, line.h);
                x += width;
                if column == 0
                    && let Some(lead) = &row.lead
                {
                    let size = 16. * scale;
                    lead.paint(
                        &mut cx,
                        Rect::new(rect.x + 8., rect.y + (rect.h - size) / 2., size, size),
                    );
                    rect.x += size + 6.;
                    rect.w = (rect.w - size - 6.).max(0.);
                }
                if column == 0
                    && let Some(profile) = &row.profile
                {
                    profile.edge(&mut cx, line);
                    let chip = profile.width(&cx, (rect.w * 0.45).min(120.));
                    rect.w = (rect.w - chip - 6.).max(0.);
                    let place = Rect::new(rect.x + rect.w, rect.y, chip, rect.h);
                    profile.paint(&mut cx, place, theme.background);
                }
                processes::cell(
                    &mut cx,
                    rect,
                    &row.cells[column],
                    row.colors[column],
                    false,
                    scale,
                );
                let edge = Rect::new(x - 1., line.y, 1., line.h);
                cx.s.quad(edge, 0., ink(theme.muted_at(22, theme.background)));
            }
        },
    );
    if cursor {
        cx.s.quad(Rect::new(line.x, line.y, 2., line.h), 0., ink(theme.accent));
    }
}

/// The rows a page shows, in order, by the identity of their keys.
fn shown(app: &Workbench, kind: Kind) -> Vec<(u64, String)> {
    match kind {
        Kind::Services => {
            let Some(Ok(rows)) = app.service_state.result.as_ref() else {
                return Vec::new();
            };
            if app.service_state.collapsed {
                return Vec::new();
            }
            super::tools::shown_services(app)
                .into_iter()
                .map(|index| (identity(&rows[index].name), rows[index].name.clone()))
                .collect()
        }
        Kind::Containers => super::container_view::shown(app)
            .into_iter()
            .map(|index| {
                let id = &app.containers.rows[index].id;
                (identity(id), id.clone())
            })
            .collect(),
    }
}

/// The key of a row by its identity.
fn key_of(app: &Workbench, kind: Kind, id: u64) -> Option<String> {
    match kind {
        Kind::Services => app
            .service_state
            .result
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .find(|row| identity(&row.name) == id)
            .map(|row| row.name.clone()),
        Kind::Containers => app
            .containers
            .rows
            .iter()
            .find(|row| identity(&row.id) == id)
            .map(|row| row.id.clone()),
    }
}

fn select(window: &mut Window, kind: Kind, key: String) {
    match kind {
        Kind::Services => window.dispatch(move |app, _| app.select_service(key)),
        Kind::Containers => window.dispatch(move |app, _| app.containers.select(&key)),
    }
}

fn open_menu(window: &mut Window, kind: Kind, key: String, point: [f32; 2]) {
    match kind {
        Kind::Services => {
            let scope = window.app.service_state.scope();
            let id = heresia_core::ServiceId { scope, name: key };
            workspace_menu::close(window);
            window.dispatch(move |app, _| app.open_service_menu(id, point));
        }
        Kind::Containers => {
            workspace_menu::show_at(window, workspace_menu::Target::Container(key), point)
        }
    }
}

/// Save the width a column was resized to.
fn set_width(window: &mut Window, kind: Kind, column: usize, width: f32) {
    let width = width.round().clamp(54., 1600.) as u16;
    let workspace = kind.workspace();
    if window.app.config.inventory_columns(workspace).widths[column] != width {
        window.dispatch(move |app, _| {
            app.config.inventory_columns_mut(workspace).widths[column] = width
        });
    }
}

fn scroll_columns(table: &mut Table, by: xen::Scroll) -> bool {
    let reach = (table.total - table.body.w).max(0.);
    let x = match by {
        xen::Scroll::Lines(lines) => table.x + lines * 40.,
        xen::Scroll::Pixels(pixels) => table.x + pixels,
        xen::Scroll::Pages(pages) => table.x + pages * table.body.w,
        xen::Scroll::Home => 0.,
        xen::Scroll::End => reach,
    }
    .clamp(0., reach);
    let moved = x != table.x;
    table.x = x;
    moved
}

pub(super) fn event(window: &mut Window, act_: Act, event: Event) -> bool {
    match (act_, event) {
        (Act::List(kind), Event::Scroll(by)) => window.ui.inventory.table(kind).list.scroll(by),
        (Act::List(kind) | Act::Heading(kind, _), Event::Secondary { point }) => {
            let column = match act_ {
                Act::Heading(_, column) => Some(usize::from(column)),
                _ => None,
            };
            workspace_menu::show_at(
                window,
                workspace_menu::Target::Inventory(kind.workspace(), column),
                [point.0, point.1],
            );
            true
        }
        (Act::Columns(kind), Event::Scroll(by)) => {
            scroll_columns(window.ui.inventory.table(kind), by)
        }
        (Act::ColumnsBar(kind), event) => {
            let table = window.ui.inventory.table(kind);
            let mut offset = table.x;
            let handled = table.columns_bar.handle(&event, &mut offset);
            table.x = offset.clamp(0., (table.total - table.body.w).max(0.));
            handled
        }
        (Act::Bar(kind), event) => {
            let table = window.ui.inventory.table(kind);
            let mut offset = table.list.offset();
            let handled = table.bar.handle(&event, &mut offset);
            table.list.scroll_to(offset);
            handled
        }
        (Act::Heading(..), Event::Drag(drag)) => {
            reorder::drag(window, Strip::Inventory, act(act_), drag)
        }
        (Act::Heading(kind, column), Event::Press) => {
            let workspace = kind.workspace();
            window.dispatch(move |app, _| {
                app.inventory_grid_mut(workspace)
                    .cycle_sort(usize::from(column))
            });
            true
        }
        (Act::Resize(kind, column), Event::Drag(drag)) => {
            let column = usize::from(column);
            let width = window.ui.inventory.table(kind).widths[column];
            if let Some(width) = ui::resize_drag(window, act(act_), drag, width, 1.) {
                set_width(window, kind, column, width);
            }
            true
        }
        (Act::Row(kind, id), Event::Press) => {
            let Some(key) = key_of(&window.app, kind, id) else {
                return false;
            };
            let table = window.ui.inventory.table(kind);
            table.cursor = Some(id);
            table.pressed = true;
            select(window, kind, key);
            true
        }
        (Act::Row(kind, id), Event::Secondary { point }) => {
            let Some(key) = key_of(&window.app, kind, id) else {
                return false;
            };
            open_menu(window, kind, key, [point.0, point.1]);
            true
        }
        _ => false,
    }
}

/// The keyboard over a table: the arrows on a focused column's edge resize it; on a row they move the keyboard's
/// row, and Enter, Space and the menu key act on it.
pub(super) fn key(window: &mut Window, key: &Keystroke) -> bool {
    match window.ui.focus {
        Some(Action::Inventory(Act::Resize(kind, column))) => {
            let column = usize::from(column);
            let width = window.ui.inventory.table(kind).widths[column];
            match ui::resize_key(key, width, 1.) {
                Some(width) => {
                    set_width(window, kind, column, width);
                    true
                }
                None => false,
            }
        }
        Some(Action::Inventory(Act::Row(kind, _))) => row_key(window, kind, key),
        None => {
            let workspace = window.app.config.last_workspace;
            match [Kind::Services, Kind::Containers]
                .into_iter()
                .find(|kind| kind.workspace() == workspace)
            {
                Some(kind) if window.ui.inventory.table(kind).pressed => row_key(window, kind, key),
                _ => false,
            }
        }
        _ => false,
    }
}

fn row_key(window: &mut Window, kind: Kind, key: &Keystroke) -> bool {
    if window.app.config.last_workspace != kind.workspace() {
        return false;
    }
    let Some(cursor) = window.ui.inventory.table(kind).cursor else {
        return false;
    };
    let rows = shown(&window.app, kind);
    let Some(index) = rows.iter().position(|(id, _)| *id == cursor) else {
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
        let table = window.ui.inventory.table(kind);
        let y = table.body.y + index as f32 * table.row_height - table.list.offset()
            + table.row_height / 2.;
        let point = [table.body.x + 30., y];
        open_menu(window, kind, rows[index].1.clone(), point);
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
            select(window, kind, rows[index].1.clone());
        }
        return true;
    }
    let target = match key.key {
        KeyValue::Named(NamedKey::ArrowUp) => index.saturating_sub(1),
        KeyValue::Named(NamedKey::ArrowDown) => (index + 1).min(rows.len() - 1),
        KeyValue::Named(NamedKey::Home) => 0,
        KeyValue::Named(NamedKey::End) => rows.len() - 1,
        _ => return false,
    };
    let table = window.ui.inventory.table(kind);
    table.cursor = Some(rows[target].0);
    table.reveal = Some(target);
    true
}
