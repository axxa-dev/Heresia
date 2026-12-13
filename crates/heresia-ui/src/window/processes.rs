use super::*;
use crate::app::process_view::{self, Column as GridColumn, HeaderAction};
use crate::config::PROCESS_COLUMNS;
use freya_components::scrollviews::ScrollController;
use heresia_api::api::{Node, Placement, ProcessRef};
use heresia_core::{Application, ApplicationIcon, ProcessRow};
use std::hash::{DefaultHasher, Hash, Hasher};
use torin::prelude::CursorPoint;
use ui::RowFocus;

mod app_menu;
mod context_actions;
mod launch;
mod row_focus;
mod viewport;

pub(super) use app_menu::catalog as app_menu_catalog;
#[cfg(test)]
pub(super) use app_menu::entries as app_menu_entries;
#[cfg(test)]
pub(super) use context_actions::{Action as MenuAction, entries as menu_entries};
pub(super) use context_actions::{
    Arrangeable, catalog as menu_catalog, current_id as menu_entry_id,
};
pub(super) use launch::launch_dialog;
use row_focus::ProcessRowFocus;

/// The process whose Properties panel is docked beside the list, if it is docked.
fn docked_selection(app: &Workbench) -> Option<ProcessKey> {
    inspector::docked(app)
}

/// Whether the docked panel shows the lifecycle actions: they sit at the bottom of its
/// Overview, where the notices of the table would otherwise cover them.
pub(super) fn lifecycle_visible(app: &Workbench) -> bool {
    app.config.last_workspace == Workspace::Processes
        && app.details.tab == crate::app::details::Tab::Overview
        && docked_selection(app).is_some()
}

pub(super) fn screen(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    revision: u64,
    window_width: f32,
) -> Element {
    let selection = docked_selection(app);
    let width = selection.map_or(window_width, |_| {
        window_width - inspector::dock_width(app, window_width) - 8.
    });
    let (widths, columns) = app.process_columns(width);
    let total = widths.iter().sum::<f32>();
    let page = if app.snapshot.sequence == 0 || app.display_rows.is_empty() {
        if app.snapshot.sequence == 0 {
            ui::notice(
                theme,
                "Collecting process data",
                "The process list will appear after the first system sample.",
            )
        } else {
            let reset = link.clone();
            rect()
                .expanded()
                .center()
                .spacing(8.)
                .child(ui::heading(theme, "No matching processes"))
                .child(button("Clear filters", theme, false, true, move || {
                    reset.dispatch(|app, ui| {
                        ui.clear_process_filters(app);
                        ui.hide_search();
                    })
                }))
                .into_element()
        }
    } else {
        let scale = app.config.page_scale(Workspace::Processes);
        let data = Rows {
            link: link.clone(),
            theme,
            scale,
            widths,
            total,
            columns: app.ordered_columns(columns).into(),
        };
        ProcessTable {
            rows: data,
            revision,
            length: app.display_rows.len(),
            row_height: app.config.row_density.height() * scale,
            tree: app.config.tree_view,
            sort: app.sort,
            descending: app.descending,
        }
        .into_element()
    };
    let menu = app
        .process_menu
        .and_then(|(key, position)| context_actions::view(link, app, theme, key, position));
    let application_menu = app
        .app_menu
        .as_ref()
        .and_then(|(id, position)| app_menu::view(link, app, theme, id, *position));
    let inspector = selection.map(|key| {
        rect()
            .expanded()
            .horizontal()
            .content(Content::Flex)
            .child(inspector::splitter(link, app, theme, window_width))
            .child(inspector::docked_content(link, app, theme, key, revision))
            .into_element()
    });
    rect()
        .expanded()
        .horizontal()
        .content(Content::Flex)
        .width(Size::fill())
        .child(
            rect()
                .width(Size::flex(1.))
                .height(Size::fill())
                .on_secondary_down({
                    let link = link.clone();
                    move |event: Event<PressEventData>| {
                        workspace_menu::show(&link, &event, workspace_menu::Target::ProcessTable);
                    }
                })
                .child(page)
                .maybe_child(
                    lifecycle_visible(app)
                        .then(|| notice_view::floating(link, app, theme))
                        .flatten(),
                ),
        )
        .child(ui::SlidingDock::new(
            app,
            false,
            inspector::dock_width(app, window_width) + 8.,
            theme,
            inspector,
        ))
        .maybe_child(menu)
        .maybe_child(application_menu)
        .into_element()
}

