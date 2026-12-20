//! The Performance page and the hardware selector shared with the other pages.
use super::{
    Action, Cx, Window, charts, contributions,
    flow::{self, Flow},
    paint::{Palette, Rgb, Text, ink, mixed},
    shell::identity,
    ui,
};
use crate::app::{Workbench, contextual_search, lifecycle::UiEffects};
use crate::config::Workspace;
use crate::plugin_host;
use heresia_core::performance::{ByteUnit, Command, Device, DeviceKind, Metric, Performance, Unit};
use std::collections::{HashMap, HashSet};
use xen::{Event, Rect};

mod devices;
mod quick_graphs;

pub(super) use devices::devices_dock;
pub(super) use quick_graphs::bar_height as graph_bar_height;
pub(super) use quick_graphs::{
    MENU_WIDTH as QUICK_GRAPHS_MENU_WIDTH, menu_at as quick_graphs_menu_at,
    menu_items as quick_graphs_items,
};
pub(super) use quick_graphs::{
    bar as graph_bar, inline as inline_graphs, inline_width as inline_graphs_width,
    options as quick_graph_options,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// A control that runs a command, by its identity in this frame.
    Command(u64),
    /// The scrolling of the graphs, of the readings beside them, or of both when they share a column.
    Graphs,
    GraphsBar,
    Readings,
    ReadingsBar,
    Devices(devices::Act),
    QuickGraphs(quick_graphs::Act),
}

/// What a control of the page does.
#[derive(Clone)]
enum Do {
    Performance(Command),
    Retry,
    ToggleAdditional(String),
}

#[derive(Default)]
pub(super) struct State {
    commands: HashMap<u64, Do>,
    graphs: flow::Page,
    readings: flow::Page,
    /// The devices whose additional measurements are open.
    additional: HashSet<String>,
    /// The device shown last, so another starts at the top.
    shown: Option<String>,
    devices: devices::State,
    pub(super) quick: quick_graphs::State,
}

impl State {
    pub(super) fn begin_frame(&mut self) {
        self.commands.clear();
        self.devices.begin_frame();
        self.quick.begin_frame();
    }

    pub(super) fn cancel_drag(&mut self) -> bool {
        self.devices.cancel_drag() || self.quick.cancel_drag()
    }
}

/// Whether the page shown can have the hardware selector beside it.
pub(super) fn devices_available(app: &Workbench) -> bool {
    matches!(
        app.config.last_workspace,
        Workspace::Processes
            | Workspace::Resources
            | Workspace::Services
            | Workspace::Containers
            | Workspace::PluginView
    )
}

/// Whether the hardware selector is open beside the page, `left` being the panel chosen for its left side.
pub(super) fn sidebar_open(app: &Workbench, left: Option<&str>) -> bool {
    devices_available(app) && app.device_sidebar.unwrap_or(left == Some("core/devices"))
}

/// The width of the hardware selector in a window `window_width` wide.
pub(super) fn sidebar_width(app: &Workbench, window_width: f32) -> f32 {
    f32::from(app.config.hardware_panel_width.clamp(144, 800)).min((window_width - 240.).max(144.))
}

/// The actions menu of the Performance page: the selector, choosing the devices it lists, and the units.
pub(super) fn actions_items(app: &Workbench) -> Vec<super::workspace_menu::Item> {
    use super::workspace_menu::{Item, action, toggle};
    let left = app.side_panel_at("performance", heresia_api::api::Side::Left);
    let open = sidebar_open(app, left.as_deref());
    vec![
        Item::Heading("Performance".into()),
        Item::Button {
            title: if open { "Hide devices" } else { "Show devices" }.into(),
            selected: false,
            enabled: !app.edit_devices,
            run: Box::new(move |window| {
                super::workspace_menu::close(window);
                window.dispatch(|app, ui| app.set_device_sidebar(ui, !open, true));
            }),
        },
        if app.edit_devices {
            toggle("Done", true, true, |app, ui| {
                ui.close_popups();
                app.toggle_device_edit(ui);
            })
        } else {
            action("Choose visible devices", |app, ui| {
                app.toggle_device_edit(ui)
            })
        },
        Item::Note("Memory and transfer units".into()),
        quick_graphs::unit_choices(app),
    ]
}

