use super::*;

pub(in crate::window) fn open(link: &Link, app: &Workbench, theme: Palette) -> Option<Element> {
    let (target, position) = link.0.workspace_menu.borrow().clone()?;
    let (target, above) = match target {
        Target::Above(inner) => (*inner, true),
        target => (target, false),
    };
    let close = link.clone();
    let view = match target {
        Target::Workspace(view) => view,
        // `open` has taken the wrapper off; a menu is not hung from another hung menu.
        Target::Above(_) => return None,
        Target::SearchOptions => {
            let owner = link.clone();
            return Some(hung_popover(
                above,
                "search-options",
                position,
                SEARCH_OPTIONS_WIDTH,
                SEARCH_OPTIONS_HEIGHT,
                ui::menu(theme)
                    .child(ui::menu_button(
                        "Typing opens search",
                        theme,
                        app.config.typing_opens_search,
                        true,
                        move || {
                            owner.dispatch(|app, ui| {
                                app.config.typing_opens_search = !app.config.typing_opens_search;
                                ui.close_popups();
                            });
                        },
                    ))
                    .child(
                        label()
                            .text("When off, typing in Apps jumps to a name.")
                            .color(theme.muted)
                            .font_size(12.),
                    )
                    .into_element(),
                move || close.dispatch(|_, ui| ui.close_popups()),
            ));
        }
        // Drawn by the notification button it opens from, at that button's own place.
        Target::Notifications => return None,
        Target::AppActions => {
            // The quick graphs menu opens from the quick graphs button, where the layout has put it; before it has
            // been laid out, at the edge the graphs are on.
            let graphs = link.0.graphs_button.get().map_or_else(
                || {
                    let size = *Platform::get().current_window().root_size.peek();
                    let edge = app.config.toolbar_position;
                    let half = performance_view::BAR_HALF;
                    let y = if edge == ToolbarPosition::Top {
                        half
                    } else {
                        size.height - half
                    };
                    quick_graphs_menu(edge, half, [36., y])
                },
                |(edge, half, button)| quick_graphs_menu(edge, half, button),
            );
            return Some(hung_popover(
                above,
                "apps-actions",
                position,
                ACTIONS_MENU_WIDTH,
                APPS_ACTIONS_HEIGHT,
                app_actions(link, app, theme, graphs),
                move || close.dispatch(|_, ui| ui.close_popups()),
            ));
        }
        Target::Container(id) => {
            let content = container_view::context_menu(link, app, theme, &id)?;
            return Some(popover(
                "container-row-menu",
                position,
                210.,
                154.,
                content,
                move || {
                    close.dispatch(|_, ui| ui.close_popups());
                },
            ));
        }
        Target::ProcessMenuLayout => {
            return Some(popover(
                "process-menu-layout",
                position,
                menu_layout::WIDTH,
                menu_layout::height(app),
                menu_layout::content(link, app, theme),
                move || close.dispatch(|_, ui| ui.close_popups()),
            ));
        }
        Target::ProcessColumns => {
            return Some(popover(
                "process-columns",
                position,
                columns::WIDTH,
                columns::height(app),
                columns::content(link, app, theme),
                move || close.dispatch(|_, ui| ui.close_popups()),
            ));
        }
        Target::ProcessColumn(_)
        | Target::ProcessPluginColumn(_)
        | Target::ProcessTable
        | Target::ProcessState => {
            return Some(process_table_menu(link, app, theme, target, position));
        }
        Target::Inventory(workspace, column) => {
            let (scope, grid, states): (_, _, std::collections::BTreeSet<_>) = match workspace {
                Workspace::Services => (
                    contextual_search::Scope::Services,
                    &app.service_state.grid,
                    app.service_state
                        .result
                        .as_ref()
                        .and_then(|rows| rows.as_ref().ok())
                        .into_iter()
                        .flatten()
                        .map(|row| row.state.as_str())
                        .collect(),
                ),
                Workspace::Containers => (
                    contextual_search::Scope::Containers,
                    &app.containers.grid,
                    app.containers
                        .rows
                        .iter()
                        .filter(|row| app.containers.filter.matches(row))
                        .map(|row| row.state.as_str())
                        .collect(),
                ),
                _ => return None,
            };
            let has_filters = grid.state.is_some() || !app.search_query(&scope).is_empty();
            let height =
                ((states.len() + if column.is_some() { 11 } else { 8 }) as f32 * 27.).min(430.);
            let content = ui::menu(theme)
                .maybe_child(column.map(|column| {
                    rect().width(Size::fill()).spacing(3.).children(
                        [
                            ("Sort ascending", Some((column, false))),
                            ("Sort descending", Some((column, true))),
                            ("Manual order", None),
                        ]
                        .map(|(label, sort)| {
                            action(link, theme, label, move |app, _| {
                                app.inventory_grid_mut(workspace).sort = sort
                            })
                        }),
                    )
                }))
                .child(action(link, theme, "Find…", {
                    let scope = scope.clone();
                    move |_, ui| ui.show_search(scope.clone())
                }))
                .maybe_child(has_filters.then(|| {
                    action(link, theme, "Clear filters", move |app, ui| {
                        app.inventory_grid_mut(workspace).state = None;
                        app.set_search_query(&scope, String::new());
                        ui.hide_search();
                    })
                }))
                .child(ui::heading(theme, "Visible columns"))
                .children({
                    let prefs = app.config.inventory_columns(workspace);
                    let names = ui::inventory_columns(workspace);
                    prefs.order.into_iter().map(move |column| {
                        let visible = !prefs.hidden[column];
                        let link = link.clone();
                        ui::menu_button(
                            column_action(names[column].0, visible),
                            theme,
                            visible,
                            !visible || prefs.can_hide_column(),
                            move || {
                                link.dispatch(|app, _| {
                                    let prefs = app.config.inventory_columns_mut(workspace);
                                    prefs.set_column_visible(column, prefs.hidden[column]);
                                })
                            },
                        )
                    })
                })
                .children(
                    std::iter::once(None)
                        .chain(states.into_iter().map(Some))
                        .map(|state| {
                            let active = grid.state.as_deref() == state;
                            let name = state.map_or_else(
                                || "All states".into(),
                                |value| format!("Only {value}"),
                            );
                            let state = state.map(str::to_owned);
                            let link = link.clone();
                            ui::menu_button(name, theme, active, true, move || {
                                link.dispatch(|app, ui| {
                                    ui.close_popups();
                                    app.inventory_grid_mut(workspace).state.clone_from(&state);
                                })
                            })
                        }),
                )
                .into_element();
            return Some(popover(
                "inventory-menu",
                position,
                258.,
                height,
                content,
                move || close.dispatch(|_, ui| ui.close_popups()),
            ));
        }
        Target::PerformanceActions => {
            return Some(hung_popover(
                above,
                "performance-actions",
                position,
                ACTIONS_MENU_WIDTH,
                PERFORMANCE_ACTIONS_HEIGHT,
                performance_view::actions(link, app, theme),
                move || close.dispatch(|_, ui| ui.close_popups()),
            ));
        }
        Target::QuickGraphs => {
            let content = ui::menu(theme)
                .child(performance_view::graph_settings(link, app, theme))
                .into_element();
            return Some(hung_popover(
                above,
                "quick-graphs",
                position,
                360.,
                QUICK_GRAPHS_HEIGHT,
                content,
                move || {
                    close.dispatch(|_, ui| ui.close_popups());
                },
            ));
        }
        Target::ProcessMetrics => {
            let content = ui::menu(theme)
                .child(ui::heading(theme, "Resource charts"))
                .children(crate::config::ProcessMetric::ALL.map(|metric| {
                    let enabled = app.config.process_metrics.contains(&metric);
                    let link = link.clone();
                    let title = format!(
                        "{} {} chart",
                        if enabled { "Hide" } else { "Show" },
                        metric.label(),
                    );
                    ui::menu_button(title, theme, enabled, true, move || {
                        link.dispatch(|app, _| {
                            let metrics = &mut app.config.process_metrics;
                            if let Some(index) = metrics.iter().position(|&id| id == metric) {
                                metrics.remove(index);
                            } else {
                                metrics.push(metric);
                                metrics.sort_unstable_by_key(|&id| id as u8);
                            }
                        });
                    })
                }))
                .into_element();
            return Some(popover(
                "process-metrics",
                position,
                228.,
                244.,
                content,
                move || close.dispatch(|_, ui| ui.close_popups()),
            ));
        }
        Target::PluginRow(row) => {
            if !row.is_current(app) {
                return None;
            }
            let height = (row.entries.len() as f32 * 30. + 16.).max(44.);
            let content = rect()
                .width(Size::fill())
                .padding(8.)
                .spacing(3.)
                .background(theme.panel)
                .children(row.entries.iter().map(|entry| {
                    let row = row.clone();
                    let action = entry.action.clone();
                    let link = link.clone();
                    ui::menu_button(entry.label.clone(), theme, false, true, move || {
                        link.dispatch(|app, ui| {
                            ui.close_popups();
                            if row.is_current(app) {
                                app.trigger_plugin_action(plugin_view::Trigger {
                                    plugin: row.plugin.clone(),
                                    action: action.clone(),
                                    target: serde_json::Value::String(row.key.clone()),
                                });
                            }
                        })
                    })
                }))
                .into_element();
            return Some(popover(
                "plugin-row-menu",
                position,
                300.,
                height,
                content,
                move || close.dispatch(|_, ui| ui.close_popups()),
            ));
        }
        Target::StatusItem { plugin, item } => {
            let name = app
                .plugin_package(&plugin)
                .map_or_else(|| plugin.clone(), |package| package.manifest.name.clone());
            let hide = link.clone();
            let key = format!("{plugin}/{item}");
            let permissions = link.clone();
            let review = plugin.clone();
            let content = ui::menu(theme)
                .child(
                    label()
                        .text(format!("Shown by the {name} extension"))
                        .color(theme.muted)
                        .font_size(12.),
                )
                .child(ui::menu_button(
                    "Hide this item",
                    theme,
                    false,
                    true,
                    move || {
                        let key = key.clone();
                        hide.dispatch(move |app, ui| {
                            ui.close_popups();
                            app.config.hidden_status_items.insert(key);
                        })
                    },
                ))
                .child(ui::menu_button(
                    format!("Permissions for {name}…"),
                    theme,
                    false,
                    app.plugin_package(&plugin).is_some(),
                    move || {
                        let review = review.clone();
                        permissions.dispatch(move |app, ui| {
                            app.settings_section = preferences::Section::Permissions;
                            app.open_settings(ui);
                            app.open_permission_review(&review);
                        })
                    },
                ))
                .child(action(link, theme, "Status bar settings…", |app, ui| {
                    app.settings_section = preferences::Section::Navigation;
                    app.open_settings(ui);
                }))
                .into_element();
            return Some(popover(
                "status-item-menu",
                position,
                300.,
                150.,
                content,
                move || close.dispatch(|_, ui| ui.close_popups()),
            ));
        }
    };
    let mut shortcuts = match view.as_str() {
        "apps" => vec![
            action(link, theme, "Inspect executable", |app, ui| {
                app.switch_workspace(ui, Workspace::Inspect)
            }),
            action(link, theme, "Extensions", open_plugin_settings),
        ],
        "performance" => vec![
            action(link, theme, "Choose visible devices", |app, ui| {
                app.switch_workspace(ui, Workspace::Resources);
                if !app.edit_devices {
                    app.toggle_device_edit(ui);
                }
            }),
            action(link, theme, "Sampling settings", |app, ui| {
                app.settings_section = preferences::Section::Monitoring;
                app.open_settings(ui);
            }),
        ],
        "services" => {
            use heresia_core::ServiceScope;
            let mut shortcuts = vec![action(link, theme, "System services", |app, ui| {
                app.service_state.set_scope(ServiceScope::System);
                app.switch_workspace(ui, Workspace::Services);
            })];
            if cfg!(target_os = "linux") {
                shortcuts.push(action(link, theme, "User services", |app, ui| {
                    app.service_state.set_scope(ServiceScope::User);
                    app.switch_workspace(ui, Workspace::Services);
                }));
            }
            shortcuts.push(action(link, theme, "Refresh services", |app, ui| {
                app.service_state.refresh();
                app.switch_workspace(ui, Workspace::Services);
            }));
            shortcuts
        }
        "containers" => vec![action(link, theme, "Refresh containers", |app, ui| {
            app.containers.refresh();
            app.switch_workspace(ui, Workspace::Containers);
        })],
        _ => vec![action(
            link,
            theme,
            "Extension settings",
            open_plugin_settings,
        )],
    };
    let tabs = visible_tabs(app);
    let count = shortcuts.len();
    if let Some(index) = tabs.iter().position(|tab| tab.view == view) {
        for (neighbor, title) in [
            (index.checked_sub(1), "Move tab left"),
            (Some(index + 1), "Move tab right"),
        ] {
            if let Some(neighbor) = neighbor.and_then(|index| tabs.get(index)) {
                let (source, target) = (tabs[index].id.clone(), neighbor.id.clone());
                shortcuts.push(action(link, theme, title, move |app, ui| {
                    app.move_workspace_tab(ui, &source, &target)
                }));
            }
        }
    }
    let height = 374. + 34. * (shortcuts.len() - count) as f32;
    let options = app.side_panel_choices();
    let content = rect()
        .width(Size::fill())
        .background(theme.panel)
        .padding(10.)
        .spacing(6.)
        .children(shortcuts)
        .children([Side::Left, Side::Right].map(|side| {
            let chosen = app.side_panel_at(&view, side);
            rect()
                .width(Size::fill())
                .spacing(4.)
                .child(
                    label()
                        .text(if side == Side::Left {
                            "Left panel"
                        } else {
                            "Right panel"
                        })
                        .color(theme.muted),
                )
                .children(
                    std::iter::once((None, "None".to_owned()))
                        .chain(
                            options
                                .iter()
                                .map(|(reference, title)| (Some(reference.clone()), title.clone())),
                        )
                        .map(|(reference, title)| {
                            let link = link.clone();
                            let view = view.clone();
                            ui::menu_button(title, theme, reference == chosen, true, move || {
                                link.dispatch(|app, ui| {
                                    app.set_side_panel(&view, side, reference.clone());
                                    ui.close_popups();
                                })
                            })
                        }),
                )
        }))
        .into_element();
    Some(popover(
        "workspace-menu",
        position,
        300.,
        height,
        content,
        move || close.dispatch(|_, ui| ui.close_popups()),
    ))
}

