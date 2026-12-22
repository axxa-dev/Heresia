//! What the machine measured, kept as frames of a few seconds: for every measurement its mean and its highest
//! value over the frame, and the processes that used the most of it.
//!
//! A frame is what is kept of the past, in memory and on disk. It holds numbers and names, never a command line
//! or a path. What a frame did not measure is absent from it, never a zero.
use crate::{
    ProcessKey, Snapshot,
    history::{ProcessMetric, process_readings},
    performance::{Catalog, Unit},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

/// The time one frame covers when samples come at least this often.
pub const FRAME_MILLIS: u64 = 5_000;
/// The time one frame of an old day covers once that day is made smaller.
pub const COARSE_MILLIS: u64 = 60_000;
/// The measurements one run names at most.
pub(super) const MOST_SERIES: usize = 4096;
/// The process names one run keeps at most; a name past it is kept as unknown.
pub(super) const MOST_NAMES: usize = 65_536;
/// The longest name kept, in bytes.
pub(super) const NAME_BYTES: usize = 256;
/// The processes one ranking of a frame keeps at most.
pub const MOST_TOP: usize = 32;
/// The followed processes one frame keeps at most.
const MOST_FOLLOWED: usize = 64;
/// The names that can be followed at most.
pub const MOST_FOLLOW: usize = 32;

/// What a measurement is: enough to draw and to label it after its device is gone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Series {
    /// The identifier the catalog gave it, such as `cpu/utilization`.
    pub id: String,
    /// The name of its device.
    pub device: String,
    pub name: String,
    pub unit: Unit,
    pub maximum: Option<f64>,
}

/// One measurement over one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value {
    /// Which measurement, by its number in the [`Names`] the frame came with.
    pub metric: u32,
    pub mean: f32,
    pub peak: f32,
}

/// One process over one frame. `NaN` is what was not measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProcessUse {
    /// Its name, by its number in the [`Names`] the frame came with.
    pub name: u32,
    pub key: ProcessKey,
    /// Mean percentage of the whole machine.
    pub cpu: f32,
    /// Highest resident memory, in bytes.
    pub memory: f32,
    /// Mean transfer, in bytes a second.
    pub io: f32,
    /// Mean percentage of a graphics processor.
    pub gpu: f32,
    /// Highest graphics memory, in bytes.
    pub gpu_memory: f32,
}

impl ProcessUse {
    /// The measure of it a ranking sorts by.
    pub fn measure(&self, metric: ProcessMetric) -> f32 {
        match metric {
            ProcessMetric::Cpu => self.cpu,
            ProcessMetric::Memory => self.memory,
            ProcessMetric::Io => self.io,
            ProcessMetric::Gpu => self.gpu,
            ProcessMetric::GpuMemory => self.gpu_memory,
            ProcessMetric::Threads => f32::NAN,
        }
    }
}

/// What was measured from `start_millis` for `span_millis`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    /// Milliseconds since the Unix epoch.
    pub start_millis: u64,
    pub span_millis: u32,
    /// In the order of their numbers.
    pub values: Vec<Value>,
    /// Empty when no inventory of processes was taken during the frame.
    pub processes: Vec<ProcessUse>,
}

impl Frame {
    pub fn end_millis(&self) -> u64 {
        self.start_millis
            .saturating_add(u64::from(self.span_millis))
    }
}

/// The measurements and the process names the frames of one run, or of one file, refer to by number.
#[derive(Clone, Debug)]
pub struct Names {
    series: Vec<Option<Series>>,
    by_id: HashMap<String, u32>,
    names: Vec<Box<str>>,
    by_name: HashMap<Box<str>, u32>,
}

impl Default for Names {
    fn default() -> Self {
        Self {
            series: Vec::new(),
            by_id: HashMap::new(),
            // Number 0 is the name that was not kept.
            names: vec!["".into()],
            by_name: HashMap::new(),
        }
    }
}

impl Names {
    pub fn series(&self, metric: u32) -> Option<&Series> {
        self.series.get(metric as usize)?.as_ref()
    }

    pub fn metric(&self, id: &str) -> Option<u32> {
        self.by_id.get(id).copied()
    }