/// The search of the hardware, on the Performance page only and not while the devices are edited.
fn device_query(app: &Workbench) -> String {
    if app.config.last_workspace == Workspace::Resources && !app.edit_devices {
        app.search_query(&contextual_search::Scope::Performance)
            .trim()
            .to_lowercase()
    } else {
        String::new()
    }
}

/// The extension's device card chosen in the selector, if it still matches the search.
fn selected_plugin_device<'a>(
    app: &'a Workbench,
    query: &str,
) -> Option<(&'a str, &'a heresia_api::api::Item)> {
    let (plugin, id) = plugin_host::parse_reference(app.selected_plugin_device.as_deref()?)?;
    let item = app.extension_view().item(plugin, id)?;
    (item.placement == heresia_api::api::Placement::DeviceCard
        && contextual_search::matches_text(&item.title, query))
    .then_some((plugin, item))
}

/// The devices in the selector's order: every device while editing, else the visible ones the search keeps.
fn displayed_devices(app: &Workbench, editing: bool) -> Vec<&Device> {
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

/// Show a device on the Performance page, coming to it from another page with the selector open.
fn pick_device(app: &mut Workbench, ui: &impl UiEffects, id: &str) {
    app.performance_command(ui, Command::SelectDevice { device: id.into() });
    if app.config.last_workspace != Workspace::Resources {
        app.set_search_query(&contextual_search::Scope::Performance, String::new());
        app.set_device_sidebar(ui, true, false);
        app.switch_workspace(ui, Workspace::Resources);
    }
}

pub(super) fn device_color(theme: Palette, kind: DeviceKind, dark: bool) -> Rgb {
    match (kind, dark) {
        (DeviceKind::Memory, true) => (132, 174, 221),
        (DeviceKind::Memory, false) => (50, 99, 154),
        (DeviceKind::Gpu, true) => (232, 129, 116),
        (DeviceKind::Gpu, false) => (166, 61, 50),
        (DeviceKind::Drive | DeviceKind::ProcessIo, true) => (145, 197, 123),
        (DeviceKind::Drive | DeviceKind::ProcessIo, false) => (66, 111, 45),
        (DeviceKind::Network, true) => (224, 174, 105),
        (DeviceKind::Network, false) => (140, 89, 26),
        (DeviceKind::Sensors, true) => (195, 155, 221),
        (DeviceKind::Sensors, false) => (117, 73, 153),
        (DeviceKind::Cpu, _) => theme.accent,
    }
}

fn chart_color(accent: Rgb, unit: Unit, index: usize) -> Rgb {
    if unit == Unit::Celsius {
        return (210, 167, 96);
    }
    [accent, (146, 200, 120), (237, 174, 95), (191, 152, 220)][index % 4]
}

/// One labelled axis of a plot: the series of one unit share it.
struct PlotAxis {
    unit: Unit,
    bounds: Option<(f64, f64)>,
    color: Rgb,
}

fn plot_axes(model: &Performance, ids: &[String], accent: Rgb) -> Vec<PlotAxis> {
    let mut axes = Vec::<PlotAxis>::new();
    for (index, metric) in ids.iter().filter_map(|id| model.metric(id)).enumerate() {
        let unit = metric.unit;
        if !axes.iter().any(|axis| axis.unit == unit) {
            let bounds = axis_range_for(
                model,
                ids.iter().filter_map(|id| {
                    model
                        .metric(id)
                        .filter(|item| item.unit == unit)
                        .map(|_| id.as_str())
                }),
            );
            axes.push(PlotAxis {
                unit,
                bounds,
                color: chart_color(accent, unit, index),
            });
        }
    }
    axes
}

fn axis_range_for<'a>(
    model: &Performance,
    ids: impl IntoIterator<Item = &'a str>,
) -> Option<(f64, f64)> {
    let mut reaches = (0_f64, 0_f64);
    let mut available = false;
    for metric in ids.into_iter().filter_map(|id| model.metric(id)) {
        if let Some(value) = metric.maximum {
            reaches.1 = reaches.1.max(value);
        }
        for value in model
            .history(&metric.id)
            .into_iter()
            .flatten()
            .filter_map(|sample| sample.value)
            .filter(|value| value.is_finite())
        {
            available = true;
            reaches.0 = reaches.0.min(value);
            reaches.1 = reaches.1.max(value);
        }
    }
    available.then(|| (reaches.0, reaches.1.max(reaches.0 + 1.)))
}

