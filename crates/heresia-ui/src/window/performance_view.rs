//! The Performance page and the hardware selector shared with the other pages.
use super::{
    Action, Cx, Window, charts, contributions,
    flow::{self, Flow},
    paint::{Palette, Rgb, Text, ink, mixed},
    shell::identity,
    ui,
};
use crate::app::{
    Workbench, contextual_search,
    lifecycle::UiEffects,
    past::{Moment, Span, clock_text},
};
use crate::config::Workspace;
use crate::locale::{t, tr};
use crate::plugin_host;
use heresia_core::history::Answer;
use heresia_core::performance::{
    ByteUnit, Command, Device, DeviceKind, Metric, Performance, Sample, Unit,
};
use std::collections::{HashMap, HashSet};
use xen::{DragOffer, DragPhase, Event, Rect};

pub(super) mod devices;
pub(super) mod quick_graphs;

pub(super) use devices::devices_dock;
pub(super) use quick_graphs::bar_height as graph_bar_height;
pub(super) use quick_graphs::reading as pinned_reading;
pub(super) use quick_graphs::{
    MENU_WIDTH as QUICK_GRAPHS_MENU_WIDTH, menu_at as quick_graphs_menu_at,
    menu_items as quick_graphs_items,
};
pub(super) use quick_graphs::{
    Strip as GraphStrip, TILE, Zone as GraphZone, header_takes as header_takes_graphs,
    held as held_graph, panel_bar as graph_panel_bar, panel_height as graph_panel_height,
    target as graph_target,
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
    /// A plot of recorded history, by its place on the page: a press chooses a moment, a drag an interval.
    Plot(u8),
}

/// What a control of the page does.
#[derive(Clone)]
enum Do {
    Performance(Command),
    Retry,
    ToggleAdditional(String),
    /// Show this much time on the plots.
    Span(Span),
    /// List the processes recorded at this time.
    Moment(Moment),
}

/// A plot of recorded history on the page: where it is and the time it covers.
#[derive(Clone, Copy)]
struct PastPlot {
    place: u8,
    rect: Rect,
    from_millis: u64,
    to_millis: u64,
}

impl PastPlot {
    /// The moment under the horizontal position `x`.
    fn moment(&self, x: f32) -> u64 {
        let share = ((x - self.rect.x) / self.rect.w.max(1.)).clamp(0., 1.);
        let span = self.to_millis.saturating_sub(self.from_millis) as f64;
        self.from_millis + (span * f64::from(share)) as u64
    }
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
    pub(super) devices: devices::State,
    pub(super) quick: quick_graphs::State,
    /// The plots of recorded history composed in this frame.
    plots: Vec<PastPlot>,
    /// A time being chosen on a plot: the plot, where the press fell and where the pointer is.
    choosing: Option<(u8, f32, f32)>,
}

impl State {
    pub(super) fn begin_frame(&mut self) {
        self.commands.clear();
        self.plots.clear();
        self.devices.begin_frame();
        self.quick.begin_frame();
    }

    pub(super) fn cancel_drag(&mut self) -> bool {
        self.choosing.take().is_some() | self.devices.cancel_drag()
    }

    /// The graph bar and the two zones of the page's graph panel, as last painted.
    pub(super) fn graph_strips(&self) -> &[GraphStrip; 3] {
        self.quick.strips()
    }

    /// Whether the bar or the page shows the place of a graph that is carried, in the frame at hand.
    pub(super) fn shows_a_place(&self) -> bool {
        self.quick.shows_a_place()
    }
}

