use super::*;
use heresia_core::{ServiceId, ServiceRow, ServiceScope};

pub(super) fn inspection(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let editable = app.can_inspect();
    let available = editable && !app.inspect_path.trim().is_empty();
    let result = match &app.inspection {
        Inspection::Idle => None,
        Inspection::Pending { hash } => Some(
            label()
                .color(theme.muted)
                .text(if *hash {
                    "Computing SHA-256…"
                } else {
                    "Inspecting executable…"
                })
                .into_element(),
        ),
        Inspection::Failed(error) => Some(
            rect()
                .width(Size::fill())
                .background(theme.panel)
                .border(Border::left(theme.muted, 2.))
                .padding((8., 10.))
                .child(
                    paragraph()
                        .width(Size::fill())
                        .color(theme.text)
                        .span(error.clone()),
                )
                .into_element(),
        ),
        Inspection::Checksum(hash) => Some(checksum_row(link, theme, hash)),
        Inspection::Report(report) => Some(inspection_report(link, theme, report)),
    };
    rect()
        .width(Size::fill()).expanded().cross_align(Alignment::Center)
        .padding((12., 16.))
        .child(rect().width(Size::fill()).max_width(Size::px(1000.)).height(Size::fill())
            .content(Content::Flex).spacing(12.)
            .child(ui::card(theme)
                .child(ui::heading(theme, "Executable inspection").font_size(20.))
                .child(paragraph().font_size(13.).color(theme.muted).span(
                    "Read binary metadata or compute SHA-256 locally. The file is not executed or uploaded.",
                ))
        .child(InspectionPath {
            link: link.clone(),
            text: app.inspect_path.clone(),
            editable,
        })
        .child(
            rect().horizontal().spacing(8.).children(
                [
                    (false, "Inspect locally"),
                    (true, "Compute SHA-256 (any size)"),
                ]
                .into_iter()
                .map(|(hash, title)| {
                    let link = link.clone();
                    ui::action(title, theme, available, !hash, move || {
                        link.dispatch(|app, ui| {
                            if app.can_inspect() && !app.inspect_path.trim().is_empty() {
                                app.open_executable(
                                    ui,
                                    PathBuf::from(app.inspect_path.trim()),
                                    hash,
                                );
                            }
                        })
                    })
                }),
            ),
        )
            )
            .maybe_child(result))
        .into_element()
}

#[derive(Clone, PartialEq)]
struct InspectionPath {
    link: Link,
    text: String,
    editable: bool,
}

impl Component for InspectionPath {
    fn render(&self) -> impl IntoElement {
        let link = self.link.clone();
        Input::new_with_editor(use_model_editor(&self.text))
            .width(Size::fill())
            .enabled(self.editable)
            .placeholder("Executable path")
            .on_validate(move |edit: InputValidator| {
                let value = edit.text();
                if *value != link.0.app.borrow().inspect_path {
                    link.dispatch(|app, _| {
                        if app.can_inspect() {
                            app.inspect_path.clone_from(&value);
                            app.inspection = Inspection::Idle;
                        }
                    });
                }
            })
    }
}

fn checksum_row(link: &Link, theme: Palette, hash: &str) -> Element {
    let clipboard = link.clone();
    let copy = hash.to_owned();
    rect()
        .width(Size::fill())
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .background(theme.panel)
        .padding((4., 8.))
        .spacing(8.)
        .child(label().text("SHA-256").font_size(12.).color(theme.muted))
        .child(
            label()
                .width(Size::flex(1.))
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .font_size(12.)
                .font_family("monospace")
                .text(hash.to_owned())
                .color(theme.text),
        )
        .child(button("Copy SHA-256", theme, false, true, move || {
            clipboard.copy_text(copy.clone())
        }))
        .into_element()
}

