//! Questions about the past: what some measurements were over a time, where nothing was recorded, when the
//! machine was under load, and which processes used the most at a moment or over an interval.
//!
//! An answer is made of the days on disk that the time asked about touches and of the frames kept in memory. It
//! is bounded whatever is asked: so many measurements, so many points, so many processes.
use super::{
    frames::{Frame, Names, Series},
    log,
};
use crate::ProcessKey;
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path};

/// The measurements one question may ask for, and those it may watch for load.
pub const MOST_TRACES: usize = 64;
/// The points one trace may have.
pub const MOST_POINTS: usize = 1024;
/// The load events one answer holds: the most recent ones.
pub const MOST_EVENTS: usize = 256;
/// The processes one answer lists.
pub const MOST_PROCESSES: usize = 512;
/// A load shorter than this is not an event.
const EVENT_MILLIS: u64 = 30_000;
/// The share of its maximum from which a measurement counts as under load.
const LOAD: f64 = 0.9;
/// How far from a moment a list of processes may be taken and still be given for it.
const NEAR_MILLIS: u64 = 90_000;

/// What is asked about the time from `from_millis` to `to_millis`, in milliseconds since the Unix epoch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Query {
    pub from_millis: u64,
    pub to_millis: u64,
    /// The measurements to trace, by identifier.
    pub metrics: Vec<String>,
    /// How many points each trace has.
    pub points: u16,
    /// The measurements whose times of load are wanted.
    pub watch: Vec<String>,
    /// The processes of this time: a moment when its two ends are equal.
    pub processes: Option<(u64, u64)>,
}

/// One measurement over the time asked about.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    pub series: Series,
    /// Mean and highest value of each point's time; `None` where nothing was recorded of it.
    pub points: Vec<Option<(f32, f32)>>,
}

/// A time a watched measurement stayed at or above nine tenths of its maximum.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub metric: String,
    pub device: String,
    pub name: String,
    pub from_millis: u64,
    pub to_millis: u64,
    pub peak: f32,
}

/// One process as it was recorded. `None` is what was not measured.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PastProcess {
    /// Empty when its name was not kept.
    pub name: String,
    pub key: ProcessKey,
    pub cpu: Option<f32>,
    pub memory: Option<f32>,
    pub io: Option<f32>,
    pub gpu: Option<f32>,
    pub gpu_memory: Option<f32>,
}

/// The processes recorded from `from_millis` to `to_millis`: the ones that used the most, not everyone that ran.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Past {
    pub from_millis: u64,
    pub to_millis: u64,
    /// The busiest first.
    pub rows: Vec<PastProcess>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub from_millis: u64,
    pub to_millis: u64,
    /// The time one point covers.
    pub step_millis: u64,
    /// In the order asked; a measurement never recorded in this time is left out.
    pub traces: Vec<Trace>,
    /// The times nothing was recorded, in order.
    pub gaps: Vec<(u64, u64)>,
    /// The oldest first.
    pub events: Vec<Event>,
    /// `None` when none were asked for or none were recorded near the time asked about.
    pub processes: Option<Past>,
    /// The start of the oldest record there is, on disk or in memory.
    pub oldest_millis: Option<u64>,
    /// Whether a day on disk could not be read whole.
    pub damaged: bool,
}

#[derive(Clone, Copy, Default)]
struct Bucket {
    sum: f64,
    weight: f64,
    peak: f32,
}

struct Run {
    from: u64,
    to: u64,
    peak: f32,
}

struct Wanted {
    series: Option<Series>,
    /// Empty when it is only watched.
    buckets: Vec<Bucket>,
    watched: bool,
    run: Option<Run>,
}

struct ProcessSum {
    cpu: f64,
    cpu_known: bool,
    memory: f32,
    io: f64,
    io_span: f64,
    gpu: f64,
    gpu_span: f64,
    gpu_memory: f32,
}

/// Takes frames in and makes the answer of them.
struct Collector<'a> {
    query: &'a Query,
    step: u64,
    points: usize,
    wanted: Vec<Wanted>,
    by_id: HashMap<&'a str, usize>,
    covered: Vec<bool>,
    events: Vec<Event>,
    /// For the source being read: its number of a measurement to the place of that measurement here.
    places: Vec<Option<Option<usize>>>,
    epoch: Option<(usize, u64)>,
    /// For a moment: the frame nearest to it that lists processes.
    nearest: Option<(u64, Past)>,
    /// For an interval.
    sums: HashMap<(String, ProcessKey), ProcessSum>,
    inventoried: f64,
    seen: Option<(u64, u64)>,
}

