use super::*;

pub(in crate::window) fn devices_available(app: &Workbench) -> bool {
    matches!(
        app.config.last_workspace,
        Workspace::Processes
            | Workspace::Resources
            | Workspace::Services
            | Workspace::Containers
            | Workspace::PluginView
    )
}

pub(in crate::window) fn devices_splitter(
    link: &Link,
    app: &Workbench,
    theme: Palette,
) -> ui::ResizeHandle {
    let link = link.clone();
    let available = Platform::get().current_window().root_size.read().width;
    ui::ResizeHandle {
        name: "Resize hardware selector".into(),
        value: sidebar_width(app),
        direction: 1.,
        color: theme.muted,
        resize: (move |width: f32| {
            link.dispatch(|app, _| {
                app.config.hardware_panel_width = width
                    .round()
                    .clamp(144., (available - 240.).clamp(144., 800.))
                    as u16;
            })
        })
        .into(),
    }
}

pub(in crate::window) fn sidebar_open(app: &Workbench, left: Option<&str>) -> bool {
    devices_available(app) && app.device_sidebar.unwrap_or(left == Some("core/devices"))
}

pub(in crate::window) fn sidebar_width(app: &Workbench) -> f32 {
    let size = *Platform::get().current_window().root_size.read();
    f32::from(app.config.hardware_panel_width.clamp(144, 800)).min((size.width - 240.).max(144.))
}

pub(super) fn device_query(app: &Workbench) -> String {
    if app.config.last_workspace == Workspace::Resources && !app.edit_devices {
        app.search_query(&contextual_search::Scope::Performance)
            .trim()
            .to_lowercase()
    } else {
        String::new()
    }
}

pub(super) fn selected_plugin_device<'a>(
    app: &'a Workbench,
    query: &str,
) -> Option<(&'a str, &'a heresia_api::api::Item)> {
    let (plugin, id) = plugin_host::parse_reference(app.selected_plugin_device.as_deref()?)?;
    let item = app.extension_view().item(plugin, id)?;
    (item.placement == heresia_api::api::Placement::DeviceCard
        && contextual_search::matches_text(&item.title, query))
    .then_some((plugin, item))
}

pub(super) fn displayed_devices(app: &Workbench, editing: bool) -> Vec<&Device> {
    let mut devices = app
        .config
        .performance
        .ordered_devices(app.performance_state.model.catalog(), editing);
    if !editing {
        let query = device_query(app);
        devices.retain(|device| {
            query.is_empty()
                || [&device.name, &device.description, &device.id]
                    .into_iter()
                    .chain(device.facts.iter().flat_map(|(key, value)| [key, value]))
                    .any(|value| contextual_search::matches_text(value, &query))
        });
    }
    devices
}

pub(in crate::window) fn devices(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    editing: bool,
) -> Element {
    let preferences = &app.config.performance;
    let model = &app.performance_state.model;
    let devices = displayed_devices(app, editing);
    let query = device_query(app);
    let selected = selected_plugin_device(app, &query)
        .is_none()
        .then(|| {
            devices
                .iter()
                .find(|device| {
                    !preferences.hidden.contains(&device.id)
                        && preferences.selected.as_ref() == Some(&device.id)
                })
                .or_else(|| {
                    devices
                        .iter()
                        .find(|device| !preferences.hidden.contains(&device.id))
                })
                .map(|device| &device.id)
        })
        .flatten();
    let width = sidebar_width(app);
    let extensions: Vec<_> = app
        .extension_view()
        .items(heresia_api::api::Placement::DeviceCard)
        .into_iter()
        .filter(|(_, item)| contextual_search::matches_text(&item.title, &query))
        .map(|(plugin, item)| {
            let reference = plugin_host::reference(plugin, &item.id);
            let selected = app.selected_plugin_device.as_ref() == Some(&reference);
            let link = link.clone();
            let (plugin, id) = (plugin.to_owned(), item.id.clone());
            let generation = app.extension_view().generation(&plugin);
            button(item.title.clone(), theme, selected, !editing, move || {
                link.dispatch(|app, ui| {
                    if generation.is_none()
                        || app.extension_view().generation(&plugin) != generation
                        || !app.extension_view().item(&plugin, &id).is_some_and(|item| {
                            item.placement == heresia_api::api::Placement::DeviceCard
                        })
                    {
                        return;
                    }
                    app.selected_plugin_device = Some(reference.clone());
                    if app.config.last_workspace != Workspace::Resources {
                        app.set_search_query(&contextual_search::Scope::Performance, String::new());
                        app.set_device_sidebar(ui, true, false);
                    }
                    app.switch_workspace(ui, Workspace::Resources);
                    if let Some(generation) = generation {
                        app.plugin_device_selected(&plugin, generation, &id);
                    }
                });
            })
        })
        .collect();
    let empty = (devices.is_empty() && extensions.is_empty()).then_some(
        if model.catalog().devices.is_empty() {
            "Reading device telemetry…"
        } else if !query.is_empty() {
            "No matching devices"
        } else {
            "All devices hidden"
        },
    );
    device_editor::Editor {
        link: link.clone(),
        theme,
        width,
        editing,
        empty,
        extensions,
        rows: devices
            .iter()
            .map(|device| {
                let hidden = preferences.hidden.contains(&device.id);
                let ink = if hidden {
                    Palette {
                        text: theme.text.with_a(112),
                        muted: theme.muted.with_a(100),
                        ..theme
                    }
                } else {
                    theme
                };
                device_editor::Row {
                    id: device.id.clone(),
                    name: device.name.clone(),
                    hidden,
                    selected: selected == Some(&device.id),
                    card: device_row_body(app, ink, device, width).into_element(),
                }
            })
            .collect(),
    }
    .into_element()
}