/// Whether the page shown can have the hardware selector beside it.
pub(super) fn devices_available(app: &Workbench) -> bool {
    matches!(
        app.config.last_workspace,
        Workspace::Processes
            | Workspace::Installed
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
    let left = app.side_panel_at("performance", heresia_api::layout::Attachment::Left);
    let open = sidebar_open(app, left.as_deref());
    vec![
        Item::Heading(t!("Performance").into()),
        Item::Button {
            title: if open {
                t!("Hide devices")
            } else {
                t!("Show devices")
            }
            .into(),
            selected: false,
            enabled: !app.edit_devices,
            run: Box::new(move |window| {
                super::workspace_menu::close(window);
                window.dispatch(|app, ui| app.set_device_sidebar(ui, !open, true));
            }),
        },
        if app.edit_devices {
            toggle(t!("Done"), true, true, |app, ui| {
                ui.close_popups();
                app.toggle_device_edit(ui);
            })
        } else {
            action(t!("Choose visible devices"), |app, ui| {
                app.toggle_device_edit(ui)
            })
        },
        Item::Note(t!("Memory and transfer units").into()),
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
        (DeviceKind::Memory, true) => (143, 182, 226),
        (DeviceKind::Memory, false) => (50, 99, 154),
        (DeviceKind::Gpu, true) => (240, 150, 124),
        (DeviceKind::Gpu, false) => (166, 61, 50),
        (DeviceKind::Drive | DeviceKind::ProcessIo, true) => (118, 204, 190),
        (DeviceKind::Drive | DeviceKind::ProcessIo, false) => (20, 110, 98),
        (DeviceKind::Network, true) => (238, 192, 120),
        (DeviceKind::Network, false) => (140, 89, 26),
        (DeviceKind::Sensors, true) => (200, 165, 228),
        (DeviceKind::Sensors, false) => (117, 73, 153),
        (DeviceKind::Cpu, _) => theme.accent,
    }
}

/// The series of one plot, each apart from the others and from the ground of the look.
fn chart_color(accent: Rgb, dark: bool, unit: Unit, index: usize) -> Rgb {
    let (blue, gold, violet) = if dark {
        ((143, 182, 226), (238, 192, 120), (200, 165, 228))
    } else {
        ((50, 99, 154), (158, 104, 14), (117, 73, 153))
    };
    if unit == Unit::Celsius {
        return gold;
    }
    [accent, blue, gold, violet][index % 4]
}

/// One labelled axis of a plot: the series of one unit share it.
struct PlotAxis {
    unit: Unit,
    bounds: Option<(f64, f64)>,
    color: Rgb,
}

fn plot_axes(
    model: &Performance,
    past: Option<&Answer>,
    ids: &[String],
    accent: Rgb,
    dark: bool,
) -> Vec<PlotAxis> {
    let mut axes = Vec::<PlotAxis>::new();
    for (index, metric) in ids.iter().filter_map(|id| model.metric(id)).enumerate() {
        let unit = metric.unit;
        if !axes.iter().any(|axis| axis.unit == unit) {
            let bounds = axis_range_for(
                model,
                past,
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
                color: chart_color(accent, dark, unit, index),
            });
        }
    }
    axes
}