impl<'a> Collector<'a> {
    fn new(query: &'a Query) -> Self {
        let points = usize::from(query.points).clamp(1, MOST_POINTS);
        let span = query.to_millis.saturating_sub(query.from_millis).max(1);
        let step = span.div_ceil(points as u64).max(1);
        let mut wanted: Vec<Wanted> = Vec::new();
        let mut by_id = HashMap::new();
        for (ids, traced) in [(&query.metrics, true), (&query.watch, false)] {
            for id in ids.iter().take(MOST_TRACES) {
                let at = *by_id.entry(id.as_str()).or_insert_with(|| {
                    wanted.push(Wanted {
                        series: None,
                        buckets: Vec::new(),
                        watched: false,
                        run: None,
                    });
                    wanted.len() - 1
                });
                if traced {
                    wanted[at].buckets = vec![Bucket::default(); points];
                } else {
                    wanted[at].watched = true;
                }
            }
        }
        Self {
            query,
            step,
            points,
            wanted,
            by_id,
            covered: vec![false; points],
            events: Vec::new(),
            places: Vec::new(),
            epoch: None,
            nearest: None,
            sums: HashMap::new(),
            inventoried: 0.,
            seen: None,
        }
    }

    /// The points the time from `start` to `end` falls on.
    fn range(&self, start: u64, end: u64) -> std::ops::Range<usize> {
        let from = self.query.from_millis;
        if end <= from || start >= self.query.to_millis.max(from + 1) {
            return 0..0;
        }
        let first = (start.saturating_sub(from) / self.step) as usize;
        let last = ((end - 1 - from) / self.step) as usize;
        first.min(self.points)..(last + 1).min(self.points)
    }

    /// Take in `frame` of the source `source`, whose numbers are those of `names` for as long as `epoch` is the
    /// same.
    fn frame(&mut self, source: usize, epoch: u64, names: &Names, frame: &Frame) {
        if self.epoch != Some((source, epoch)) {
            self.epoch = Some((source, epoch));
            self.places.clear();
        }
        let (start, end) = (
            frame.start_millis,
            frame.end_millis().max(frame.start_millis + 1),
        );
        let range = self.range(start, end);
        let inside = !range.is_empty();
        for point in range.clone() {
            self.covered[point] = true;
        }
        let span = f64::from(frame.span_millis.max(1));
        for value in &frame.values {
            let number = value.metric as usize;
            if self.places.len() <= number {
                self.places.resize(number + 1, None);
            }
            let place = *self.places[number].get_or_insert_with(|| {
                let series = names.series(value.metric)?;
                let place = *self.by_id.get(series.id.as_str())?;
                // The newest description of a measurement is the one an answer gives.
                self.wanted[place].series = Some(series.clone());
                Some(place)
            });
            let Some(place) = place else {
                continue;
            };
            let wanted = &mut self.wanted[place];
            if inside && !wanted.buckets.is_empty() {
                for point in range.clone() {
                    let bucket = &mut wanted.buckets[point];
                    bucket.peak = if bucket.weight == 0. {
                        value.peak
                    } else {
                        bucket.peak.max(value.peak)
                    };
                    bucket.sum += f64::from(value.mean) * span;
                    bucket.weight += span;
                }
            }
            if wanted.watched && inside {
                let loaded = wanted
                    .series
                    .as_ref()
                    .and_then(|series| series.maximum)
                    .is_some_and(|maximum| maximum > 0. && f64::from(value.mean) >= maximum * LOAD);
                // A load goes on through frames that follow one another; a time with no record ends it.
                let follows = wanted.run.as_ref().is_some_and(|run| {
                    start >= run.from && start <= run.to + u64::from(frame.span_millis)
                });
                match (&mut wanted.run, loaded && follows) {
                    (Some(run), true) => {
                        run.to = end;
                        run.peak = run.peak.max(value.peak);
                    }
                    (run, _) => {
                        let ended = run.take();
                        if loaded {
                            *run = Some(Run {
                                from: start,
                                to: end,
                                peak: value.peak,
                            });
                        }
                        if let Some(ended) = ended {
                            close_run(&mut self.events, wanted.series.as_ref(), ended);
                        }
                    }
                }
            }
        }
        self.seen = Some(match self.seen {
            Some((first, last)) => (first.min(start), last.max(end)),
            None => (start, end),
        });
        let Some((from, to)) = self.query.processes else {
            return;
        };
        if frame.processes.is_empty() {
            return;
        }
        if from >= to {
            let distance = if from < start {
                start - from
            } else {
                from.saturating_sub(end - 1)
            };
            if distance <= NEAR_MILLIS
                && self
                    .nearest
                    .as_ref()
                    .is_none_or(|(nearest, _)| distance <= *nearest)
            {
                self.nearest = Some((
                    distance,
                    Past {
                        from_millis: start,
                        to_millis: end,
                        rows: frame
                            .processes
                            .iter()
                            .take(MOST_PROCESSES)
                            .map(|process| PastProcess {
                                name: names.name(process.name).to_owned(),
                                key: process.key,
                                cpu: known(process.cpu),
                                memory: known(process.memory),
                                io: known(process.io),
                                gpu: known(process.gpu),
                                gpu_memory: known(process.gpu_memory),
                            })
                            .collect(),
                    },
                ));
            }
        } else if start < to && end > from {
            self.inventoried += span;
            for process in &frame.processes {
                // Bounded by what is asked of it: a long interval lists many short processes.
                if self.sums.len() >= 16 * MOST_PROCESSES {
                    break;
                }
                let sum = self
                    .sums
                    .entry((names.name(process.name).to_owned(), process.key))
                    .or_insert(ProcessSum {
                        cpu: 0.,
                        cpu_known: false,
                        memory: f32::NAN,
                        io: 0.,
                        io_span: 0.,
                        gpu: 0.,
                        gpu_span: 0.,
                        gpu_memory: f32::NAN,
                    });
                if !process.cpu.is_nan() {
                    sum.cpu += f64::from(process.cpu) * span;
                    sum.cpu_known = true;
                }
                if !process.io.is_nan() {
                    sum.io += f64::from(process.io) * span;
                    sum.io_span += span;
                }
                if !process.gpu.is_nan() {
                    sum.gpu += f64::from(process.gpu) * span;
                    sum.gpu_span += span;
                }
                for (kept, value) in [
                    (&mut sum.memory, process.memory),
                    (&mut sum.gpu_memory, process.gpu_memory),
                ] {
                    if !value.is_nan() && (kept.is_nan() || value > *kept) {
                        *kept = value;
                    }
                }
            }
        }
    }

