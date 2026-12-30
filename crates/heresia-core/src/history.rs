//! What each process and each application measured over the last samples, kept in memory.
//!
//! One store serves every reader of a process's recent past (the graphs of its Properties, the graph of a table
//! cell), so a reading is taken once and no reader keeps a history of its own. It is filled from the samples the
//! monitor delivers; what a sample did not measure is a gap, never a zero.
use languages::title;
pub mod clock;
mod frames;
pub mod log;
mod query;

pub use frames::{
    Aggregator, COARSE_MILLIS, FRAME_MILLIS, Frame, MOST_FOLLOW, MOST_TOP, Names, ProcessUse, Ring,
    Series, Value, coarsen,
};
pub use query::{
    Answer, Event, MOST_POINTS, MOST_TRACES, Memory, Past, PastProcess, Query, Trace, answer,
};

use crate::{Application, ProcessKey, ProcessRow, Snapshot, performance::Sample};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

/// A measure of one process, or of the processes of one application together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessMetric {
    Cpu,
    Memory,
    Gpu,
    GpuMemory,
    Threads,
    Io,
}

impl ProcessMetric {
    pub const ALL: [Self; 6] = [
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::GpuMemory,
        Self::Threads,
        Self::Io,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => title!("Memory"),
            Self::Gpu => "GPU",
            Self::GpuMemory => title!("GPU memory"),
            Self::Threads => title!("Threads"),
            Self::Io => "I/O",
        }
    }
}

const METRICS: usize = ProcessMetric::ALL.len();
/// The samples kept of each subject: a minute at the default interval.
pub const SAMPLES: usize = 60;
/// The applications whose readings are kept at most; a desktop lists far fewer.
const MOST_APPLICATIONS: usize = 4096;

/// What one sample measured of one subject, in the order of [`ProcessMetric::ALL`]. A transfer is a rate in
/// bytes a second over the sample's interval.
pub type Readings = [Option<f64>; METRICS];

/// What `snapshot` measured of the process `row`.
pub fn process_readings(snapshot: &Snapshot, row: &ProcessRow) -> Readings {
    [
        snapshot.cpu_ready.then_some(f64::from(row.cpu_percent)),
        row.memory_bytes.map(|bytes| bytes as f64),
        row.gpu.percent.map(f64::from),
        row.gpu.memory_bytes.map(|bytes| bytes as f64),
        row.thread_count.map(f64::from),
        rate(snapshot, row.read_bytes, row.write_bytes),
    ]
}

/// What `snapshot` measured of the processes of `application` together; nothing where its usage was not summed.
pub fn application_readings(snapshot: &Snapshot, application: &Application) -> Readings {
    let Some(usage) = &application.usage else {
        return [None; METRICS];
    };
    [
        snapshot.cpu_ready.then_some(f64::from(usage.cpu_percent)),
        usage.memory_bytes.map(|bytes| bytes as f64),
        usage.gpu_percent.map(f64::from),
        usage.gpu_memory_bytes.map(|bytes| bytes as f64),
        usage.thread_count.map(|count| count as f64),
        rate(snapshot, usage.read_bytes, usage.write_bytes),
    ]
}

fn rate(snapshot: &Snapshot, read: Option<u64>, write: Option<u64>) -> Option<f64> {
    snapshot
        .process_interval_millis()
        .filter(|&interval| interval != 0)
        .zip(read.zip(write))
        .map(|(interval, (read, write))| {
            read.saturating_add(write) as f64 * 1000. / interval as f64
        })
}

/// Whose readings a store keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// Every process and every application of the sample.
    Everyone,
    /// One process, or nobody: what a single open panel needs.
    Only(Option<ProcessKey>),
}

#[derive(Clone, Copy)]
struct Reading {
    time_millis: u64,
    /// `NaN` where the sample did not measure.
    values: [f32; METRICS],
}

