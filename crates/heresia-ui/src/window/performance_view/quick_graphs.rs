use super::*;

pub(super) const QUICK_GRAPH_HEIGHT: f32 = 38.;
/// Half the height of the graph bar: its quick graphs button has its middle this far from the bar's outer edge.
pub(in crate::window) const BAR_HALF: f32 = QUICK_GRAPH_HEIGHT / 2.;
pub(super) const QUICK_GRAPH_WIDTH: f32 = 124.;
pub(super) const QUICK_GRAPH_GAP: f32 = 8.;

pub(in crate::window) fn quick_graphs(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    edge: ToolbarPosition,
) -> Element {
    let tiles: Vec<_> = app
        .config
        .performance
        .quick_graphs
        .iter()
        .map(|id| graph_tile(link, app, id, theme))
        .collect();
    let bar = ui::bar(theme).border(match edge {
        ToolbarPosition::Top => Border::bottom(theme.muted.with_a(48), 1.),
        ToolbarPosition::Bottom => Border::top(theme.muted.with_a(48), 1.),
    });
    let overview = quick_graph_options(link, theme, edge, None);
    if tiles.is_empty() {
        return bar
            .height(Size::px(38.))
            .main_align(Alignment::Center)
            .child(overview)
            .into_element();
    }
    bar.child(
        rect()
            .width(Size::flex(1.))
            .height(Size::px(QUICK_GRAPH_HEIGHT))
            .cross_align(Alignment::Center)
            .child(
                rect()
                    .width(Size::px(
                        (QUICK_GRAPH_WIDTH + QUICK_GRAPH_GAP) * tiles.len() as f32
                            + ui::ICON_BUTTON_SIZE,
                    ))
                    .max_width(Size::fill())
                    .height(Size::fill())
                    .content(Content::Flex)
                    .horizontal()
                    .cross_align(Alignment::Center)
                    .spacing(QUICK_GRAPH_GAP)
                    .child(overview)
                    .child(TileRow {
                        link: link.clone(),
                        theme,
                        tiles,
                        scrolling: true,
                    }),
            ),
    )
    .into_element()
}

/// Use only space left by navigation; render whole tiles in pinned order.
pub(in crate::window) fn inline_graph_tiles(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    available: f32,
) -> (f32, Option<Element>) {
    let ids = &app.config.performance.quick_graphs;
    let count = (((available + QUICK_GRAPH_GAP) / (QUICK_GRAPH_WIDTH + QUICK_GRAPH_GAP)).floor()
        as usize)
        .min(ids.len());
    if count == 0 {
        return (0., None);
    }
    let width = QUICK_GRAPH_WIDTH * count as f32 + QUICK_GRAPH_GAP * (count - 1) as f32;
    let tiles = TileRow {
        link: link.clone(),
        theme,
        tiles: ids[..count]
            .iter()
            .map(|id| graph_tile(link, app, id, theme))
            .collect(),
        scrolling: false,
    }
    .into_element();
    (width, Some(tiles))
}

pub(in crate::window) fn quick_graph_options(
    link: &Link,
    theme: Palette,
    edge: ToolbarPosition,
    inline_x: Option<f32>,
) -> Element {
    let options = link.clone();
    let measured = link.clone();
    let side = if edge == ToolbarPosition::Top {
        ui::TipSide::Below
    } else {
        ui::TipSide::Above
    };
    // In the header (`inline_x`) the button sits in a bar as high as the header; in the graph bar, in one of its own.
    let half = if inline_x.is_some() {
        workspace_menu::HEADER_HALF
    } else {
        BAR_HALF
    };
    ui::tip(
        theme,
        "Quick graphs",
        side,
        // The menu hangs from the button's own middle, wherever the button is pressed and whichever way it is
        // opened (the page's actions menu has an entry for it too, and no pointer to say where the button is).
        rect()
            .on_sized(move |event: Event<SizedEventData>| {
                let area = event.area;
                measured.0.graphs_button.set(Some((
                    edge,
                    half,
                    [
                        area.min_x() + area.width() / 2.,
                        area.min_y() + area.height() / 2.,
                    ],
                )));
            })
            .child(
                ui::icon_button(theme, Glyph::Graph, "Quick graphs", false, true).on_press(
                    move |_: Event<PressEventData>| {
                        let size = *Platform::get().current_window().root_size.peek();
                        let (edge, half, button) = options.0.graphs_button.get().unwrap_or((
                            edge,
                            half,
                            [
                                inline_x.unwrap_or(size.width / 2.),
                                if edge == ToolbarPosition::Top {
                                    half
                                } else {
                                    size.height - half
                                },
                            ],
                        ));
                        let (target, position) =
                            workspace_menu::quick_graphs_menu(edge, half, button);
                        workspace_menu::show_at(&options, target, position);
                    },
                ),
            ),
    )
}