    fn finish(mut self, oldest_millis: Option<u64>, damaged: bool) -> Answer {
        for wanted in &mut self.wanted {
            if let Some(run) = wanted.run.take() {
                close_run(&mut self.events, wanted.series.as_ref(), run);
            }
        }
        self.events.sort_by_key(|event| event.from_millis);
        if self.events.len() > MOST_EVENTS {
            self.events.drain(..self.events.len() - MOST_EVENTS);
        }
        let mut gaps = Vec::new();
        let mut open: Option<usize> = None;
        let from = self.query.from_millis;
        let to = self.query.to_millis.max(from);
        for point in 0..=self.points {
            let empty = point < self.points && !self.covered[point];
            match (open, empty) {
                (None, true) => open = Some(point),
                (Some(first), false) => {
                    let start = from + first as u64 * self.step;
                    let end = (from + point as u64 * self.step).min(to);
                    if start < end {
                        gaps.push((start, end));
                    }
                    open = None;
                }
                _ => {}
            }
        }
        let processes = match self.query.processes {
            Some((from, to)) if from < to && !self.sums.is_empty() => {
                let inventoried = self.inventoried.max(1.);
                let mut rows: Vec<PastProcess> = self
                    .sums
                    .into_iter()
                    .map(|((name, key), sum)| PastProcess {
                        name,
                        key,
                        // Over the whole time that listed processes: one that ran for a part of it used the
                        // machine for that part only.
                        cpu: sum.cpu_known.then(|| (sum.cpu / inventoried) as f32),
                        memory: known(sum.memory),
                        io: (sum.io_span > 0.).then(|| (sum.io / sum.io_span) as f32),
                        gpu: (sum.gpu_span > 0.).then(|| (sum.gpu / sum.gpu_span) as f32),
                        gpu_memory: known(sum.gpu_memory),
                    })
                    .collect();
                rows.sort_by(|a, b| {
                    b.cpu
                        .unwrap_or(-1.)
                        .total_cmp(&a.cpu.unwrap_or(-1.))
                        .then(a.key.cmp(&b.key))
                });
                rows.truncate(MOST_PROCESSES);
                Some(Past {
                    from_millis: from,
                    to_millis: to,
                    rows,
                })
            }
            _ => self.nearest.map(|(_, past)| past),
        };
        Answer {
            from_millis: from,
            to_millis: to,
            step_millis: self.step,
            traces: self
                .wanted
                .into_iter()
                .filter(|wanted| !wanted.buckets.is_empty())
                .filter_map(|wanted| {
                    Some(Trace {
                        series: wanted.series?,
                        points: wanted
                            .buckets
                            .into_iter()
                            .map(|bucket| {
                                (bucket.weight > 0.)
                                    .then(|| ((bucket.sum / bucket.weight) as f32, bucket.peak))
                            })
                            .collect(),
                    })
                })
                .collect(),
            gaps,
            events: self.events,
            processes,
            oldest_millis: match (oldest_millis, self.seen) {
                (Some(oldest), Some((first, _))) => Some(oldest.min(first)),
                (oldest, seen) => oldest.or(seen.map(|(first, _)| first)),
            },
            damaged,
        }
    }
}

