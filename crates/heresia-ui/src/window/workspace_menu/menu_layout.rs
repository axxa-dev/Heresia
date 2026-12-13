//! "Customize right-click menu": reorder or hide the entries of the process or application
//! group right-click menu. Entries are kept by stable id (plugins by plugin id); unknown ids
//! are ignored and new entries are appended in the default order. Properties stays last and
//! cannot be hidden; a layout saved while Quick View was a separate entry reads that id as
//! Properties.
use super::*;
use crate::app::MenuLayoutKind;
use crate::window::processes::{self, Arrangeable};

const ROW: f32 = 30.;
pub(super) const WIDTH: f32 = 300.;
const PINNED: &str = "Always shown, always last";
const DRAG: &str = "Drag to reorder";

/// The entries the open menu offers, in default order.
fn catalog(app: &Workbench) -> Vec<Arrangeable> {
    match app.menu_layout {
        MenuLayoutKind::Process => processes::menu_catalog(app),
        MenuLayoutKind::Application => processes::app_menu_catalog(),
    }
}

/// The saved order and hidden ids of the menu being arranged.
fn saved(app: &Workbench) -> (&Vec<String>, &Vec<String>) {
    match app.menu_layout {
        MenuLayoutKind::Process => (
            &app.config.process_menu_order,
            &app.config.process_menu_hidden,
        ),
        MenuLayoutKind::Application => (&app.config.app_menu_order, &app.config.app_menu_hidden),
    }
}

fn saved_mut(app: &mut Workbench) -> (&mut Vec<String>, &mut Vec<String>) {
    match app.menu_layout {
        MenuLayoutKind::Process => (
            &mut app.config.process_menu_order,
            &mut app.config.process_menu_hidden,
        ),
        MenuLayoutKind::Application => (
            &mut app.config.app_menu_order,
            &mut app.config.app_menu_hidden,
        ),
    }
}

pub(super) fn height(app: &Workbench) -> f32 {
    (ROW + 2.) * catalog(app).len() as f32 + 124.
}

/// The entries in display order, hidden ones included, as the popover lists them.
pub(in crate::window) fn ordered_ids(app: &Workbench) -> Vec<Arrangeable> {
    let mut catalog = catalog(app);
    let mut out = Vec::with_capacity(catalog.len());
    for id in saved(app).0 {
        let id = processes::menu_entry_id(id);
        if let Some(at) = catalog.iter().position(|known| known.id == id) {
            out.push(catalog.remove(at));
        }
    }
    out.extend(catalog);
    if let Some(at) = out.iter().position(|entry| entry.id == "properties") {
        let pinned = out.remove(at);
        out.push(pinned);
    }
    out
}

pub(super) fn content(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let rows = ordered_ids(app)
        .into_iter()
        .map(|entry| {
            let shown = entry.id == "properties"
                || !saved(app)
                    .1
                    .iter()
                    .any(|hidden| processes::menu_entry_id(hidden) == entry.id);
            Row { entry, shown }
        })
        .collect();
    MenuLayoutList {
        link: link.clone(),
        theme,
        rows,
        customized: !saved(app).0.is_empty() || !saved(app).1.is_empty(),
        kind: app.menu_layout,
    }
    .into_element()
}

#[derive(PartialEq)]
struct Row {
    entry: Arrangeable,
    shown: bool,
}

#[derive(PartialEq)]
struct MenuLayoutList {
    link: Link,
    theme: Palette,
    rows: Vec<Row>,
    /// The layout differs from the default one, so there is something to reset.
    customized: bool,
    kind: MenuLayoutKind,
}

/// Record the current order explicitly after a move.
fn move_entry(app: &mut Workbench, from: &str, to: &str) {
    let mut ids: Vec<String> = ordered_ids(app).into_iter().map(|entry| entry.id).collect();
    let (Some(source), Some(target)) = (
        ids.iter().position(|id| id == from),
        ids.iter().position(|id| id == to),
    ) else {
        return;
    };
    let moved = ids.remove(source);
    ids.insert(target, moved);
    *saved_mut(app).0 = ids;
}

/// A small padlock drawn from shapes, for the entry that cannot move or hide.
fn lock(theme: Palette) -> Element {
    let ink = theme.muted;
    ui::tip(
        theme,
        PINNED,
        ui::TipSide::Above,
        rect()
            .width(Size::px(22.))
            .height(Size::px(ROW))
            .center()
            .a11y_alt(PINNED)
            .child(
                rect()
                    .width(Size::px(12.))
                    .cross_align(Alignment::Center)
                    .child(
                        rect()
                            .width(Size::px(8.))
                            .height(Size::px(5.))
                            .overflow(Overflow::Clip)
                            .child(
                                rect()
                                    .width(Size::px(8.))
                                    .height(Size::px(10.))
                                    .corner_radius(4.)
                                    .border(
                                        Border::new()
                                            .width(1.5)
                                            .alignment(BorderAlignment::Inner)
                                            .fill(ink),
                                    ),
                            ),
                    )
                    .child(
                        rect()
                            .width(Size::px(12.))
                            .height(Size::px(8.))
                            .corner_radius(2.)
                            .background(ink),
                    ),
            ),
    )
}

/// What marks an entry as the same item the menu shows: a submenu has an arrow, and an
/// extension's entry says whose it is.
fn trailing(theme: Palette, entry: &Arrangeable) -> [Option<Element>; 2] {
    [
        entry.extension.then(|| {
            rect()
                .padding((1., 6.))
                .corner_radius(8.)
                .border(
                    Border::new()
                        .width(1.)
                        .alignment(BorderAlignment::Inner)
                        .fill(theme.muted.with_a(90)),
                )
                .child(label().text("Extension").font_size(10.).color(theme.muted))
                .into_element()
        }),
        entry.submenu.then(|| {
            label()
                .text("›")
                .font_size(16.)
                .color(theme.muted)
                .into_element()
        }),
    ]
}