    /// The name with this number; empty for a name that was not kept.
    pub fn name(&self, name: u32) -> &str {
        self.names.get(name as usize).map_or("", |name| name)
    }

    /// Every measurement named, with its number.
    pub fn all_series(&self) -> impl Iterator<Item = (u32, &Series)> {
        self.series
            .iter()
            .enumerate()
            .filter_map(|(index, series)| Some((index as u32, series.as_ref()?)))
    }

    /// Give `series` the number `metric`. Refused past the most a run names.
    pub(super) fn define_series(&mut self, metric: u32, series: Series) -> bool {
        let index = metric as usize;
        if index >= MOST_SERIES {
            return false;
        }
        if self.series.len() <= index {
            self.series.resize(index + 1, None);
        }
        if let Some(old) = &self.series[index]
            && old.id != series.id
        {
            self.by_id.remove(&old.id);
        }
        self.by_id.insert(series.id.clone(), metric);
        self.series[index] = Some(series);
        true
    }

    /// Give `name` the next number, which must be `number`.
    pub(super) fn define_name(&mut self, number: u32, name: &str) -> bool {
        if number as usize != self.names.len() || self.names.len() >= MOST_NAMES {
            return false;
        }
        self.names.push(name.into());
        self.by_name.insert(name.into(), number);
        true
    }

    fn intern_series(&mut self, series: Series) -> Option<u32> {
        if let Some(&metric) = self.by_id.get(&series.id) {
            if self.series[metric as usize].as_ref() != Some(&series) {
                self.series[metric as usize] = Some(series);
            }
            return Some(metric);
        }
        let metric = self.series.len() as u32;
        self.define_series(metric, series).then_some(metric)
    }

    pub(super) fn intern_name(&mut self, name: &str) -> u32 {
        let name = clip(name);
        if let Some(&number) = self.by_name.get(name) {
            return number;
        }
        let number = self.names.len() as u32;
        if self.define_name(number, name) {
            number
        } else {
            0
        }
    }
}