fn known(value: f32) -> Option<f32> {
    (!value.is_nan()).then_some(value)
}

fn close_run(events: &mut Vec<Event>, series: Option<&Series>, run: Run) {
    let Some(series) = series else {
        return;
    };
    if run.to.saturating_sub(run.from) >= EVENT_MILLIS {
        events.push(Event {
            metric: series.id.clone(),
            device: series.device.clone(),
            name: series.name.clone(),
            from_millis: run.from,
            to_millis: run.to,
            peak: run.peak,
        });
        // Many more than an answer holds are never kept while reading.
        if events.len() > 4 * MOST_EVENTS {
            events.drain(..2 * MOST_EVENTS);
        }
    }
}

/// The newest frames there are, kept in memory.
#[derive(Clone, Copy)]
pub struct Memory<'a> {
    /// What the numbers of `frames` refer to.
    pub names: &'a Names,
    /// In the order of time; those the question is about are enough.
    pub frames: &'a [Frame],
    /// The start of the oldest frame memory holds, whether or not it is among `frames`: nothing from then on is
    /// read from the disk. `None` when memory holds nothing.
    pub start_millis: Option<u64>,
}

/// Answer `query` from the days kept in `folder`, if there is one, and from the frames in `memory`.
pub fn answer(query: &Query, folder: Option<&Path>, memory: Option<Memory>) -> Answer {
    let mut collector = Collector::new(query);
    let memory_start = memory.and_then(|memory| memory.start_millis);
    // What memory holds is not read again from the disk.
    let disk_end = memory_start.unwrap_or(u64::MAX).min(query.to_millis);
    // A list of processes for a moment may come from a little before or after it.
    let reach = query.processes.map_or(0, |_| NEAR_MILLIS);
    let mut oldest = memory_start;
    let mut damaged = false;
    if let Some(folder) = folder {
        match log::days(folder) {
            Ok(days) => {
                if let Some(first) = days.first() {
                    let start = log::day_start(first.day);
                    oldest = Some(oldest.map_or(start, |oldest| oldest.min(start)));
                }
                let first = log::day_of(query.from_millis.saturating_sub(reach));
                let last = log::day_of(query.to_millis.saturating_add(reach));
                for (source, file) in days
                    .iter()
                    .filter(|file| (first..=last).contains(&file.day))
                    .enumerate()
                {
                    let read = log::read(&file.path, |scope, frame| {
                        if frame.start_millis < disk_end.saturating_add(reach) {
                            collector.frame(source + 1, scope.epoch, scope.names, &frame);
                        }
                    });
                    damaged |= !matches!(read, Ok(ending) if !ending.damaged);
                }
            }
            Err(_) => damaged = true,
        }
    }
    if let Some(memory) = memory {
        for frame in memory.frames {
            collector.frame(0, 0, memory.names, frame);
        }
    }
    collector.finish(oldest, damaged)
}

#[cfg(test)]
mod tests {
    use super::super::frames::{
        Aggregator, Ring,
        tests::{catalog, inventory},
    };
    use super::*;
    use crate::history::log::Journal;

    /// Everything `ring` holds, as memory.
    fn held<'a>(names: &'a Names, frames: &'a [Frame]) -> Option<Memory<'a>> {
        Some(Memory {
            names,
            frames,
            start_millis: frames.first().map(|frame| frame.start_millis),
        })
    }