impl Component for MenuLayoutList {
    fn render(&self) -> impl IntoElement {
        let theme = self.theme;
        let mut grab = use_state(|| None::<(usize, f64)>);
        let mut moved = use_state(|| None::<(usize, f32)>);
        let ids: Vec<String> = self.rows.iter().map(|row| row.entry.id.clone()).collect();
        let (finish_link, release_ids) = (self.link.clone(), ids.clone());
        let count = self.rows.len();
        // Properties is always last and is not a place an entry can be dropped on.
        let movable = if ids.last().is_some_and(|id| id == "properties") {
            count - 1
        } else {
            count
        }
        .max(1);
        let rows = self.rows.iter().enumerate().map(|(position, row)| {
            let id = row.entry.id.clone();
            let (title, shown) = (row.entry.title.clone(), row.shown);
            let pinned = id == "properties";
            let (link, toggle) = (self.link.clone(), self.link.clone());
            let key_ids = ids.clone();
            let own = id.clone();
            let lifted = moved().filter(|(from, _)| *from == position);
            // The drop indicator sits where the entry will land: below the row it moves down
            // past, above the row it moves up past.
            let landing = moved().and_then(|(from, dy)| {
                (from != position && columns::landing(from, dy, movable) == position)
                    .then_some(from < position)
            });
            let leading = if pinned {
                lock(theme)
            } else {
                ui::tip(
                    theme,
                    DRAG,
                    ui::TipSide::Above,
                    rect()
                        .width(Size::px(22.))
                        .height(Size::px(ROW))
                        .center()
                        .cursor(CursorIcon::Pointer)
                        .a11y_role(AccessibilityRole::Button)
                        .a11y_alt(DRAG)
                        .a11y_focusable(true)
                        .on_pointer_down(move |event: Event<PointerEventData>| {
                            if event.is_primary() {
                                grab.set(Some((position, event.global_location().y)));
                            }
                        })
                        .on_key_down(move |event: Event<KeyboardEventData>| {
                            let neighbor = match event.key {
                                Key::Named(NamedKey::ArrowUp) if position > 0 => position - 1,
                                Key::Named(NamedKey::ArrowDown) if position + 1 < movable => {
                                    position + 1
                                }
                                _ => return,
                            };
                            event.stop_propagation();
                            event.prevent_default();
                            let (from, to) = (own.clone(), key_ids[neighbor].clone());
                            link.dispatch(move |app, _| move_entry(app, &from, &to));
                        })
                        .child(label().text("⋮⋮").font_size(13.).color(theme.muted)),
                )
            };
            let name = if shown {
                format!("Hide {title} entry")
            } else {
                format!("Show {title} entry")
            };
            let heading = if pinned {
                rect()
                    .width(Size::flex(1.))
                    .height(Size::px(ROW))
                    .horizontal()
                    .cross_align(Alignment::Center)
                    .child(label().text(title.clone()).font_size(13.).color(theme.text))
                    .into_element()
            } else {
                rect()
                    .width(Size::flex(1.))
                    .height(Size::px(ROW))
                    .horizontal()
                    .cross_align(Alignment::Center)
                    .spacing(8.)
                    .a11y_role(AccessibilityRole::CheckBox)
                    .a11y_alt(name)
                    .a11y_focusable(true)
                    .cursor(CursorIcon::Pointer)
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        let id = id.clone();
                        toggle.dispatch(move |app, _| {
                            let hidden = saved_mut(app).1;
                            if let Some(at) = hidden.iter().position(|h| *h == id) {
                                hidden.remove(at);
                            } else {
                                hidden.push(id);
                            }
                        });
                    })
                    .child(columns::check_box(theme, shown, true))
                    .child(label().text(title.clone()).font_size(13.).color(theme.text))
                    .into_element()
            };
            rect()
                .key(row.entry.id.clone())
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
                        .border(
                            Border::new()
                                .width(1.)
                                .alignment(BorderAlignment::Inner)
                                .fill(theme.accent.with_a(170)),
                        )
                        .offset_y(lifted.map_or(0., |(_, dy)| dy))
                })
                .maybe(landing == Some(false), |row| {
                    row.border(Border::top(theme.accent, 2.))
                })
                .maybe(landing == Some(true), |row| {
                    row.border(Border::bottom(theme.accent, 2.))
                })
                .child(leading)
                .child(heading)
                .children(trailing(theme, &row.entry).into_iter().flatten())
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
                if let (Some((position, _)), Some((_, dy))) = (held, travel) {
                    let target = columns::landing(position, dy, movable);
                    if target != position {
                        let (from, to) =
                            (release_ids[position].clone(), release_ids[target].clone());
                        finish_link.dispatch(move |app, _| move_entry(app, &from, &to));
                    }
                }
            })
            .child(ui::heading(theme, "Customize right-click menu").font_size(14.))
            .child(
                paragraph()
                    .width(Size::fill())
                    .font_size(11.)
                    .color(theme.muted)
                    .span(
                        "Drag to reorder. Uncheck to hide an entry. Properties always stays last.",
                    ),
            )
            .children(rows)
            .child(ui::action(
                "Reset to default",
                theme,
                self.customized,
                false,
                move || {
                    reset.dispatch(|app, _| {
                        let (order, hidden) = saved_mut(app);
                        order.clear();
                        hidden.clear();
                    })
                },
            ))
            .into_element()
    }
}