fn axis_ticks(unit: Unit, bounds: Option<(f64, f64)>, bytes: ByteUnit, steps: u8) -> Vec<String> {
    let Some((minimum, maximum)) = bounds else {
        return Vec::new();
    };
    (0..=steps)
        .map(|index| {
            unit.format(
                Some(maximum - f64::from(index) * (maximum - minimum) / f64::from(steps)),
                bytes,
            )
        })
        .collect()
}

/// The labels of an axis beside a plot `height` tall: their width, and their painting into a rectangle that wide.
fn axis_labels(
    axis: &PlotAxis,
    bytes: ByteUnit,
    height: f32,
    compact: bool,
) -> Option<(f32, Vec<String>, u8, f32)> {
    let steps = if height < 80. { 2 } else { 4 };
    let ticks = axis_ticks(axis.unit, axis.bounds, bytes, steps);
    let font = if compact { 10. } else { 11. };
    let longest = ticks.iter().map(|tick| tick.chars().count()).max()?;
    let width = (longest as f32 * font * 0.65 + 7.).clamp(42., 112.);
    Some((width, ticks, steps, font))
}

fn paint_axis_labels(
    cx: &mut Cx,
    rect: Rect,
    labels: &(f32, Vec<String>, u8, f32),
    color: Rgb,
    right: bool,
) {
    let (width, ticks, steps, font) = labels;
    for (index, text) in ticks.iter().enumerate() {
        let top = rect.y + index as f32 * (rect.h - 14.) / f32::from(*steps);
        let label = Text::new(text, *font, color).mono();
        let label = if right { label } else { label.end() };
        label.paint(cx.s, cx.f, Rect::new(rect.x + 2., top, width - 4., 14.));
    }
}

/// A plot of `ids` in `rect`: a frame, a grid unless it is a `preview`, and one line per series against its axis.
fn graph(cx: &mut Cx, rect: Rect, ids: &[String], axes: &[PlotAxis], accent: Rgb, preview: bool) {
    let theme = cx.t;
    let model = &cx.app.performance_state.model;
    let end = model.catalog().time_millis as f64;
    type Series = (u64, Rgb, (f64, f64), Vec<heresia_core::performance::Sample>);
    let series: Vec<Series> = ids
        .iter()
        .enumerate()
        .filter_map(|(index, id)| {
            let metric = model.metric(id)?;
            let bounds = axes.iter().find(|axis| axis.unit == metric.unit)?.bounds?;
            let history = model.history(id)?.iter().copied().collect::<Vec<_>>();
            Some((
                identity((id, preview, "plot")),
                chart_color(accent, metric.unit, index),
                bounds,
                history,
            ))
        })
        .collect();
    let span = if preview {
        series
            .iter()
            .filter_map(|(_, _, _, history)| history.first())
            .map(|sample| end - sample.time_millis as f64)
            .fold(1., f64::max)
    } else {
        60_000.
    };
    cx.s.quad(rect, 6., ink(mixed(accent, theme.background, 165. / 255.)));
    let inner = rect.inset(1., 1.);
    cx.s.quad(inner, 5., ink(theme.background));
    if series.is_empty() && !preview {
        Text::new("No samples for this measurement", 12., theme.muted)
            .center()
            .paint(cx.s, cx.f, inner);
    }
    let grid = ink(theme.muted_at(44, theme.background));
    cx.s.clip(inner, |s| {
        if !preview {
            let divisions = if inner.h >= 80. { 4 } else { 2 };
            for i in 0..=divisions {
                let y = inner.y + (inner.h - 1.) * i as f32 / divisions as f32;
                s.quad(Rect::new(inner.x, y, inner.w, 1.), 0., grid);
            }
            for i in 1..=5 {
                let x = inner.x + inner.w * i as f32 / 6.;
                s.quad(Rect::new(x, inner.y, 1., inner.h), 0., grid);
            }
        }
    });
    let dot = if inner.h >= 80. { 2.3 } else { 1.3 };
    for (id, color, bounds, history) in series {
        cx.s.clip(inner, |s| {
            let mut inner_cx = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            charts::series(
                &mut inner_cx,
                inner,
                id,
                &history,
                bounds,
                (end, span),
                color,
                dot,
            );
        });
    }
}

