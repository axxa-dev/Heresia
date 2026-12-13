use super::*;
use crate::app::containers::{Action, Filter, container_error};
use crate::app::contextual_search::{Scope, matches_text};
use heresia_core::containers::Container;

pub(super) fn screen(link: &Link, app: &Workbench, theme: Palette, revision: u64) -> Element {
    let state = &app.containers;
    let refresh = link.clone();
    let query = app.search_query(&Scope::Containers).trim().to_lowercase();
    let matches = |row: &Container| {
        state.grid.matches(&row.state)
            && [&*row.name, &*row.image, row.engine.kind, &*row.state]
                .into_iter()
                .any(|value| matches_text(value, &query))
    };
    let mut shown: Vec<_> = state
        .rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| (state.filter.matches(row) && matches(row)).then_some(index))
        .collect();
    if let Some((column, descending)) = state.grid.sort {
        shown.sort_by(|&left, &right| {
            let (left, right) = (&state.rows[left], &state.rows[right]);
            let order = match column {
                0 => left.name.cmp(&right.name),
                1 => left.image.cmp(&right.image),
                2 => left.engine.kind.cmp(right.engine.kind),
                3 => left.state.cmp(&right.state),
                _ => unreachable!("container column"),
            };
            if descending { order.reverse() } else { order }
        });
    }
    let selected = state.selected().filter(|row| matches(row));
    let layout = ui::InventoryLayout::new(app, Workspace::Containers, selected.is_some());
    let menu = link.clone();
    let shown_len = shown.len();
    let table = rect()
        .width(Size::px(layout.total))
        .height(Size::fill())
        .content(Content::Flex)
        .a11y_role(AccessibilityRole::Table)
        .a11y_alt("Container table")
        .on_secondary_down(move |event: Event<PressEventData>| {
            workspace_menu::show(&menu, &event, workspace_menu::Target::Inventory(Workspace::Containers, None));
        })
        .child(ui::inventory_header(link, theme, Workspace::Containers, layout, &state.grid))
        .child(match (&state.error, shown.first()) {
            (Some(error), _) => ui::notice(theme, "Containers unavailable", error),
            (None, None) if state.busy => ui::notice(
                theme,
                "Reading containers…",
                "Waiting for a response from the local engine.",
            ),
            (None, None) if state.filter != Filter::All && !state.connected.contains(state.filter.label()) => {
                ui::notice(
                    theme,
                    &format!("{} unavailable", state.filter.label()),
                    "The local API did not return an inventory for this engine. Check its service and refresh.",
                )
            }
            (None, None) if !query.is_empty() || state.grid.state.is_some() => ui::notice(
                theme,
                "No matching containers",
                "Edit or clear the search or state filter, or select another engine.",
            ),
            (None, None) => ui::notice(
                theme,
                "No containers",
                "No containers match the selected engine.",
            ),
            (None, Some(_)) => ui::inventory_rows(
                (revision, Rc::<[usize]>::from(shown), link.clone(), theme, layout),
                shown_len,
                layout.row_height(app),
                |item, (_, shown, link, theme, layout), focus, length| {
                    let app = link.0.app.borrow();
                    let Some(row) = shown.get(item.index).and_then(|&index| app.containers.rows.get(index)) else {
                        return rect().height(Size::px(item.size)).into_element();
                    };
                    let select = link.clone();
                    let menu = link.clone();
                    let id = row.id.clone();
                    let menu_id = id.clone();
                    ui::InventoryRow {
                        key: row.id.clone(),
                        link: link.clone(),
                        theme: *theme,
                        selected: app.containers.selected.as_ref() == Some(&row.id),
                        height: item.size,
                        navigation: (item.index, length, focus.clone()),
                        cells: layout.cells(*theme, [
                            row.name.clone(),
                            row.image.clone(),
                            row.engine.kind.into(),
                            row.state.clone(),
                        ], |_, _| theme.text),
                        select: (move |()| select.dispatch(|app, _| app.containers.select(&id))).into(),
                        menu: (move |position: [f32; 2]| workspace_menu::show_at(
                            &menu, workspace_menu::Target::Container(menu_id.clone()), position,
                        )).into(),
                    }
                    .into_element()
                },
            )
                .into_element(),
        });
    rect()
        .expanded()
        .content(Content::Flex)
        .child(
            ui::bar(theme)
                .children(Filter::ALL.into_iter().map(|filter| {
                    let link = link.clone();
                    button(
                        filter.label(),
                        theme,
                        state.filter == filter,
                        true,
                        move || {
                            link.dispatch(|app, _| app.containers.filter = filter);
                        },
                    )
                }))
                .child(ui::inventory_state_button(
                    link,
                    theme,
                    Workspace::Containers,
                    &state.grid,
                ))
                .child(button(
                    "Refresh containers",
                    theme,
                    false,
                    !state.busy,
                    move || {
                        refresh.dispatch(|app, _| app.containers.refresh());
                    },
                ))
                .maybe_child((!state.connected.is_empty()).then(|| {
                    label().color(theme.muted).max_lines(1).text(format!(
                        "Docker: {} · Podman: {}",
                        connection_label(state.connected.contains("Docker")),
                        connection_label(state.connected.contains("Podman")),
                    ))
                }))
                .maybe_child(
                    state
                        .truncated
                        .then(|| label().text("List truncated").color(theme.muted)),
                )
                .maybe_child(state.notice.as_ref().map(|text| {
                    label()
                        .width(Size::flex(1.))
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis)
                        .text(text.clone())
                        .color(theme.muted)
                })),
        )
        .child(
            rect()
                .width(Size::fill())
                .height(Size::flex(1.))
                .horizontal()
                .content(Content::Flex)
                .child(reorder::InventoryScroll(table.into_element()))
                .child(layout.dock(
                    link,
                    app,
                    theme,
                    selected.map(|row| inspector(link, app, theme, row)),
                )),
        )
        .into_element()
}