fn inspection_report(link: &Link, theme: Palette, report: &ExecutableReport) -> Element {
    let rows = link.clone();
    let length = report.findings.len() + report.imports.len() + 2;
    rect()
        .width(Size::fill())
        .height(Size::flex(1.))
        .content(Content::Flex)
        .spacing(6.)
        .child(checksum_row(link, theme, &report.sha256))
        .child(
            plain_table(theme)
                .column_widths([Size::percent(24.), Size::flex(1.)])
                .children(
                    [
                        ("Format", report.format.clone()),
                        ("Architecture", report.architecture.clone()),
                        ("Size", view::bytes(report.size_bytes)),
                    ]
                    .into_iter()
                    .map(|(name, value)| {
                        TableRow::new()
                            .key(name)
                            .child(label().text(name).color(theme.muted))
                            .child(label().text(value).color(theme.text))
                    }),
                ),
        )
        .child(
            VirtualScrollView::new_with_data(report.sha256.clone(), move |item, _| {
                let app = rows.0.app.borrow();
                let Inspection::Report(report) = &app.inspection else {
                    return rect().height(Size::px(item.size)).into_element();
                };
                let findings = report.findings.len();
                let (name, value) = match item.index {
                    0 => (format!("Static findings ({findings})"), None),
                    index if index <= findings => {
                        let finding = &report.findings[index - 1];
                        (finding.rule.clone(), Some(finding.description.clone()))
                    }
                    index if index == findings + 1 => (
                        format!(
                            "Static imports ({}) · not observed calls",
                            report.imports.len()
                        ),
                        None,
                    ),
                    index => match report.imports.get(index - findings - 2) {
                        Some(import) => (import.library.clone(), Some(import.name.clone())),
                        None => return rect().height(Size::px(item.size)).into_element(),
                    },
                };
                let field = |text: String| {
                    label()
                        .font_size(12.)
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis)
                        .text(text)
                };
                rect()
                    .width(Size::fill())
                    .height(Size::px(item.size))
                    .horizontal()
                    .content(Content::Flex)
                    .cross_align(Alignment::Center)
                    .padding((0., 8.))
                    .spacing(8.)
                    .background(if value.is_none() {
                        theme.panel
                    } else {
                        theme.background
                    })
                    .border(Border::bottom(theme.muted.with_a(42), 1.))
                    .child(
                        field(name)
                            .width(if value.is_some() {
                                Size::percent(24.)
                            } else {
                                Size::fill()
                            })
                            .color(theme.text),
                    )
                    .maybe_child(
                        value.map(|value| field(value).width(Size::flex(1.)).color(theme.text)),
                    )
                    .into_element()
            })
            .length(length)
            .item_size(26.)
            .height(Size::flex(1.)),
        )
        .into_element()
}