#[derive(PartialEq)]
struct ProcessTable {
    rows: Rows,
    revision: u64,
    length: usize,
    row_height: f32,
    tree: bool,
    sort: Sort,
    descending: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct RowDrag {
    source: ProcessKey,
    began: Instant,
    finger: Option<u64>,
    origin: CursorPoint,
    pointer: CursorPoint,
    active: bool,
    cancelled: bool,
}

impl RowDrag {
    fn finger(event: &PointerEventData) -> Option<u64> {
        match event {
            PointerEventData::Mouse(_) => None,
            PointerEventData::Touch(touch) => Some(touch.finger_id),
        }
    }
}

pub(super) fn cancel_drag(drag: &mut State<Option<RowDrag>>) {
    if let Some(motion) = drag.write().as_mut() {
        motion.cancelled = true;
        motion.active = false;
    }
}

#[derive(Clone, Copy, PartialEq)]
struct RowDrop {
    target: ProcessKey,
    after: bool,
    from: usize,
    len: usize,
    boundary: usize,
}

impl RowDrop {
    fn at(app: &Workbench, source: ProcessKey, slot: f32) -> Option<Self> {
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

fn row_slot(
    pointer: CursorPoint,
    body: [f32; 4],
    scroll: ScrollController,
    height: f32,
) -> Option<f32> {
    let [left, top, width, viewport] = body;
    let (x, y) = pointer.to_f32().to_tuple();
    ((left..left + width).contains(&x) && (top..top + viewport).contains(&y))
        .then(|| (y - top + scroll.position().y as f32) / height)
}

impl Component for ProcessTable {
    fn render(&self) -> impl IntoElement {
        let scroll = reorder::use_table_scroll();
        let mut drag = use_state(|| None::<RowDrag>);
        let owner = self.rows.link.clone();
        use_hook(move || owner.0.process_drag.set(Some(drag)));
        let owner = self.rows.link.clone();
        use_drop(move || owner.0.process_scroll.set(None));
        self.rows
            .link
            .0
            .process_scroll
            .set(Some(search_view::ProcessScroll {
                controller: scroll,
                row_height: self.row_height,
            }));
        let owner = self.rows.link.clone();
        use_drop(move || owner.0.process_drag.set(None));
        let mut released = use_state(|| None::<Instant>);
        let body = use_hook(|| Rc::new(Cell::new([0_f32; 4])));
        let measure = body.clone();
        let move_body = body.clone();
        let link = self.rows.link.clone();
        let drop_scroll = scroll;
        let row_height = self.row_height;
        let focus = RowFocus::new(scroll, row_height);
        let owner = self.rows.link.clone();
        let jump_focus = focus.clone();
        use_side_effect_with_deps(&(self.revision, row_height), move |(_, row_height)| {
            if let Some(index) = owner.apply_process_scroll(scroll, *row_height) {
                jump_focus.focus_at(index);
            }
        });
        // Which rows are on screen decides what the sampler reads and what extensions are told.
        let tracker = viewport::track(&self.rows.link, scroll, body.clone(), row_height);
        let motion = *drag.read();
        let focused = *Platform::get().current_window().is_app_focused.read();
        use_side_effect_with_deps(&focused, move |focused| {
            if !focused {
                drag.set_if_modified(None);
            }
        });
        let preview = motion.filter(|drag| drag.active).and_then(|motion| {
            let app = self.rows.link.0.app.borrow();
            let process = app
                .snapshot
                .processes
                .iter()
                .find(|row| row.key == motion.source)?;
            let target = row_slot(motion.pointer, body.get(), scroll, row_height)
                .and_then(|slot| RowDrop::at(&app, motion.source, slot));
            Some((motion.pointer, process.name.clone(), target))
        });
        rect()
            .expanded()
            .content(Content::Flex)
            .a11y_role(if self.tree {
                AccessibilityRole::TreeGrid
            } else {
                AccessibilityRole::Table
            })
            .a11y_alt("Processes")
            .on_capture_global_pointer_move(move |event: Event<PointerEventData>| {
                let mut scroll = scroll;
                let Some(mut motion) = *drag.peek() else {
                    return;
                };
                if motion.cancelled || motion.finger != RowDrag::finger(&event) {
                    return;
                }
                motion.pointer = event.global_location();
                let delta = motion.pointer - motion.origin;
                if motion.active || delta.x.hypot(delta.y) >= 5. {
                    let start_scroll = !motion.active;
                    motion.active = true;
                    drag.set(Some(motion));
                    event.prevent_default();
                    if start_scroll {
                        let bounds = move_body.clone();
                        let began = motion.began;
                        spawn(async move {
                            loop {
                                timer(Duration::from_millis(16)).await;
                                let Some(motion) = (*drag.peek())
                                    .filter(|motion| motion.active && motion.began == began)
                                else {
                                    break;
                                };
                                let [left, top, width, height] = bounds.get();
                                let (x, y) = motion.pointer.to_f32().to_tuple();
                                if !(left..left + width).contains(&x)
                                    || !(top - 24. ..top + height + 24.).contains(&y)
                                {
                                    continue;
                                }
                                let edge = (height / 5.).min(28.);
                                let speed = if y < top + edge {
                                    8
                                } else if y > top + height - edge {
                                    -8
                                } else {
                                    0
                                };
                                if speed != 0 {
                                    scroll
                                        .scroll_to_y(f64::from(scroll.position().y as i32 - speed));
                                }
                            }
                        });
                    }
                }
            })
            .on_capture_global_pointer_up(move |event: Event<PointerEventData>| {
                if !event.is_primary()
                    || drag
                        .peek()
                        .is_none_or(|motion| motion.finger != RowDrag::finger(&event))
                {
                    return;
                }
                let Some(motion) = drag
                    .write()
                    .take()
                    .filter(|drag| drag.active || drag.cancelled)
                else {
                    return;
                };
                released.set(Some(Instant::now()));
                event.prevent_default();
                event.stop_propagation();
                if !motion.cancelled
                    && let Some(slot) =
                        row_slot(event.global_location(), body.get(), drop_scroll, row_height)
                {
                    link.dispatch(|app, _| {
                        if let Some(target) = RowDrop::at(app, motion.source, slot) {
                            app.move_process_row(motion.source, target.target, target.after);
                        }
                    });
                }
            })
            .on_touch_cancel(move |event: Event<TouchEventData>| {
                if drag
                    .peek()
                    .is_some_and(|motion| motion.finger == Some(event.finger_id))
                {
                    drag.set(None);
                }
            })
            .child(ColumnHeader {
                rows: self.rows.clone(),
                sort: self.sort,
                descending: self.descending,
            })
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::flex(1.))
                    .on_sized(move |event: Event<SizedEventData>| {
                        let area = event.area;
                        measure.set([area.min_x(), area.min_y(), area.width(), area.height()]);
                        tracker.report();
                    })
                    .child(
                        VirtualScrollView::new_with_data(
                            (
                                self.rows.clone(),
                                self.revision,
                                drag,
                                released,
                                focus,
                                preview.as_ref().and_then(|(_, _, target)| *target),
                            ),
                            |item, (rows, _, drag, released, focus, preview)| {
                                let index = preview
                                    .map_or(item.index, |target| target.preview_index(item.index));
                                rows.view(index, item.size, *drag, *released, focus)
                            },
                        )
                        .scroll_controller(scroll)
                        .item_size(self.row_height)
                        .drag_scrolling(false)
                        .length(self.length)
                        .height(Size::fill())
                        .width(Size::fill()),
                    ),
            )
            .maybe_child(preview.map(|(pointer, name, _)| {
                ui::menu(self.rows.theme)
                    .width(Size::px(230.))
                    .position(
                        Position::new_global()
                            .left(pointer.x as f32 + 12.)
                            .top(pointer.y as f32 + 12.),
                    )
                    .layer(Layer::Overlay)
                    .a11y_alt("Moving process")
                    .interactive(false)
                    .child(ui::heading(self.rows.theme, name))
            }))
    }
}

#[derive(Clone, PartialEq)]
struct Rows {
    link: Link,
    theme: Palette,
    /// The size of this page's rows, pictures and text (`Config::page_scales`).
    scale: f32,
    widths: [f32; PROCESS_COLUMNS],
    total: f32,
    columns: Rc<[GridColumn]>,
}

#[derive(PartialEq)]
struct ColumnHeader {
    rows: Rows,
    sort: Sort,
    descending: bool,
}

impl Component for ColumnHeader {
    fn render(&self) -> impl IntoElement {
        #[cfg(test)]
        PROCESS_HEADER_RENDERS.set(PROCESS_HEADER_RENDERS.get() + 1);
        self.rows.heading(self.sort, self.descending)
    }
}

impl Rows {
    fn visible_columns(&self) -> impl Iterator<Item = &GridColumn> {
        self.columns.iter().filter(|column| match column {
            GridColumn::Core(index) => self.widths[*index] > 0.,
            GridColumn::Plugin(_) => true,
        })
    }

