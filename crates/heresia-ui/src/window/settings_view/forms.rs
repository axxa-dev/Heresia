use super::*;

pub(super) fn tables(link: &Link, app: &Workbench, theme: Palette) -> Element {
    use crate::config::RowDensity;
    rect()
        .width(Size::fill())
        .spacing(10.)
        .padding(6.)
        .child(heading("Row density", theme))
        .child(
            rect().horizontal().spacing(5.).children(
                [
                    ("Compact", RowDensity::Compact),
                    ("Standard", RowDensity::Standard),
                    ("Spacious", RowDensity::Spacious),
                ]
                .map(|(title, density)| {
                    let link = link.clone();
                    button(
                        title,
                        theme,
                        app.config.row_density == density,
                        true,
                        move || {
                            link.dispatch(|app, _| app.config.row_density = density);
                        },
                    )
                }),
            ),
        )
        .maybe_child(
            crate::config::SCALED_PAGES
                .contains(&app.config.last_workspace)
                .then(|| page_size(link, app, theme, app.config.last_workspace)),
        )
        .child(match app.config.last_workspace {
            Workspace::Services => {
                inventory_table(link, app, theme, Workspace::Services, "Services columns")
            }
            Workspace::Containers => rect()
                .width(Size::fill())
                .spacing(10.)
                .child(ContainerEndpoint {
                    link: link.clone(),
                    theme,
                    endpoint: app.config.containers.endpoint.clone(),
                })
                .child(inventory_table(
                    link,
                    app,
                    theme,
                    Workspace::Containers,
                    "Containers columns",
                ))
                .into_element(),
            _ => process_table(link, app, theme),
        })
        .child(linked_services(link, app, theme))
        .into_element()
}

/// The size of this page's rows, pictures and text; the interface and text scales apply on top.
fn page_size(link: &Link, app: &Workbench, theme: Palette, page: Workspace) -> Element {
    let current = app.config.page_scale(page);
    rect()
        .width(Size::fill())
        .spacing(6.)
        .child(heading("Page size", theme))
        .child(paragraph().color(theme.muted).span(
            "Rows, pictures and text of this page. The interface and text scales apply on top of it.",
        ))
        .child(
            rect().horizontal().spacing(5.).children(
                [0.9_f32, 1., 1.1, 1.25, 1.5, 1.75, 2.].map(|scale| {
                    let link = link.clone();
                    button(
                        format!("{}%", (scale * 100.).round()),
                        theme,
                        (current - scale).abs() < 0.001,
                        true,
                        move || {
                            link.dispatch(move |app, _| {
                                if scale == 1. {
                                    app.config.page_scales.remove(&page);
                                } else {
                                    app.config.page_scales.insert(page, scale);
                                }
                            });
                        },
                    )
                }),
            ),
        )
        .into_element()
}

/// The saved decisions about which services belong to which application, to review and remove.
fn linked_services(link: &Link, app: &Workbench, theme: Palette) -> Element {
    use heresia_core::LinkState;
    let saved = &app.config.service_links;
    rect()
        .width(Size::fill())
        .spacing(6.)
        .child(heading("Linked services", theme))
        .child(paragraph().color(theme.muted).span(
            "Applications and the services you confirmed or dismissed in Properties. Removing a choice forgets it.",
        ))
        .maybe_child(saved.is_empty().then(|| {
            label()
                .color(theme.muted)
                .font_size(12.)
                .text("Nothing saved yet.")
        }))
        .children(saved.iter().map(|entry| {
            let id = entry.service();
            let name = app
                .snapshot
                .applications
                .entries
                .iter()
                .find(|application| application.id == entry.app)
                .map_or_else(|| entry.app.clone(), |application| application.name.clone());
            let gone = app.service_links.unit_gone(&id)
                || (app.service_state.scope() == id.scope
                    && matches!(
                        &app.service_state.result,
                        Some(Ok(rows)) if !rows.iter().any(|row| row.name == id.name)
                    ));
            let state = match entry.state {
                LinkState::Confirmed => "Confirmed",
                LinkState::Dismissed => "Dismissed",
            };
            let remove = link.clone();
            let (app_id, target) = (entry.app.clone(), id.clone());
            rect()
                .key(format!("{}|{}", entry.app, id.display()))
                .width(Size::fill())
                .horizontal()
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .spacing(8.)
                .child(
                    rect().width(Size::flex(1.)).child(
                        paragraph().color(theme.text).span(format!(
                            "{name} · {} · {state}{}",
                            id.display(),
                            if gone { " · unit not found" } else { "" }
                        )),
                    ),
                )
                .child(button("Remove", theme, false, true, move || {
                    let (app_id, target) = (app_id.clone(), target.clone());
                    remove.dispatch(move |app, _| app.forget_link(&app_id, &target))
                }))
                .into_element()
        }))
        .into_element()
}