/// The plots of a device: each of its groups, or only the measurement it was opened on.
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

fn command(cx: &mut Cx, what: Do, key: impl std::hash::Hash) -> Action {
    let id = identity(key);
    cx.ui.performance.commands.insert(id, what);
    Action::Performance(Act::Command(id))
}

pub(super) fn screen(cx: &mut Cx, area: Rect) {
    let theme = cx.t;
    cx.s.quad(area, 0., ink(theme.background));
    let mut area = area.inset(8., 8.);
    if let Some(error) = cx.app.performance_control.error.clone() {
        let row = Rect::new(area.x, area.y, area.w, 30.);
        let button = "Retry saving changes";
        let button_w = ui::button_width(cx.f, button, 13.);
        Text::new(&error, 13., theme.text).paint(
            cx.s,
            cx.f,
            Rect::new(row.x, row.y, (row.w - button_w - 8.).max(0.), row.h),
        );
        let id = command(cx, Do::Retry, "retry");
        ui::button(
            cx,
            id,
            Rect::new(row.x + row.w - button_w, row.y, button_w, row.h),
            button,
            false,
            true,
            theme.background,
        );
        area.y += 38.;
        area.h = (area.h - 38.).max(0.);
    }
    let query = device_query(cx.app);
    if let Some((plugin, item)) = selected_plugin_device(cx.app, &query)
        .map(|(plugin, item)| (plugin.to_owned(), item.clone()))
    {
        let mut page = std::mem::take(&mut cx.ui.performance.graphs);
        flow::page(
            cx,
            area,
            &mut page,
            (performance(Act::Graphs), performance(Act::GraphsBar)),
            |cx, flow| {
                let inner_w = (flow.w - 24.).max(0.);
                let title = Text::new(&item.title, 24., cx.t.text).semibold().wrapped();
                let title_h = title.height(cx.f, inner_w);
                let context = contributions::Context::new(&plugin);
                let body_h = contributions::measure(cx, inner_w, context, &item.elements);
                let card = flow.take(12. + title_h + 10. + body_h + 12.);
                ui::card(cx, card);
                title.paint(
                    cx.s,
                    cx.f,
                    Rect::new(card.x + 12., card.y + 12., inner_w, title_h),
                );
                let mut inner = Flow::new(Rect::new(
                    card.x + 12.,
                    card.y + 12. + title_h + 10.,
                    inner_w,
                    0.,
                ));
                contributions::nodes(cx, &mut inner, context, &item.elements);
            },
        );
        cx.ui.performance.graphs = page;
        return;
    }
    let preferences = &cx.app.config.performance;
    let visible = displayed_devices(cx.app, false);
    let selected = visible
        .iter()
        .find(|device| preferences.selected.as_ref() == Some(&device.id))
        .or_else(|| visible.first())
        .map(|device| (*device).clone());
    match selected {
        Some(device) => detail(cx, area, &device),
        None => {
            let (title, text) = if cx.app.performance_state.model.catalog().devices.is_empty() {
                (
                    "Reading device telemetry…",
                    "Charts will appear once the first measurements arrive.",
                )
            } else if !cx
                .app
                .search_query(&contextual_search::Scope::Performance)
                .trim()
                .is_empty()
            {
                ("No matching devices", "Edit or clear the hardware search.")
            } else {
                (
                    "No visible devices",
                    "Open Performance actions to choose which devices to show.",
                )
            };
            ui::notice(cx, area, title, text);
        }
    }
}

fn performance(act: Act) -> Action {
    Action::Performance(act)
}