    fn heading(&self, sort: Sort, descending: bool) -> Element {
        let theme = self.theme;
        rect()
            .width(Size::fill())
            .height(Size::px(32. * self.scale))
            .background(theme.panel)
            .child(reorder::Strip {
                link: self.link.clone(),
                theme,
                viewport: reorder::Viewport::Processes,
                height: 31. * self.scale,
                gap: 0.,
                items: self.heading_cells(sort, descending),
            })
            .child(
                rect()
                    .interactive(false)
                    .width(Size::fill())
                    .height(Size::px(1.))
                    .background(theme.accent.with_a(78)),
            )
            .into_element()
    }

    fn heading_cells(&self, sort: Sort, descending: bool) -> Vec<reorder::Item> {
        let theme = self.theme;
        self.visible_columns()
            .map(|column| {
                let column = match column {
                    GridColumn::Core(column) => *column,
                    GridColumn::Plugin(item) => {
                        let title = item.title.clone();
                        let menu = self.link.clone();
                        let face = rect()
                            .width(Size::fill())
                            .a11y_focusable(true)
                            .height(Size::fill())
                            .a11y_role(AccessibilityRole::ColumnHeader)
                            .a11y_alt(title.clone())
                            .on_secondary_down(move |event: Event<PressEventData>| {
                                workspace_menu::show(
                                    &menu,
                                    &event,
                                    workspace_menu::Target::ProcessPluginColumn(title.clone()),
                                );
                            })
                            .child(cell(
                                item.title.clone(),
                                item.width,
                                theme.muted,
                                false,
                                self.scale,
                            ))
                            .into_element();
                        return reorder::Item {
                            id: reorder::KeyId::Column(layout::Id::Plugin(item.reference())),
                            title: item.title.clone(),
                            width: item.width,
                            face,
                            resize: None,
                        };
                    }
                };
                let width = self.widths[column];
                let (title, action) = process_view::column(column);
                let selected = action == Some(sort);
                let content = rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .horizontal()
                    .cross_align(Alignment::Center)
                    .child(cell(
                        title.to_owned(),
                        width - 8. - if selected { 14. } else { 0. },
                        if selected { theme.accent } else { theme.muted },
                        numeric_column(column),
                        self.scale,
                    ))
                    .maybe_child(selected.then(|| {
                        label()
                            .text(if descending { "▼" } else { "▲" })
                            .font_size(9. * self.scale)
                            .color(theme.accent)
                    }));
                let link = self.link.clone();
                let menu = self.link.clone();
                let heading = rect()
                    .width(Size::fill())
                    .height(Size::fill())
                    .a11y_role(AccessibilityRole::ColumnHeader)
                    .on_secondary_down(move |event: Event<PressEventData>| {
                        workspace_menu::show(
                            &menu,
                            &event,
                            workspace_menu::Target::ProcessColumn(column),
                        );
                    })
                    .child(if let Some(sort) = action {
                        let link = self.link.clone();
                        control(theme, false, true)
                            .width(Size::fill())
                            .height(Size::fill())
                            .padding(Gaps::new_all(0.))
                            .on_press(move |event: Event<PressEventData>| {
                                if reorder::released(&link, &event) {
                                    return;
                                }
                                link.dispatch(|app, ui| {
                                    app.apply_process_header(ui, HeaderAction::Sort(sort))
                                })
                            })
                            .child(content)
                            .into_element()
                    } else {
                        content.into_element()
                    })
                    .into_element();
                reorder::Item {
                    id: reorder::KeyId::Column(layout::Id::Core(column)),
                    title: title.to_owned(),
                    width,
                    face: heading,
                    resize: Some(ui::ResizeHandle {
                        name: format!("Resize {title} column"),
                        value: width,
                        direction: 1.,
                        color: theme.muted,
                        resize: (move |width: f32| {
                            link.dispatch(|app, _| {
                                app.config.column_widths[column] = width
                                    .round()
                                    .clamp(if column == 0 { 96. } else { 54. }, 1600.)
                                    as u16;
                            })
                        })
                        .into(),
                    }),
                }
            })
            .collect()
    }