#[derive(PartialEq)]
struct ContainerEndpoint {
    link: Link,
    theme: Palette,
    endpoint: String,
}

impl Component for ContainerEndpoint {
    fn render(&self) -> impl IntoElement {
        let draft = use_state(|| self.endpoint.clone());
        let validate =
            |value: &str| value.is_empty() || heresia_core::containers::valid_endpoint(value);
        let (valid, changed) = {
            let value = draft.read();
            (validate(&value), value.as_str() != self.endpoint.as_str())
        };
        let link = self.link.clone();
        let apply = move |value: String| {
            if validate(&value) {
                link.dispatch(|app, _| app.set_container_endpoint(value));
            }
        };
        rect()
            .width(Size::fill())
            .spacing(6.)
            .child(heading("Engine socket", self.theme))
            .child(
                paragraph()
                    .color(self.theme.muted)
                    .span("Leave empty to discover local Docker and Podman engines."),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .horizontal()
                    .content(Content::Flex)
                    .cross_align(Alignment::Center)
                    .spacing(6.)
                    .child(
                        Input::new(draft)
                            .width(Size::flex(1.))
                            .placeholder("Auto-detect local engines")
                            .on_submit(apply.clone()),
                    )
                    .child(button(
                        "Apply",
                        self.theme,
                        false,
                        valid && changed,
                        move || {
                            apply(draft.peek().clone());
                        },
                    )),
            )
            .maybe_child((!valid).then(|| {
                paragraph().color(self.theme.muted).span(if cfg!(windows) {
                    "Enter a local Windows named pipe."
                } else {
                    "Enter an absolute Unix socket path."
                })
            }))
    }
}

fn process_table(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let columns = link.clone();
    rect()
        .width(Size::fill())
        .spacing(10.)
        .child(heading("Process view", theme))
        .child(toggle(
            link,
            theme,
            "Parent process",
            "Show the parent identity in Properties.",
            app.config.show_parent,
            true,
            |app, value| app.config.show_parent = value,
        ))
        .child(toggle(
            link,
            theme,
            "Process tree",
            "Group child processes below their owning application.",
            app.config.tree_view,
            true,
            |app, value| {
                app.config.tree_view = value;
                app.reindex();
            },
        ))
        .child(toggle(
            link,
            theme,
            "Process status badges",
            "Show each process's reported state next to its icon.",
            app.config.show_process_status_badges,
            true,
            |app, value| app.config.show_process_status_badges = value,
        ))
        .child(toggle(
            link,
            theme,
            "Open Properties when selecting a process",
            "Off: a click only selects. Press Enter, double-click or use the menu to open it.",
            app.config.quick_view_on_select,
            true,
            |app, value| app.config.quick_view_on_select = value,
        ))
        .child(heading("Visible process columns", theme))
        .child(paragraph().color(theme.muted).span(view::gpu_note()))
        .child(ui::action("Columns…", theme, true, false, || {}).on_press(
            move |event: Event<PressEventData>| {
                let size = *Platform::get().current_window().root_size.peek();
                let anchor = match &*event {
                    PressEventData::Mouse(mouse) => [
                        mouse.global_location.x as f32,
                        mouse.global_location.y as f32,
                    ],
                    _ => [(size.width - 300.).max(0.), 160.],
                };
                workspace_menu::show_at(&columns, workspace_menu::Target::ProcessColumns, anchor);
            },
        ))
        .into_element()
}

fn inventory_table(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    workspace: Workspace,
    heading_text: &'static str,
) -> Element {
    let names = ui::inventory_columns(workspace);
    let prefs = app.config.inventory_columns(workspace);
    let layout = ui::InventoryLayout::new(app, workspace, false);
    let can_hide = prefs.can_hide_column();
    let reset = link.clone();
    rect()
        .width(Size::fill())
        .spacing(6.)
        .child(heading(heading_text, theme))
        .children(
            prefs
                .order
                .into_iter()
                .enumerate()
                .map(|(position, column)| {
                    let name = names[column].0;
                    let visible = !prefs.hidden[column];
                    let width = if visible {
                        layout.widths[column].round().clamp(54., 1600.) as u16
                    } else if prefs.widths[column] == 0 {
                        54
                    } else {
                        prefs.widths[column]
                    };
                    let resize = link.clone();
                    rect()
                        .key(column)
                        .width(Size::fill())
                        .horizontal()
                        .spacing(5.)
                        .content(Content::Flex)
                        .cross_align(Alignment::Center)
                        .child(rect().width(Size::flex(1.)).child(toggle(
                            link,
                            theme,
                            name,
                            "",
                            visible,
                            !visible || can_hide,
                            move |app, value| {
                                app.config
                                    .inventory_columns_mut(workspace)
                                    .set_column_visible(column, value);
                            },
                        )))
                        .child(pixels(
                            theme,
                            format!("{name} width"),
                            width,
                            move |width| {
                                resize.dispatch(|app, _| {
                                    app.config.inventory_columns_mut(workspace).widths[column] =
                                        width.clamp(54, 1600)
                                });
                            },
                        ))
                        .children(order_controls(
                            theme,
                            name,
                            position,
                            &prefs.order,
                            |target| {
                                let link = link.clone();
                                move || {
                                    link.dispatch(|app, _| {
                                        app.config
                                            .inventory_columns_mut(workspace)
                                            .move_column(column, target)
                                    })
                                }
                            },
                        ))
                }),
        )
        .child(button(
            format!("Reset {heading_text}"),
            theme,
            false,
            true,
            move || {
                reset.dispatch(|app, _| {
                    *app.config.inventory_columns_mut(workspace) = Default::default()
                })
            },
        ))
        .into_element()
}