fn graph_tile(link: &Link, app: &Workbench, id: &str, theme: Palette) -> Tile {
    let metric = app.performance_state.model.metric(id);
    Tile {
        id: id.to_owned(),
        name: metric
            .map_or("Pinned measurement", |metric| metric.name.as_str())
            .to_owned(),
        card: quick_graph(link, app, metric, id, theme),
    }
}

fn quick_graph(
    link: &Link,
    app: &Workbench,
    metric: Option<&Metric>,
    id: &str,
    theme: Palette,
) -> Element {
    let model = &app.performance_state.model;
    let device = metric.and_then(|metric| {
        model
            .catalog()
            .devices
            .iter()
            .find(|device| device.id == metric.device_id)
    });
    let legend = match (device, metric) {
        (Some(device), Some(metric)) => format!("{} · {}", device.name, metric.name),
        (_, Some(metric)) => metric.name.clone(),
        _ => "Pinned measurement".into(),
    };
    let value = metric.map_or_else(
        || "Unavailable".into(),
        |metric| {
            metric
                .unit
                .format(metric.value, app.config.performance.byte_unit)
        },
    );
    let color = device.map_or(theme.muted, |device| {
        device_color(theme, device.kind, app.config.dark)
    });
    let available = metric.is_some_and(|metric| metric.value.is_some());
    let select = link.clone();
    let options = link.clone();
    let metric_id = id.to_owned();
    control(theme, false, metric.is_some())
        .key(metric_id.clone())
        .width(Size::fill())
        .height(Size::fill())
        .padding(0.)
        .hover_background(theme.fill.with_a(110))
        .on_press(move |_| {
            // The press that ended a drag of this tile is not a press on it.
            if select
                .0
                .tile_released
                .get()
                .is_some_and(|at| at.elapsed() < Duration::from_millis(150))
            {
                return;
            }
            select.dispatch(|app, ui| {
                app.performance_command(
                    ui,
                    Command::SelectMetric {
                        metric: metric_id.clone(),
                    },
                );
                app.switch_workspace(ui, Workspace::Resources);
            });
        })
        .on_secondary_down(move |event| {
            workspace_menu::show(&options, &event, workspace_menu::Target::QuickGraphs);
        })
        .child(
            rect()
                .width(Size::fill())
                .height(Size::fill())
                .child(
                    rect()
                        .position(Position::new_absolute().top(5.).left(0.))
                        .width(Size::fill())
                        .height(Size::px(QUICK_GRAPH_HEIGHT - 6.))
                        .corner_radius(7.)
                        .overflow(Overflow::Clip)
                        .border(Border::new().fill(color.with_a(150)).width(1.))
                        .background(sparkline(model, id, color))
                        .center()
                        .child(
                            label()
                                .text(value)
                                .font_size(16.)
                                .font_weight(FontWeight::SEMI_BOLD)
                                .color(if available { theme.text } else { theme.muted }),
                        ),
                )
                .child(
                    rect()
                        .width(Size::fill())
                        .height(Size::px(12.))
                        .padding((0., 7.))
                        .center()
                        .child(
                            rect()
                                .max_width(Size::fill())
                                .background(theme.panel)
                                .padding((0., 3.))
                                .child(
                                    label()
                                        .text(legend)
                                        .max_lines(1)
                                        .text_overflow(TextOverflow::Ellipsis)
                                        .font_size(9.)
                                        .color(theme.muted),
                                ),
                        ),
                ),
        )
        .into_element()
}

