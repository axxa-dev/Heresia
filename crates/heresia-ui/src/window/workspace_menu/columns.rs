//! One ordered checklist and the same move operation as the table headers.
use super::*;
use crate::app::{layout::Id, process_view::Column};
use crate::config::{PROCESS_COLUMN_LABELS, PROCESS_COLUMNS, is_core_process_column};

const ROW: f32 = 30.;
pub(super) const WIDTH: f32 = 270.;

/// Restore the default columns, widths and visibility.
pub(in crate::window) fn reset(app: &mut Workbench) {
    app.config.column_order = crate::config::DEFAULT_COLUMN_ORDER;
    app.config.column_widths = [0; crate::config::PROCESS_COLUMNS];
    app.config.hidden_columns = crate::config::DEFAULT_HIDDEN_COLUMNS.to_vec();
    app.config.plugin_column_visibility.clear();
    app.config.plugin_column_slots.clear();
    app.config.show_io = true;
}

/// The title of the checkbox: it names what pressing it does.
pub(in crate::window) fn toggle_name(title: &str, visible: bool) -> String {
    if visible {
        format!("Hide {title} column")
    } else {
        format!("Show {title} column")
    }
}

/// Popover height for the current column set.
pub(super) fn height(app: &Workbench) -> f32 {
    let extensions = app.plugin_columns().len();
    let core = (0..PROCESS_COLUMNS)
        .filter(|&index| is_core_process_column(index))
        .count();
    26. + ROW * (core + extensions) as f32 + 64.
}

pub(super) fn content(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let entries = app
        .ordered_columns(app.plugin_columns())
        .into_iter()
        .map(|column| match column {
            Column::Core(index) => (
                Id::Core(index),
                PROCESS_COLUMN_LABELS[index].to_owned(),
                app.config.process_column_visible(index),
            ),
            Column::Plugin(column) => {
                let reference = column.reference();
                let visible = app.config.plugin_column_visible(&reference);
                (Id::Plugin(reference), column.title, visible)
            }
        })
        .collect();
    ColumnList {
        link: link.clone(),
        theme,
        entries,
    }
    .into_element()
}

#[derive(PartialEq)]
struct ColumnList {
    link: Link,
    theme: Palette,
    entries: Vec<(Id<usize>, String, bool)>,
}

/// The row a grip dragged by `dy` pixels lands on.
pub(in crate::window) fn landing(position: usize, dy: f32, count: usize) -> usize {
    ((position as f32 + (dy / ROW).round()).max(0.) as usize).min(count.saturating_sub(1))
}