pub(in crate::window) fn pick_device(app: &mut Workbench, ui: &Link, id: &str) {
    app.performance_command(ui, Command::SelectDevice { device: id.into() });
    if app.config.last_workspace != Workspace::Resources {
        app.set_search_query(&contextual_search::Scope::Performance, String::new());
        app.set_device_sidebar(ui, true, false);
        app.switch_workspace(ui, Workspace::Resources);
    }
}

fn device_row_body(app: &Workbench, theme: Palette, device: &Device, panel_width: f32) -> Rect {
    let model = &app.performance_state.model;
    let ink = device_color(theme, device.kind, app.config.dark);
    let previews = chart_groups(model, device, None);
    let plot = previews.first().filter(|plot| !plot.is_empty());
    let summary = plot
        .into_iter()
        .flatten()
        .filter_map(|id| model.metric(id))
        .take(2)
        .map(|metric| {
            crate::app::performance::metric_text(metric, app.config.performance.byte_unit)
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let narrow = panel_width <= 158.;
    let (width, height, title_size, text_size) = if narrow {
        (Size::fill(), 18., 12., 9.)
    } else if panel_width <= 234. {
        (Size::px(49.), 45., 12.5, 10.)
    } else {
        (Size::px(65.), 50., 14., 11.5)
    };
    let preview = plot.map(|ids| {
        let chart_theme = Palette {
            accent: ink.with_a(theme.text.a()),
            ..theme
        };
        let axes = plot_axes(model, ids, chart_theme);
        rect().width(width).height(Size::px(height)).child(graph(
            model,
            ids,
            &axes,
            chart_theme,
            height,
            true,
        ))
    });
    let caption = rect()
        .width(if narrow { Size::fill() } else { Size::flex(1.) })
        .overflow(Overflow::Clip)
        .spacing(1.)
        .child(
            label()
                .color(theme.text)
                .font_size(title_size)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .text(device.name.clone()),
        )
        .maybe_child((!narrow && !device.description.is_empty()).then(|| {
            label()
                .color(theme.muted)
                .font_size(text_size)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .text(device.description.clone())
        }))
        .maybe_child((!summary.is_empty()).then(|| {
            label()
                .color(theme.text)
                .font_size(text_size)
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .text(summary)
        }));
    let row = rect()
        .width(Size::fill())
        .height(Size::fill())
        .content(Content::Flex);
    if narrow {
        row.spacing(4.)
            .main_align(Alignment::Center)
            .child(caption)
            .maybe_child(preview)
    } else {
        row.horizontal()
            .spacing(7.)
            .cross_align(Alignment::Center)
            .maybe_child(preview)
            .child(caption)
    }
}

pub(super) fn detail(link: &Link, app: &Workbench, theme: Palette, device: &Device) -> Element {
    let model = &app.performance_state.model;
    let preferences = &app.config.performance;
    let focused = preferences.focus_metric.as_deref().filter(|id| {
        model
            .metric(id)
            .is_some_and(|metric| metric.device_id == device.id)
    });
    let window = *Platform::get().current_window().root_size.read();
    let compact = window.width < 680. || window.height < 400.;
    let chart_theme = Palette {
        accent: device_color(theme, device.kind, app.config.dark),
        ..theme
    };
    let groups = chart_groups(model, device, focused);
    let graphs = rect()
        .width(Size::fill())
        .spacing(16.)
        .children(groups.iter().map(|ids| {
            let height = if compact {
                (window.height - 192. - 28. * ids.len().saturating_sub(1) as f32).clamp(56., 125.)
            } else if groups.len() == 1 {
                (window.height - 220. - 30. * ids.len() as f32).max(204.)
            } else {
                156.
            };
            let axes = plot_axes(model, ids, chart_theme);
            let readings = ids.iter().filter_map(|id| model.metric(id));
            ui::card(theme)
                .padding(if compact { 6. } else { 10. })
                .children(readings.enumerate().map(|(index, metric)| {
                    let pinned = preferences.quick_graphs.contains(&metric.id);
                    rect()
                        .width(Size::fill())
                        .horizontal()
                        .content(Content::Flex)
                        .cross_align(Alignment::Center)
                        .spacing(if compact { 4. } else { 8. })
                        .child(
                            rect()
                                .width(Size::flex(1.))
                                .horizontal()
                                .content(Content::Flex)
                                .cross_align(Alignment::Center)
                                .spacing(8.)
                                .child(
                                    rect()
                                        .width(Size::px(7.))
                                        .height(Size::px(7.))
                                        .corner_radius(2.)
                                        .background(chart_color(chart_theme, metric.unit, index)),
                                )
                                .child(
                                    label()
                                        .width(Size::flex(1.))
                                        .max_lines(1)
                                        .text_overflow(TextOverflow::Ellipsis)
                                        .text(metric.name.clone())
                                        .color(theme.text),
                                )
                                .child(
                                    label()
                                        .font_size(12.)
                                        .font_family("monospace")
                                        .color(theme.text)
                                        .text(
                                            metric.unit.format(metric.value, preferences.byte_unit),
                                        ),
                                ),
                        )
                        .child(command(
                            link,
                            theme,
                            match (compact, pinned) {
                                (true, true) => "Unpin",
                                (true, false) => "Pin",
                                (false, true) => "Remove quick graph",
                                (false, false) => "Add quick graph",
                            },
                            pinned,
                            Command::SetQuickGraph {
                                metric: metric.id.clone(),
                                enabled: !pinned,
                            },
                        ))
                }))
                .child(
                    rect()
                        .width(Size::fill())
                        .horizontal()
                        .content(Content::Flex)
                        .spacing(6.)
                        .maybe_child(axes.first().and_then(|axis| {
                            axis_labels(axis, preferences.byte_unit, height, compact, false)
                        }))
                        .child(
                            rect()
                                .width(Size::flex(1.))
                                .height(Size::px(height))
                                .child(graph(model, ids, &axes, chart_theme, height, false)),
                        )
                        .children(axes.iter().skip(1).filter_map(|axis| {
                            axis_labels(axis, preferences.byte_unit, height, compact, true)
                        })),
                )
                .child(
                    rect()
                        .width(Size::fill())
                        .horizontal()
                        .content(Content::Flex)
                        .child(
                            label()
                                .width(Size::flex(1.))
                                .font_size(11.)
                                .text("60 seconds ago")
                                .color(theme.muted),
                        )
                        .child(
                            label()
                                .font_size(11.)
                                .text("Latest sample")
                                .color(theme.muted),
                        ),
                )
        }));
    let measurements = measurements(app, theme, device);
    let left = app.side_panel_at("performance", heresia_api::api::Side::Left);
    let main_width = if sidebar_open(app, left.as_deref()) {
        window.width - sidebar_width(app) - 8.
    } else {
        window.width
    };
    let two_columns = main_width >= 778.;
    let all_metrics = |title| {
        command(
            link,
            theme,
            title,
            false,
            Command::SelectDevice {
                device: device.id.clone(),
            },
        )
    };
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .content(Content::Flex)
        .padding(if compact { (3., 6.) } else { (8., 12.) })
        .spacing(if compact { 5. } else { 10. })
        .child(
            rect()
                .width(Size::fill())
                .spacing(4.)
                .child(
                    rect()
                        .width(Size::fill())
                        .horizontal()
                        .content(Content::Flex)
                        .cross_align(Alignment::Center)
                        .child(
                            label()
                                .width(Size::flex(1.))
                                .text(device.name.clone())
                                .font_size(if compact { 20. } else { 26. })
                                .color(theme.text),
                        )
                        .maybe_child(
                            (compact && focused.is_some()).then(|| all_metrics("All metrics")),
                        ),
                )
                .maybe_child((!compact).then(|| {
                    label()
                        .text(device.description.clone())
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis)
                        .font_size(13.)
                        .color(theme.muted)
                })),
        )
        .maybe_child(
            (!compact && focused.is_some()).then(|| all_metrics("Show all device measurements")),
        )
        .child(if two_columns {
            rect()
                .width(Size::fill())
                .height(Size::flex(1.))
                .horizontal()
                .content(Content::Flex)
                .spacing(18.)
                .child(
                    ScrollView::new()
                        .width(Size::flex(1.))
                        .height(Size::fill())
                        .child(graphs),
                )
                .child(
                    ScrollView::new()
                        .width(Size::px(265.))
                        .height(Size::fill())
                        .child(measurements),
                )
                .into_element()
        } else {
            ScrollView::new()
                .width(Size::fill())
                .height(Size::flex(1.))
                .child(
                    rect()
                        .width(Size::fill())
                        .spacing(20.)
                        .child(graphs)
                        .maybe_child(compact.then(|| {
                            label()
                                .text(device.description.clone())
                                .font_size(12.)
                                .color(theme.muted)
                        }))
                        .child(measurements),
                )
                .into_element()
        })
        .into_element()
}

fn chart_groups(model: &Performance, device: &Device, focused: Option<&str>) -> Vec<Vec<String>> {
    if let Some(metric) = focused.and_then(|id| model.metric(id)) {
        return vec![vec![metric.id.clone()]];
    }
    let mut groups: Vec<Vec<String>> = device
        .plots
        .iter()
        .map(|plot| {
            plot.iter()
                .filter(|id| model.metric(id).is_some())
                .cloned()
                .collect()
        })
        .filter(|plot: &Vec<_>| !plot.is_empty())
        .collect();
    let temperature = format!("{}/temperature", device.id);
    if !groups.iter().any(|ids| ids.contains(&temperature))
        && model
            .metric(&temperature)
            .is_some_and(|metric| metric.value.is_some())
        && let Some(main) = groups.first_mut()
    {
        main.push(temperature);
    }
    groups
}

fn measurements(app: &Workbench, theme: Palette, device: &Device) -> Element {
    let model = &app.performance_state.model;
    let preferences = &app.config.performance;
    let (regular, extra): (Vec<_>, Vec<_>) = device
        .metrics
        .iter()
        .filter_map(|id| model.metric(id))
        .partition(|metric| !metric.id.contains("/sensor/") && !metric.id.contains("/core/"));
    let row = |metric: &Metric| {
        measurement_line(
            metric.name.clone(),
            crate::app::performance::metric_text(metric, preferences.byte_unit),
            theme,
        )
    };
    rect()
        .width(Size::fill())
        .spacing(2.)
        .child(
            label()
                .text("Live measurements")
                .font_size(15.)
                .color(theme.text),
        )
        .child(readings_table(theme).children(regular.into_iter().map(&row)))
        .maybe_child((!extra.is_empty()).then(|| {
            Accordion::new()
                .key(device.id.clone())
                .header(
                    label()
                        .text(format!("Additional measurements ({})", extra.len()))
                        .color(theme.muted),
                )
                .child(readings_table(theme).children(extra.into_iter().map(&row)))
        }))
        .maybe_child((!device.facts.is_empty()).then(|| {
            rect()
                .width(Size::fill())
                .spacing(5.)
                .padding((10., 0.))
                .child(
                    label()
                        .text("Device information")
                        .font_size(15.)
                        .color(theme.text),
                )
                .child(
                    readings_table(theme).children(
                        device.facts.iter().map(|(name, value)| {
                            measurement_line(name.clone(), value.clone(), theme)
                        }),
                    ),
                )
        }))
        .into_element()
}

fn readings_table(theme: Palette) -> Table {
    Table::new()
        .column_widths([Size::flex(1.3), Size::flex(1.)])
        .row_background(theme.background)
        .hover_row_background(theme.panel)
        .divider_fill(theme.muted.with_a(35))
        .cell_padding(Gaps::new(4., 8., 4., 8.))
        .corner_radius(0.)
}

fn measurement_line(name: String, value: String, theme: Palette) -> TableRow {
    TableRow::new()
        .child(label().text(name).font_size(12.).color(theme.muted))
        .child(label().text(value).font_size(12.).color(theme.text))
}