impl Reading {
    fn new(time_millis: u64, readings: Readings) -> Self {
        Self {
            time_millis,
            values: readings.map(|value| value.map_or(f32::NAN, |value| value as f32)),
        }
    }
}

#[derive(Default)]
struct Track {
    samples: VecDeque<Reading>,
    /// The sample that last added to it: a track no sample adds to is dropped.
    sequence: u64,
}

impl Track {
    fn push(&mut self, sequence: u64, time_millis: u64, readings: Readings) {
        if self.samples.len() == SAMPLES {
            self.samples.pop_front();
        }
        // Two samples never share an instant: a line is drawn through them in order.
        let time_millis = self.samples.back().map_or(time_millis, |previous| {
            time_millis.max(previous.time_millis.saturating_add(1))
        });
        self.samples.push_back(Reading::new(time_millis, readings));
        self.sequence = sequence;
    }

    fn history(&self, metric: ProcessMetric) -> Vec<Sample> {
        self.samples
            .iter()
            .map(|reading| {
                let value = reading.values[metric as usize];
                Sample {
                    time_millis: reading.time_millis,
                    value: (!value.is_nan()).then_some(f64::from(value)),
                }
            })
            .collect()
    }
}

/// The recent readings of the processes and applications of the samples it was given.
#[derive(Default)]
pub struct Recent {
    time_millis: u64,
    processes: HashMap<ProcessKey, Track>,
    applications: HashMap<String, Track>,
}

impl Recent {
    /// Add what `snapshot` measured of those `keep` names, once for each sample. Whoever the sample no longer
    /// lists, or `keep` no longer names, is forgotten; a clock that went back starts everything again.
    pub fn record(&mut self, snapshot: &Snapshot, keep: Keep) {
        if snapshot.unix_millis < self.time_millis {
            self.processes.clear();
            self.applications.clear();
        }
        self.time_millis = snapshot.unix_millis;
        let (sequence, time) = (snapshot.sequence, snapshot.unix_millis);
        // A sample given again adds only to those it has not added to yet (a process just named).
        let added = |track: &Track| track.sequence == sequence && !track.samples.is_empty();
        let mut add = |row: &ProcessRow| {
            let track = self.processes.entry(row.key).or_default();
            if !added(track) {
                track.push(sequence, time, process_readings(snapshot, row));
            }
        };
        match keep {
            Keep::Everyone => snapshot.processes.iter().for_each(&mut add),
            Keep::Only(Some(key)) => {
                if let Some(row) = snapshot.processes.iter().find(|row| row.key == key) {
                    add(row);
                }
            }
            Keep::Only(None) => {}
        }
        match keep {
            Keep::Everyone => {
                self.processes.retain(|_, track| track.sequence == sequence);
                for application in snapshot.applications.entries.iter().take(MOST_APPLICATIONS) {
                    if !self.applications.contains_key(&application.id) {
                        self.applications
                            .insert(application.id.clone(), Track::default());
                    }
                    if let Some(track) = self.applications.get_mut(&application.id)
                        && !added(track)
                    {
                        track.push(sequence, time, application_readings(snapshot, application));
                    }
                }
                self.applications
                    .retain(|_, track| track.sequence == sequence);
            }
            Keep::Only(named) => {
                self.processes
                    .retain(|key, track| Some(*key) == named && track.sequence == sequence);
                self.applications.clear();
            }
        }
    }

    /// The readings of `metric` kept of the process `key`, oldest first.
    pub fn process(&self, key: ProcessKey, metric: ProcessMetric) -> Vec<Sample> {
        self.processes
            .get(&key)
            .map_or_else(Vec::new, |track| track.history(metric))
    }