/// The page of one device: its name, its plots with their readings, and every measurement it reports.
fn detail(cx: &mut Cx, area: Rect, device: &Device) {
    let theme = cx.t;
    if cx.ui.performance.shown.as_deref() != Some(device.id.as_str()) {
        cx.ui.performance.shown = Some(device.id.clone());
        cx.ui.performance.graphs.top();
        cx.ui.performance.readings.top();
    }
    let (window_w, window_h) = cx.ui.size;
    let compact = window_w < 680. || window_h < 400.;
    let focused = cx.app.config.performance.focus_metric.clone().filter(|id| {
        cx.app
            .performance_state
            .model
            .metric(id)
            .is_some_and(|metric| metric.device_id == device.id)
    });
    let accent = device_color(theme, device.kind, cx.app.config.dark);
    let groups = chart_groups(&cx.app.performance_state.model, device, focused.as_deref());
    let inner = if compact {
        Rect::new(
            area.x + 6.,
            area.y + 3.,
            (area.w - 12.).max(0.),
            (area.h - 6.).max(0.),
        )
    } else {
        Rect::new(
            area.x + 12.,
            area.y + 8.,
            (area.w - 24.).max(0.),
            (area.h - 16.).max(0.),
        )
    };
    let mut y = inner.y;
    let title_size = if compact { 20. } else { 26. };
    let all = "All metrics";
    let all_w = ui::button_width(cx.f, all, 13.);
    let title_room = if compact && focused.is_some() {
        inner.w - all_w - 8.
    } else {
        inner.w
    };
    let title_h = cx.f.line_height(title_size).max(30.);
    Text::new(&device.name, title_size, theme.text).paint(
        cx.s,
        cx.f,
        Rect::new(inner.x, y, title_room.max(0.), title_h),
    );
    let select_all = Do::Performance(Command::SelectDevice {
        device: device.id.clone(),
    });
    if compact && focused.is_some() {
        let id = command(cx, select_all.clone(), ("all", &device.id));
        ui::button(
            cx,
            id,
            Rect::new(
                inner.x + inner.w - all_w,
                y + (title_h - 30.) / 2.,
                all_w,
                30.,
            ),
            all,
            false,
            true,
            theme.background,
        );
    }
    y += title_h + 4.;
    if !compact {
        Text::new(&device.description, 13., theme.muted).paint(
            cx.s,
            cx.f,
            Rect::new(inner.x, y, inner.w, 18.),
        );
        y += 18. + 10.;
        if focused.is_some() {
            let label = "Show all device measurements";
            let w = ui::button_width(cx.f, label, 13.);
            let id = command(cx, select_all, ("all", &device.id));
            ui::button(
                cx,
                id,
                Rect::new(inner.x, y, w, 30.),
                label,
                false,
                true,
                theme.background,
            );
            y += 30. + 10.;
        }
    } else {
        y += 1.;
    }
    let body = Rect::new(inner.x, y, inner.w, (inner.y + inner.h - y).max(0.));
    let main_width = area.w;
    let two_columns = main_width >= 778.;
    let graph_count = groups.len();
    let device = device.clone();
    if two_columns {
        let readings_w = 265.;
        let graphs_rect = Rect::new(body.x, body.y, (body.w - readings_w - 18.).max(0.), body.h);
        let readings_rect = Rect::new(body.x + body.w - readings_w, body.y, readings_w, body.h);
        let mut page = std::mem::take(&mut cx.ui.performance.graphs);
        flow::page(
            cx,
            graphs_rect,
            &mut page,
            (performance(Act::Graphs), performance(Act::GraphsBar)),
            |cx, flow| {
                graphs(cx, flow, &groups, accent, compact, graph_count, window_h);
            },
        );
        cx.ui.performance.graphs = page;
        let mut page = std::mem::take(&mut cx.ui.performance.readings);
        flow::page(
            cx,
            readings_rect,
            &mut page,
            (performance(Act::Readings), performance(Act::ReadingsBar)),
            |cx, flow| {
                measurements(cx, flow, &device);
            },
        );
        cx.ui.performance.readings = page;
    } else {
        let mut page = std::mem::take(&mut cx.ui.performance.graphs);
        flow::page(
            cx,
            body,
            &mut page,
            (performance(Act::Graphs), performance(Act::GraphsBar)),
            |cx, flow| {
                graphs(cx, flow, &groups, accent, compact, graph_count, window_h);
                flow.gap(20.);
                if compact {
                    let text = Text::new(&device.description, 12., cx.t.muted).wrapped();
                    let rect = flow.take(text.height(cx.f, flow.w));
                    text.paint(cx.s, cx.f, rect);
                    flow.gap(20.);
                }
                measurements(cx, flow, &device);
            },
        );
        cx.ui.performance.graphs = page;
    }
}