pub(in crate::window) fn graph_settings(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let model = &app.performance_state.model;
    let clear = link.clone();
    let retry = link.clone();
    rect()
        .width(Size::fill())
        .spacing(6.)
        .child(
            label()
                .font_size(17.)
                .color(theme.text)
                .text("Apps toolbar graphs"),
        )
        .child(label().color(theme.text).text("Memory and transfer units"))
        .child(unit_buttons(link, app, theme))
        .maybe_child(app.performance_control.error.as_ref().map(|error| {
            rect()
                .width(Size::fill())
                .spacing(4.)
                .child(
                    paragraph()
                        .width(Size::fill())
                        .color(theme.text)
                        .span(error.clone()),
                )
                .child(button(
                    "Retry saving changes",
                    theme,
                    false,
                    true,
                    move || {
                        retry.dispatch(|app, ui| app.finish_performance_edit(ui));
                    },
                ))
        }))
        .child(button(
            "Clear quick graphs",
            theme,
            false,
            !app.config.performance.quick_graphs.is_empty(),
            move || {
                clear.dispatch(|app, ui| {
                    app.performance_command(
                        ui,
                        Command::SetQuickGraphs {
                            metrics: Vec::new(),
                        },
                    )
                })
            },
        ))
        .maybe_child(model.catalog().devices.is_empty().then(|| {
            label()
                .color(theme.muted)
                .text("Waiting for the first telemetry sample…")
        }))
        .children(model.catalog().devices.iter().map(|device| {
            let color = device_color(theme, device.kind, app.config.dark);
            let rows = device
                .metrics
                .iter()
                .filter_map(|id| model.metric(id))
                .map(|metric| {
                    let pinned = app.config.performance.quick_graphs.contains(&metric.id);
                    let id = metric.id.clone();
                    let choose = link.clone();
                    control(theme, pinned, true)
                        .width(Size::fill())
                        .on_press(move |event: Event<PressEventData>| {
                            event.stop_propagation();
                            choose.dispatch(|app, ui| {
                                app.performance_command(
                                    ui,
                                    Command::SetQuickGraph {
                                        metric: id.clone(),
                                        enabled: !pinned,
                                    },
                                )
                            });
                        })
                        .child(
                            rect()
                                .width(Size::fill())
                                .horizontal()
                                .content(Content::Flex)
                                .spacing(8.)
                                .child(
                                    label()
                                        .width(Size::px(14.))
                                        .text(if pinned { "✓" } else { "" })
                                        .color(color),
                                )
                                .child(
                                    label()
                                        .width(Size::flex(1.))
                                        .text(metric.name.clone())
                                        .color(theme.text),
                                )
                                .child(
                                    label().font_size(11.).color(theme.muted).text(
                                        metric
                                            .unit
                                            .format(metric.value, app.config.performance.byte_unit),
                                    ),
                                ),
                        )
                        .into_element()
                })
                .collect();
            rect()
                .key(device.id.clone())
                .width(Size::fill())
                .child(GraphOptionGroup {
                    title: device.name.clone(),
                    description: device.description.clone(),
                    color,
                    theme,
                    rows,
                })
        }))
        .into_element()
}

#[derive(Clone, PartialEq)]
struct GraphOptionGroup {
    title: String,
    description: String,
    color: Color,
    theme: Palette,
    rows: Vec<Element>,
}

impl Component for GraphOptionGroup {
    fn render(&self) -> impl IntoElement {
        let mut open = use_state(|| false);
        let expanded = open();
        rect()
            .width(Size::fill())
            .spacing(3.)
            .corner_radius(6.)
            .background(self.theme.background)
            .child(
                control(self.theme, expanded, true)
                    .width(Size::fill())
                    .height(Size::px(31.))
                    .on_press(move |_| {
                        open.toggled();
                    })
                    .child(
                        rect()
                            .width(Size::fill())
                            .horizontal()
                            .content(Content::Flex)
                            .cross_align(Alignment::Center)
                            .spacing(7.)
                            .child(
                                rect()
                                    .width(Size::px(6.))
                                    .height(Size::px(6.))
                                    .corner_radius(3.)
                                    .background(self.color),
                            )
                            .child(
                                label()
                                    .text(self.title.clone())
                                    .font_size(13.)
                                    .color(self.theme.text),
                            )
                            .child(
                                label()
                                    .width(Size::flex(1.))
                                    .text(self.description.clone())
                                    .font_size(11.)
                                    .max_lines(1)
                                    .text_overflow(TextOverflow::Ellipsis)
                                    .color(self.theme.muted),
                            )
                            .child(
                                label()
                                    .text(if expanded { "▾" } else { "▸" })
                                    .font_size(12.)
                                    .color(self.theme.muted),
                            ),
                    ),
            )
            .maybe_child(expanded.then(|| {
                rect()
                    .width(Size::fill())
                    .padding((0., 4., 4., 4.))
                    .children(self.rows.iter().cloned())
            }))
    }
}
