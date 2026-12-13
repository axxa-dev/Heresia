//! Native window chrome, view routing and overlays.
use super::*;

/// Between the window batch and the notification button floating beside it.
const BATCH_CLEARANCE: f32 = 6.;

pub(super) fn render(link: &Link, app: &Workbench, theme: Palette, revision: u64) -> Element {
    let view = plugin_view::view_name(app.config.last_workspace, app.config.plugin_view.as_deref());
    let header_edge = app.config.header_position;
    let graph_edge = app.config.toolbar_position;
    let merge = header_edge == graph_edge;
    let header = header(link, app, theme, &view, merge);
    let (top_header, bottom_header) = match header_edge {
        ToolbarPosition::Top => (Some(header), None),
        ToolbarPosition::Bottom => (None, Some(header)),
    };
    let graphs = (!merge).then(|| performance_view::quick_graphs(link, app, theme, graph_edge));
    let (top_graphs, bottom_graphs) = match graph_edge {
        ToolbarPosition::Top => (graphs, None),
        ToolbarPosition::Bottom => (None, graphs),
    };
    let status = status_bar(link, app, theme, &view);
    let (top_status, bottom_status) = match app.config.status_position {
        BarPosition::Top => (status, None),
        BarPosition::Bottom | BarPosition::Hidden => (None, status),
    };
    let body = workspace(link, app, theme, revision, &view);
    let close = link.clone();
    let pointer = link.clone();
    let pressed = link.clone();
    let modal = confirmation::showing(app);
    let background = rect()
        .expanded()
        .content(Content::Flex)
        .background(theme.background)
        .maybe(modal, |layer| layer.a11y_builder(|node| node.set_hidden()))
        .on_global_key_down(move |event: Event<KeyboardEventData>| {
            close.handle_key(&event);
        })
        .on_global_pointer_move(move |event: Event<PointerEventData>| {
            let point = event.global_location();
            pointer.window_batch_pointer_moved(point.x as f32, point.y as f32);
        })
        .on_global_pointer_down(move |event: Event<PointerEventData>| {
            let point = event.global_location();
            pressed.window_batch_pointer_pressed(point.x as f32, point.y as f32);
        })
        .maybe_child(top_header)
        .maybe_child(top_graphs)
        .maybe_child(app.demo.then(|| {
            ui::bar(theme).child(
                label()
                    .text(app.text(crate::locale::Message::DemoBanner))
                    .color(theme.accent),
            )
        }))
        .maybe_child(top_status)
        .child(
            rect()
                .width(Size::fill())
                .height(Size::flex(1.))
                .child(body)
                .child(settings_view::SettingsOverlay {
                    link: link.clone(),
                    theme,
                    revision,
                    open: app.settings_open,
                    section: app.settings_section,
                    geometry: {
                        let size = *Platform::get().current_window().root_size.read();
                        (size.width, size.height)
                    },
                })
                // In the corner of the page beside the bar's right end. Apps mounts it over its
                // table instead while the docked panel shows lifecycle actions.
                .maybe_child(
                    floats_in_page(app)
                        .then(|| notice_view::floating(link, app, theme))
                        .flatten(),
                ),
        )
        .maybe_child(bottom_header)
        .maybe_child(bottom_graphs)
        .maybe_child(bottom_status)
        .child(reorder::Preview(
            link.clone(),
            theme,
            app.text(crate::locale::Message::Moving),
        ))
        .maybe_child(
            (!link.0.maximized.get()).then(|| window_frame::resize_grip(theme, app.config.scale)),
        )
        .child(inspector::floating_layer(link, app, theme, revision))
        .maybe_child(
            (!modal)
                .then(|| workspace_menu::open(link, app, theme))
                .flatten(),
        )
        .maybe_child(
            app.launch_process
                .as_ref()
                .map(|dialog| processes::launch_dialog(link, theme, dialog)),
        );
    rect()
        .expanded()
        .child(background)
        .maybe_child(confirmation::view(link, app, theme))
        .into_element()
}

fn apps_visible(app: &Workbench) -> bool {
    app.config.last_workspace == Workspace::Processes
        && app.extension_view().override_of("core/view/apps").is_none()
}

/// Whether the notification button floats in the page's own corner.
fn floats_in_page(app: &Workbench) -> bool {
    !(processes::lifecycle_visible(app) && apps_visible(app))
}