    /// Record from `from_second` for `seconds`, the processor at `cpu` of a hundred.
    fn record(
        aggregator: &mut Aggregator,
        from_second: u64,
        seconds: u64,
        cpu: impl Fn(u64) -> f64,
    ) -> Vec<Frame> {
        let mut frames = Vec::new();
        for second in (from_second..from_second + seconds).step_by(5) {
            let rows = [
                (1, "worker", cpu(second) as f32, 100 + second),
                (2, "idle", 0.5, 5),
            ];
            frames.extend(aggregator.accept(
                &catalog(second * 1000, cpu(second), Some(200.)),
                Some(&inventory(second * 1000, &rows)),
                5000,
            ));
        }
        frames.extend(aggregator.close());
        frames
    }

    fn query(from: u64, to: u64, points: u16) -> Query {
        Query {
            from_millis: from * 1000,
            to_millis: to * 1000,
            metrics: vec!["cpu/utilization".into(), "never/recorded".into()],
            points,
            watch: vec!["cpu/utilization".into()],
            processes: None,
        }
    }

    #[test]
    fn a_trace_has_means_and_peaks_where_there_are_records_and_gaps_where_there_are_none() {
        let mut aggregator = Aggregator::new(4, &[]);
        let mut ring = Ring::new(u64::MAX);
        // Two minutes recorded, three not, one recorded.
        for (from, seconds) in [(0, 120), (300, 60)] {
            for frame in record(&mut aggregator, from, seconds, |second| {
                if second < 60 {
                    20.
                } else {
                    40. + (second % 10) as f64
                }
            }) {
                ring.push(frame);
            }
        }
        let kept = ring.between(0, u64::MAX);
        let answer = answer(&query(0, 360, 6), None, held(aggregator.names(), &kept));
        assert_eq!(answer.step_millis, 60_000);
        assert_eq!(
            answer.traces.len(),
            1,
            "what was never recorded has no trace"
        );
        assert_eq!(answer.traces[0].series.id, "cpu/utilization");
        assert_eq!(
            answer.traces[0].points,
            [
                Some((20., 20.)),
                Some((42.5, 45.)),
                None,
                None,
                None,
                Some((42.5, 45.))
            ]
        );
        assert_eq!(answer.gaps, [(120_000, 300_000)]);
        assert_eq!(answer.oldest_millis, Some(0));
        assert!(answer.events.is_empty() && !answer.damaged);
        // Finer than the frames: every point a frame covers has its value, and there is no gap between frames.
        let fine = super::answer(&query(0, 10, 10), None, held(aggregator.names(), &kept));
        assert!(
            fine.traces[0]
                .points
                .iter()
                .all(|point| *point == Some((20., 20.)))
        );
        assert!(fine.gaps.is_empty());
    }

    #[test]
    fn a_sustained_load_is_an_event_and_a_short_one_or_one_across_a_gap_is_not() {
        let mut aggregator = Aggregator::new(4, &[]);
        let mut ring = Ring::new(u64::MAX);
        let load = |second: u64| match second {
            // Forty seconds of load, ten of rest, twenty of load: only the first is long enough.
            100..140 => 95.,
            150..170 => 99.,
            // Twenty seconds before a gap and twenty after it are two short loads, not one long one.
            280..300 => 97.,
            _ => 10.,
        };
        for (from, seconds) in [(0, 300), (600, 100)] {
            for frame in record(&mut aggregator, from, seconds, |second| {
                if (600..620).contains(&second) {
                    97.
                } else {
                    load(second)
                }
            }) {
                ring.push(frame);
            }
        }
        let kept = ring.between(0, u64::MAX);
        let answer = answer(&query(0, 700, 70), None, held(aggregator.names(), &kept));
        assert_eq!(
            answer.events,
            [Event {
                metric: "cpu/utilization".into(),
                device: "CPU".into(),
                name: "Utilization".into(),
                from_millis: 100_000,
                to_millis: 140_000,
                peak: 95.,
            }]
        );
    }