impl Component for ColumnList {
    fn render(&self) -> impl IntoElement {
        let theme = self.theme;
        // (grabbed position, press y) while a grip is held; (position, travel) once it moves.
        let mut grab = use_state(|| None::<(usize, f64)>);
        let mut moved = use_state(|| None::<(usize, f32)>);
        let ids: Rc<[_]> = self.entries.iter().map(|(id, ..)| id.clone()).collect();
        let (finish_link, release_ids) = (self.link.clone(), ids.clone());
        let count = self.entries.len();
        let motion = moved().filter(|(from, _)| *from < count);
        let mut order: Vec<_> = (0..count).collect();
        if let Some((from, dy)) = motion {
            order.remove(from);
            order.insert(landing(from, dy, count), from);
        }
        let rows = order.into_iter().enumerate().map(|(slot, position)| {
            let (id, title, visible) = &self.entries[position];
            let can_hide = *id != Id::Core(0);
            let toggle_id = id.clone();
            let visible = *visible;
            let link = self.link.clone();
            let toggle = self.link.clone();
            let key_ids = ids.clone();
            let lifted = motion.filter(|(from, _)| *from == position);
            let offset = lifted.map_or(0., |(_, dy)| {
                dy - (slot as f32 - position as f32) * (ROW + 2.)
            });
            let name = toggle_name(title, visible);
            rect()
                .key(id)
                .width(Size::fill())
                .height(Size::px(ROW))
                .horizontal()
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .spacing(6.)
                .padding((0., 6.))
                .corner_radius(6.)
                .maybe(lifted.is_some(), |row| {
                    row.background(theme.fill)
                        .offset_y(offset)
                        .border(Border::new().fill(theme.accent).width(2.))
                })
                .child(
                    rect()
                        .width(Size::px(22.))
                        .height(Size::px(ROW))
                        .center()
                        .cursor(CursorIcon::Grab)
                        .a11y_role(AccessibilityRole::Button)
                        .a11y_alt(format!("Move {title}"))
                        .a11y_focusable(true)
                        .on_pointer_down(move |event: Event<PointerEventData>| {
                            if event.is_primary() {
                                grab.set(Some((position, event.global_location().y)));
                            }
                        })
                        .on_key_down(move |event: Event<KeyboardEventData>| {
                            let neighbor = match event.key {
                                Key::Named(NamedKey::ArrowUp) if position > 0 => position - 1,
                                Key::Named(NamedKey::ArrowDown) if position + 1 < count => {
                                    position + 1
                                }
                                _ => return,
                            };
                            event.stop_propagation();
                            event.prevent_default();
                            link.dispatch(|app, _| {
                                app.move_process_column(&key_ids[position], &key_ids[neighbor])
                            });
                        })
                        .child(label().text("⋮⋮").font_size(13.).color(theme.muted)),
                )
                .child(
                    rect()
                        .width(Size::flex(1.))
                        .height(Size::px(ROW))
                        .horizontal()
                        .cross_align(Alignment::Center)
                        .spacing(8.)
                        .a11y_role(AccessibilityRole::CheckBox)
                        .a11y_alt(name)
                        .a11y_focusable(can_hide)
                        .a11y_enabled(can_hide)
                        .maybe(can_hide, |row| {
                            row.cursor(CursorIcon::Pointer).on_press(
                                move |event: Event<PressEventData>| {
                                    event.stop_propagation();
                                    toggle.dispatch(|app, _| match &toggle_id {
                                        Id::Core(index) => {
                                            app.config.set_process_column_visible(*index, !visible)
                                        }
                                        Id::Plugin(reference) => app
                                            .config
                                            .set_plugin_column_visible(reference, !visible),
                                    });
                                },
                            )
                        })
                        .child(check_box(theme, visible, can_hide))
                        .child(
                            label()
                                .text(title.clone())
                                .font_size(13.)
                                .color(if can_hide { theme.text } else { theme.muted }),
                        ),
                )
                .into_element()
        });
        let reset = self.link.clone();
        ui::menu(theme)
            .spacing(2.)
            .padding(8.)
            .on_capture_global_pointer_move(move |event: Event<PointerEventData>| {
                let Some((position, start)) = *grab.peek() else {
                    return;
                };
                let dy = (event.global_location().y - start) as f32;
                if moved.peek().is_some() || dy.abs() >= 4. {
                    event.prevent_default();
                    moved.set(Some((position, dy)));
                }
            })
            .on_capture_global_pointer_up(move |event: Event<PointerEventData>| {
                if !event.is_primary() {
                    return;
                }
                let held = grab.write().take();
                let travel = moved.write().take();
                if let (Some((position, _)), Some((_, dy))) = (held, travel)
                    && position < release_ids.len()
                {
                    let target = landing(position, dy, release_ids.len());
                    if target != position {
                        finish_link.dispatch(|app, _| {
                            app.move_process_column(&release_ids[position], &release_ids[target])
                        });
                    }
                }
            })
            .child(ui::heading(theme, "Columns").font_size(14.))
            .children(rows)
            .child(button("Reset columns", theme, false, true, move || {
                reset.dispatch(|app, _| self::reset(app))
            }))
            .into_element()
    }
}

pub(super) fn check_box(theme: Palette, checked: bool, enabled: bool) -> Element {
    rect()
        .width(Size::px(16.))
        .height(Size::px(16.))
        .corner_radius(4.)
        .center()
        .background(if checked {
            if enabled { theme.accent } else { theme.muted }
        } else {
            Color::TRANSPARENT
        })
        .border(
            Border::new()
                .width(1.5)
                .alignment(BorderAlignment::Inner)
                .fill(if enabled { theme.accent } else { theme.muted }),
        )
        .maybe_child(checked.then(|| label().text("✓").font_size(11.).color(theme.background)))
        .into_element()
}