fn workspace(link: &Link, app: &Workbench, theme: Palette, revision: u64, view: &str) -> Element {
    let replaced = if matches!(
        app.config.last_workspace,
        Workspace::PluginView | Workspace::Containers
    ) {
        None
    } else {
        contributions::view_override(link, app, theme, view)
    };
    use heresia_api::api::Side::{Left, Right};
    let left = app.side_panel_at(view, Left);
    let devices_open = performance_view::sidebar_open(app, left.as_deref());
    let left_panel = (left.as_deref() != Some("core/devices"))
        .then(|| contributions::side_panel(link, app, theme, view, Left))
        .flatten();
    let right_panel = (!(devices_open
        && app.side_panel_at(view, Right).as_deref() == Some("core/devices")))
    .then(|| contributions::side_panel(link, app, theme, view, Right))
    .flatten();
    let main = replaced.unwrap_or_else(|| match app.config.last_workspace {
        Workspace::Processes | Workspace::Plugins => {
            let window = Platform::get().current_window().root_size.read().width;
            let devices_width = if devices_open {
                performance_view::sidebar_width(app) + 7.
            } else {
                0.
            };
            processes::screen(link, app, theme, revision, window - devices_width)
        }
        Workspace::Resources => performance_view::screen(link, app, theme),
        Workspace::Services => tools::services(link, app, theme, revision),
        Workspace::Containers => container_view::screen(link, app, theme, revision),
        Workspace::Inspect => tools::inspection(link, app, theme),
        Workspace::PluginView => contributions::workspace(link, app, theme),
    });
    let dock_focus = link.clone();
    let main_focus = link.clone();
    let workspace = app.config.last_workspace;
    rect()
        .expanded()
        .horizontal()
        .content(Content::Flex)
        .spacing(
            if devices_open || left_panel.is_some() || right_panel.is_some() {
                6.
            } else {
                0.
            },
        )
        .child(ui::SlidingDock::new(
            app,
            true,
            performance_view::sidebar_width(app) + 8.,
            theme,
            devices_open.then(|| {
                rect()
                    .horizontal()
                    .height(Size::fill())
                    .on_pointer_down(move |_: Event<PointerEventData>| {
                        dock_focus.0.dock_active.set(Some((workspace, Left)));
                    })
                    .child(performance_view::devices(
                        link,
                        app,
                        theme,
                        app.edit_devices,
                    ))
                    .child(performance_view::devices_splitter(link, app, theme))
                    .into_element()
            }),
        ))
        .maybe_child(left_panel)
        .child(
            rect()
                .width(Size::flex(1.))
                .height(Size::fill())
                .on_pointer_down(move |_: Event<PointerEventData>| {
                    main_focus.0.dock_active.set(Some((workspace, Right)));
                })
                .child(ui::WorkspaceFade::new(app, main)),
        )
        .maybe_child(right_panel)
        .into_element()
}