    #[test]
    fn the_processes_of_a_moment_are_those_of_the_nearest_frame_and_of_an_interval_their_means() {
        let mut aggregator = Aggregator::new(4, &[]);
        let mut ring = Ring::new(u64::MAX);
        for frame in record(
            &mut aggregator,
            0,
            60,
            |second| if second < 30 { 10. } else { 50. },
        ) {
            ring.push(frame);
        }
        let kept = ring.between(0, u64::MAX);
        let memory = held(aggregator.names(), &kept);
        let mut moment = query(0, 60, 6);
        moment.processes = Some((42_000, 42_000));
        let past = answer(&moment, None, memory).processes.unwrap();
        assert_eq!((past.from_millis, past.to_millis), (40_000, 45_000));
        assert_eq!(past.rows[0].name, "worker");
        assert_eq!(
            (past.rows[0].cpu, past.rows[0].memory),
            (Some(50.), Some(140.))
        );
        assert_eq!(past.rows[1].io, None);
        // A moment a minute after the last record is still answered from it; one long after is not.
        moment.processes = Some((120_000, 120_000));
        assert_eq!(
            answer(&moment, None, memory).processes.unwrap().from_millis,
            55_000
        );
        moment.processes = Some((900_000, 900_000));
        assert_eq!(answer(&moment, None, memory).processes, None);
        let mut interval = query(0, 60, 6);
        interval.processes = Some((20_000, 40_000));
        let past = answer(&interval, None, memory).processes.unwrap();
        assert_eq!((past.from_millis, past.to_millis), (20_000, 40_000));
        assert_eq!(past.rows.len(), 2);
        assert_eq!(
            (past.rows[0].cpu, past.rows[0].memory),
            (Some(30.), Some(135.))
        );
    }

    #[test]
    fn the_disk_answers_for_what_memory_no_longer_holds_and_is_not_read_twice() {
        let folder = tempfile::tempdir().unwrap();
        let mut aggregator = Aggregator::new(4, &[]);
        let mut ring = Ring::new(60_000);
        let mut journal = Journal::open(folder.path()).unwrap();
        // The end of one day and the start of the next.
        let midnight = 86_400;
        for frame in record(&mut aggregator, midnight - 120, 240, |second| {
            if second < midnight { 20. } else { 60. }
        }) {
            journal.append(aggregator.names(), &frame).unwrap();
            ring.push(frame);
        }
        drop(journal);
        assert_eq!(log::days(folder.path()).unwrap().len(), 2);
        assert_eq!(ring.start_millis(), Some((midnight + 60) * 1000));
        let kept = ring.between(0, u64::MAX);
        let memory = held(aggregator.names(), &kept);
        let asked = query(midnight - 120, midnight + 120, 4);
        let whole = answer(&asked, Some(folder.path()), memory);
        assert_eq!(
            whole.traces[0].points,
            [
                Some((20., 20.)),
                Some((20., 20.)),
                Some((60., 60.)),
                Some((60., 60.))
            ]
        );
        assert!(whole.gaps.is_empty() && !whole.damaged);
        assert_eq!(whole.oldest_millis, Some(0));
        // Memory alone knows only its last minute; the disk alone knows everything written.
        let recent = answer(&asked, None, memory);
        assert_eq!(
            recent.gaps,
            [((midnight - 120) * 1000, (midnight + 60) * 1000)]
        );
        assert_eq!(
            answer(&asked, Some(folder.path()), None).traces,
            whole.traces
        );
        // A day that ends in the middle of a record is read up to there; one with a wrong byte inside is also
        // said to be damaged.
        let first = &log::days(folder.path()).unwrap()[0];
        let bytes = std::fs::read(&first.path).unwrap();
        std::fs::write(&first.path, &bytes[..bytes.len() - 3]).unwrap();
        let torn = answer(&asked, Some(folder.path()), memory);
        assert!(!torn.damaged);
        assert_eq!(torn.traces[0].points[0], Some((20., 20.)));
        let mut wrong = bytes.clone();
        let middle = wrong.len() / 2;
        wrong[middle] ^= 1;
        std::fs::write(&first.path, &wrong).unwrap();
        assert!(answer(&asked, Some(folder.path()), memory).damaged);
    }

    #[test]
    fn an_answer_is_bounded_whatever_is_asked() {
        let ring = Ring::new(u64::MAX);
        let names = Names::default();
        let asked = Query {
            from_millis: 5,
            to_millis: 1,
            metrics: (0..1000).map(|index| format!("m/{index}")).collect(),
            points: u16::MAX,
            watch: Vec::new(),
            processes: Some((9, 3)),
        };
        let answer = answer(&asked, None, held(&names, &ring.between(0, u64::MAX)));
        assert!(answer.traces.is_empty() && answer.processes.is_none());
        assert_eq!((answer.from_millis, answer.to_millis), (5, 5));
        assert_eq!(answer.gaps, []);
    }
}
