//! Toolkit-independent performance catalog, histories and layout commands.
//! Raw values, units and stable metric IDs are shared by every consumer.
use crate::{SensorKind, Snapshot};
use languages::title;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Percent,
    Bytes,
    BytesPerSecond,
    Celsius,
    Rpm,
    Megahertz,
    Watts,
    Count,
    Seconds,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ByteUnit {
    #[default]
    Auto,
    #[serde(rename = "mib")]
    MiB,
    #[serde(rename = "gib")]
    GiB,
}

impl Unit {
    pub fn format(self, value: Option<f64>, bytes: ByteUnit) -> String {
        let Some(value) = value.filter(|value| value.is_finite()) else {
            return title!("Unavailable").into();
        };
        match self {
            Self::Percent => format!("{value:.1}%"),
            Self::Celsius => format!("{value:.1} °C"),
            Self::Rpm => format!("{value:.0} RPM"),
            Self::Megahertz => format!("{:.2} GHz", value / 1000.0),
            Self::Watts => format!("{value:.1} W"),
            Self::Count => format!("{value:.0}"),
            Self::Seconds => {
                let seconds = value.max(0.0) as u64;
                format!(
                    "{}:{:02}:{:02}:{:02}",
                    seconds / 86400,
                    seconds / 3600 % 24,
                    seconds / 60 % 60,
                    seconds % 60
                )
            }
            Self::Bytes | Self::BytesPerSecond => {
                let (amount, unit) = match bytes {
                    ByteUnit::MiB => (value / 1_048_576.0, "MiB"),
                    ByteUnit::GiB => (value / 1_073_741_824.0, "GiB"),
                    ByteUnit::Auto if value >= 1_099_511_627_776.0 => {
                        (value / 1_099_511_627_776.0, "TiB")
                    }
                    ByteUnit::Auto if value >= 1_073_741_824.0 => (value / 1_073_741_824.0, "GiB"),
                    ByteUnit::Auto if value >= 1_048_576.0 => (value / 1_048_576.0, "MiB"),
                    ByteUnit::Auto if value >= 1024.0 => (value / 1024.0, "KiB"),
                    _ => (value, "B"),
                };
                format!(
                    "{amount:.1} {unit}{}",
                    if self == Self::BytesPerSecond {
                        "/s"
                    } else {
                        ""
                    }
                )
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Cpu,
    Memory,
    Drive,
    Network,
    Gpu,
    Sensors,
    ProcessIo,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Metric {
    pub id: String,
    pub device_id: String,
    pub name: String,
    pub unit: Unit,
    pub value: Option<f64>,
    pub maximum: Option<f64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: DeviceKind,
    pub metrics: Vec<String>,
    /// Each group is one plot. Different units require independently labeled axes.
    pub plots: Vec<Vec<String>>,
    pub facts: Vec<(String, String)>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Sample {
    pub time_millis: u64,
    pub value: Option<f64>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Catalog {
    pub sequence: u64,
    pub time_millis: u64,
    pub devices: Vec<Device>,
    pub metrics: BTreeMap<String, Metric>,
}

/// Pinned measurements in the two zones, a top and a bottom one, of the panel of graphs in the application's window.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PanelGraphs {
    pub top: Vec<String>,
    pub bottom: Vec<String>,
}

impl PanelGraphs {
    pub fn is_empty(&self) -> bool {
        self.top.is_empty() && self.bottom.is_empty()
    }

    pub fn len(&self) -> usize {
        self.top.len() + self.bottom.len()
    }

    /// Every detached measurement, the top zone first.
    pub fn iter(&self) -> impl Iterator<Item = &String> {
        self.top.iter().chain(&self.bottom)
    }

    pub fn contains(&self, metric: &str) -> bool {
        self.iter().any(|id| id == metric)
    }

    fn remove(&mut self, metric: &str) {
        self.top.retain(|id| id != metric);
        self.bottom.retain(|id| id != metric);
    }
}

/// The most widgets there can be: each is attached to the application's window or a window of its own over the other
/// windows, which the application's settings say; here it is the stack of measurements.
pub const MOST_WIDGETS: usize = 8;

/// The device whose measurements are sums over every process.
const PROCESS_IO: &str = "process-io";

/// Whether the measurement `id` is a sum over every process. Reading that costs a file for each of them, so it is
/// measured only while a [`crate::Demand`] asks for all of them: whatever shows it has to.
pub fn sums_processes(id: &str) -> bool {
    id.split_once('/')
        .is_some_and(|(device, _)| device == PROCESS_IO)
}
/// The most graphs one widget holds.
pub const MOST_IN_WIDGET: usize = 16;

/// A graph widget: the measurements stacked in it, one card each. A widget with one measurement is the common case;
/// attached to another, its measurements join that one's stack. Where it is (attached to a side of the application's
/// window, or a window of its own over the other windows) is not here: this is what it holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Widget {
    /// What names it while it lives, so that the window it is in can be told which it is. Never zero.
    pub id: u32,
    pub graphs: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub version: u32,
    pub revision: u64,
    pub activation: u64,
    pub order: Vec<String>,
    pub hidden: BTreeSet<String>,
    pub quick_graphs: Vec<String>,
    /// The panel of graphs in the application's window: a top and a bottom zone, over the page in every view.
    /// A pinned measurement is in the quick graphs, the panel or the widget, never in two.
    #[serde(skip_serializing_if = "PanelGraphs::is_empty")]
    pub panel: PanelGraphs,
    /// The widgets, each with the measurements stacked in it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<Widget>,
    pub byte_unit: ByteUnit,
    pub selected: Option<String>,
    pub focus_metric: Option<String>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 1,
            revision: 0,
            activation: 0,
            order: Vec::new(),
            hidden: BTreeSet::new(),
            quick_graphs: Vec::new(),
            panel: PanelGraphs::default(),
            widgets: Vec::new(),
            byte_unit: ByteUnit::Auto,
            selected: None,
            focus_metric: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    SetVisible {
        device: String,
        visible: bool,
    },
    MoveDevice {
        device: String,
        before: Option<String>,
    },
    /// Reorder the supplied view without moving any device outside that view.
    ReorderDeviceSlots {
        order: Vec<String>,
    },
    SetQuickGraph {
        metric: String,
        enabled: bool,
    },
    SetQuickGraphs {
        metrics: Vec<String>,
    },
    /// Put these measurements in the two zones of the panel in the window, in this order. One that was in the
    /// quick graphs or the widget leaves it; one that is in neither zone is no longer in the panel.
    SetPanelGraphs {
        top: Vec<String>,
        bottom: Vec<String>,
    },
    /// Take this pinned measurement, from wherever it is, into a widget of its own.
    DetachWidget {
        metric: String,
    },
    /// Attach the widget `widget` to the widget `to`: its measurements join the end of that one's stack, and it
    /// is no more.
    AttachWidget {
        widget: u32,
        to: u32,
    },
    /// Take this pinned measurement, from wherever it is, to the end of the stack of the widget `to`.
    JoinWidget {
        metric: String,
        to: u32,
    },
    /// Put the measurements of a widget in this order: the same ones, one after the other.
    ArrangeWidget {
        widget: u32,
        graphs: Vec<String>,
    },
    SetByteUnit {
        unit: ByteUnit,
    },
    SelectDevice {
        device: String,
    },
    SelectMetric {
        metric: String,
    },
    ResetLayout,
    ShowAllDevices,
}

impl Preferences {
    /// Whether the measurement is pinned anywhere: in either zone of the graph bars or detached.
    pub fn is_pinned(&self, metric: &str) -> bool {
        self.quick_graphs.iter().any(|id| id == metric)
            || self.panel.contains(metric)
            || self
                .widgets
                .iter()
                .any(|widget| widget.graphs.iter().any(|id| id == metric))
    }

    /// Take the measurement out of the widget that holds it; a widget left with nothing is no more.
    fn unwidget(&mut self, metric: &str) {
        for widget in &mut self.widgets {
            widget.graphs.retain(|id| id != metric);
        }
        self.widgets.retain(|widget| !widget.graphs.is_empty());
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(title!("Unsupported Performance preferences version").into());
        }
        if self.order.len() > 512
            || self.hidden.len() > 512
            || self.quick_graphs.len() > 32
            || self.panel.len() > 32
            || self.widgets.len() > MOST_WIDGETS
            || self.widgets.iter().any(|widget| {
                widget.graphs.is_empty() || widget.graphs.len() > MOST_IN_WIDGET || widget.id == 0
            })
        {
            return Err(title!("Performance preference limit exceeded").into());
        }
        let valid =
            |id: &str| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control);
        if self
            .order
            .iter()
            .chain(&self.hidden)
            .chain(&self.quick_graphs)
            .chain(self.panel.iter())
            .chain(self.widgets.iter().flat_map(|widget| &widget.graphs))
            .chain(self.selected.iter())
            .chain(self.focus_metric.iter())
            .any(|id| !valid(id))
        {
            return Err(title!("Invalid performance identifier").into());
        }
        // A pinned measurement has one place: once in the bar, or once in a zone of the panel or of the widget.
        let widgeted: usize = self.widgets.iter().map(|widget| widget.graphs.len()).sum();
        let pinned = self.quick_graphs.len() + self.panel.len() + widgeted;
        if self.order.iter().collect::<BTreeSet<_>>().len() != self.order.len()
            || self
                .quick_graphs
                .iter()
                .chain(self.panel.iter())
                .chain(self.widgets.iter().flat_map(|widget| &widget.graphs))
                .collect::<BTreeSet<_>>()
                .len()
                != pinned
        {
            return Err(title!("Duplicate performance identifiers").into());
        }
        if self
            .widgets
            .iter()
            .map(|widget| widget.id)
            .collect::<BTreeSet<_>>()
            .len()
            != self.widgets.len()
        {
            return Err(title!("Duplicate widget identifiers").into());
        }
        Ok(())
    }
    /// Transactional: a rejected command does not partially change preferences.
    pub fn apply(&mut self, catalog: &Catalog, command: &Command) -> Result<bool, String> {
        self.validate()?;
        let mut next = self.clone();
        let known_device = |id: &str| {
            catalog.devices.iter().any(|device| device.id == id)
                || self.order.iter().any(|device| device == id)
                || self.hidden.contains(id)
        };
        let require_device = |id: &str| {
            if known_device(id) {
                Ok(())
            } else {
                Err(title!("Unknown performance device").to_owned())
            }
        };
        match command {
            Command::SetVisible { device, visible } => {
                require_device(device)?;
                if *visible {
                    next.hidden.remove(device);
                } else {
                    next.hidden.insert(device.clone());
                    if next.selected.as_deref() == Some(device) {
                        next.selected = next
                            .ordered_devices(catalog, false)
                            .first()
                            .map(|item| item.id.clone());
                        next.focus_metric = None;
                    }
                }
            }
            Command::MoveDevice { device, before } => {
                require_device(device)?;
                if let Some(target) = before {
                    require_device(target)?;
                    if target == device {
                        return Ok(false);
                    }
                }
                for item in &catalog.devices {
                    if !next.order.contains(&item.id) {
                        next.order.push(item.id.clone());
                    }
                }
                for item in &self.hidden {
                    if !next.order.contains(item) {
                        next.order.push(item.clone());
                    }
                }
                let active: BTreeSet<_> = catalog
                    .devices
                    .iter()
                    .map(|item| item.id.as_str())
                    .collect();
                let connected = active.contains(device.as_str())
                    && before
                        .as_ref()
                        .is_none_or(|target| active.contains(target.as_str()));
                let mut order: Vec<_> = next
                    .order
                    .iter()
                    .filter(|id| !connected || active.contains(id.as_str()))
                    .cloned()
                    .collect();
                order.retain(|item| item != device);
                let index = before
                    .as_ref()
                    .and_then(|target| order.iter().position(|item| item == target))
                    .unwrap_or(order.len());
                order.insert(index, device.clone());
                if connected {
                    let mut projected = order.into_iter();
                    for item in next
                        .order
                        .iter_mut()
                        .filter(|item| active.contains(item.as_str()))
                    {
                        *item = projected.next().expect("same connected device set");
                    }
                } else {
                    next.order = order;
                }
            }
            Command::ReorderDeviceSlots { order } => {
                let projected: BTreeSet<_> = order.iter().collect();
                if order.len() > 512 || projected.len() != order.len() {
                    return Err(title!("Duplicate or excessive devices in reorder").into());
                }
                if order.iter().any(|id| !known_device(id)) {
                    return Err(title!("Unknown performance device").into());
                }
                for item in &catalog.devices {
                    if !next.order.contains(&item.id) {
                        next.order.push(item.id.clone());
                    }
                }
                for item in &self.hidden {
                    if !next.order.contains(item) {
                        next.order.push(item.clone());
                    }
                }
                if next
                    .order
                    .iter()
                    .filter(|id| projected.contains(id))
                    .eq(order)
                {
                    return Ok(false);
                }
                let mut replacement = order.iter();
                for id in next.order.iter_mut().filter(|id| projected.contains(*id)) {
                    id.clone_from(replacement.next().expect("same projected device set"));
                }
                if next.selected.is_none() {
                    next.selected = self
                        .ordered_devices(catalog, false)
                        .first()
                        .map(|device| device.id.clone());
                }
            }
            Command::SetQuickGraph { metric, enabled } => {
                if !catalog.metrics.contains_key(metric) && !self.is_pinned(metric) {
                    return Err(title!("Unknown performance metric").into());
                }
                if *enabled {
                    // Pinned to the bar: one in the panel or the widget comes back to it.
                    next.panel.remove(metric);
                    next.unwidget(metric);
                    if !next.quick_graphs.contains(metric) {
                        next.quick_graphs.push(metric.clone());
                    }
                } else {
                    next.quick_graphs.retain(|item| item != metric);
                    next.panel.remove(metric);
                    next.unwidget(metric);
                }
            }
            Command::SetQuickGraphs { metrics } => {
                // As with a single pin, a metric that is pinned but not measured now stays allowed.
                let known = |id: &String| catalog.metrics.contains_key(id) || self.is_pinned(id);
                if !metrics.iter().all(known) {
                    return Err(title!("Unknown performance metric").into());
                }
                next.quick_graphs = metrics.clone();
                for metric in metrics {
                    next.panel.remove(metric);
                    next.unwidget(metric);
                }
            }
            Command::SetPanelGraphs { top, bottom } => {
                let known = |id: &String| catalog.metrics.contains_key(id) || self.is_pinned(id);
                if !top.iter().chain(bottom).all(known) {
                    return Err(title!("Unknown performance metric").into());
                }
                let placed = |id: &String| top.contains(id) || bottom.contains(id);
                next.quick_graphs.retain(|id| !placed(id));
                for id in top.iter().chain(bottom) {
                    next.unwidget(id);
                }
                next.panel = PanelGraphs {
                    top: top.clone(),
                    bottom: bottom.clone(),
                };
            }
            Command::DetachWidget { metric } => {
                if !self.is_pinned(metric) {
                    return Err(title!("Unknown performance metric").into());
                }
                if self
                    .widgets
                    .iter()
                    .any(|widget| widget.graphs == [metric.clone()])
                {
                    return Ok(false);
                }
                next.quick_graphs.retain(|id| id != metric);
                next.panel.remove(metric);
                next.unwidget(metric);
                if next.widgets.len() >= MOST_WIDGETS {
                    return Err(title!("There are too many widgets: attach one to another").into());
                }
                let id = next
                    .widgets
                    .iter()
                    .map(|widget| widget.id)
                    .max()
                    .unwrap_or(0)
                    + 1;
                next.widgets.push(Widget {
                    id,
                    graphs: vec![metric.clone()],
                });
            }
            Command::JoinWidget { metric, to } => {
                if !self.is_pinned(metric) {
                    return Err(title!("Unknown performance metric").into());
                }
                let target = self
                    .widgets
                    .iter()
                    .find(|candidate| candidate.id == *to)
                    .ok_or(title!("Unknown widget"))?;
                if target.graphs.contains(metric) {
                    return Ok(false);
                }
                if target.graphs.len() >= MOST_IN_WIDGET {
                    return Err(title!("That widget holds as many graphs as it can").into());
                }
                next.quick_graphs.retain(|id| id != metric);
                next.panel.remove(metric);
                next.unwidget(metric);
                next.widgets
                    .iter_mut()
                    .find(|candidate| candidate.id == *to)
                    .ok_or(title!("Unknown widget"))?
                    .graphs
                    .push(metric.clone());
            }
            Command::AttachWidget { widget, to } => {
                let from = self
                    .widgets
                    .iter()
                    .find(|candidate| candidate.id == *widget)
                    .ok_or(title!("Unknown widget"))?;
                if widget == to || !self.widgets.iter().any(|candidate| candidate.id == *to) {
                    return Err(title!("Unknown widget").into());
                }
                let graphs = from.graphs.clone();
                next.widgets.retain(|candidate| candidate.id != *widget);
                let target = next
                    .widgets
                    .iter_mut()
                    .find(|candidate| candidate.id == *to)
                    .ok_or(title!("Unknown widget"))?;
                if target.graphs.len() + graphs.len() > MOST_IN_WIDGET {
                    return Err(title!("That widget holds as many graphs as it can").into());
                }
                target.graphs.extend(graphs);
            }
            Command::ArrangeWidget { widget, graphs } => {
                let current = self
                    .widgets
                    .iter()
                    .find(|candidate| candidate.id == *widget)
                    .ok_or(title!("Unknown widget"))?;
                let mut same = current.graphs.clone();
                let mut given = graphs.clone();
                same.sort();
                given.sort();
                if same != given {
                    return Err(title!("A widget is arranged with the graphs it holds").into());
                }
                if current.graphs == *graphs {
                    return Ok(false);
                }
                if let Some(target) = next
                    .widgets
                    .iter_mut()
                    .find(|candidate| candidate.id == *widget)
                {
                    target.graphs.clone_from(graphs);
                }
            }
            Command::SetByteUnit { unit } => next.byte_unit = *unit,
            Command::SelectDevice { device } => {
                require_device(device)?;
                next.selected = Some(device.clone());
                next.focus_metric = None;
                next.activation = next
                    .activation
                    .checked_add(1)
                    .ok_or(title!("Performance activation exhausted"))?;
            }
            Command::SelectMetric { metric } => {
                let metric = catalog
                    .metrics
                    .get(metric)
                    .ok_or(title!("Unknown performance metric"))?;
                next.selected = Some(metric.device_id.clone());
                next.focus_metric = Some(metric.id.clone());
                next.activation = next
                    .activation
                    .checked_add(1)
                    .ok_or(title!("Performance activation exhausted"))?;
            }
            Command::ResetLayout => {
                next.order.clear();
                next.hidden.clear();
                next.selected = None;
                next.focus_metric = None;
            }
            Command::ShowAllDevices => next.hidden.clear(),
        }
        if matches!(
            command,
            Command::MoveDevice { .. } | Command::SetVisible { .. }
        ) && next.selected.is_none()
            && (next.order != self.order || next.hidden != self.hidden)
        {
            next.selected = next
                .ordered_devices(catalog, false)
                .first()
                .map(|device| device.id.clone());
        }
        next.validate()?;
        let changed = next != *self;
        *self = next;
        Ok(changed)
    }
    /// Edit mode keeps hidden devices in their saved slots; only the normal list filters them out.
    pub fn ordered_devices<'a>(&self, catalog: &'a Catalog, editing: bool) -> Vec<&'a Device> {
        let mut devices: Vec<_> = catalog
            .devices
            .iter()
            .filter(|device| editing || !self.hidden.contains(&device.id))
            .collect();
        devices.sort_by_key(|device| {
            self.order
                .iter()
                .position(|id| id == &device.id)
                .unwrap_or(usize::MAX)
        });
        devices
    }
}