fn column_action(title: &str, visible: bool) -> String {
    columns::toggle_name(title, visible)
}

fn process_table_menu(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    target: Target,
    position: [f32; 2],
) -> Element {
    use crate::app::process_view::{self, HeaderAction};
    let column = match &target {
        Target::ProcessColumn(column) => Some(process_view::column(*column)),
        Target::ProcessPluginColumn(name) => Some((name.as_str(), None)),
        _ => None,
    };
    let close = link.clone();
    let menu = ui::menu(theme).maybe_child(column.map(|(title, _)| ui::heading(theme, title)));
    let is_state = matches!(target, Target::ProcessState);
    let content = if is_state {
        let mut states: Vec<_> = app
            .snapshot
            .processes
            .iter()
            .map(|p| p.status.as_str())
            .collect();
        states.sort_unstable();
        states.dedup();
        menu.child(ui::heading(theme, "Process state")).children(
            std::iter::once(None)
                .chain(states.into_iter().map(Some))
                .map(|state| {
                    let selected = app.process_status.as_deref() == state;
                    let title = state
                        .map_or_else(|| "All states".to_owned(), |state| format!("Only {state}"));
                    let state = state.map(str::to_owned);
                    let link = link.clone();
                    ui::menu_button(title, theme, selected, true, move || {
                        link.dispatch(|app, ui| {
                            ui.close_popups();
                            app.set_process_status(state.clone());
                        })
                    })
                }),
        )
    } else {
        let blank = column.is_none();
        menu.maybe_child(column.and_then(|(_, sort)| sort).map(|sort| {
            rect()
                .spacing(4.)
                .children([("Sort ascending", false), ("Sort descending", true)].map(
                    |(label, descending)| {
                        action(link, theme, label, move |app, ui| {
                            app.apply_process_header(ui, HeaderAction::SetSort(sort, descending));
                        })
                    },
                ))
        }))
        .maybe_child(matches!(target, Target::ProcessColumn(0)).then(|| {
            let link = link.clone();
            ui::menu_button(
                "Sort by state",
                theme,
                app.sort == Sort::State,
                true,
                move || {
                    link.dispatch(|app, ui| {
                        ui.close_popups();
                        app.apply_process_header(ui, HeaderAction::Sort(Sort::State));
                    })
                },
            )
        }))
        .maybe_child(column.is_some().then(|| {
            action(link, theme, "Manual order", |app, ui| {
                app.apply_process_header(ui, HeaderAction::SetSort(Sort::Manual, false));
            })
        }))
        .maybe_child((blank && !app.demo).then(|| {
            action(link, theme, "Run process…", |app, ui| {
                app.show_launch_dialog(ui)
            })
        }))
        .child(action(link, theme, "Find…", |_, ui| {
            ui.show_search(contextual_search::Scope::Apps)
        }))
        .child(action(link, theme, "Filter by state…", move |_, ui| {
            *ui.0.workspace_menu.borrow_mut() = Some((Target::ProcessState, position));
        }))
        .maybe_child(
            (app.process_status.is_some() || !app.search.is_empty()).then(|| {
                action(link, theme, "Clear filters", |app, ui| {
                    ui.clear_process_filters(app);
                    ui.hide_search();
                })
            }),
        )
        .maybe_child((blank && app.config.tree_view).then(|| {
            rect().spacing(4.).children(
                [
                    ("Expand all children", true),
                    ("Collapse all children", false),
                ]
                .map(|(label, expanded)| {
                    action(link, theme, label, move |app, _| {
                        app.set_all_process_branches(expanded)
                    })
                }),
            )
        }))
        .maybe_child(blank.then(|| {
            action(
                link,
                theme,
                if app.paused {
                    "Resume updates"
                } else {
                    "Pause updates"
                },
                |app, _| app.toggle_pause(),
            )
        }))
        .child(action(link, theme, "Columns…", move |_, ui| {
            *ui.0.workspace_menu.borrow_mut() = Some((Target::ProcessColumns, position));
        }))
    };
    popover(
        if is_state {
            "process-state-menu"
        } else {
            "process-table-menu"
        },
        position,
        235.,
        if is_state { 330. } else { 410. },
        content.into_element(),
        move || {
            close.dispatch(|_, ui| ui.close_popups());
        },
    )
}