/// `text` cut to the longest name kept, on a character boundary.
pub(super) fn clip(text: &str) -> &str {
    if text.len() <= NAME_BYTES {
        return text;
    }
    let mut end = NAME_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

#[derive(Clone, Copy, Default)]
struct Sum {
    total: f64,
    count: u32,
    peak: f32,
}

struct ProcessSum {
    name: Box<str>,
    seen: u32,
    cpu: f64,
    cpu_known: bool,
    memory: f32,
    io: f64,
    io_count: u32,
    gpu: f64,
    gpu_count: u32,
    gpu_memory: f32,
}

impl ProcessSum {
    fn clear(&mut self) {
        self.seen = 0;
        self.cpu = 0.;
        self.cpu_known = false;
        self.memory = f32::NAN;
        self.io = 0.;
        self.io_count = 0;
        self.gpu = 0.;
        self.gpu_count = 0;
        self.gpu_memory = f32::NAN;
    }
}

fn highest(kept: f32, value: Option<f64>) -> f32 {
    match value {
        Some(value) if kept.is_nan() || value as f32 > kept => value as f32,
        _ => kept,
    }
}

/// Makes frames of the samples it is given.
pub struct Aggregator {
    names: Names,
    top: usize,
    follow: Vec<String>,
    /// The frame being filled: its start and its span.
    open: Option<(u64, u64)>,
    sums: Vec<Sum>,
    inventories: u32,
    processes: HashMap<ProcessKey, ProcessSum>,
}

impl Aggregator {
    /// Keep the `top` processes of each ranking in a frame, and every process named in `follow`.
    pub fn new(top: usize, follow: &[String]) -> Self {
        let mut aggregator = Self {
            names: Names::default(),
            top: 0,
            follow: Vec::new(),
            open: None,
            sums: Vec::new(),
            inventories: 0,
            processes: HashMap::new(),
        };
        aggregator.set_processes(top, follow);
        aggregator
    }

    pub fn set_processes(&mut self, top: usize, follow: &[String]) {
        self.top = top.min(MOST_TOP);
        self.follow = follow
            .iter()
            .take(MOST_FOLLOW)
            .map(|name| name.trim().to_lowercase())
            .filter(|name| !name.is_empty())
            .collect();
    }

    pub fn names(&self) -> &Names {
        &self.names
    }

    /// Add one sample: the measurements of `catalog` and, when the sample took one, the `inventory` of processes.
    /// `interval_millis` is how often samples are asked for. Returns the frame this sample ended, if any.
    pub fn accept(
        &mut self,
        catalog: &Catalog,
        inventory: Option<&Snapshot>,
        interval_millis: u64,
    ) -> Option<Frame> {
        // A frame is never shorter than the time between two samples, so that slow sampling is not read as gaps.
        let span = interval_millis
            .clamp(1, 3_600_000)
            .div_ceil(FRAME_MILLIS)
            .max(1)
            * FRAME_MILLIS;
        let start = catalog.time_millis / span * span;
        let ended = match self.open {
            Some(open) if open != (start, span) => self.close(),
            _ => None,
        };
        self.open = Some((start, span));
        for metric in catalog.metrics.values() {
            let Some(value) = metric.value.filter(|value| value.is_finite()) else {
                continue;
            };
            let device = catalog
                .devices
                .iter()
                .find(|device| device.id == metric.device_id)
                .map_or("", |device| device.name.as_str());
            // The catalog is rebuilt for every sample, so what a measurement is called is compared each time; the
            // comparison is of a few short strings.
            let number = match self.names.by_id.get(&metric.id) {
                Some(&number)
                    if self.names.series(number).is_some_and(|series| {
                        series.unit == metric.unit
                            && series.maximum == metric.maximum
                            && series.name == metric.name
                            && series.device == device
                    }) =>
                {
                    number
                }
                _ => {
                    let Some(number) = self.names.intern_series(Series {
                        id: metric.id.clone(),
                        device: clip(device).to_owned(),
                        name: clip(&metric.name).to_owned(),
                        unit: metric.unit,
                        maximum: metric.maximum,
                    }) else {
                        continue;
                    };
                    number
                }
            } as usize;
            if self.sums.len() <= number {
                self.sums.resize(number + 1, Sum::default());
            }
            let sum = &mut self.sums[number];
            sum.peak = if sum.count == 0 {
                value as f32
            } else {
                sum.peak.max(value as f32)
            };
            sum.total += value;
            sum.count += 1;
        }
        if let Some(snapshot) = inventory.filter(|snapshot| !snapshot.processes.is_empty()) {
            self.inventories += 1;
            for row in &snapshot.processes {
                let sum = self.processes.entry(row.key).or_insert_with(|| ProcessSum {
                    name: clip(&row.name).into(),
                    seen: 0,
                    cpu: 0.,
                    cpu_known: false,
                    memory: f32::NAN,
                    io: 0.,
                    io_count: 0,
                    gpu: 0.,
                    gpu_count: 0,
                    gpu_memory: f32::NAN,
                });
                let readings = process_readings(snapshot, row);
                sum.seen += 1;
                if let Some(cpu) = readings[ProcessMetric::Cpu as usize] {
                    sum.cpu += cpu;
                    sum.cpu_known = true;
                }
                sum.memory = highest(sum.memory, readings[ProcessMetric::Memory as usize]);
                if let Some(io) = readings[ProcessMetric::Io as usize] {
                    sum.io += io;
                    sum.io_count += 1;
                }
                if let Some(gpu) = readings[ProcessMetric::Gpu as usize] {
                    sum.gpu += gpu;
                    sum.gpu_count += 1;
                }
                sum.gpu_memory =
                    highest(sum.gpu_memory, readings[ProcessMetric::GpuMemory as usize]);
            }
        }
        ended
    }

    /// End the frame being filled, as when recording stops.
    pub fn close(&mut self) -> Option<Frame> {
        let (start_millis, span) = self.open.take()?;
        let mut values = Vec::new();
        for (metric, sum) in self.sums.iter_mut().enumerate() {
            if sum.count != 0 {
                values.push(Value {
                    metric: metric as u32,
                    mean: (sum.total / f64::from(sum.count)) as f32,
                    peak: sum.peak,
                });
                *sum = Sum::default();
            }
        }
        let processes = self.close_processes();
        (!values.is_empty() || !processes.is_empty()).then_some(Frame {
            start_millis,
            span_millis: span as u32,
            values,
            processes,
        })
    }

    fn close_processes(&mut self) -> Vec<ProcessUse> {
        let inventories = std::mem::take(&mut self.inventories);
        if inventories == 0 {
            return Vec::new();
        }
        // Whoever no inventory of this frame listed has ended.
        self.processes.retain(|_, sum| sum.seen != 0);
        let mut all: Vec<(ProcessUse, &str)> = self
            .processes
            .iter()
            .map(|(&key, sum)| {
                let mean = |total: f64, count: u32| {
                    if count == 0 {
                        f32::NAN
                    } else {
                        (total / f64::from(count)) as f32
                    }
                };
                (
                    ProcessUse {
                        name: 0,
                        key,
                        // Over every inventory of the frame: a process that lived for a part of it used the
                        // machine for that part only.
                        cpu: if sum.cpu_known {
                            (sum.cpu / f64::from(inventories)) as f32
                        } else {
                            f32::NAN
                        },
                        memory: sum.memory,
                        io: mean(sum.io, sum.io_count),
                        gpu: mean(sum.gpu, sum.gpu_count),
                        gpu_memory: sum.gpu_memory,
                    },
                    &*sum.name,
                )
            })
            .collect();
        let mut kept = vec![false; all.len()];
        let mut order: Vec<usize> = Vec::with_capacity(all.len());
        for metric in [
            ProcessMetric::Cpu,
            ProcessMetric::Memory,
            ProcessMetric::Io,
            ProcessMetric::Gpu,
        ] {
            order.clear();
            order.extend((0..all.len()).filter(|&index| all[index].0.measure(metric) > 0.));
            order.sort_unstable_by(|&a, &b| {
                all[b]
                    .0
                    .measure(metric)
                    .total_cmp(&all[a].0.measure(metric))
                    .then(all[a].0.key.cmp(&all[b].0.key))
            });
            for &index in order.iter().take(self.top) {
                kept[index] = true;
            }
        }
        if !self.follow.is_empty() {
            order.clear();
            order.extend((0..all.len()).filter(|&index| {
                !kept[index]
                    && self
                        .follow
                        .iter()
                        .any(|name| all[index].1.to_lowercase() == *name)
            }));
            order.sort_unstable_by(|&a, &b| {
                all[b]
                    .0
                    .cpu
                    .total_cmp(&all[a].0.cpu)
                    .then(all[a].0.key.cmp(&all[b].0.key))
            });
            for &index in order.iter().take(MOST_FOLLOWED) {
                kept[index] = true;
            }
        }
        let mut chosen: Vec<ProcessUse> = Vec::new();
        for (index, (mut process, name)) in all.drain(..).enumerate() {
            if kept[index] {
                process.name = self.names.intern_name(name);
                chosen.push(process);
            }
        }
        chosen.sort_unstable_by(|a, b| b.cpu.total_cmp(&a.cpu).then(a.key.cmp(&b.key)));
        for sum in self.processes.values_mut() {
            sum.clear();
        }
        chosen
    }
}

/// The frames of the last while, kept in memory.
pub struct Ring {
    frames: VecDeque<Frame>,
    keep_millis: u64,
}

impl Ring {
    pub fn new(keep_millis: u64) -> Self {
        Self {
            frames: VecDeque::new(),
            keep_millis,
        }
    }

    pub fn push(&mut self, frame: Frame) {
        // A clock that went back starts the memory again: its frames would no longer be in the order of time.
        if self
            .frames
            .back()
            .is_some_and(|last| frame.start_millis < last.start_millis)
        {
            self.frames.clear();
        }
        let end = frame.end_millis();
        self.frames.push_back(frame);
        while self
            .frames
            .front()
            .is_some_and(|first| end.saturating_sub(first.start_millis) > self.keep_millis)
        {
            self.frames.pop_front();
        }
    }

    /// The start of the oldest frame kept.
    pub fn start_millis(&self) -> Option<u64> {
        self.frames.front().map(|frame| frame.start_millis)
    }

    pub fn frames(&self) -> impl Iterator<Item = &Frame> {
        self.frames.iter()
    }

    /// A copy of the frames that touch the time from `from_millis` to `to_millis`, in the order of time.
    pub fn between(&self, from_millis: u64, to_millis: u64) -> Vec<Frame> {
        self.frames
            .iter()
            .filter(|frame| frame.end_millis() > from_millis && frame.start_millis <= to_millis)
            .cloned()
            .collect()
    }

    pub fn clear(&mut self) {
        self.frames.clear();
    }
}

/// Make `frames`, given in the order of time, into frames of at least `span_millis`, keeping the `top` processes
/// of each ranking. A frame already as long is kept as it is.
pub fn coarsen(frames: &[Frame], span_millis: u64, top: usize) -> Vec<Frame> {
    let mut out: Vec<Frame> = Vec::new();
    let mut group: Vec<&Frame> = Vec::new();
    let slot = |frame: &Frame| frame.start_millis / span_millis;
    let flush = |group: &mut Vec<&Frame>, out: &mut Vec<Frame>| {
        let Some(first) = group.first() else {
            return;
        };
        if group.len() == 1 && u64::from(first.span_millis) >= span_millis {
            out.push((*first).clone());
        } else {
            out.push(merge(group, slot(first) * span_millis, span_millis, top));
        }
        group.clear();
    };
    for frame in frames {
        if group
            .first()
            .is_some_and(|first| slot(first) != slot(frame))
            || u64::from(frame.span_millis) >= span_millis
        {
            flush(&mut group, &mut out);
        }
        group.push(frame);
    }
    flush(&mut group, &mut out);
    out
}

/// A process over several frames: the process with its highest memories, then for the processor, the transfer and
/// the graphics processor the sums of value times span and the spans that measured them.
type Merged = (ProcessUse, [f64; 3], [f64; 3]);

fn merge(group: &[&Frame], start_millis: u64, span_millis: u64, top: usize) -> Frame {
    // Number, sum of mean times span, span, peak.
    let mut values: Vec<(u32, f64, f64, f32)> = Vec::new();
    let mut processes: HashMap<(u32, ProcessKey), Merged> = HashMap::new();
    let mut inventoried = 0.;
    for frame in group {
        let span = f64::from(frame.span_millis.max(1));
        for value in &frame.values {
            match values.binary_search_by_key(&value.metric, |entry| entry.0) {
                Ok(at) => {
                    let entry = &mut values[at];
                    entry.1 += f64::from(value.mean) * span;
                    entry.2 += span;
                    entry.3 = entry.3.max(value.peak);
                }
                Err(at) => values.insert(
                    at,
                    (value.metric, f64::from(value.mean) * span, span, value.peak),
                ),
            }
        }
        if frame.processes.is_empty() {
            continue;
        }
        inventoried += span;
        for process in &frame.processes {
            let entry = processes.entry((process.name, process.key)).or_insert((
                ProcessUse {
                    cpu: f32::NAN,
                    memory: f32::NAN,
                    io: f32::NAN,
                    gpu: f32::NAN,
                    gpu_memory: f32::NAN,
                    ..*process
                },
                [0.; 3],
                [0.; 3],
            ));
            for (at, value) in [process.cpu, process.io, process.gpu]
                .into_iter()
                .enumerate()
            {
                if !value.is_nan() {
                    entry.1[at] += f64::from(value) * span;
                    entry.2[at] += span;
                }
            }
            entry.0.memory = highest(entry.0.memory, finite(process.memory));
            entry.0.gpu_memory = highest(entry.0.gpu_memory, finite(process.gpu_memory));
        }
    }
    let mut all: Vec<ProcessUse> = processes
        .into_values()
        .map(|(mut process, sums, spans)| {
            // The processor over every frame that listed processes, as in a frame; a transfer and a graphics
            // processor over the frames that measured them.
            if spans[0] > 0. {
                process.cpu = (sums[0] / inventoried) as f32;
            }
            if spans[1] > 0. {
                process.io = (sums[1] / spans[1]) as f32;
            }
            if spans[2] > 0. {
                process.gpu = (sums[2] / spans[2]) as f32;
            }
            process
        })
        .collect();
    let mut kept = vec![false; all.len()];
    let mut order: Vec<usize> = Vec::new();
    for metric in [
        ProcessMetric::Cpu,
        ProcessMetric::Memory,
        ProcessMetric::Io,
        ProcessMetric::Gpu,
    ] {
        order.clear();
        order.extend((0..all.len()).filter(|&index| all[index].measure(metric) > 0.));
        order.sort_unstable_by(|&a, &b| {
            all[b]
                .measure(metric)
                .total_cmp(&all[a].measure(metric))
                .then(all[a].key.cmp(&all[b].key))
        });
        for &index in order.iter().take(top.min(MOST_TOP)) {
            kept[index] = true;
        }
    }
    let mut index = 0;
    all.retain(|_| {
        index += 1;
        kept[index - 1]
    });
    all.sort_unstable_by(|a, b| b.cpu.total_cmp(&a.cpu).then(a.key.cmp(&b.key)));
    Frame {
        start_millis,
        span_millis: span_millis as u32,
        values: values
            .into_iter()
            .map(|(metric, sum, span, peak)| Value {
                metric,
                mean: (sum / span) as f32,
                peak,
            })
            .collect(),
        processes: all,
    }
}

fn finite(value: f32) -> Option<f64> {
    (!value.is_nan()).then_some(f64::from(value))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        ProcessRow,
        performance::{Device, DeviceKind, Metric},
    };

    pub(in crate::history) fn catalog(time_millis: u64, cpu: f64, memory: Option<f64>) -> Catalog {
        let mut catalog = Catalog {
            sequence: time_millis,
            time_millis,
            ..Default::default()
        };
        catalog.devices.push(Device {
            id: "cpu".into(),
            name: "CPU".into(),
            description: String::new(),
            kind: DeviceKind::Cpu,
            metrics: Vec::new(),
            plots: Vec::new(),
            facts: Vec::new(),
        });
        for (id, name, unit, value, maximum) in [
            (
                "cpu/utilization",
                "Utilization",
                Unit::Percent,
                Some(cpu),
                Some(100.),
            ),
            ("memory/used", "In use", Unit::Bytes, memory, Some(1000.)),
        ] {
            catalog.metrics.insert(
                id.into(),
                Metric {
                    id: id.into(),
                    device_id: id.split('/').next().unwrap().into(),
                    name: name.into(),
                    unit,
                    value,
                    maximum,
                },
            );
        }
        catalog
    }

    pub(in crate::history) fn inventory(
        time_millis: u64,
        processes: &[(u32, &str, f32, u64)],
    ) -> Snapshot {
        Snapshot {
            sequence: time_millis,
            unix_millis: time_millis,
            cpu_ready: true,
            interval_millis: 1000,
            processes: processes
                .iter()
                .map(|&(pid, name, cpu_percent, memory)| ProcessRow {
                    key: ProcessKey { pid, start_time: 7 },
                    parent_pid: None,
                    name: name.into(),
                    cpu_percent,
                    memory_bytes: Some(memory),
                    thread_count: None,
                    read_bytes: None,
                    write_bytes: None,
                    status: String::new(),
                    executable: None,
                    context: Default::default(),
                    gpu: Default::default(),
                    service: None,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_frame_holds_the_mean_and_the_peak_of_its_samples_and_what_was_not_measured_is_absent() {
        let mut aggregator = Aggregator::new(2, &[]);
        let mut frames = Vec::new();
        for (second, cpu, memory) in [
            (10, 10., Some(100.)),
            (11, 30., None),
            (14, 80., None),
            (15, 50., None),
        ] {
            frames.extend(aggregator.accept(&catalog(second * 1000, cpu, memory), None, 1000));
        }
        frames.extend(aggregator.close());
        assert_eq!(frames.len(), 2);
        let names = aggregator.names();
        let (cpu, memory) = (
            names.metric("cpu/utilization").unwrap(),
            names.metric("memory/used").unwrap(),
        );
        assert_eq!(
            (frames[0].start_millis, frames[0].span_millis),
            (10_000, 5000)
        );
        let value = |frame: &Frame, metric| {
            frame
                .values
                .iter()
                .find(|value| value.metric == metric)
                .map(|value| (value.mean, value.peak))
        };
        assert_eq!(value(&frames[0], cpu), Some((40., 80.)));
        assert_eq!(value(&frames[0], memory), Some((100., 100.)));
        assert_eq!(value(&frames[1], cpu), Some((50., 50.)));
        assert_eq!(value(&frames[1], memory), None);
        assert_eq!(names.series(cpu).unwrap().device, "CPU");
    }

    #[test]
    fn slow_sampling_makes_longer_frames_instead_of_gaps() {
        let mut aggregator = Aggregator::new(2, &[]);
        let first = aggregator.accept(&catalog(60_000, 1., None), None, 12_000);
        assert!(first.is_none());
        let frame = aggregator
            .accept(&catalog(75_000, 2., None), None, 12_000)
            .unwrap();
        assert_eq!((frame.start_millis, frame.span_millis), (60_000, 15_000));
    }

    #[test]
    fn a_frame_keeps_the_top_processes_of_each_ranking_and_the_followed_ones() {
        let mut aggregator = Aggregator::new(1, &["Quiet".into()]);
        let rows = [
            (1, "busy", 60., 10),
            (2, "large", 1., 900),
            (3, "quiet", 0., 1),
            (4, "other", 2., 20),
        ];
        aggregator.accept(
            &catalog(5000, 1., None),
            Some(&inventory(5000, &rows)),
            1000,
        );
        // In the second inventory of the frame the busy one is gone: it used the processor for half of the frame.
        aggregator.accept(
            &catalog(6000, 1., None),
            Some(&inventory(6000, &rows[1..])),
            1000,
        );
        let frame = aggregator.close().unwrap();
        let names = aggregator.names();
        let kept: Vec<(&str, f32, f32)> = frame
            .processes
            .iter()
            .map(|process| (names.name(process.name), process.cpu, process.memory))
            .collect();
        assert_eq!(
            kept,
            [("busy", 30., 10.), ("large", 1., 900.), ("quiet", 0., 1.)]
        );
        assert!(frame.processes.iter().all(|process| process.io.is_nan()));
        // A frame with no inventory lists nobody, which is not the same as nobody running.
        aggregator.accept(&catalog(10_000, 1., None), None, 1000);
        assert!(aggregator.close().unwrap().processes.is_empty());
    }

    #[test]
    fn an_old_day_is_made_of_minutes_that_keep_the_means_the_peaks_and_the_top_processes() {
        let mut aggregator = Aggregator::new(4, &[]);
        let mut frames = Vec::new();
        for second in (0..120).step_by(5) {
            let cpu = if second < 60 { 20. } else { 60. };
            let rows = [(1, "a", cpu as f32, 10 + second), (2, "b", 1., 5)];
            frames.extend(aggregator.accept(
                &catalog(second * 1000, cpu + (second % 10) as f64, None),
                Some(&inventory(second * 1000, &rows)),
                5000,
            ));
        }
        frames.extend(aggregator.close());
        assert_eq!(frames.len(), 24);
        let minutes = coarsen(&frames, COARSE_MILLIS, 1);
        assert_eq!(minutes.len(), 2);
        assert_eq!(
            (minutes[1].start_millis, minutes[1].span_millis),
            (60_000, 60_000)
        );
        assert_eq!(
            (minutes[0].values[0].mean, minutes[0].values[0].peak),
            (22.5, 25.)
        );
        assert_eq!(minutes[1].processes.len(), 1);
        assert_eq!(
            (minutes[1].processes[0].cpu, minutes[1].processes[0].memory),
            (60., 125.)
        );
        // Made smaller once, it stays as it is.
        // (What was not measured is `NaN`, which is not equal to itself: the two are compared as they print.)
        assert_eq!(
            format!("{:?}", coarsen(&minutes, COARSE_MILLIS, 1)),
            format!("{minutes:?}")
        );
    }

    #[test]
    fn the_memory_keeps_the_last_while_and_starts_again_when_the_clock_goes_back() {
        let mut ring = Ring::new(20_000);
        for start in (0..50_000).step_by(5000) {
            ring.push(Frame {
                start_millis: start,
                span_millis: 5000,
                ..Default::default()
            });
        }
        assert_eq!(ring.start_millis(), Some(30_000));
        assert_eq!(ring.frames().count(), 4);
        ring.push(Frame {
            start_millis: 10_000,
            span_millis: 5000,
            ..Default::default()
        });
        assert_eq!(ring.frames().count(), 1);
    }
}