#[derive(Default)]
pub struct Performance {
    catalog: Arc<Catalog>,
    histories: BTreeMap<String, VecDeque<Sample>>,
}
impl Performance {
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }
    pub fn metric(&self, id: &str) -> Option<&Metric> {
        self.catalog.metrics.get(id)
    }
    pub fn history(&self, id: &str) -> Option<&VecDeque<Sample>> {
        self.histories.get(id)
    }
    pub fn update(&mut self, snapshot: &Snapshot) {
        if self.catalog.sequence == snapshot.sequence {
            return;
        }
        self.accept_catalog(Arc::new(build_catalog(snapshot)));
    }

    /// Update a bounded presentation history from measurements already resolved by the owner.
    pub fn accept_catalog(&mut self, catalog: Arc<Catalog>) {
        if self.catalog.sequence == catalog.sequence {
            return;
        }
        if catalog.time_millis < self.catalog.time_millis {
            self.histories.clear();
        }
        self.histories
            .retain(|id, _| catalog.metrics.contains_key(id));
        for metric in catalog.metrics.values() {
            let history = self.histories.entry(metric.id.clone()).or_default();
            history.push_back(Sample {
                time_millis: catalog.time_millis,
                value: metric.value,
            });
            while history.front().is_some_and(|sample| {
                catalog.time_millis.saturating_sub(sample.time_millis) > 60_000
            }) || history.len() > 256
            {
                history.pop_front();
            }
        }
        self.catalog = catalog;
    }
}