    fn view(
        &self,
        index: usize,
        height: f32,
        drag: State<Option<RowDrag>>,
        released: State<Option<Instant>>,
        focus: &RowFocus,
    ) -> Element {
        let mut app = self.link.0.app.borrow_mut();
        // The virtual viewport may request the last visible row from the preceding projection.
        let Some(row) = app.display_rows.get(index).copied() else {
            return rect().height(Size::px(height)).into_element();
        };
        let theme = self.theme;
        let line = || row_background(self.total, height);
        match row {
            hierarchy::DisplayRow::Group { category, count } => {
                let collapsed = app.collapsed_groups[category as usize];
                let link = self.link.clone();
                line()
                    .key(format!("group-{}", category as u8))
                    .background(theme.panel)
                    .a11y_role(AccessibilityRole::Row)
                    .child(sized_button(
                        format!(
                            "{} {} · {count}",
                            if collapsed { "▸" } else { "▾" },
                            category.label()
                        ),
                        theme,
                        false,
                        true,
                        13. * self.scale,
                        move || {
                            link.dispatch(|app, ui| {
                                app.apply_process_header(ui, HeaderAction::Toggle(category))
                            })
                        },
                    ))
                    .into_element()
            }
            hierarchy::DisplayRow::Window { process, index } => {
                let key = app.snapshot.processes[app.rows[process]].key;
                let Some(title) = app
                    .snapshot
                    .applications
                    .window_titles
                    .get(&key)
                    .and_then(|titles| titles.get(index))
                else {
                    return line().into_element();
                };
                let title = if title.is_empty() {
                    format!("Window {}", index + 1)
                } else {
                    title.clone()
                };
                line()
                    .key(format!("window-{}-{}-{index}", key.pid, key.start_time))
                    .a11y_role(AccessibilityRole::Row)
                    .a11y_alt(format!("Window: {title}"))
                    .child(
                        rect()
                            .width(Size::px(self.widths[0]))
                            .height(Size::fill())
                            .horizontal()
                            .content(Content::Flex)
                            .cross_align(Alignment::Center)
                            .spacing(5.)
                            .padding((0., 8.))
                            .child(
                                rect().width(Size::px(
                                    (app.depths[process].min(16) as f32 * 17. + 37.)
                                        .min(self.widths[0] - 48.),
                                )),
                            )
                            .child(Glyph::Window.draw_mono(14. * self.scale, theme.muted))
                            .child(
                                label()
                                    .width(Size::flex(1.))
                                    .max_lines(1)
                                    .text_overflow(TextOverflow::Ellipsis)
                                    .font_size(12. * self.scale)
                                    .color(theme.muted)
                                    .text(title),
                            ),
                    )
                    .into_element()
            }
            hierarchy::DisplayRow::Application { entry, .. } => {
                let application = &app.snapshot.applications.entries[entry];
                let state = if app.config.show_process_status_badges {
                    app.snapshot
                        .processes
                        .iter()
                        .find(|process| process.key == application.root)
                        .map(|process| process.status.as_str())
                } else {
                    None
                };
                let expanded =
                    app.expanded_apps.contains(&application.id) || !app.search.trim().is_empty();
                let services: Vec<String> = app
                    .linked_services(entry)
                    .into_iter()
                    .map(|linked| linked.id.name)
                    .collect();
                let tags = app.extension_view().application_tags(&application.id);
                let mut tags = tags.into_iter().peekable();
                let chip_width = if services.is_empty() || tags.peek().is_none() {
                    (self.widths[0] * 0.4).clamp(32., 170.)
                } else {
                    (self.widths[0] * 0.27).clamp(26., 120.)
                };
                let badges = [
                    service_badge(theme, &services, chip_width),
                    application_tag_badge(theme, tags, chip_width),
                ];
                ApplicationRow {
                    link: self.link.clone(),
                    app_id: application.id.clone(),
                    index,
                    focus: focus.clone(),
                    theme,
                    selected: app.selected.is_none()
                        && app.selected_app.as_deref() == Some(application.id.as_str()),
                    width: self.total,
                    height,
                    line: self.application_row(
                        line(),
                        application,
                        expanded,
                        app.snapshot.cpu_ready,
                        badges,
                        state,
                    ),
                }
                .into_element()
            }
            hierarchy::DisplayRow::Process(row) => {
                let process_index = app.rows[row];
                let key = app.snapshot.processes[process_index].key;
                let mut publisher = (self.widths[6] > 0.).then(|| {
                    let Workbench {
                        snapshot,
                        publishers,
                        detail_jobs,
                        ..
                    } = &mut *app;
                    publishers.text(&snapshot.processes[process_index], detail_jobs.is_some())
                });
                let process = &app.snapshot.processes[process_index];
                let id = ProcessRef {
                    pid: key.pid,
                    start: key.start_time,
                };
                let unknown = || "—".to_owned();
                let cells = self
                    .visible_columns()
                    .map(|column| {
                        let i = match column {
                            GridColumn::Plugin(column) => {
                                let value =
                                    app.extension_view().cell(&column.plugin, &column.item, &id);
                                return ProcessCell::Value {
                                    text: value.map_or_else(unknown, |value| value.text.clone()),
                                    width: column.width,
                                    color: value
                                        .and_then(|value| value.tone)
                                        .map_or(theme.muted, |tone| super::tone(theme, tone)),
                                    numeric: false,
                                };
                            }
                            GridColumn::Core(0) => {
                                let application = app.apps[row]
                                    .entry()
                                    .map(|entry| &app.snapshot.applications.entries[entry]);
                                return ProcessCell::Name {
                                    text: process.name.clone(),
                                    width: self.widths[0],
                                    depth: (app.depths[row].min(16) as f32 * 17.)
                                        .min(self.widths[0] - 85.),
                                    expanded: app.branches[row]
                                        .then(|| !app.collapsed.contains(&key)),
                                    icon: RowIcon::for_process(
                                        process,
                                        application,
                                        app.snapshot.applications.window_icons.get(&key),
                                        theme.muted,
                                    )
                                    .scaled(self.scale),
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
                                };
                            }
                            GridColumn::Core(i) => *i,
                        };
                        let text = match i {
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
                            _ => unreachable!("only real process columns are visible"),
                        };
                        ProcessCell::Value {
                            text,
                            width: self.widths[i],
                            color: theme.text,
                            numeric: numeric_column(i),
                        }
                    })
                    .collect();
                ProcessRowPaint {
                    link: self.link.clone(),
                    index,
                    key,
                    height,
                    width: self.total,
                    theme,
                    selected: app.selected == Some(key),
                    drag,
                    released,
                    focus: focus.clone(),
                    cells,
                    scale: self.scale,
                }
                .into_element()
            }
        }
    }