fn connection_label(connected: bool) -> &'static str {
    if connected {
        "connected"
    } else {
        "not connected"
    }
}

pub(super) fn context_menu(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    id: &str,
) -> Option<Element> {
    let row = app.containers.rows.iter().find(|row| row.id == id)?;
    let show = link.clone();
    let id = id.to_owned();
    Some(
        ui::menu(theme)
            .children(actions(link, app, theme, row))
            .child(ui::menu_button(
                "Properties",
                theme,
                false,
                true,
                move || {
                    show.dispatch(|app, ui| {
                        ui.close_popups();
                        app.containers.select(&id);
                    })
                },
            ))
            .into_element(),
    )
}

fn actions(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    row: &Container,
) -> impl Iterator<Item = Element> {
    let read_only = app.demo || app.containers.busy;
    let row = row.clone();
    let link = link.clone();
    [Action::Start, Action::Stop, Action::Restart]
        .into_iter()
        .map(move |action| {
            let enabled = !read_only && action.allowed(&row);
            let link = link.clone();
            let row = row.clone();
            ui::menu_button(action.label(), theme, false, enabled, move || {
                link.dispatch(|app, ui| {
                    ui.close_popups();
                    if !app.demo && !app.containers.busy {
                        app.containers.pending = Some((row.clone(), action));
                    }
                })
            })
        })
}

fn inspector(link: &Link, app: &Workbench, theme: Palette, row: &Container) -> Element {
    let close = link.clone();
    let detail = app.containers.detail.as_ref();
    let field = |name: &str, value: String| {
        rect()
            .width(Size::fill())
            .horizontal()
            .content(Content::Flex)
            .spacing(5.)
            .padding((6., 0.))
            .border(Border::bottom(theme.muted.with_a(34), 1.))
            .child(
                label()
                    .color(theme.muted)
                    .text(name.to_owned())
                    .font_size(12.),
            )
            .child(
                label()
                    .width(Size::flex(1.))
                    .color(theme.text)
                    .text(value)
                    .text_align(TextAlign::Right)
                    .font_size(12.)
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            )
    };
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .background(theme.panel)
        .border(Border::left(theme.muted.with_a(56), 1.))
        .padding(12.)
        .spacing(10.)
        .content(Content::Flex)
        .child(
            rect()
                .width(Size::fill())
                .horizontal()
                .cross_align(Alignment::Center)
                .content(Content::Flex)
                .child(ui::heading(theme, "Container Properties").width(Size::flex(1.)))
                .child(button("Close", theme, false, true, move || {
                    close.dispatch(|app, ui| {
                        app.containers.selected = None;
                        app.containers.detail = None;
                        ui::restore_inspector_focus(ui);
                    })
                })),
        )
        .child(
            ScrollView::new()
                .width(Size::fill())
                .height(Size::flex(1.))
                .child(
                    rect()
                        .width(Size::fill())
                        .spacing(6.)
                        .child(ui::heading(theme, row.name.clone()))
                        .child(field("Engine", row.engine.kind.into()))
                        .child(field("Image", row.image.clone()))
                        .child(field("Status", row.status.clone()))
                        .maybe_child(detail.map(|detail| {
                            rect()
                                .width(Size::fill())
                                .spacing(5.)
                                .child(match &detail.stats {
                                    Ok(stats) => rect()
                                        .width(Size::fill())
                                        .child(field(
                                            "CPU",
                                            stats
                                                .cpu_percent
                                                .map_or_else(|| "—".into(), |v| format!("{v:.1}%")),
                                        ))
                                        .child(field(
                                            "Memory",
                                            stats
                                                .memory_bytes
                                                .map_or_else(|| "—".into(), view::bytes),
                                        ))
                                        .into_element(),
                                    Err(error) => {
                                        field("Resource usage", container_error(error).into())
                                            .into_element()
                                    }
                                })
                                .maybe_child(detail.namespaces.as_ref().ok().map(
                                    |(pid, network)| {
                                        rect()
                                            .width(Size::fill())
                                            .child(field("PID namespace", pid.clone()))
                                            .child(field("Network namespace", network.clone()))
                                    },
                                ))
                                .child(ui::heading(theme, "Container processes"))
                                .child(match &detail.processes {
                                    Ok((rows, truncated)) => rect()
                                        .width(Size::fill())
                                        .children(rows.iter().map(|item| {
                                            field(&item.pid.to_string(), item.name.clone())
                                        }))
                                        .maybe_child(truncated.then(|| {
                                            label().color(theme.muted).text("List truncated")
                                        }))
                                        .into_element(),
                                    Err(error) => label()
                                        .color(theme.muted)
                                        .text(container_error(error))
                                        .into_element(),
                                })
                        })),
                ),
        )
        .child(
            rect()
                .horizontal()
                .spacing(6.)
                .children(actions(link, app, theme, row)),
        )
        .into_element()
}