fn status_bar(link: &Link, app: &Workbench, theme: Palette, view: &str) -> Option<Element> {
    use crate::config::StatusField;
    use heresia_api::api::Placement;

    if app.config.last_workspace == Workspace::Plugins {
        return None;
    }
    let builtin = app.config.status_position != BarPosition::Hidden;
    let host = app.extension_view();
    let visible = |field| !app.config.hidden_status_fields.contains(&field);
    let plugins = visible(StatusField::Plugins);
    let matches_view = |item: &heresia_api::api::Item| {
        item.views.is_empty() || item.views.iter().any(|name| name == view)
    };
    let fields = StatusField::ALL.map(|field| {
        let override_by = if builtin && plugins {
            field.host_id().and_then(|id| host.override_of(id))
        } else {
            None
        };
        (field, override_by)
    });
    let segment = |value: String| {
        label()
            .text(value)
            .color(theme.muted)
            .font_size(11.)
            .max_lines(1)
            .text_overflow(TextOverflow::Ellipsis)
    };
    let mut segments = Vec::<Element>::new();
    let hidden_item = |plugin: &str, item: &heresia_api::api::Item| {
        app.config
            .hidden_status_items
            .contains(&format!("{plugin}/{}", item.id))
    };
    let name_of = |plugin: &str| {
        app.plugin_package(plugin).map_or_else(
            || plugin.to_owned(),
            |package| package.manifest.name.clone(),
        )
    };
    for (field, override_by) in fields {
        if !visible(field) {
            continue;
        }
        if field == StatusField::Plugins {
            segments.extend(
                host.items(Placement::Status)
                    .into_iter()
                    .filter(|(plugin, item)| {
                        let replacing = fields.iter().any(|(_, value)| {
                            value.is_some_and(|(owner, id)| {
                                owner == plugin && id.as_ref() == Some(&item.id)
                            })
                        });
                        matches_view(item) && !replacing && !hidden_item(plugin, item)
                    })
                    .map(|(plugin, item)| {
                        contributions::status_item(link, theme, plugin, &name_of(plugin), item)
                    }),
            );
            continue;
        }
        if !builtin {
            continue;
        }
        if let Some((plugin, replacement)) = override_by {
            let Some(id) = replacement else { continue };
            if let Some(item) = host.item(plugin, id).filter(|item| {
                item.placement == Placement::Status
                    && matches_view(item)
                    && !hidden_item(plugin, item)
            }) {
                segments.push(contributions::status_item(
                    link,
                    theme,
                    plugin,
                    &name_of(plugin),
                    item,
                ));
                continue;
            }
        }
        match field {
            StatusField::Summary => {
                let selected = app.selected.and_then(|key| {
                    app.snapshot
                        .processes
                        .iter()
                        .find(|process| process.key == key)
                });
                segments.push(
                    segment(format!(
                        "{} shown / {} processes",
                        app.rows.len(),
                        app.snapshot.processes.len()
                    ))
                    .into_element(),
                );
                segments.push(
                    segment(selected.map_or_else(
                        || "No selection".into(),
                        |process| format!("{} · {}", process.name, process.key.pid),
                    ))
                    .into_element(),
                );
            }
            StatusField::Refresh => {
                let refresh = if app.paused {
                    segment("Refresh paused".into()).color(theme.text)
                } else {
                    segment(format!("Refresh · {} ms", app.config.interval_ms))
                };
                segments.push(refresh.into_element());
            }
            StatusField::Message if !app.status.is_empty() => {
                segments.push(segment(app.status.clone()).into_element());
            }
            StatusField::Renderer if !app.renderer.is_empty() => {
                segments.push(segment(app.renderer.clone()).into_element());
            }
            _ => {}
        }
    }
    if segments.is_empty() {
        return None;
    }
    Some(
        rect()
            .width(Size::fill())
            .height(Size::px(if builtin { 26. } else { 32. }))
            .padding((1., 8.))
            .background(theme.panel)
            .horizontal()
            .content(Content::Flex)
            .cross_align(Alignment::Center)
            .spacing(6.)
            .border(if app.config.status_position == BarPosition::Top {
                Border::bottom(theme.muted.with_a(48), 1.)
            } else {
                Border::top(theme.muted.with_a(48), 1.)
            })
            .child(
                ScrollView::new()
                    .width(Size::flex(1.))
                    .height(Size::fill())
                    .direction(Direction::Horizontal)
                    .invert_scroll_wheel(true)
                    .show_scrollbar(false)
                    .child(
                        rect()
                            .horizontal()
                            .height(Size::fill())
                            .cross_align(Alignment::Center)
                            .spacing(14.)
                            .children(segments),
                    ),
            )
            .into_element(),
    )
}