    fn application_row(
        &self,
        line: Rect,
        application: &Application,
        expanded: bool,
        cpu_ready: bool,
        badges: [Option<Element>; 2],
        status: Option<&str>,
    ) -> Element {
        let theme = self.theme;
        let usage = application.usage.as_ref();
        let unavailable = || "—".to_owned();
        let menu = self.link.clone();
        let menu_id = application.id.clone();
        let mut badges = badges.into_iter().flatten();
        line.key(format!("application-{}", application.id))
            .a11y_role(AccessibilityRole::Row)
            .a11y_alt(format!(
                "{} {}",
                if expanded { "Collapse" } else { "Expand" },
                application.name
            ))
            .on_secondary_down(move |event: Event<PressEventData>| {
                let PressEventData::Mouse(mouse) = &*event else {
                    return;
                };
                event.stop_propagation();
                let position = [
                    mouse.global_location.x as f32,
                    mouse.global_location.y as f32,
                ];
                let id = menu_id.clone();
                menu.dispatch(move |app, _| app.open_app_menu(id, position));
            })
            .children(self.visible_columns().map(|column| {
                let i = match column {
                    GridColumn::Core(i) => *i,
                    GridColumn::Plugin(column) => {
                        return cell(unavailable(), column.width, theme.muted, false, self.scale);
                    }
                };
                if i == 0 {
                    let link = self.link.clone();
                    let id = application.id.clone();
                    return control(theme, false, true)
                        .hover_background(Color::TRANSPARENT)
                        .width(Size::px(self.widths[0]))
                        .height(Size::fill())
                        .padding((0., 6.))
                        .child(
                            rect()
                                .width(Size::fill())
                                .height(Size::fill())
                                .horizontal()
                                .content(Content::Flex)
                                .cross_align(Alignment::Center)
                                .spacing(4.)
                                .child(
                                    label()
                                        .width(Size::px(16. * self.scale))
                                        .font_size(16. * self.scale)
                                        .color(theme.muted)
                                        .text(if expanded { "▾" } else { "▸" }),
                                )
                                .child(with_state(
                                    RowIcon::new(
                                        application.icon.as_ref(),
                                        Glyph::Program,
                                        theme.muted,
                                    )
                                    .scaled(self.scale)
                                    .into_element(),
                                    status.and_then(|state| {
                                        state_indicator(
                                            theme,
                                            state,
                                            "Main process state",
                                            self.scale,
                                        )
                                    }),
                                    self.scale,
                                ))
                                .child(
                                    label()
                                        .width(Size::flex(1.))
                                        .max_lines(1)
                                        .text_overflow(TextOverflow::Ellipsis)
                                        .font_size(13. * self.scale)
                                        .color(theme.text)
                                        .text(application.name.clone()),
                                )
                                .children(badges.by_ref()),
                        )
                        .on_press(move |_| {
                            link.dispatch(|app, _| {
                                app.toggle_application(&id);
                                app.select_application_row(id.clone());
                            })
                        })
                        .into_element();
                }
                let value = usage.and_then(|usage| {
                    // A sum over processes that were not all measured is a lower bound.
                    let io = |value: u64| {
                        let mut text = view::bytes(value);
                        if usage.io_measured_processes < usage.processes {
                            text.push('+');
                        }
                        text
                    };
                    match i {
                        2 if cpu_ready => Some(format!("{:.2}", usage.cpu_percent)),
                        3 => usage.memory_bytes.map(|value| {
                            let mut text = view::bytes(value);
                            if usage.memory_measured_processes < usage.processes {
                                text.push('+');
                            }
                            text
                        }),
                        4 => usage
                            .read_bytes
                            .zip(usage.write_bytes)
                            .map(|(read, write)| io(read.saturating_add(write))),
                        8 => usage.gpu_percent.map(|value| {
                            format!(
                                "{value:.2}{}",
                                if usage.gpu_measured_processes < usage.processes {
                                    "+"
                                } else {
                                    ""
                                }
                            )
                        }),
                        9 => usage.gpu_memory_bytes.map(|value| {
                            let mut text = view::bytes(value);
                            if usage.gpu_memory_measured_processes < usage.processes {
                                text.push('+');
                            }
                            text
                        }),
                        10 => usage.read_bytes.map(io),
                        11 => usage.write_bytes.map(io),
                        crate::config::THREADS_COLUMN => usage.thread_count.map(|value| {
                            let mut text = value.to_string();
                            if usage.thread_count_measured_processes < usage.processes {
                                text.push('+');
                            }
                            text
                        }),
                        _ => None,
                    }
                });
                cell(
                    value.unwrap_or_else(unavailable),
                    self.widths[i],
                    theme.text,
                    numeric_column(i),
                    self.scale,
                )
            }))
            .into_element()
    }
}

/// Show short service names in the chip and full unit names in its tooltip.
fn service_badge(theme: Palette, services: &[String], width: f32) -> Option<Element> {
    let text = match services {
        [] => return None,
        [one] => short_unit(one).to_owned(),
        many => format!("{} services", many.len()),
    };
    let full = format!("Runs as service: {}", services.join(", "));
    Some(application_badge(theme, theme.accent, text, full, width))
}

fn application_tag_badge<'a>(
    theme: Palette,
    mut tags: impl Iterator<Item = (&'a str, &'a str)>,
    width: f32,
) -> Option<Element> {
    use std::fmt::Write;
    const MAX_DETAILS: usize = 4;
    let (first, author) = tags.next()?;
    let mut full = format!("Extension tags:\n{first} — {author}");
    let mut count = 1;
    for (text, author) in tags {
        if count < MAX_DETAILS {
            let _ = write!(full, "\n{text} — {author}");
        }
        count += 1;
    }
    let text = if count == 1 {
        first.to_owned()
    } else {
        format!("{count} tags")
    };
    if count > MAX_DETAILS {
        let _ = write!(full, "\n+{} more", count - MAX_DETAILS);
    }
    Some(application_badge(theme, theme.text, text, full, width))
}