/// The reach of an axis over the values drawn against it: the live minute, or the recorded time when `past` is
/// what the plots show.
fn axis_range_for<'a>(
    model: &Performance,
    past: Option<&Answer>,
    ids: impl IntoIterator<Item = &'a str>,
) -> Option<(f64, f64)> {
    let mut reaches = (0_f64, 0_f64);
    let mut available = false;
    for metric in ids.into_iter().filter_map(|id| model.metric(id)) {
        if let Some(value) = metric.maximum {
            reaches.1 = reaches.1.max(value);
        }
        let live = model
            .history(&metric.id)
            .into_iter()
            .flatten()
            .filter_map(|sample| sample.value);
        let recorded = past
            .into_iter()
            .flat_map(|answer| &answer.traces)
            .filter(|trace| trace.series.id == metric.id)
            .flat_map(|trace| &trace.points)
            .flatten()
            .flat_map(|(mean, peak)| [f64::from(*mean), f64::from(*peak)]);
        let values: Box<dyn Iterator<Item = f64>> = if past.is_some() {
            Box::new(recorded)
        } else {
            Box::new(live)
        };
        for value in values.filter(|value| value.is_finite()) {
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
/// A trace of recorded history as the samples of a line in steps: each point is level over the time it covers,
/// and a time with no record breaks the line. `peaks` takes the highest values instead of the means.
fn steps(answer: &Answer, points: &[Option<(f32, f32)>], peaks: bool) -> Vec<Sample> {
    let mut samples = Vec::with_capacity(points.len() * 2);
    for (index, point) in points.iter().enumerate() {
        let start = answer.from_millis + index as u64 * answer.step_millis;
        match point {
            Some((mean, peak)) => {
                let value = Some(f64::from(if peaks { *peak } else { *mean }));
                samples.push(Sample {
                    time_millis: start,
                    value,
                });
                samples.push(Sample {
                    time_millis: (start + answer.step_millis).min(answer.to_millis),
                    value,
                });
            }
            None => samples.push(Sample {
                time_millis: start,
                value: None,
            }),
        }
    }
    samples
}

fn graph(cx: &mut Cx, rect: Rect, ids: &[String], axes: &[PlotAxis], accent: Rgb, preview: bool) {
    let theme = cx.t;
    let model = &cx.app.performance_state.model;
    let past = if preview { None } else { cx.app.past.answer() };
    // A longer time was chosen and is not answered yet: the live minute is not drawn in its place.
    let waiting = !preview && past.is_none() && !cx.app.past.span.live();
    let end = past.map_or(model.catalog().time_millis as f64, |answer| {
        answer.to_millis as f64
    });
    type Series = (u64, Rgb, (f64, f64), Vec<Sample>);
    let mut series: Vec<Series> = Vec::new();
    for (index, id) in ids.iter().enumerate() {
        let Some(metric) = model.metric(id) else {
            continue;
        };
        let Some(bounds) = axes
            .iter()
            .find(|axis| axis.unit == metric.unit)
            .and_then(|axis| axis.bounds)
        else {
            continue;
        };
        let color = chart_color(accent, theme.dark, metric.unit, index);
        match past {
            Some(answer) => {
                let Some(trace) = answer.traces.iter().find(|trace| trace.series.id == *id) else {
                    continue;
                };
                // The highest values behind the means, fainter: what a mean over a long time hides.
                series.push((
                    identity((id, "peaks")),
                    mixed(color, theme.background, 110. / 255.),
                    bounds,
                    steps(answer, &trace.points, true),
                ));
                series.push((
                    identity((id, "means")),
                    color,
                    bounds,
                    steps(answer, &trace.points, false),
                ));
            }
            None if waiting => {}
            None => {
                if let Some(history) = model.history(id) {
                    series.push((
                        identity((id, preview, "plot")),
                        color,
                        bounds,
                        history.iter().copied().collect(),
                    ));
                }
            }
        }
    }
    let gaps: Vec<(u64, u64)> = past.map_or_else(Vec::new, |answer| answer.gaps.clone());
    let window = past.map(|answer| (answer.from_millis, answer.to_millis));
    let span = if let Some((from, to)) = window {
        to.saturating_sub(from).max(1) as f64
    } else if preview {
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
        let words = match window {
            Some(_) => t!("Nothing was recorded of this measurement in this time"),
            None if waiting => t!("Reading the history…"),
            None => t!("No samples for this measurement"),
        };
        Text::new(words, 12., theme.muted)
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
    if let Some((from, _)) = window {
        for (index, (start, finish)) in gaps.into_iter().enumerate() {
            let left = inner.x + inner.w * ((start.saturating_sub(from)) as f64 / span) as f32;
            let right = inner.x + inner.w * ((finish.saturating_sub(from)) as f64 / span) as f32;
            let gap = Rect::new(left, inner.y, (right - left).max(1.), inner.h);
            let cache = &mut cx.ui.charts;
            cx.s.clip(inner, |s| {
                charts::hatch(s, cache, gap, identity((ids, "gap", index)), theme.muted);
            });
        }
    }
    // A recorded trace ends where its time ends: the dot of the newest sample belongs to the live line.
    let dot = match window {
        Some(_) => 0.,
        None if inner.h >= 80. => 2.3,
        None => 1.3,
    };
    for (id, color, bounds, history) in series {
        let cache = &mut cx.ui.charts;
        cx.s.clip(inner, |s| {
            charts::series(
                s,
                cache,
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
    let temperature = t!("{id}/temperature", id = device.id);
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
        let button = t!("Retry saving changes");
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
                let title = Text::new(&item.title, 26., cx.t.text).title().wrapped();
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
                    t!("Reading device telemetry…"),
                    t!("Charts will appear once the first measurements arrive."),
                )
            } else if !cx
                .app
                .search_query(&contextual_search::Scope::Performance)
                .trim()
                .is_empty()
            {
                (
                    t!("No matching devices"),
                    t!("Edit or clear the hardware search."),
                )
            } else {
                (
                    t!("No visible devices"),
                    t!("Open Performance actions to choose which devices to show."),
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
    tell_shown(cx, &groups);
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
    let all = t!("All metrics");
    let all_w = ui::button_width(cx.f, all, 13.);
    // She stands at the head of the right column, where the page is wide and tall enough to have one beside the title.
    let beside = !compact && inner.w >= 690. && inner.h >= 540.;
    let column = Rect::new(inner.x + inner.w - 265., inner.y, 265., inner.h);
    let whole = inner;
    let inner = if beside {
        super::hero::head(cx, column);
        Rect::new(inner.x, inner.y, inner.w - 265. - 18., inner.h)
    } else {
        inner
    };
    let title_room = if compact && focused.is_some() {
        inner.w - all_w - 8.
    } else {
        inner.w
    };
    let title_h = cx.f.line_height(title_size).max(30.);
    Text::new(tr(&device.name), title_size, theme.text)
        .title()
        .paint(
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
        Text::new(tr(&device.description), 13., theme.muted).paint(
            cx.s,
            cx.f,
            Rect::new(inner.x, y, inner.w, 18.),
        );
        y += 18. + 10.;
        if focused.is_some() {
            let label = t!("Show all device measurements");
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
    spans(cx, Rect::new(inner.x, y, inner.w, 26.));
    y += 26. + 8.;
    let two_columns = area.w >= 778.;
    let under = whole.y + super::hero::HEAD + 8.;
    if beside && !two_columns {
        y = y.max(under);
    }
    let body = Rect::new(whole.x, y, whole.w, (whole.y + whole.h - y).max(0.));
    let graph_count = groups.len();
    let device = device.clone();
    if two_columns {
        let readings_w = 265.;
        let graphs_rect = Rect::new(body.x, body.y, (body.w - readings_w - 18.).max(0.), body.h);
        let top = if beside { under.max(body.y) } else { body.y };
        let readings_rect = Rect::new(
            body.x + body.w - readings_w,
            top,
            readings_w,
            (body.y + body.h - top).max(0.),
        );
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
                    let text = Text::new(tr(&device.description), 12., cx.t.muted).wrapped();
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

/// Tell the workbench which measurements the page draws and which are watched for load, so that it asks the owner
/// for their past when more than the live minute is shown.
fn tell_shown(cx: &mut Cx, groups: &[Vec<String>]) {
    let shown: Vec<String> = groups
        .iter()
        .flatten()
        .take(heresia_core::history::MOST_TRACES)
        .cloned()
        .collect();
    if cx.app.past.shown != shown {
        cx.app.past.shown = shown;
        cx.ui.wake = true;
    }
    let model = &cx.app.performance_state.model;
    let watch: Vec<String> = ["cpu/utilization", "memory/used"]
        .into_iter()
        .filter(|id| model.metric(id).is_some())
        .map(str::to_owned)
        .chain(
            model
                .catalog()
                .metrics
                .values()
                .filter(|metric| metric.unit == Unit::Celsius && metric.maximum.is_some())
                .map(|metric| metric.id.clone())
                .take(16),
        )
        .collect();
    if cx.app.past.watch != watch {
        cx.app.past.watch = watch;
    }
}

/// The choice of how much time the plots show, and what is to be said about the record of that time.
fn spans(cx: &mut Cx, row: Rect) {
    let theme = cx.t;
    let chosen = cx.app.past.span;
    let mut x = row.x;
    for span in Span::ALL {
        let width = ui::button_width(cx.f, tr(span.label()), 12.);
        if x + width > row.x + row.w {
            break;
        }
        let id = command(cx, Do::Span(span), ("span", span));
        let rect = Rect::new(x, row.y, width, row.h);
        ui::sized_button(
            cx,
            id,
            rect,
            tr(span.label()),
            span == chosen,
            true,
            12.,
            theme.background,
        );
        ui::tip(cx, id, rect, span.name(), ui::TipSide::Below);
        x += width + 4.;
    }
    if chosen.live() {
        return;
    }
    let words = match cx.app.past.answer() {
        None => t!("Reading the history…"),
        Some(answer) if answer.damaged => {
            t!("A part of this time could not be read from the disk.")
        }
        Some(answer) if answer.traces.is_empty() => t!("Nothing was recorded in this time."),
        Some(_) => t!("Press a moment for its processes, drag for an interval."),
    };
    Text::new(words, 11., theme.muted).end().paint(
        cx.s,
        cx.f,
        Rect::new(x + 8., row.y, (row.x + row.w - x - 8.).max(0.), row.h),
    );
}

/// How long `millis` is, in the two largest units that say it.
fn duration_text(millis: u64) -> String {
    let seconds = millis / 1000;
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => t!("{value} min", value = seconds / 60),
        3600..86_400 => t!(
            "{value} h {value2} min",
            value = seconds / 3600,
            value2 = seconds / 60 % 60
        ),
        _ => format!("{} d {} h", seconds / 86_400, seconds / 3600 % 24),
    }
}

/// The times a watched measurement stayed near its limit in the recorded time shown, the newest first. Pressing
/// one lists the processes of that time.
fn load_events(cx: &mut Cx, flow: &mut Flow) {
    let theme = cx.t;
    let bytes = cx.app.config.performance.byte_unit;
    let Some(answer) = cx.app.past.answer() else {
        return;
    };
    let rows: Vec<(Moment, String, String)> = answer
        .events
        .iter()
        .rev()
        .take(40)
        .map(|event| {
            let unit = cx
                .app
                .performance_state
                .model
                .metric(&event.metric)
                .map(|metric| metric.unit);
            let length = event.to_millis.saturating_sub(event.from_millis);
            (
                Moment {
                    from_millis: event.from_millis,
                    to_millis: event.to_millis,
                },
                format!("{} · {}", event.device, event.name),
                format!(
                    "{} · {}{}",
                    clock_text(event.from_millis, length < 3_600_000),
                    duration_text(length),
                    unit.map(|unit| t!(
                        " · up to {value}",
                        value = unit.format(Some(f64::from(event.peak)), bytes)
                    ))
                    .unwrap_or_default()
                ),
            )
        })
        .collect();
    flow.gap(16.);
    let title = flow.take(24.);
    Text::new(t!("Load in this time"), 17., theme.text)
        .title()
        .paint(cx.s, cx.f, title);
    flow.gap(2.);
    if rows.is_empty() {
        let note = flow.take(20.);
        Text::new(
            t!("Nothing watched stayed at nine tenths of its limit for half a minute."),
            12.,
            theme.muted,
        )
        .paint(cx.s, cx.f, note);
        return;
    }
    for (index, (moment, what, when)) in rows.into_iter().enumerate() {
        let row = flow.take(30.);
        let id = command(cx, Do::Moment(moment), ("load", index));
        let hovered = cx.s.feedback.hovered == Some(id);
        if hovered || cx.s.feedback.focused == Some(id) {
            cx.s.quad(row, 6., ink(theme.hover));
        }
        let name = t!(
            "{what}, {when}: list the processes of this time",
            what = what,
            when = when
        );
        cx.s.describe(
            xen::Description::new(xen::Role::Button, row)
                .target(id)
                .name(&name),
            |s| {
                s.control(row, id);
                s.cursor(row, xen::Cursor::Pointer);
            },
        );
        let when_text = Text::new(&when, 12., theme.muted).mono();
        let when_w = (when_text.width(cx.f) + 2.).min(row.w * 0.6);
        Text::new(&what, 13., theme.text).paint(
            cx.s,
            cx.f,
            Rect::new(row.x + 8., row.y, (row.w - when_w - 24.).max(0.), row.h),
        );
        when_text.end().paint(
            cx.s,
            cx.f,
            Rect::new(row.x + row.w - when_w - 8., row.y, when_w, row.h),
        );
        cx.s.quad(
            Rect::new(row.x, row.y + row.h - 1., row.w, 1.),
            0.,
            ink(theme.muted_at(35, theme.background)),
        );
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
        let axes = plot_axes(
            &cx.app.performance_state.model,
            cx.app.past.answer(),
            ids,
            accent,
            cx.t.dark,
        );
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
                (true, true) => t!("Unpin"),
                (true, false) => t!("Pin"),
                (false, true) => t!("Remove quick graph"),
                (false, false) => t!("Add quick graph"),
            };
            let button_w = ui::button_width(cx.f, title, 13.);
            let row = Rect::new(inner.x, y, inner.w, reading_h);
            let swatch = Rect::new(row.x, row.y + (row.h - 7.) / 2., 7., 7.);
            cx.s.quad(
                swatch,
                2.,
                ink(chart_color(accent, cx.t.dark, metric.unit, index)),
            );
            let value = metric.unit.format(metric.value, bytes);
            let value_text = Text::new(&value, 12., theme.text).mono();
            let value_w = value_text.width(cx.f) + 2.;
            let gap = if compact { 4. } else { 8. };
            let value_x = row.x + row.w - button_w - gap - value_w;
            Text::new(tr(&metric.name), 14., theme.text).paint(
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
        let recorded = cx
            .app
            .past
            .answer()
            .map(|answer| (answer.from_millis, answer.to_millis));
        if let Some((from_millis, to_millis)) = recorded
            && let Ok(place) = u8::try_from(group)
        {
            let target = performance(Act::Plot(place));
            let inside = plot.inset(1., 1.);
            cx.ui.performance.plots.push(PastPlot {
                place,
                rect: inside,
                from_millis,
                to_millis,
            });
            if let Some((_, from, to)) = cx
                .ui
                .performance
                .choosing
                .filter(|(chosen, ..)| *chosen == place)
            {
                let left = from.min(to).clamp(inside.x, inside.x + inside.w);
                let right = from.max(to).clamp(inside.x, inside.x + inside.w);
                cx.s.opacity(0.22, |s| {
                    s.quad(
                        Rect::new(left, inside.y, (right - left).max(1.), inside.h),
                        0.,
                        ink(accent),
                    );
                });
            }
            let phone = cx.ui.phone.on;
            cx.s.describe(
                xen::Description::new(xen::Role::Button, plot)
                    .target(target)
                    .name(t!("Recorded history: press a moment to list its processes")),
                |s| {
                    // A finger that goes up or down over a graph scrolls the page.
                    let offer = if phone {
                        DragOffer::Axis(xen::ScrollAxis::Horizontal)
                    } else {
                        DragOffer::Any
                    };
                    s.control_with_drag(plot, target, offer);
                    s.cursor(plot, xen::Cursor::Crosshair);
                },
            );
        }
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
        let (oldest, newest) = match recorded {
            Some((from, to)) => {
                let seconds = to.saturating_sub(from) <= 3_600_000;
                (clock_text(from, seconds), clock_text(to, seconds))
            }
            None if !cx.app.past.span.live() => (String::new(), String::new()),
            None => (
                t!("60 seconds ago").to_owned(),
                t!("Latest sample").to_owned(),
            ),
        };
        Text::new(&oldest, 11., theme.muted).paint(
            cx.s,
            cx.f,
            Rect::new(inner.x, y, inner.w / 2., 16.),
        );
        Text::new(&newest, 11., theme.muted).end().paint(
            cx.s,
            cx.f,
            Rect::new(inner.x + inner.w / 2., y, inner.w / 2., 16.),
        );
    }
    load_events(cx, flow);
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
    Text::new(t!("Live measurements"), 17., theme.text)
        .title()
        .paint(cx.s, cx.f, title);
    flow.gap(2.);
    let rows = |metrics: &[Metric]| -> Vec<(String, String)> {
        metrics
            .iter()
            .map(|metric| {
                (
                    tr(&metric.name).to_owned(),
                    crate::app::performance::metric_text(metric, bytes),
                )
            })
            .collect()
    };
    readings(cx, flow, &rows(&regular));
    if !extra.is_empty() {
        flow.gap(2.);
        let open = cx.ui.performance.additional.contains(&device.id);
        let label = t!(
            "{value} Additional measurements ({extra})",
            value = if open { "▾" } else { "▸" },
            extra = extra.len()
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
        Text::new(t!("Device information"), 17., theme.text)
            .title()
            .paint(cx.s, cx.f, title);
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
        let name_text = Text::new(tr(name), 12., theme.muted).wrapped();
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
        Act::Plot(place) => plot_event(window, place, event),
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
                Do::Span(span) => window.dispatch(|app, ui| app.set_span(ui, span)),
                Do::Moment(moment) => window.dispatch(|app, ui| app.show_moment(ui, moment)),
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

/// A press on a plot of recorded history lists the processes of the moment under it; a drag across it, those of
/// the interval it covers.
fn plot_event(window: &mut Window, place: u8, event: Event) -> bool {
    /// A drag shorter than this is a press.
    const SLOP: f32 = 4.;
    let Some(plot) = window
        .ui
        .performance
        .plots
        .iter()
        .find(|plot| plot.place == place)
        .copied()
    else {
        return false;
    };
    match event {
        Event::Drag(drag) => {
            let x = drag.point.0 / window.scale();
            match drag.phase {
                DragPhase::Start => {
                    window.ui.performance.choosing = Some((place, x, x));
                    true
                }
                DragPhase::Move => {
                    if let Some((_, _, to)) = &mut window.ui.performance.choosing {
                        *to = x;
                    }
                    true
                }
                DragPhase::End => {
                    let Some((_, from, _)) = window.ui.performance.choosing.take() else {
                        return false;
                    };
                    let moment = if (x - from).abs() < SLOP {
                        Moment::at(plot.moment(from))
                    } else {
                        Moment {
                            from_millis: plot.moment(from.min(x)),
                            to_millis: plot.moment(from.max(x)),
                        }
                    };
                    window.dispatch(|app, ui| app.show_moment(ui, moment));
                    true
                }
                DragPhase::Cancel => window.ui.performance.choosing.take().is_some(),
            }
        }
        // From the keyboard there is no place on the plot: the newest recorded moment is the one listed.
        Event::Press => {
            let moment = Moment::at(plot.to_millis);
            window.dispatch(|app, ui| app.show_moment(ui, moment));
            true
        }
        _ => false,
    }
}

pub(super) fn key(window: &mut Window, key: &xen::Keystroke) -> bool {
    devices::key(window, key) || quick_graphs::key(window, key)
}