    /// The readings of `metric` kept of the application `id`, oldest first.
    pub fn application(&self, id: &str, metric: ProcessMetric) -> Vec<Sample> {
        self.applications
            .get(id)
            .map_or_else(Vec::new, |track| track.history(metric))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(pid: u32) -> ProcessKey {
        ProcessKey { pid, start_time: 7 }
    }

    fn sample(sequence: u64, pids: &[u32]) -> Snapshot {
        Snapshot {
            sequence,
            unix_millis: 1_000 * sequence,
            cpu_ready: true,
            processes: pids
                .iter()
                .map(|&pid| ProcessRow {
                    key: key(pid),
                    parent_pid: None,
                    name: "probe".into(),
                    cpu_percent: pid as f32 + sequence as f32,
                    memory_bytes: (sequence % 2 == 1).then_some(u64::from(pid) * 1024),
                    thread_count: None,
                    read_bytes: None,
                    write_bytes: None,
                    status: "Running".into(),
                    executable: None,
                    context: crate::ProcessContext::User,
                    gpu: crate::ProcessGpu::default(),
                    service: None,
                })
                .collect(),
            ..Snapshot::default()
        }
    }

    fn values(history: &[Sample]) -> Vec<Option<f64>> {
        history.iter().map(|sample| sample.value).collect()
    }

    #[test]
    fn every_process_of_a_sample_is_kept_once_and_an_unmeasured_reading_is_a_gap() {
        let mut recent = Recent::default();
        for sequence in 1..=3 {
            let snapshot = sample(sequence, &[10, 20]);
            recent.record(&snapshot, Keep::Everyone);
            recent.record(&snapshot, Keep::Everyone);
        }
        assert_eq!(
            values(&recent.process(key(10), ProcessMetric::Cpu)),
            [Some(11.), Some(12.), Some(13.)]
        );
        assert_eq!(
            values(&recent.process(key(20), ProcessMetric::Memory)),
            [Some(20480.), None, Some(20480.)]
        );
        let times: Vec<u64> = recent
            .process(key(20), ProcessMetric::Cpu)
            .iter()
            .map(|sample| sample.time_millis)
            .collect();
        assert_eq!(times, [1_000, 2_000, 3_000]);
    }

    #[test]
    fn a_process_that_ended_and_one_no_longer_named_are_forgotten() {
        let mut recent = Recent::default();
        recent.record(&sample(1, &[10, 20]), Keep::Everyone);
        recent.record(&sample(2, &[10]), Keep::Everyone);
        assert!(recent.process(key(20), ProcessMetric::Cpu).is_empty());
        assert_eq!(recent.process(key(10), ProcessMetric::Cpu).len(), 2);
        // Only one is named: the other goes, and naming another on the same sample starts it at that sample.
        let third = sample(3, &[10, 30]);
        recent.record(&third, Keep::Only(Some(key(10))));
        assert_eq!(recent.process(key(10), ProcessMetric::Cpu).len(), 3);
        recent.record(&third, Keep::Only(Some(key(30))));
        assert!(recent.process(key(10), ProcessMetric::Cpu).is_empty());
        assert_eq!(
            values(&recent.process(key(30), ProcessMetric::Cpu)),
            [Some(33.)]
        );
        recent.record(&third, Keep::Only(None));
        assert!(recent.process(key(30), ProcessMetric::Cpu).is_empty());
    }

    #[test]
    fn no_more_than_the_last_samples_are_kept_and_a_clock_set_back_starts_again() {
        let mut recent = Recent::default();
        for sequence in 1..=(SAMPLES as u64 + 5) {
            recent.record(&sample(sequence, &[10]), Keep::Everyone);
        }
        let history = recent.process(key(10), ProcessMetric::Cpu);
        assert_eq!(history.len(), SAMPLES);
        assert_eq!(history[0].value, Some(16.));
        let mut earlier = sample(SAMPLES as u64 + 6, &[10]);
        earlier.unix_millis = 5;
        recent.record(&earlier, Keep::Everyone);
        assert_eq!(recent.process(key(10), ProcessMetric::Cpu).len(), 1);
    }
}