fn app_actions(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    graphs: (Target, [f32; 2]),
) -> Element {
    let title = if app.paused {
        "Resume live updates"
    } else {
        "Pause live updates"
    };
    ui::menu(theme)
        .child(ui::heading(theme, "Apps"))
        .maybe_child((!app.demo).then(|| {
            action(link, theme, "Run process…", |app, ui| {
                app.show_launch_dialog(ui)
            })
        }))
        .child(action(link, theme, title, |app, _| app.toggle_pause()))
        .child(action(link, theme, "Refresh now", |app, _| {
            app.request_manual_refresh()
        }))
        .child(action(
            link,
            theme,
            if app.config.tree_view {
                "Switch to flat list"
            } else {
                "Switch to process tree"
            },
            |app, _| {
                app.config.tree_view = !app.config.tree_view;
                app.reindex();
            },
        ))
        .child(action(link, theme, "Inspect executable", |app, ui| {
            app.switch_workspace(ui, Workspace::Inspect)
        }))
        .child(action(
            link,
            theme,
            "Configure quick graphs",
            move |_, ui| {
                *ui.0.workspace_menu.borrow_mut() = Some(graphs.clone());
            },
        ))
        .into_element()
}

fn action(
    link: &Link,
    theme: Palette,
    title: &str,
    run: impl Fn(&mut Workbench, &Link) + 'static,
) -> Element {
    let link = link.clone();
    ui::menu_button(title, theme, false, true, move || {
        link.dispatch(|app, ui| {
            ui.close_popups();
            run(app, ui);
        })
    })
}

fn open_plugin_settings(app: &mut Workbench, ui: &Link) {
    app.settings_section = preferences::Section::Plugins;
    app.open_settings(ui);
}