pub(super) fn services(link: &Link, app: &Workbench, theme: Palette, revision: u64) -> Element {
    let state = &app.service_state;
    let refresh = link.clone();
    let collapse = link.clone();
    let scope = state.scope();
    let query = state.search.trim().to_lowercase();
    let scopes = [ServiceScope::System, ServiceScope::User]
        .into_iter()
        .filter(|scope| *scope == ServiceScope::System || cfg!(target_os = "linux"))
        .map(|item| {
            let link = link.clone();
            button(
                if item == ServiceScope::System {
                    "System"
                } else {
                    "User"
                },
                theme,
                item == scope,
                true,
                move || link.dispatch(|app, _| app.service_state.set_scope(item)),
            )
        });
    let matches = |row: &ServiceRow| {
        state.grid.matches(&row.state)
            && ([&row.name, &row.description, &row.state]
                .into_iter()
                .any(|value| contextual_search::matches_text(value, &query))
                || row.pid.is_some_and(|pid| pid.to_string().contains(&query)))
    };
    let docked = inspector::docked_service(app);
    let layout = ui::InventoryLayout::new(app, Workspace::Services, docked.is_some());
    let table_menu = link.clone();
    let body = match state.result.as_ref() {
        None => ui::notice(
            theme,
            "Reading service manager…",
            "The list will appear when the service manager responds.",
        ),
        Some(Err(error)) => ui::notice(theme, "Could not load services", error),
        Some(Ok(rows)) => {
            let mut indexes: Vec<_> = rows
                .iter()
                .enumerate()
                .filter_map(|(i, row)| matches(row).then_some(i))
                .collect();
            if let Some((column, descending)) = state.grid.sort {
                indexes.sort_by(|&left, &right| {
                    let (left, right) = (&rows[left], &rows[right]);
                    let order = match column {
                        0 => left.name.cmp(&right.name),
                        1 => left.pid.cmp(&right.pid),
                        2 => left.state.cmp(&right.state),
                        3 => left.description.cmp(&right.description),
                        _ => unreachable!("service column"),
                    };
                    if descending { order.reverse() } else { order }
                });
            }
            let indexes: Rc<[usize]> = indexes.into();
            let len = indexes.len();
            let rows_link = link.clone();
            let reveal = state.reveal.as_ref().and_then(|(name, token)| {
                indexes
                    .iter()
                    .position(|&index| rows[index].name == *name)
                    .map(|position| (position, *token))
            });
            let table = (!state.collapsed && len != 0).then(|| {
                ui::inventory_rows_at(
                    (revision, indexes, rows_link.clone(), theme, scope, layout),
                    len,
                    layout.row_height(app),
                    reveal,
                    |item, (_, indexes, rows_link, theme, scope, layout), focus, length| {
                        let select = rows_link.clone();
                        let context = rows_link.clone();
                        let scope = *scope;
                        let (theme, layout) = (*theme, *layout);
                        let app = rows_link.0.app.borrow();
                        let Some(row) = indexes.get(item.index).and_then(|&index| {
                            app.service_state
                                .result
                                .as_ref()
                                .and_then(|result| result.as_ref().ok())
                                .and_then(|rows| rows.get(index))
                        }) else {
                            return rect().height(Size::px(item.size)).into_element();
                        };
                        let name = row.name.clone();
                        let right_click = name.clone();
                        let lead = linked_application(
                            &app,
                            theme,
                            &ServiceId {
                                scope,
                                name: name.clone(),
                            },
                            layout.scale,
                        );
                        ui::InventoryRow {
                            key: name.clone(),
                            link: select.clone(),
                            theme,
                            selected: app.service_state.selected.as_ref() == Some(&name),
                            height: item.size,
                            navigation: (item.index, length, focus.clone()),
                            select: (move |()| {
                                select.dispatch(|app, _| app.select_service(name.clone()))
                            })
                            .into(),
                            menu: (move |position: [f32; 2]| {
                                let id = ServiceId {
                                    scope,
                                    name: right_click.clone(),
                                };
                                context.dispatch(move |app, ui| {
                                    ui.close_popups();
                                    app.open_service_menu(id, position);
                                })
                            })
                            .into(),
                            cells: service_line(
                                theme,
                                layout,
                                [
                                    row.name.clone(),
                                    row.pid.map_or_else(|| "—".into(), |pid| pid.to_string()),
                                    row.state.clone(),
                                    row.description.clone(),
                                ],
                                lead,
                            ),
                        }
                        .into_element()
                    },
                )
            });
            rect()
                .width(Size::px(layout.total))
                .height(Size::fill())
                .a11y_role(AccessibilityRole::Table)
                .a11y_alt("Services")
                .on_secondary_down(move |event: Event<PressEventData>| {
                    workspace_menu::show(
                        &table_menu,
                        &event,
                        workspace_menu::Target::Inventory(Workspace::Services, None),
                    );
                })
                .child(service_header(theme, state.collapsed, len, move || {
                    collapse.dispatch(|app, _| {
                        app.service_state.collapsed = !app.service_state.collapsed;
                    });
                }))
                .maybe_child((!state.collapsed).then(|| {
                    ui::inventory_header(link, theme, Workspace::Services, layout, &state.grid)
                }))
                .maybe_child(table)
                .maybe_child((len == 0).then(|| {
                    if query.is_empty() && state.grid.state.is_none() {
                        ui::notice(
                            theme,
                            "No services in this scope",
                            "Select another scope or refresh the list.",
                        )
                    } else {
                        ui::notice(
                            theme,
                            "No matching services",
                            "Edit or clear the service filter.",
                        )
                    }
                }))
                .into_element()
        }
    };
    rect()
        .width(Size::fill())
        .expanded()
        .content(Content::Flex)
        .child(
            ui::bar(theme)
                .height(Size::px(44.))
                .children(scopes)
                .child(ui::inventory_state_button(
                    link,
                    theme,
                    Workspace::Services,
                    &state.grid,
                ))
                .child(rect().width(Size::flex(1.)))
                .child(ui::action(
                    "Refresh",
                    theme,
                    state.pending.is_none(),
                    false,
                    move || refresh.dispatch(|app, _| app.service_state.refresh()),
                )),
        )
        .child(
            rect()
                .width(Size::fill())
                .height(Size::flex(1.))
                .horizontal()
                .content(Content::Flex)
                .child(reorder::InventoryScroll(body))
                .child(layout.dock(
                    link,
                    app,
                    theme,
                    docked.map(|id| {
                        inspector::docked_service_content(link, app, theme, id, revision)
                    }),
                )),
        )
        .maybe_child(
            app.service_state
                .menu
                .as_ref()
                .map(|(id, position)| service_menu::view(link, app, theme, id, *position)),
        )
        .into_element()
}
fn service_header(
    theme: Palette,
    collapsed: bool,
    len: usize,
    toggle: impl Fn() + 'static,
) -> Element {
    ui::surface(theme)
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .padding((0., 8.))
        .height(Size::px(32.))
        .a11y_role(AccessibilityRole::Row)
        .border(Border::bottom(theme.muted.with_a(50), 1.))
        .child(button(
            format!("{} Services · {len}", if collapsed { "▸" } else { "▾" }),
            theme,
            false,
            true,
            toggle,
        ))
        .into_element()
}

fn service_line(
    theme: Palette,
    layout: ui::InventoryLayout,
    columns: [String; 4],
    lead: Option<Element>,
) -> Element {
    layout.cells_led(theme, columns, lead, |i, value| {
        if i == 2 && value.starts_with("failed") {
            Color::from_rgb(229, 122, 119)
        } else if i == 2 && value.starts_with("active · running") {
            Color::from_rgb(120, 190, 145)
        } else {
            theme.text
        }
    })
}

/// A small mark in the Name cell of a service that belongs to an application, exactly or by
/// the owner's confirmation.
fn linked_application(
    app: &Workbench,
    theme: Palette,
    id: &ServiceId,
    scale: f32,
) -> Option<Element> {
    let (entry, _) = *app.linked_applications(id).first()?;
    let application = app.snapshot.applications.entries.get(entry)?;
    Some(
        rect()
            .a11y_alt(format!("Application: {}", application.name))
            .child(
                processes::RowIcon::new(application.icon.as_ref(), Glyph::Program, theme.muted)
                    .scaled(scale),
            )
            .into_element(),
    )
}