/// The cards of a device's plots: the readings of each plot over it, its axes beside it and its time under it.
#[allow(clippy::too_many_arguments)]
fn graphs(
    cx: &mut Cx,
    flow: &mut Flow,
    groups: &[Vec<String>],
    accent: Rgb,
    compact: bool,
    count: usize,
    window_h: f32,
) {
    let theme = cx.t;
    let bytes = cx.app.config.performance.byte_unit;
    let padding = if compact { 6. } else { 10. };
    for (group, ids) in groups.iter().enumerate() {
        if group > 0 {
            flow.gap(16.);
        }
        let height = if compact {
            (window_h - 192. - 28. * ids.len().saturating_sub(1) as f32).clamp(56., 125.)
        } else if count == 1 {
            (window_h - 220. - 30. * ids.len() as f32).max(204.)
        } else {
            156.
        };
        let axes = plot_axes(&cx.app.performance_state.model, ids, accent);
        let metrics: Vec<Metric> = ids
            .iter()
            .filter_map(|id| cx.app.performance_state.model.metric(id).cloned())
            .collect();
        let reading_h = 30.;
        let card_h = padding * 2. + reading_h * metrics.len() as f32 + 6. + height + 4. + 16.;
        let card = flow.take(card_h);
        ui::card(cx, card);
        let inner = card.inset(padding, padding);
        let mut y = inner.y;
        for (index, metric) in metrics.iter().enumerate() {
            let pinned = cx.app.config.performance.quick_graphs.contains(&metric.id);
            let title = match (compact, pinned) {
                (true, true) => "Unpin",
                (true, false) => "Pin",
                (false, true) => "Remove quick graph",
                (false, false) => "Add quick graph",
            };
            let button_w = ui::button_width(cx.f, title, 13.);
            let row = Rect::new(inner.x, y, inner.w, reading_h);
            let swatch = Rect::new(row.x, row.y + (row.h - 7.) / 2., 7., 7.);
            cx.s.quad(swatch, 2., ink(chart_color(accent, metric.unit, index)));
            let value = metric.unit.format(metric.value, bytes);
            let value_text = Text::new(&value, 12., theme.text).mono();
            let value_w = value_text.width(cx.f) + 2.;
            let gap = if compact { 4. } else { 8. };
            let value_x = row.x + row.w - button_w - gap - value_w;
            Text::new(&metric.name, 14., theme.text).paint(
                cx.s,
                cx.f,
                Rect::new(
                    row.x + 15.,
                    row.y,
                    (value_x - row.x - 15. - 8.).max(0.),
                    row.h,
                ),
            );
            value_text.paint(cx.s, cx.f, Rect::new(value_x, row.y, value_w, row.h));
            let id = command(
                cx,
                Do::Performance(Command::SetQuickGraph {
                    metric: metric.id.clone(),
                    enabled: !pinned,
                }),
                ("pin", &metric.id),
            );
            ui::button(
                cx,
                id,
                Rect::new(row.x + row.w - button_w, row.y, button_w, row.h),
                title,
                pinned,
                true,
                theme.panel,
            );
            y += reading_h;
        }
        y += 6.;
        let left = axes.first().and_then(|axis| {
            axis_labels(axis, bytes, height, compact).map(|labels| (labels, axis.color))
        });
        let rights: Vec<_> = axes
            .iter()
            .skip(1)
            .filter_map(|axis| {
                axis_labels(axis, bytes, height, compact).map(|labels| (labels, axis.color))
            })
            .collect();
        let mut x = inner.x;
        if let Some((labels, color)) = &left {
            paint_axis_labels(cx, Rect::new(x, y, labels.0, height), labels, *color, false);
            x += labels.0 + 6.;
        }
        let rights_w: f32 = rights.iter().map(|(labels, _)| labels.0 + 6.).sum();
        let plot = Rect::new(x, y, (inner.x + inner.w - x - rights_w).max(0.), height);
        graph(cx, plot, ids, &axes, accent, false);
        let mut right_x = plot.x + plot.w + 6.;
        for (labels, color) in &rights {
            paint_axis_labels(
                cx,
                Rect::new(right_x, y, labels.0, height),
                labels,
                *color,
                true,
            );
            right_x += labels.0 + 6.;
        }
        y += height + 4.;
        Text::new("60 seconds ago", 11., theme.muted).paint(
            cx.s,
            cx.f,
            Rect::new(inner.x, y, inner.w / 2., 16.),
        );
        Text::new("Latest sample", 11., theme.muted).end().paint(
            cx.s,
            cx.f,
            Rect::new(inner.x + inner.w / 2., y, inner.w / 2., 16.),
        );
    }
}