/// Where a notification is announced outside the window: one button for each edge of the screen,
/// the chosen one marked, named apart from the bar's own Top and Bottom on the same page. Offered
/// only where a panel can stand.
fn notice_place(link: &Link, app: &Workbench, theme: Palette) -> Option<Element> {
    use crate::config::NoticePlace;
    link.0.panel_launch.borrow().as_ref()?;
    let instant = ui::motion_reduced(app);
    let places = [
        (NoticePlace::Top, "At the top"),
        (NoticePlace::Bottom, "At the bottom"),
        (NoticePlace::Left, "On the left"),
        (NoticePlace::Right, "On the right"),
    ];
    Some(
        rect()
            .width(Size::fill())
            .spacing(10.)
            .child(heading("Notifications outside the window", theme))
            .child(
                label()
                    .font_size(12.)
                    .color(theme.muted)
                    .text("The edge of the screen where a notification is shown over what you are doing while Heresia is not in front."),
            )
            .child({
                let link = link.clone();
                ui::choice(
                    theme,
                    instant,
                    &places,
                    app.config.notice_place,
                    move |place| link.dispatch(move |app, _| app.config.notice_place = place),
                )
            })
            .into_element(),
    )
}

pub(super) fn navigation(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let instant = ui::motion_reduced(app);
    let tabs = workspace_menu::visible_tabs(app);
    let order: Vec<_> = tabs.iter().map(|tab| tab.id.clone()).collect();
    let gap = link.clone();
    rect()
        .width(Size::fill())
        .spacing(10.)
        .padding(6.)
        .child(heading("Navigation layout", theme))
        .child({
            let link = link.clone();
            ui::choice(
                theme,
                instant,
                &[
                    (ToolbarPosition::Top, "Top"),
                    (ToolbarPosition::Bottom, "Bottom"),
                ],
                app.config.header_position,
                move |position| link.dispatch(move |app, _| app.config.header_position = position),
            )
        })
        .child(heading("Quick graphs", theme))
        .child({
            let link = link.clone();
            ui::choice(
                theme,
                instant,
                &[
                    (ToolbarPosition::Top, "Graphs at top"),
                    (ToolbarPosition::Bottom, "Graphs at bottom"),
                ],
                app.config.toolbar_position,
                move |position| link.dispatch(move |app, _| app.config.toolbar_position = position),
            )
        })
        .child(heading("Window buttons", theme))
        .child({
            let link = link.clone();
            ui::choice(
                theme,
                instant,
                &[
                    (WindowButtons::AlwaysShown, "Always shown"),
                    (WindowButtons::OnApproach, "Show on approach"),
                ],
                app.config.window_buttons,
                move |mode| {
                    link.dispatch(move |app, ui| {
                        app.config.window_buttons = mode;
                        ui.set_window_batch_open(false);
                    })
                },
            )
        })
        .maybe_child(notice_place(link, app, theme))
        .child(status_layout(link, app, theme))
        .child(heading("Workspace tabs", theme))
        .child(toggle(
            link,
            theme,
            "Show plugin workspace tabs",
            "Shows pages currently published by enabled plugins in the main navigation.",
            !app.config.hidden_tabs.contains(&Workspace::PluginView),
            true,
            |app, show| {
                let hidden = &mut app.config.hidden_tabs;
                if show {
                    hidden.retain(|&tab| tab != Workspace::PluginView);
                } else if !hidden.contains(&Workspace::PluginView) {
                    hidden.push(Workspace::PluginView);
                }
            },
        ))
        .child(
            rect()
                .width(Size::fill())
                .horizontal()
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .child(
                    label()
                        .width(Size::flex(1.))
                        .color(theme.text)
                        .text("Space between tabs"),
                )
                .child(pixels(
                    theme,
                    "Space between tabs".into(),
                    app.config.tab_gap.into(),
                    move |value| {
                        gap.dispatch(|app, _| app.config.tab_gap = value.min(24) as u8);
                    },
                )),
        )
        .children(tabs.into_iter().enumerate().map(|(position, tab)| {
            let workspace = tab.core();
            let title = &tab.title;
            let resize = link.clone();
            rect()
                .key(&tab.id)
                .width(Size::fill())
                .horizontal()
                .spacing(5.)
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .child(
                    label()
                        .width(Size::flex(1.))
                        .color(theme.text)
                        .text(title.clone()),
                )
                .maybe_child(workspace.map(|workspace| {
                    pixels(
                        theme,
                        format!("{title} width"),
                        workspace_menu::tab_width(app, workspace, title) as u16,
                        move |value| {
                            resize.dispatch(|app, _| {
                                app.config
                                    .tab_widths
                                    .insert(workspace, value.clamp(70, 240));
                            });
                        },
                    )
                }))
                .children(order_controls(theme, title, position, &order, |target| {
                    let source = tab.id.clone();
                    let link = link.clone();
                    move || link.dispatch(|app, ui| app.move_workspace_tab(ui, &source, &target))
                }))
        }))
        .into_element()
}