fn application_badge(
    theme: Palette,
    color: Color,
    text: String,
    full: String,
    width: f32,
) -> Element {
    ui::wrapped_tip(
        theme,
        full.clone(),
        ui::TipSide::Below,
        rect()
            .max_width(Size::px(width))
            .padding((1., 6.))
            .corner_radius(8.)
            .border(Border::new().fill(color.with_a(110)).width(1.))
            .a11y_alt(full)
            .child(
                label()
                    .max_width(Size::px(width - 12.))
                    .font_size(10.)
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis)
                    .color(color)
                    .text(text),
            ),
    )
}

/// A unit name as people read it: without `.service`, without the D-Bus activation prefix
/// (`dbus-:1.3-org.gnome.Nautilus@1` is `org.gnome.Nautilus`) and without a numeric instance.
fn short_unit(name: &str) -> &str {
    let name = name.strip_suffix(".service").unwrap_or(name);
    let name = name
        .strip_prefix("dbus-:")
        .and_then(|rest| rest.split_once('-'))
        .map_or(name, |(_, bus_name)| bus_name);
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

fn row_background(width: f32, height: f32) -> Rect {
    rect()
        .width(Size::px(width))
        .height(Size::px(height))
        .horizontal()
        .cross_align(Alignment::Center)
}

/// The fill of a row, inset and rounded like Peersus's cards: the accent wash of a selection,
/// a subtler neutral for hover, nothing at rest. A small accent bar is the second cue.
fn row_highlight(
    theme: Palette,
    selected: bool,
    hovered: bool,
    width: f32,
    height: f32,
) -> Element {
    let fill = if selected {
        theme.selected
    } else if hovered {
        theme.hover
    } else {
        Color::TRANSPARENT
    };
    rect()
        .position(Position::new_absolute().left(4.).top(1.))
        .width(Size::px((width - 8.).max(0.)))
        .height(Size::px((height - 2.).max(0.)))
        .interactive(false)
        .corner_radius(8.)
        .background(fill)
        .maybe_child(selected.then(|| {
            rect()
                .width(Size::px(3.))
                .height(Size::fill())
                .corner_radius(2.)
                .background(theme.accent)
        }))
        .into_element()
}

/// An application group row: the line itself plus the same rounded fill, hover and selection
/// a process row has, so both read alike. Its own component so hover is per row and cheap.
#[derive(PartialEq)]
struct ApplicationRow {
    link: Link,
    app_id: String,
    index: usize,
    focus: RowFocus,
    theme: Palette,
    selected: bool,
    width: f32,
    height: f32,
    line: Element,
}

impl Component for ApplicationRow {
    fn render(&self) -> impl IntoElement {
        let mut hovered = use_state(|| false);
        let theme = self.theme;
        let id = use_a11y();
        let focused = use_focus(id);
        let index = self.index;
        self.focus.register(index, id);
        let focus = self.focus.clone();
        let link = self.link.clone();
        let app_id = self.app_id.clone();
        rect()
            // A virtual item must consume exactly its row height, not the rest of the viewport.
            .width(Size::px(self.width))
            .height(Size::px(self.height))
            .a11y_id(id)
            .a11y_role(AccessibilityRole::Row)
            .a11y_focusable(true)
            .on_sized(move |_| focus.laid_out(index, id))
            .on_key_down(move |event: Event<KeyboardEventData>| {
                if id.is_focused() && event.modifiers.is_empty() && event.is_press_event() {
                    event.stop_propagation();
                    event.prevent_default();
                    link.dispatch(|app, _| {
                        app.toggle_application(&app_id);
                        app.select_application_row(app_id.clone());
                    });
                }
            })
            .border(Border::bottom(theme.muted.with_a(36), 1.))
            .background(theme.background)
            .on_pointer_enter(move |_| hovered.set_if_modified(true))
            .on_pointer_leave(move |_| hovered.set_if_modified(false))
            .child(row_highlight(
                theme,
                self.selected,
                hovered(),
                self.width,
                self.height,
            ))
            .child(self.line.clone())
            .maybe_child((focused() == Focus::Keyboard).then(|| {
                rect()
                    .interactive(false)
                    .position(Position::new_absolute().left(0.).top(0.))
                    .width(Size::fill())
                    .height(Size::fill())
                    .border(Border::left(theme.accent, 2.))
            }))
    }
}

#[derive(PartialEq)]
enum ProcessCell {
    Name {
        text: String,
        width: f32,
        depth: f32,
        expanded: Option<bool>,
        icon: RowIcon,
        via_service: bool,
        window_count: usize,
        status: Option<String>,
    },
    Value {
        text: String,
        width: f32,
        color: Color,
        numeric: bool,
    },
}

/// Only visible presentation reaches the component diff; a new snapshot's
/// sequence or an unshown measurement does not rebuild an unchanged row.
#[derive(PartialEq)]
struct ProcessRowPaint {
    link: Link,
    index: usize,
    key: ProcessKey,
    height: f32,
    width: f32,
    theme: Palette,
    selected: bool,
    drag: State<Option<RowDrag>>,
    released: State<Option<Instant>>,
    focus: RowFocus,
    cells: Vec<ProcessCell>,
    /// The size of this page's rows, pictures and text (`Config::page_scales`).
    scale: f32,
}

#[cfg(test)]
std::thread_local! {
    pub(super) static PROCESS_ROW_RENDERS: Cell<usize> = const { Cell::new(0) };
    pub(super) static PROCESS_HEADER_RENDERS: Cell<usize> = const { Cell::new(0) };
}

impl Component for ProcessRowPaint {
    fn render(&self) -> impl IntoElement {
        #[cfg(test)]
        PROCESS_ROW_RENDERS.with(|renders| renders.set(renders.get() + 1));
        let key = self.key;
        let theme = self.theme;
        let mut drag = self.drag;
        let mut hovered = use_state(|| false);
        let released = self.released;
        let select = self.link.clone();
        let menu = self.link.clone();
        let line = row_background(self.width, self.height)
            .key(format!("process-{}-{}", key.pid, key.start_time))
            .on_pointer_enter(move |_| hovered.set_if_modified(true))
            .on_pointer_leave(move |_| hovered.set_if_modified(false))
            .on_pointer_down(move |event: Event<PointerEventData>| {
                if event.is_primary() && drag.peek().is_none() {
                    let origin = event.global_location();
                    drag.set(Some(RowDrag {
                        source: key,
                        began: Instant::now(),
                        finger: RowDrag::finger(&event),
                        origin,
                        pointer: origin,
                        active: false,
                        cancelled: false,
                    }));
                } else if let PointerEventData::Mouse(mouse) = &*event
                    && mouse.button == Some(MouseButton::Right)
                {
                    event.stop_propagation();
                    menu.dispatch(|app, _| {
                        app.open_process_menu(
                            key,
                            [
                                mouse.global_location.x as f32,
                                mouse.global_location.y as f32,
                            ],
                        );
                    });
                }
            })
            .border(Border::bottom(theme.muted.with_a(22), 1.))
            .background(theme.background)
            .child(row_highlight(
                theme,
                self.selected,
                hovered(),
                self.width,
                self.height,
            ))
            .on_press(move |_| {
                if released
                    .peek()
                    .is_some_and(|at| at.elapsed() < Duration::from_millis(80))
                {
                    return;
                }
                select.dispatch(|app, ui| {
                    app.process_menu = None;
                    let now = Instant::now();
                    let second = ui.0.row_press.get().is_some_and(|(previous, at)| {
                        previous == key && now.duration_since(at) < Duration::from_millis(450)
                    });
                    ui.0.row_press.set(Some((key, now)));
                    app.select_process_row(ui, key, second);
                })
            })
            .children(self.cells.iter().map(|value| match value {
                ProcessCell::Value {
                    text,
                    width,
                    color,
                    numeric,
                } => cell(text.clone(), *width, *color, *numeric, self.scale),
                ProcessCell::Name {
                    text,
                    width,
                    depth,
                    expanded,
                    icon,
                    via_service,
                    window_count,
                    status,
                } => {
                    let branch = expanded.is_some();
                    let expand = self.link.clone();
                    rect()
                        .width(Size::px(*width))
                        .height(Size::fill())
                        .a11y_role(AccessibilityRole::Cell)
                        .overflow(Overflow::Clip)
                        .horizontal()
                        .content(Content::Flex)
                        .cross_align(Alignment::Center)
                        .child(rect().width(Size::px(*depth + 6.)))
                        .child(
                            rect()
                                .width(Size::px(20. * self.scale))
                                .height(Size::fill())
                                .center()
                                .on_pointer_down(move |event: Event<PointerEventData>| {
                                    if branch {
                                        event.stop_propagation();
                                    }
                                })
                                .maybe_child(expanded.map(|expanded| {
                                    control(theme, false, true)
                                        .width(Size::px(20. * self.scale))
                                        .height(Size::px(20. * self.scale))
                                        .padding(Gaps::new_all(0.))
                                        .on_press(move |event: Event<PressEventData>| {
                                            event.stop_propagation();
                                            expand.dispatch(|app, _| {
                                                app.toggle_process_children(key)
                                            });
                                        })
                                        .child(
                                            label()
                                                .font_size(16. * self.scale)
                                                .color(theme.muted)
                                                .text(if expanded { "▾" } else { "▸" }),
                                        )
                                })),
                        )
                        .child(with_state(
                            icon.clone().into_element(),
                            status.as_deref().and_then(|status| {
                                state_indicator(theme, status, "State", self.scale)
                            }),
                            self.scale,
                        ))
                        .child(
                            label()
                                .width(Size::flex(1.))
                                .max_lines(1)
                                .text_overflow(TextOverflow::Ellipsis)
                                .font_size(13. * self.scale)
                                .color(theme.text)
                                .text(text.clone()),
                        )
                        .maybe_child((*window_count != 0).then(|| {
                            label()
                                .font_size(10. * self.scale)
                                .max_lines(1)
                                .color(theme.muted)
                                .text(if *window_count == 1 {
                                    "1 window".into()
                                } else {
                                    format!("{window_count} windows")
                                })
                        }))
                        .maybe_child(via_service.then(|| {
                            label()
                                .font_size(10. * self.scale)
                                .max_lines(1)
                                .color(theme.muted)
                                .text("via service")
                        }))
                        .into_element()
                }
            }))
            .into_element();
        ProcessRowFocus {
            link: self.link.clone(),
            index: self.index,
            key,
            focus: self.focus.clone(),
            line,
            width: self.width,
            theme,
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct RowIcon {
    artwork: Option<RowArtwork>,
    fallback: Glyph,
    color: Color,
    size: f32,
}

#[derive(Clone, PartialEq)]
struct RowArtwork {
    id: u64,
    bytes: Arc<[u8]>,
    svg: bool,
}

// Visible rows share one thumbnail, and a short grace period avoids decoding it
// again during quick scrolling without keeping unused encoded and raster data indefinitely.
const ROW_ARTWORK_CACHE_GRACE: Duration = Duration::from_secs(2);

impl RowIcon {
    pub(super) fn new(icon: Option<&ApplicationIcon>, fallback: Glyph, color: Color) -> Self {
        let artwork = icon.map(|icon| {
            let mut key = DefaultHasher::new();
            ("application-icon", &icon.uri).hash(&mut key);
            RowArtwork {
                id: key.finish(),
                bytes: icon.bytes.clone(),
                svg: icon.uri.ends_with(".svg"),
            }
        });
        Self {
            artwork,
            fallback,
            color,
            size: glyph::ROW_SIZE,
        }
    }

    /// The icon at `scale` times the row icon size.
    pub(super) fn scaled(self, scale: f32) -> Self {
        Self {
            size: glyph::ROW_SIZE * scale,
            ..self
        }
    }

    pub(super) fn for_process(
        process: &ProcessRow,
        application: Option<&Application>,
        window_icon: Option<&ApplicationIcon>,
        color: Color,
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
            color,
        )
    }
}

// This component depends on icon identity and color, not on sampled metrics.
impl Component for RowIcon {
    fn render(&self) -> impl IntoElement {
        let glyph = self.fallback;
        let color = self.color;
        let size = self.size;
        let fallback = move || glyph.draw(size, color);
        let Some(artwork) = &self.artwork else {
            return fallback().into_element();
        };
        let source = ImageSource::Bytes(artwork.id, Bytes::from_owner(artwork.bytes.clone()));
        let error = move |_: String| fallback().into_element();
        if artwork.svg {
            glyph::decorative(
                SvgViewer::new(source)
                    .width(Size::px(size))
                    .height(Size::px(size))
                    .color(color)
                    .show_loader(false)
                    .asset_age(ROW_ARTWORK_CACHE_GRACE)
                    .async_rasterization(true)
                    .error_renderer(error),
            )
            .into_element()
        } else {
            glyph::decorative(
                ImageViewer::new(source)
                    .width(Size::px(size))
                    .height(Size::px(size))
                    .asset_age(ROW_ARTWORK_CACHE_GRACE)
                    .loading_placeholder(fallback())
                    .error_renderer(error),
            )
            .into_element()
        }
    }
}

fn numeric_column(index: usize) -> bool {
    matches!(index, 1..=4 | 8..=crate::config::THREADS_COLUMN)
}

/// Room the state sign takes beside an icon, kept on every row so names stay aligned.
const STATE_OVERHANG: f32 = 5.;
const STATE_SIZE: f32 = 9.;

/// An icon with its state sign, when there is one, small at its top right corner.
fn with_state(icon: Element, indicator: Option<Element>, scale: f32) -> Element {
    rect()
        .width(Size::px((glyph::ROW_SIZE + STATE_OVERHANG) * scale))
        .height(Size::px(glyph::ROW_SIZE * scale))
        .child(icon)
        .maybe_child(indicator)
        .into_element()
}

/// Marks only states the sampler actually reported, without inferring a state from CPU usage.
fn state_indicator(theme: Palette, status: &str, title: &str, scale: f32) -> Option<Element> {
    let (glyph, ink) = match status {
        "Running" | "Runnable" | "Waking" => (Glyph::StateRunning, theme.accent),
        "Sleeping" => (Glyph::Moon, theme.text),
        "Idle" | "Parked" | "UninterruptibleDiskSleep" => (Glyph::StateWaiting, theme.text),
        "Paused" | "Suspended" | "Stopped" | "Tracing" => (Glyph::StatePaused, theme.text),
        "Zombie" | "Dead" => (Glyph::Close, theme.text),
        _ => return None,
    };
    let name = format!("{title}: {status}");
    Some(
        rect()
            .position(Position::new_absolute().right(0.).top(-3.))
            .child(ui::tip(
                theme,
                name.clone(),
                ui::TipSide::Right,
                rect()
                    .a11y_role(AccessibilityRole::Image)
                    .a11y_alt(name)
                    .child(glyph.draw(STATE_SIZE * scale, ink)),
            ))
            .into_element(),
    )
}

fn cell(text: String, width: f32, color: Color, numeric: bool, scale: f32) -> Element {
    rect()
        .width(Size::px(width))
        .height(Size::fill())
        .a11y_role(AccessibilityRole::Cell)
        .overflow(Overflow::Clip)
        .padding((0., 8.))
        .main_align(Alignment::Center)
        .child(
            label()
                .width(Size::fill())
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .text(text)
                .font_size(12. * scale)
                .color(color)
                .maybe(numeric, |el| {
                    el.font_family("monospace").text_align(TextAlign::Right)
                }),
        )
        .into_element()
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