/// Every measurement a device reports, the rarely wanted ones folded, and what is known about the device.
fn measurements(cx: &mut Cx, flow: &mut Flow, device: &Device) {
    let theme = cx.t;
    let bytes = cx.app.config.performance.byte_unit;
    let model = &cx.app.performance_state.model;
    let (regular, extra): (Vec<Metric>, Vec<Metric>) = device
        .metrics
        .iter()
        .filter_map(|id| model.metric(id).cloned())
        .partition(|metric| !metric.id.contains("/sensor/") && !metric.id.contains("/core/"));
    let title = flow.take(24.);
    Text::new("Live measurements", 15., theme.text).paint(cx.s, cx.f, title);
    flow.gap(2.);
    let rows = |metrics: &[Metric]| -> Vec<(String, String)> {
        metrics
            .iter()
            .map(|metric| {
                (
                    metric.name.clone(),
                    crate::app::performance::metric_text(metric, bytes),
                )
            })
            .collect()
    };
    readings(cx, flow, &rows(&regular));
    if !extra.is_empty() {
        flow.gap(2.);
        let open = cx.ui.performance.additional.contains(&device.id);
        let label = format!(
            "{} Additional measurements ({})",
            if open { "▾" } else { "▸" },
            extra.len()
        );
        let id = command(
            cx,
            Do::ToggleAdditional(device.id.clone()),
            ("additional", &device.id),
        );
        let rect = flow.take(30.);
        ui::button(cx, id, rect, &label, false, true, theme.background);
        if open {
            readings(cx, flow, &rows(&extra));
        }
    }
    if !device.facts.is_empty() {
        flow.gap(10.);
        let title = flow.take(24.);
        Text::new("Device information", 15., theme.text).paint(cx.s, cx.f, title);
        flow.gap(5.);
        readings(cx, flow, &device.facts);
        flow.gap(10.);
    }
}

/// Name and value pairs, one row each with a divider under it.
fn readings(cx: &mut Cx, flow: &mut Flow, rows: &[(String, String)]) {
    let theme = cx.t;
    let name_w = flow.w * 1.3 / 2.3;
    let value_w = flow.w - name_w;
    for (name, value) in rows {
        let name_text = Text::new(name, 12., theme.muted).wrapped();
        let value_text = Text::new(value, 12., theme.text).wrapped();
        let height = name_text
            .height(cx.f, name_w - 16.)
            .max(value_text.height(cx.f, value_w - 16.))
            + 8.;
        let row = flow.take(height);
        name_text.paint(
            cx.s,
            cx.f,
            Rect::new(row.x + 8., row.y + 4., name_w - 16., height - 8.),
        );
        value_text.paint(
            cx.s,
            cx.f,
            Rect::new(row.x + name_w + 8., row.y + 4., value_w - 16., height - 8.),
        );
        cx.s.quad(
            Rect::new(row.x, row.y + row.h - 1., row.w, 1.),
            0.,
            ink(theme.muted_at(35, theme.background)),
        );
    }
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match act {
        Act::Graphs | Act::GraphsBar => window.ui.performance.graphs.event(&event),
        Act::Readings | Act::ReadingsBar => window.ui.performance.readings.event(&event),
        Act::Devices(act) => devices::event(window, act, event),
        Act::QuickGraphs(act) => quick_graphs::event(window, act, event),
        Act::Command(id) => {
            if !matches!(event, Event::Press) {
                return false;
            }
            let Some(what) = window.ui.performance.commands.get(&id).cloned() else {
                return false;
            };
            match what {
                Do::Performance(command) => {
                    window.dispatch(|app, ui| app.performance_command(ui, command))
                }
                Do::Retry => window.dispatch(|app, ui| app.finish_performance_edit(ui)),
                Do::ToggleAdditional(device) => {
                    let open = &mut window.ui.performance.additional;
                    if !open.remove(&device) {
                        open.insert(device);
                    }
                }
            }
            true
        }
    }
}

pub(super) fn key(window: &mut Window, key: &xen::Keystroke) -> bool {
    devices::key(window, key) || quick_graphs::key(window, key)
}