fn header(link: &Link, app: &Workbench, theme: Palette, view: &str, merge_graphs: bool) -> Element {
    let can_navigate = !confirmation::showing(app)
        && app.plugin_permissions.review.is_none()
        && app.launch_process.is_none();
    let window_width = Platform::get().current_window().root_size.read().width;
    let compact = window_width < 820.;
    let padding = if compact { 6. } else { 8. };
    let gap = if compact { 4. } else { 8. };
    let icon = ui::ICON_BUTTON_SIZE;
    let leading_gap = 5.;
    let actions_gap = 3.;
    let devices = performance_view::devices_available(app);
    let search = search_view::dock(link, app, theme, can_navigate);
    let show_apps_actions = apps_visible(app) && can_navigate && !app.settings_open;
    let approach = app.config.window_buttons == WindowButtons::OnApproach;
    let menu_target = if show_apps_actions {
        Some(("App actions", workspace_menu::Target::AppActions))
    } else if can_navigate
        && !app.settings_open
        && app.config.last_workspace == Workspace::Resources
        && app
            .extension_view()
            .override_of("core/view/performance")
            .is_none()
    {
        Some((
            "Performance actions",
            workspace_menu::Target::PerformanceActions,
        ))
    } else {
        None
    };
    // The page's actions menu keeps one place in both window-button modes, before the search. On
    // approach the four discs give way to one Window controls button at the far right, and the
    // batch it summons opens outside the bar, so it covers none of the header's own controls.
    let right_icons =
        usize::from(menu_target.is_some()) + usize::from(search.is_some()) + usize::from(approach);
    let batch_width = if approach {
        0.
    } else {
        window_frame::CONTROLS_WIDTH
    };
    let right_gaps = if approach {
        right_icons.saturating_sub(1)
    } else {
        right_icons
    };
    let actions_width = right_icons as f32 * icon + batch_width + right_gaps as f32 * actions_gap;
    let left_icons = usize::from(devices) + usize::from(merge_graphs);
    let leading_min = left_icons as f32 * icon + left_icons.saturating_sub(1) as f32 * leading_gap;
    let row_width = window_width - 2. * padding - 3. * gap;
    // Navigation and its controls claim space before any informational tiles do.
    let nav_limit = (row_width - actions_width - leading_min).max(0.);
    let entries = workspace_menu::visible_tabs(app);
    let count = entries.len();
    let tab_gap = f32::from(app.config.tab_gap);
    let gaps = count.saturating_sub(1) as f32 * tab_gap;
    let per_tab = ((nav_limit - gaps) / count.max(1) as f32).max(45.);
    let tabs: Vec<_> = entries
        .into_iter()
        .map(|entry| {
            let mut width = match entry.core() {
                Some(workspace) => workspace_menu::tab_width(app, workspace, &entry.title),
                None => workspace_menu::natural_tab_width(&entry.title, false),
            };
            if compact
                && entry
                    .core()
                    .is_none_or(|key| !app.config.tab_widths.contains_key(&key))
            {
                width = width.min(per_tab);
            }
            let selected = entry.view == view;
            workspace_menu::tab(link, theme, entry, selected, can_navigate, width)
        })
        .collect();
    let nav_width = (tabs.iter().map(|tab| tab.width).sum::<f32>() + gaps).min(nav_limit);
    let free = nav_limit - nav_width;
    let (tiles_width, tiles) = if merge_graphs {
        performance_view::inline_graph_tiles(link, app, theme, free - leading_gap - icon / 2.)
    } else {
        (0., None)
    };
    let leading_width =
        (leading_min + tiles_width + if tiles.is_some() { leading_gap } else { 0. })
            .max((window_width - nav_width) / 2. - padding - gap)
            .min(leading_min + free);
    let edge = app.config.header_position;
    let bottom = edge == ToolbarPosition::Bottom;
    let tip_side = if bottom {
        ui::TipSide::Above
    } else {
        ui::TipSide::Below
    };
    let trigger_center = window_width - padding - actions_width + icon / 2.;
    let page_actions = menu_target.map(|(name, target)| {
        let menu = link.clone();
        let measured = link.clone();
        ui::tip(
            theme,
            name,
            tip_side,
            // The menu hangs from the button's own middle, so a press on its edge opens it where a press on its
            // middle does; the area comes from the layout, the press does not say where the button is.
            rect()
                .on_sized(move |event: Event<SizedEventData>| {
                    let area = event.area;
                    measured.0.actions_trigger_area.set(Some([
                        area.min_x(),
                        area.min_y(),
                        area.width(),
                        area.height(),
                    ]));
                })
                .child(
                    ui::icon_button(theme, Glyph::More, name, false, true).on_press(
                        move |_: Event<PressEventData>| {
                            let size = *Platform::get().current_window().root_size.peek();
                            let [x, y] = menu.0.actions_trigger_area.get().map_or(
                                [trigger_center, if bottom { size.height - 27. } else { 27. }],
                                |[x, y, w, h]| [x + w / 2., y + h / 2.],
                            );
                            let (target, position) = workspace_menu::hung_from(
                                edge,
                                workspace_menu::HEADER_HALF,
                                target.clone(),
                                [x, y],
                                icon / 2. - workspace_menu::ACTIONS_MENU_WIDTH,
                            );
                            workspace_menu::show_at(&menu, target, position);
                        },
                    ),
                ),
        )
    });
    // As tall as its tallest control, said outright: the batch hangs from this row's own edges,
    // and a row that only finds its height from its children offers the bar's height instead.
    let mut actions = rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .width(Size::px(actions_width))
        .height(Size::px(if approach {
            icon
        } else {
            window_frame::WINDOW_DISC_HIT
        }))
        .spacing(actions_gap)
        .maybe_child(page_actions)
        .maybe_child(search);
    if approach {
        let measured = link.clone();
        let pin = link.clone();
        // The batch opens under (or over) this button, where a centred tip would be: its name
        // opens beside it instead.
        let anchor = ui::tip(
            theme,
            window_frame::ANCHOR_NAME,
            ui::TipSide::Left,
            rect()
                .on_sized(move |event: Event<SizedEventData>| {
                    let area = event.area;
                    measured.0.batch_trigger_area.set(Some([
                        area.min_x(),
                        area.min_y(),
                        area.width(),
                        area.height(),
                    ]));
                })
                .child(
                    ui::icon_button(
                        theme,
                        Glyph::Window,
                        window_frame::ANCHOR_NAME,
                        link.0.window_batch_pinned.get(),
                        true,
                    )
                    .on_press(move |_| pin.toggle_window_batch()),
                ),
        );
        actions = actions.child(anchor).child(window_frame::WindowBatch {
            link: link.clone(),
            theme,
            enabled: can_navigate,
            selected: app.settings_open,
            open: link.0.window_batch_open.get(),
            focus: link.0.window_batch_focus.get(),
            instant: ui::instant(app),
            edge,
            // The notification button floats in the corner of the page the batch opens over.
            inset: if floats_in_page(app) && notice_view::floating_visible(app) {
                notice_view::FLOATING_MARGIN + notice_view::FLOATING_BUTTON + BATCH_CLEARANCE
                    - padding
            } else {
                0.
            },
        });
    } else {
        actions = actions.child(window_frame::controls(
            link,
            theme,
            can_navigate,
            app.settings_open,
            false,
        ));
    }
    let leading = rect()
        .width(Size::px(leading_width))
        .height(Size::fill())
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(leading_gap)
        .maybe_child(devices.then(|| {
            let left = app.side_panel_at(view, heresia_api::api::Side::Left);
            let open = performance_view::sidebar_open(app, left.as_deref());
            let link = link.clone();
            let name = if open {
                "Hide hardware selector"
            } else {
                "Show hardware selector"
            };
            ui::tip(
                theme,
                name,
                tip_side,
                ui::icon_button(theme, Glyph::Sidebar, name, open, can_navigate).on_press(
                    move |_| {
                        link.dispatch(|app, ui| {
                            use heresia_api::api::Side::{Left, Right};
                            ui.0.dock_active.set(Some((
                                app.config.last_workspace,
                                if open { Right } else { Left },
                            )));
                            app.set_device_sidebar(ui, !open, true);
                        })
                    },
                ),
            )
        }))
        .maybe_child(merge_graphs.then(|| {
            let overview_x = padding + icon / 2. + if devices { icon + leading_gap } else { 0. };
            performance_view::quick_graph_options(link, theme, edge, Some(overview_x))
        }))
        .maybe_child(tiles)
        .child(window_frame::drag_area());
    rect()
        .width(Size::fill())
        .height(Size::px(54.))
        .horizontal()
        .content(Content::Flex)
        .cross_align(Alignment::Center)
        .spacing(gap)
        .padding((4., padding))
        .background(theme.panel)
        .border(if app.config.header_position == ToolbarPosition::Top {
            Border::bottom(theme.muted.with_a(45), 1.)
        } else {
            Border::top(theme.muted.with_a(45), 1.)
        })
        .child(leading)
        .child(reorder::Strip {
            link: link.clone(),
            theme,
            viewport: reorder::Viewport::Tabs {
                width: nav_width,
                end: window_width - padding - actions_width,
                enabled: can_navigate,
            },
            height: 39.,
            gap: tab_gap,
            items: tabs,
        })
        .child(window_frame::drag_area())
        .child(actions)
        .into()
}