fn add(
    catalog: &mut Catalog,
    device: &mut Device,
    key: &str,
    name: &str,
    unit: Unit,
    value: Option<f64>,
    maximum: Option<f64>,
) -> String {
    let id = format!("{}/{key}", device.id);
    device.metrics.push(id.clone());
    catalog.metrics.insert(
        id.clone(),
        Metric {
            id: id.clone(),
            device_id: device.id.clone(),
            name: name.into(),
            unit,
            value: value.filter(|value| value.is_finite()),
            maximum: maximum.filter(|value| value.is_finite() && *value > 0.0),
        },
    );
    id
}
fn device(id: String, name: String, description: String, kind: DeviceKind) -> Device {
    Device {
        id,
        name,
        description,
        kind,
        metrics: Vec::new(),
        plots: Vec::new(),
        facts: Vec::new(),
    }
}

pub fn build_catalog(snapshot: &Snapshot) -> Catalog {
    let process_interval = snapshot.process_interval_millis();
    let mut catalog = Catalog {
        sequence: snapshot.sequence,
        time_millis: snapshot.unix_millis,
        ..Default::default()
    };
    let h = &snapshot.hardware;
    let mut cpu = device(
        "cpu".into(),
        "CPU".into(),
        h.cpu_name.clone(),
        DeviceKind::Cpu,
    );
    let usage = add(
        &mut catalog,
        &mut cpu,
        "utilization",
        title!("Utilization"),
        Unit::Percent,
        snapshot.cpu_ready.then_some(snapshot.cpu_percent as f64),
        Some(100.0),
    );
    let temperature = add(
        &mut catalog,
        &mut cpu,
        "temperature",
        title!("Package temperature"),
        Unit::Celsius,
        h.cpu_temperature_c,
        h.cpu_temperature_limit_c,
    );
    cpu.plots.push(if h.cpu_temperature_c.is_some() {
        vec![usage, temperature]
    } else {
        vec![usage]
    });
    add(
        &mut catalog,
        &mut cpu,
        "clock",
        title!("Speed"),
        Unit::Megahertz,
        h.cpu_frequency_mhz.map(|v| v as f64),
        None,
    );
    add(
        &mut catalog,
        &mut cpu,
        "power",
        title!("Power draw"),
        Unit::Watts,
        h.cpu_power_watts,
        None,
    );
    add(
        &mut catalog,
        &mut cpu,
        "processes",
        title!("Processes"),
        Unit::Count,
        process_interval.map(|_| snapshot.processes.len() as f64),
        None,
    );
    add(
        &mut catalog,
        &mut cpu,
        "threads",
        title!("Threads"),
        Unit::Count,
        h.thread_count.map(|v| v as f64),
        None,
    );
    add(
        &mut catalog,
        &mut cpu,
        "handles",
        title!("File handles"),
        Unit::Count,
        h.open_files.map(|v| v as f64),
        None,
    );
    add(
        &mut catalog,
        &mut cpu,
        "uptime",
        title!("Up time"),
        Unit::Seconds,
        h.uptime_seconds.map(|v| v as f64),
        None,
    );
    cpu.facts = h.cpu_properties.clone();
    cpu.facts.insert(
        0,
        (
            title!("Logical processors").into(),
            snapshot.per_cpu.len().to_string(),
        ),
    );
    for (index, value) in snapshot.per_cpu.iter().enumerate() {
        add(
            &mut catalog,
            &mut cpu,
            &format!("core/{index}/utilization"),
            &format!("Core {index} utilization"),
            Unit::Percent,
            snapshot.cpu_ready.then_some(*value as f64),
            Some(100.0),
        );
    }
    catalog.devices.push(cpu);
    let mut memory = device(
        "memory".into(),
        title!("Memory").into(),
        title!("Physical memory and swap").into(),
        DeviceKind::Memory,
    );
    let used = add(
        &mut catalog,
        &mut memory,
        "used",
        title!("Memory used"),
        Unit::Bytes,
        Some(snapshot.memory_used as f64),
        Some(snapshot.memory_total as f64),
    );
    add(
        &mut catalog,
        &mut memory,
        "available",
        title!("Available"),
        Unit::Bytes,
        Some(snapshot.memory_total.saturating_sub(snapshot.memory_used) as f64),
        Some(snapshot.memory_total as f64),
    );
    add(
        &mut catalog,
        &mut memory,
        "total",
        title!("Capacity"),
        Unit::Bytes,
        Some(snapshot.memory_total as f64),
        None,
    );
    add(
        &mut catalog,
        &mut memory,
        "utilization",
        title!("Utilization"),
        Unit::Percent,
        if snapshot.memory_total == 0 {
            None
        } else {
            Some(snapshot.memory_used as f64 / snapshot.memory_total as f64 * 100.0)
        },
        Some(100.0),
    );
    let swap = add(
        &mut catalog,
        &mut memory,
        "swap",
        title!("Swap used"),
        Unit::Bytes,
        Some(snapshot.swap_used as f64),
        Some(snapshot.swap_total as f64),
    );
    memory.plots.push(vec![used]);
    if snapshot.swap_total > 0 {
        memory.plots.push(vec![swap]);
    }
    catalog.devices.push(memory);
    for (index, drive) in h.drives.iter().enumerate() {
        let name = if drive.id.starts_with("nvme") {
            format!("NVMe {index} ({})", drive.id)
        } else {
            format!("Disk {index} ({})", drive.id)
        };
        let mut disk = device(
            format!("drive/{}", drive.id),
            name,
            drive.name.clone(),
            DeviceKind::Drive,
        );
        let busy = add(
            &mut catalog,
            &mut disk,
            "activity",
            title!("Active time"),
            Unit::Percent,
            drive.busy_percent,
            Some(100.0),
        );
        let read = add(
            &mut catalog,
            &mut disk,
            "read",
            title!("Read speed"),
            Unit::BytesPerSecond,
            drive.read_bytes_per_second,
            None,
        );
        let write = add(
            &mut catalog,
            &mut disk,
            "write",
            title!("Write speed"),
            Unit::BytesPerSecond,
            drive.write_bytes_per_second,
            None,
        );
        add(
            &mut catalog,
            &mut disk,
            "capacity",
            title!("Capacity"),
            Unit::Bytes,
            Some(drive.capacity_bytes as f64),
            None,
        );
        disk.plots = vec![vec![busy], vec![read, write]];
        catalog.devices.push(disk);
    }
    if h.drives.is_empty() {
        for disk in &snapshot.disks {
            let mut volume = device(
                format!("volume/{}", disk.name),
                disk.name.clone(),
                title!("Volume capacity").into(),
                DeviceKind::Drive,
            );
            let used = add(
                &mut catalog,
                &mut volume,
                "used",
                title!("Used capacity"),
                Unit::Bytes,
                Some(disk.total_bytes.saturating_sub(disk.available_bytes) as f64),
                Some(disk.total_bytes as f64),
            );
            add(
                &mut catalog,
                &mut volume,
                "available",
                title!("Available"),
                Unit::Bytes,
                Some(disk.available_bytes as f64),
                Some(disk.total_bytes as f64),
            );
            volume.plots.push(vec![used]);
            catalog.devices.push(volume);
        }
    }
    let seconds =
        (snapshot.interval_millis > 0).then_some(snapshot.interval_millis as f64 / 1000.0);
    let mut network_total = device(
        "network-total".into(),
        title!("All interfaces").into(),
        title!("Sum of interface counters, including virtual interfaces").into(),
        DeviceKind::Network,
    );
    let total_receive = seconds.filter(|_| !snapshot.networks.is_empty()).map(|s| {
        snapshot
            .networks
            .iter()
            .map(|n| n.received_bytes as f64)
            .sum::<f64>()
            / s
    });
    let total_send = seconds.filter(|_| !snapshot.networks.is_empty()).map(|s| {
        snapshot
            .networks
            .iter()
            .map(|n| n.transmitted_bytes as f64)
            .sum::<f64>()
            / s
    });
    let receive = add(
        &mut catalog,
        &mut network_total,
        "receive",
        title!("Aggregate receive"),
        Unit::BytesPerSecond,
        total_receive,
        None,
    );
    let send = add(
        &mut catalog,
        &mut network_total,
        "send",
        title!("Aggregate send"),
        Unit::BytesPerSecond,
        total_send,
        None,
    );
    add(
        &mut catalog,
        &mut network_total,
        "total",
        title!("Aggregate traffic"),
        Unit::BytesPerSecond,
        total_receive.zip(total_send).map(|(r, s)| r + s),
        None,
    );
    network_total.plots.push(vec![receive, send]);
    catalog.devices.push(network_total);
    for network in &snapshot.networks {
        let mut nic = device(
            format!("network/{}", network.name),
            network.name.clone(),
            title!("Network interface").into(),
            DeviceKind::Network,
        );
        let receive = add(
            &mut catalog,
            &mut nic,
            "receive",
            title!("Receive"),
            Unit::BytesPerSecond,
            seconds.map(|s| network.received_bytes as f64 / s),
            None,
        );
        let send = add(
            &mut catalog,
            &mut nic,
            "send",
            title!("Send"),
            Unit::BytesPerSecond,
            seconds.map(|s| network.transmitted_bytes as f64 / s),
            None,
        );
        nic.plots.push(vec![receive, send]);
        catalog.devices.push(nic);
    }
    for gpu in &h.gpus {
        let mut graphics = device(
            format!("gpu/{}", gpu.id),
            "GPU".into(),
            gpu.name.clone(),
            DeviceKind::Gpu,
        );
        let utilization = add(
            &mut catalog,
            &mut graphics,
            "utilization",
            title!("Utilization"),
            Unit::Percent,
            gpu.utilization,
            Some(100.0),
        );
        let temperature_limit = h
            .sensors
            .iter()
            .find(|sensor| sensor.owners.contains(&graphics.id) && sensor.id.ends_with("/temp1"))
            .and_then(|sensor| sensor.maximum);
        let temperature = add(
            &mut catalog,
            &mut graphics,
            "temperature",
            title!("Temperature"),
            Unit::Celsius,
            gpu.temperature_c,
            temperature_limit,
        );
        let used = add(
            &mut catalog,
            &mut graphics,
            "memory",
            title!("Dedicated memory"),
            Unit::Bytes,
            gpu.vram_used.map(|v| v as f64),
            gpu.vram_total.map(|v| v as f64),
        );
        let shared = add(
            &mut catalog,
            &mut graphics,
            "shared_memory",
            title!("Shared memory"),
            Unit::Bytes,
            gpu.shared_used.map(|v| v as f64),
            gpu.shared_total.map(|v| v as f64),
        );
        add(
            &mut catalog,
            &mut graphics,
            "clock",
            title!("Clock speed"),
            Unit::Megahertz,
            gpu.core_clock_mhz,
            gpu.core_clock_max_mhz,
        );
        add(
            &mut catalog,
            &mut graphics,
            "memory_clock",
            title!("Memory clock"),
            Unit::Megahertz,
            gpu.memory_clock_mhz,
            gpu.memory_clock_max_mhz,
        );
        add(
            &mut catalog,
            &mut graphics,
            "power",
            title!("Power draw"),
            Unit::Watts,
            gpu.power_watts,
            gpu.power_limit_watts,
        );
        if gpu.fan_rpm.is_some() {
            add(
                &mut catalog,
                &mut graphics,
                "fan",
                title!("Fan speed"),
                Unit::Rpm,
                gpu.fan_rpm,
                None,
            );
        }
        graphics.plots = vec![
            if gpu.temperature_c.is_some() {
                vec![utilization, temperature]
            } else {
                vec![utilization]
            },
            vec![used, shared],
        ];
        if let Some(speed) = &gpu.link_speed {
            graphics.facts.push((
                title!("PCI Express link").into(),
                format!(
                    "{} · x{}",
                    speed.trim_end_matches(" PCIe"),
                    gpu.link_width.as_deref().unwrap_or("?")
                ),
            ));
        }
        catalog.devices.push(graphics);
    }
    for sensor in &h.sensors {
        let owners = if !sensor.owners.is_empty() {
            sensor.owners.clone()
        } else if matches!(sensor.device.as_str(), "coretemp" | "k10temp" | "zenpower") {
            vec!["cpu".into()]
        } else {
            Vec::new()
        };
        let targets: Vec<_> = owners
            .iter()
            .filter_map(|owner| {
                catalog
                    .devices
                    .iter()
                    .position(|device| &device.id == owner)
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let targets = if targets.is_empty() {
            let id = "system-sensors";
            let index = catalog
                .devices
                .iter()
                .position(|device| device.id == id)
                .unwrap_or_else(|| {
                    catalog.devices.push(device(
                        id.into(),
                        title!("System sensors").into(),
                        title!("Board sensors not assigned to another device").into(),
                        DeviceKind::Sensors,
                    ));
                    catalog.devices.len() - 1
                });
            vec![index]
        } else {
            targets
        };
        for index in targets {
            let mut owner = catalog.devices.remove(index);
            let unit = if sensor.kind == SensorKind::Temperature {
                Unit::Celsius
            } else {
                Unit::Rpm
            };
            let duplicate = if owner.kind == DeviceKind::Gpu && sensor.id.ends_with("/temp1") {
                Some("temperature")
            } else if owner.kind == DeviceKind::Gpu && sensor.id.ends_with("/fan1") {
                Some("fan")
            } else if owner.kind == DeviceKind::Cpu
                && sensor.name.contains("Package")
                && h.sensors
                    .iter()
                    .filter(|item| {
                        item.name.contains("Package")
                            && item.owners.iter().any(|owner| owner == "cpu")
                    })
                    .count()
                    == 1
            {
                Some("temperature")
            } else {
                None
            };
            if let Some(key) = duplicate
                && let Some(metric) = catalog.metrics.get_mut(&format!("{}/{key}", owner.id))
            {
                metric.maximum = sensor.maximum;
                catalog.devices.insert(index, owner);
                continue;
            }
            let metric = add(
                &mut catalog,
                &mut owner,
                &format!("sensor/{}", sensor.id),
                &sensor.name,
                unit,
                Some(sensor.value),
                sensor.maximum,
            );
            if owner.plots.is_empty() {
                owner.plots.push(vec![metric.clone()]);
            } else if unit == Unit::Celsius
                && matches!(owner.kind, DeviceKind::Drive | DeviceKind::Network)
            {
                let plot = &mut owner.plots[0];
                if let Some(position) = plot.iter().position(|id| {
                    catalog
                        .metrics
                        .get(id)
                        .is_some_and(|metric| metric.unit == Unit::Celsius)
                }) {
                    if sensor.name == "Composite" {
                        plot[position] = metric;
                    }
                } else {
                    plot.push(metric);
                }
            }
            catalog.devices.insert(index, owner);
        }
    }
    let process_seconds = process_interval
        .filter(|&ms| ms > 0)
        .map(|ms| ms as f64 / 1000.0);
    // A total over some processes is not the total: without every process measured, the
    // aggregate is not measured either.
    let io_seconds = process_seconds.filter(|_| snapshot.io_coverage == crate::Coverage::All);
    let mut io = device(
        PROCESS_IO.into(),
        title!("Process I/O").into(),
        title!("Sum of accessible process counters").into(),
        DeviceKind::ProcessIo,
    );
    let read = add(
        &mut catalog,
        &mut io,
        "read",
        title!("Observed process reads"),
        Unit::BytesPerSecond,
        io_seconds.map(|s| {
            snapshot
                .processes
                .iter()
                .filter_map(|p| p.read_bytes)
                .map(|bytes| bytes as f64)
                .sum::<f64>()
                / s
        }),
        None,
    );
    let write = add(
        &mut catalog,
        &mut io,
        "write",
        title!("Observed process writes"),
        Unit::BytesPerSecond,
        io_seconds.map(|s| {
            snapshot
                .processes
                .iter()
                .filter_map(|p| p.write_bytes)
                .map(|bytes| bytes as f64)
                .sum::<f64>()
                / s
        }),
        None,
    );
    add(
        &mut catalog,
        &mut io,
        "total",
        title!("Observed process I/O"),
        Unit::BytesPerSecond,
        io_seconds
            .filter(|_| !snapshot.processes.is_empty())
            .map(|s| {
                snapshot
                    .processes
                    .iter()
                    .filter_map(|p| Some(p.read_bytes? as f64 + p.write_bytes? as f64))
                    .sum::<f64>()
                    / s
            }),
        None,
    );
    io.plots.push(vec![read, write]);
    catalog.devices.push(io);
    catalog
}

#[cfg(test)]
mod tests {
    use super::*;
    fn catalog() -> Catalog {
        build_catalog(&Snapshot {
            sequence: 1,
            unix_millis: 1000,
            memory_total: 8 * 1024 * 1024 * 1024,
            memory_used: 2 * 1024 * 1024 * 1024,
            ..Default::default()
        })
    }
    #[test]
    fn commands_are_transactional_and_hidden_devices_keep_their_slots() {
        let c = catalog();
        let mut p = Preferences::default();
        p.apply(
            &c,
            &Command::MoveDevice {
                device: "memory".into(),
                before: Some("cpu".into()),
            },
        )
        .unwrap();
        assert_eq!(p.ordered_devices(&c, true)[0].id, "memory");
        p.apply(
            &c,
            &Command::SetVisible {
                device: "memory".into(),
                visible: false,
            },
        )
        .unwrap();
        assert_eq!(p.ordered_devices(&c, true)[0].id, "memory");
        assert_eq!(p.ordered_devices(&c, false)[0].id, "cpu");
        let before = p.clone();
        assert!(
            p.apply(
                &c,
                &Command::SetQuickGraphs {
                    metrics: vec!["cpu/utilization".into(), "invalid".into()]
                }
            )
            .is_err()
        );
        assert_eq!(p, before);
    }
    #[test]
    fn connected_devices_reorder_around_an_unplugged_device() {
        let catalog = catalog();
        let mut preferences = Preferences {
            order: vec!["cpu".into(), "detached-drive".into(), "memory".into()],
            ..Default::default()
        };
        preferences
            .apply(
                &catalog,
                &Command::MoveDevice {
                    device: "memory".into(),
                    before: Some("cpu".into()),
                },
            )
            .unwrap();
        assert_eq!(&preferences.order[..3], ["memory", "detached-drive", "cpu"]);
    }

    #[test]
    fn metric_units_and_byte_format_are_shared() {
        let c = catalog();
        let memory = &c.metrics["memory/used"];
        assert_eq!(memory.unit, Unit::Bytes);
        assert_eq!(
            memory.unit.format(memory.value, ByteUnit::MiB),
            "2048.0 MiB"
        );
        assert_eq!(memory.unit.format(memory.value, ByteUnit::GiB), "2.0 GiB");
    }
    #[test]
    fn layout_changes_do_not_reset_metric_history() {
        let mut p = Performance::default();
        let mut s = Snapshot {
            sequence: 1,
            unix_millis: 1000,
            cpu_ready: true,
            cpu_percent: 25.0,
            ..Default::default()
        };
        p.update(&s);
        let mut preferences = Preferences::default();
        preferences
            .apply(
                p.catalog(),
                &Command::SetVisible {
                    device: "cpu".into(),
                    visible: false,
                },
            )
            .unwrap();
        s.sequence = 2;
        s.unix_millis = 2000;
        s.cpu_percent = 50.0;
        p.update(&s);
        assert_eq!(p.history("cpu/utilization").unwrap().len(), 2);
        assert_eq!(p.history("cpu/utilization").unwrap()[0].value, Some(25.0));
    }
    #[test]
    fn history_preserves_missing_readings_and_expires_old_samples() {
        let mut model = Performance::default();
        let mut snapshot = Snapshot {
            sequence: 1,
            unix_millis: 1000,
            cpu_ready: true,
            cpu_percent: 25.0,
            ..Default::default()
        };
        model.update(&snapshot);
        snapshot.sequence = 2;
        snapshot.unix_millis = 2000;
        snapshot.cpu_ready = false;
        model.update(&snapshot);
        assert_eq!(model.history("cpu/utilization").unwrap()[1].value, None);
        snapshot.sequence = 3;
        snapshot.unix_millis = 64000;
        model.update(&snapshot);
        assert_eq!(model.history("cpu/utilization").unwrap().len(), 1);
    }

    #[test]
    fn system_only_history_keeps_live_rates_without_inventing_process_measurements() {
        let mut performance = Performance::default();
        let mut snapshot = Snapshot {
            sequence: 1,
            unix_millis: 1_500,
            interval_millis: 1_500,
            cpu_ready: true,
            cpu_percent: 20.0,
            networks: vec![crate::NetworkRow {
                name: "eth-test".into(),
                received_bytes: 3_000,
                transmitted_bytes: 0,
            }],
            ..Default::default()
        };
        performance.update(&snapshot);
        assert_eq!(
            performance.metric("cpu/processes").unwrap().value,
            Some(0.0)
        );

        snapshot.sequence += 1;
        snapshot.unix_millis += 1_500;
        snapshot.cpu_percent = 35.0;
        snapshot.process_sample = crate::ProcessSample::Skipped;
        performance.update(&snapshot);
        assert_eq!(
            performance.history("cpu/utilization").unwrap()[1].value,
            Some(35.0)
        );
        assert_eq!(
            performance.metric("network-total/receive").unwrap().value,
            Some(2_000.0)
        );
        assert_eq!(performance.metric("cpu/processes").unwrap().value, None);
        assert_eq!(performance.metric("process-io/read").unwrap().value, None);

        snapshot.sequence += 1;
        snapshot.unix_millis += 1_500;
        snapshot.process_sample = crate::ProcessSample::SeparateInterval {
            interval_millis: 7_500,
        };
        snapshot.processes.push(crate::ProcessRow {
            key: crate::ProcessKey {
                pid: 42,
                start_time: 1,
            },
            parent_pid: None,
            name: "worker".into(),
            cpu_percent: 0.0,
            memory_bytes: None,
            thread_count: None,
            read_bytes: Some(15_000),
            write_bytes: Some(0),
            status: "Running".into(),
            executable: None,
            context: crate::ProcessContext::Unknown,
            gpu: crate::ProcessGpu::default(),
            service: None,
        });
        performance.update(&snapshot);
        assert_eq!(
            performance.metric("process-io/read").unwrap().value,
            Some(2_000.0)
        );
        assert_eq!(
            performance.metric("network-total/receive").unwrap().value,
            Some(2_000.0)
        );
        assert_eq!(
            performance.metric("cpu/processes").unwrap().value,
            Some(1.0)
        );
    }
    #[test]
    fn sensor_ownership_groups_physical_devices_without_duplicate_gpu_readings() {
        let mut snapshot = Snapshot {
            sequence: 1,
            ..Default::default()
        };
        snapshot.hardware.gpus.push(crate::Gpu {
            id: "card0".into(),
            name: "GPU".into(),
            temperature_c: Some(40.0),
            fan_rpm: Some(1000.0),
            ..Default::default()
        });
        snapshot.hardware.drives.push(crate::Drive {
            id: "nvme0n1".into(),
            name: "NVMe".into(),
            capacity_bytes: 1_000_000_000,
            ..Default::default()
        });
        snapshot.hardware.sensors = vec![
            crate::Sensor {
                id: "coretemp/cpu/temp2".into(),
                name: "Core 0".into(),
                device: "coretemp".into(),
                kind: SensorKind::Temperature,
                value: 45.0,
                maximum: Some(95.0),
                owners: vec!["cpu".into()],
            },
            crate::Sensor {
                id: "amdgpu/gpu/temp1".into(),
                name: "edge".into(),
                device: "amdgpu".into(),
                kind: SensorKind::Temperature,
                value: 40.0,
                maximum: Some(110.0),
                owners: vec!["gpu/card0".into()],
            },
            crate::Sensor {
                id: "amdgpu/gpu/fan1".into(),
                name: "fan1".into(),
                device: "amdgpu".into(),
                kind: SensorKind::Fan,
                value: 1000.0,
                maximum: Some(3000.0),
                owners: vec!["gpu/card0".into()],
            },
            crate::Sensor {
                id: "nvme/disk/temp1".into(),
                name: "Composite".into(),
                device: "nvme".into(),
                kind: SensorKind::Temperature,
                value: 35.0,
                maximum: Some(80.0),
                owners: vec!["drive/nvme0n1".into()],
            },
        ];
        let catalog = build_catalog(&snapshot);
        assert!(
            !catalog
                .devices
                .iter()
                .any(|device| device.kind == DeviceKind::Sensors)
        );
        let gpu = catalog
            .devices
            .iter()
            .find(|device| device.id == "gpu/card0")
            .unwrap();
        assert_eq!(
            gpu.metrics
                .iter()
                .filter(|id| catalog.metrics[*id].unit == Unit::Celsius)
                .count(),
            1
        );
        assert_eq!(catalog.metrics["gpu/card0/fan"].maximum, Some(3000.0));
        let disk = catalog
            .devices
            .iter()
            .find(|device| device.id == "drive/nvme0n1")
            .unwrap();
        assert_eq!(disk.plots[0].len(), 2);
        assert!(
            catalog
                .devices
                .iter()
                .find(|device| device.id == "cpu")
                .unwrap()
                .metrics
                .iter()
                .any(|id| id.contains("coretemp/cpu/temp2"))
        );
    }
    #[test]
    fn enabling_an_existing_quick_graph_is_idempotent() {
        let catalog = catalog();
        let mut preferences = Preferences::default();
        for metric in ["cpu/utilization", "memory/used"] {
            preferences
                .apply(
                    &catalog,
                    &Command::SetQuickGraph {
                        metric: metric.into(),
                        enabled: true,
                    },
                )
                .unwrap();
        }
        let before = preferences.clone();
        assert!(
            !preferences
                .apply(
                    &catalog,
                    &Command::SetQuickGraph {
                        metric: "cpu/utilization".into(),
                        enabled: true
                    }
                )
                .unwrap()
        );
        assert_eq!(preferences, before);
    }
    #[test]
    fn a_pinned_graph_that_is_not_measured_now_still_reorders() {
        let catalog = catalog();
        let mut preferences = Preferences {
            quick_graphs: vec!["cpu/utilization".into(), "detached-drive/used".into()],
            ..Default::default()
        };
        let reordered = Command::SetQuickGraphs {
            metrics: vec!["detached-drive/used".into(), "cpu/utilization".into()],
        };
        assert!(preferences.apply(&catalog, &reordered).unwrap());
        assert_eq!(
            preferences.quick_graphs,
            ["detached-drive/used", "cpu/utilization"]
        );
        // A metric that is neither measured nor pinned is still refused, and nothing changes.
        let before = preferences.clone();
        let unknown = Command::SetQuickGraphs {
            metrics: vec!["cpu/utilization".into(), "never-pinned".into()],
        };
        assert!(preferences.apply(&catalog, &unknown).is_err());
        assert_eq!(preferences, before);
    }

    #[test]
    fn a_widget_is_its_own_window_and_one_attaches_to_another() {
        let catalog = catalog();
        let mut preferences = Preferences {
            quick_graphs: vec!["cpu/utilization".into(), "memory/used".into()],
            ..Preferences::default()
        };
        let detach = |metric: &str| Command::DetachWidget {
            metric: metric.into(),
        };
        // Each one detached is a widget of its own, out of the bar.
        assert!(preferences.apply(&catalog, &detach("memory/used")).unwrap());
        assert!(
            preferences
                .apply(&catalog, &detach("cpu/utilization"))
                .unwrap()
        );
        assert!(preferences.quick_graphs.is_empty());
        let ids: Vec<u32> = preferences.widgets.iter().map(|widget| widget.id).collect();
        assert_eq!(ids, [1, 2]);
        assert_eq!(preferences.widgets[0].graphs, ["memory/used"]);
        // The same one detached again changes nothing.
        assert!(
            !preferences
                .apply(&catalog, &detach("cpu/utilization"))
                .unwrap()
        );
        // One attached to the other joins its stack, and is no more.
        let attach = Command::AttachWidget { widget: 2, to: 1 };
        assert!(preferences.apply(&catalog, &attach).unwrap());
        assert_eq!(preferences.widgets.len(), 1);
        assert_eq!(
            preferences.widgets[0].graphs,
            ["memory/used", "cpu/utilization"]
        );
        // The stack is arranged with the graphs it holds, and no others.
        let reversed = Command::ArrangeWidget {
            widget: 1,
            graphs: vec!["cpu/utilization".into(), "memory/used".into()],
        };
        assert!(preferences.apply(&catalog, &reversed).unwrap());
        assert_eq!(preferences.widgets[0].graphs[0], "cpu/utilization");
        let before = preferences.clone();
        for refused in [
            Command::ArrangeWidget {
                widget: 1,
                graphs: vec!["cpu/utilization".into()],
            },
            Command::ArrangeWidget {
                widget: 9,
                graphs: Vec::new(),
            },
            Command::AttachWidget { widget: 1, to: 1 },
            Command::AttachWidget { widget: 7, to: 1 },
            detach("never-pinned"),
        ] {
            assert!(preferences.apply(&catalog, &refused).is_err());
            assert_eq!(preferences, before);
        }
        // Put back in the bar, the widget that held it is no more.
        let back = Command::SetQuickGraph {
            metric: "memory/used".into(),
            enabled: true,
        };
        assert!(preferences.apply(&catalog, &back).unwrap());
        assert_eq!(preferences.widgets[0].graphs, ["cpu/utilization"]);
        let back = Command::SetQuickGraph {
            metric: "cpu/utilization".into(),
            enabled: true,
        };
        assert!(preferences.apply(&catalog, &back).unwrap());
        assert!(preferences.widgets.is_empty());
        preferences.validate().unwrap();
    }

    #[test]
    fn a_pinned_graph_joins_the_stack_of_a_widget_from_wherever_it_is() {
        let catalog = catalog();
        let mut preferences = Preferences {
            quick_graphs: vec!["cpu/utilization".into(), "memory/used".into()],
            ..Preferences::default()
        };
        let detach = |metric: &str| Command::DetachWidget {
            metric: metric.into(),
        };
        preferences
            .apply(&catalog, &detach("cpu/utilization"))
            .unwrap();
        let join = |metric: &str, to| Command::JoinWidget {
            metric: metric.into(),
            to,
        };
        // A tile of the bar joins the stack without a widget of its own being made for it first.
        assert!(
            preferences
                .apply(&catalog, &join("memory/used", 1))
                .unwrap()
        );
        assert!(preferences.quick_graphs.is_empty());
        assert_eq!(
            preferences.widgets,
            [Widget {
                id: 1,
                graphs: vec!["cpu/utilization".into(), "memory/used".into()],
            }]
        );
        // Joining the stack it is in changes nothing, and a card taken from one stack to another empties that one.
        assert!(
            !preferences
                .apply(&catalog, &join("memory/used", 1))
                .unwrap()
        );
        preferences.widgets.push(Widget {
            id: 2,
            graphs: vec!["pinned/other".into()],
        });
        assert!(
            preferences
                .apply(&catalog, &join("pinned/other", 1))
                .unwrap()
        );
        assert_eq!(preferences.widgets.len(), 1);
        assert_eq!(
            preferences.widgets[0].graphs,
            ["cpu/utilization", "memory/used", "pinned/other"]
        );
        let before = preferences.clone();
        for refused in [join("never-pinned", 1), join("memory/used", 7)] {
            assert!(preferences.apply(&catalog, &refused).is_err());
            assert_eq!(preferences, before);
        }
        // A stack that holds as many as it can takes no more.
        preferences.widgets[0].graphs =
            (0..MOST_IN_WIDGET).map(|n| format!("pinned/{n}")).collect();
        preferences.quick_graphs = vec!["cpu/utilization".into()];
        let full = preferences.clone();
        assert!(
            preferences
                .apply(&catalog, &join("cpu/utilization", 1))
                .is_err()
        );
        assert_eq!(preferences, full);
    }

    #[test]
    fn there_are_at_most_so_many_widgets_and_a_stack_has_a_most() {
        let catalog = catalog();
        let mut preferences = Preferences {
            quick_graphs: vec!["cpu/utilization".into(), "memory/used".into()],
            ..Preferences::default()
        };
        preferences.widgets = (1..=MOST_WIDGETS as u32)
            .map(|id| Widget {
                id,
                graphs: vec![format!("pinned/{id}")],
            })
            .collect();
        preferences.validate().unwrap();
        let before = preferences.clone();
        let one_too_many = Command::DetachWidget {
            metric: "cpu/utilization".into(),
        };
        assert!(preferences.apply(&catalog, &one_too_many).is_err());
        assert_eq!(preferences, before);
        // A file with an empty widget, or two with the same name, is refused.
        let mut bad = before.clone();
        bad.widgets[0].graphs.clear();
        assert!(bad.validate().is_err());
        let mut bad = before;
        bad.widgets[1].id = bad.widgets[0].id;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn the_panel_zones_and_the_widgets_exclude_each_other_and_the_bar() {
        let catalog = catalog();
        let mut preferences = Preferences {
            quick_graphs: vec!["cpu/utilization".into(), "memory/used".into()],
            ..Preferences::default()
        };
        let panel = Command::SetPanelGraphs {
            top: vec!["cpu/utilization".into()],
            bottom: vec!["memory/used".into()],
        };
        assert!(preferences.apply(&catalog, &panel).unwrap());
        assert!(preferences.quick_graphs.is_empty());
        assert_eq!(preferences.panel.top, ["cpu/utilization"]);
        assert_eq!(preferences.panel.bottom, ["memory/used"]);
        // A widget takes one out of the panel.
        let widget = Command::DetachWidget {
            metric: "memory/used".into(),
        };
        assert!(preferences.apply(&catalog, &widget).unwrap());
        assert_eq!(preferences.panel.top, ["cpu/utilization"]);
        assert!(preferences.panel.bottom.is_empty());
        assert_eq!(preferences.widgets[0].graphs, ["memory/used"]);
        // The panel takes it back; pinning one that is in the panel puts it in the bar.
        assert!(preferences.apply(&catalog, &panel).unwrap());
        assert!(preferences.widgets.is_empty());
        let pin = Command::SetQuickGraph {
            metric: "cpu/utilization".into(),
            enabled: true,
        };
        assert!(preferences.apply(&catalog, &pin).unwrap());
        assert_eq!(preferences.quick_graphs, ["cpu/utilization"]);
        assert_eq!(preferences.panel.bottom, ["memory/used"]);
        assert!(preferences.panel.top.is_empty());
        // Pressing a pin that sits in the panel unpins it wherever it is.
        let unpin = Command::SetQuickGraph {
            metric: "memory/used".into(),
            enabled: false,
        };
        assert!(preferences.apply(&catalog, &unpin).unwrap());
        assert!(!preferences.is_pinned("memory/used"));
        preferences.validate().unwrap();
    }
}