fn status_layout(link: &Link, app: &Workbench, theme: Palette) -> Element {
    ui::card(theme)
        .width(Size::fill())
        .child(heading("Status bar", theme))
        .child(rect().horizontal().spacing(6.).children(
            [
                (BarPosition::Top, "Status at top"),
                (BarPosition::Bottom, "Status at bottom"),
                (BarPosition::Hidden, "Hide built-in status"),
            ]
            .map(|(position, title)| {
                let link = link.clone();
                button(title, theme, app.config.status_position == position, true, move || {
                    link.dispatch(|app, _| app.config.status_position = position);
                })
            }),
        ))
        .children(StatusField::ALL.map(|field| {
            toggle(
                link,
                theme,
                field.label(),
                if field == StatusField::Plugins {
                    "Allow plugin content and replacements. When built-in status is hidden, plugin content appears at the bottom."
                } else {
                    ""
                },
                !app.config.hidden_status_fields.contains(&field),
                true,
                move |app, show| {
                    if show {
                        app.config.hidden_status_fields.remove(&field);
                    } else {
                        app.config.hidden_status_fields.insert(field);
                    }
                },
            )
        }))
        .children(app.config.hidden_status_items.iter().map(|key| {
            let (plugin, item) = key.split_once('/').unwrap_or((key.as_str(), ""));
            let name = app.plugin_package(plugin)
                .map_or_else(|| plugin.to_owned(), |package| package.manifest.name.clone());
            let show = link.clone();
            let key = key.clone();
            rect()
                .width(Size::fill())
                .horizontal()
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .spacing(8.)
                .child(
                    label()
                        .width(Size::flex(1.))
                        .color(theme.muted)
                        .text(format!("Hidden: {name} · {item}"))
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                )
                .child(button("Show", theme, false, true, move || {
                    let key = key.clone();
                    show.dispatch(move |app, _| {
                        app.config.hidden_status_items.remove(&key);
                    })
                }))
        }))
        .into_element()
}

fn order_controls<T: Clone, F: Fn() + 'static>(
    theme: Palette,
    title: &str,
    position: usize,
    order: &[T],
    run: impl Fn(T) -> F,
) -> [Element; 2] {
    [(-1, "↑", "earlier"), (1, "↓", "later")].map(|(delta, glyph, direction)| {
        let action = position
            .checked_add_signed(delta)
            .and_then(|index| order.get(index).cloned())
            .map(&run);
        control(theme, false, action.is_some())
            .on_press(move |_| {
                if let Some(run) = &action {
                    run()
                }
            })
            .child(
                label()
                    .text(glyph)
                    .color(theme.text)
                    .a11y_alt(format!("Move {title} {direction}")),
            )
            .into_element()
    })
}

fn pixels(theme: Palette, name: String, value: u16, save: impl Fn(u16) + 'static) -> Element {
    rect()
        .key(value)
        .a11y_alt(name.clone())
        .child(PixelField {
            theme,
            name,
            value,
            save: save.into(),
        })
        .into_element()
}

#[derive(PartialEq)]
struct PixelField {
    theme: Palette,
    name: String,
    value: u16,
    save: EventHandler<u16>,
}

impl Component for PixelField {
    fn render(&self) -> impl IntoElement {
        let mut draft = use_state(|| self.value.to_string());
        let save = self.save.clone();
        let previous = self.value;
        Input::new(draft)
            .placeholder(self.name.clone())
            .width(Size::px(81.))
            .compact()
            .trailing(label().color(self.theme.muted).text("px"))
            .on_submit(move |input: String| {
                if let Ok(value) = input.trim().parse::<u16>() {
                    save.call(value);
                }
                draft.set(previous.to_string());
            })
    }
}
