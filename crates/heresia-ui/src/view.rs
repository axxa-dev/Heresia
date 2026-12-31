//! Cached index projection: sorting never clones process rows.
use crate::locale::t;
use heresia_core::{Application, ProcessRow, Snapshot};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    Manual,
    State,
    Name,
    Pid,
    #[default]
    Cpu,
    Memory,
    Io,
    Gpu,
    GpuMemory,
    Read,
    Write,
    Parent,
    Uptime,
    Threads,
}

pub(crate) fn gpu_note() -> &'static str {
    t!(
        "Per-process DRM accounting: GPU % is the busiest engine; GPU memory is resident buffers across video and system memory. Shared buffers can be counted in more than one process. Unsupported drivers or denied access show Unavailable."
    )
}

/// Process uptime from the snapshot clock; unknown or future start times stay unavailable.
pub(crate) fn process_uptime(start: u64, sampled_millis: u64) -> Option<String> {
    let elapsed = (start != 0)
        .then_some(sampled_millis / 1000)?
        .checked_sub(start)?;
    Some(format!(
        "{}d {:02}:{:02}:{:02}",
        elapsed / 86_400,
        elapsed / 3600 % 24,
        elapsed / 60 % 60,
        elapsed % 60
    ))
}

/// Flat projection kept for its unit tests; the application and the benchmark project through `projection::project`.
#[cfg(test)]
pub fn project(
    snapshot: &Snapshot,
    search: &str,
    sort: Sort,
    descending: bool,
    out: &mut Vec<usize>,
) {
    out.clear();
    let query = search.trim().to_lowercase();
    let pid = query.parse::<u32>().ok();
    out.extend(
        snapshot
            .processes
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                query.is_empty()
                    || pid.map_or_else(
                        || p.name.to_lowercase().contains(&query),
                        |pid| p.key.pid == pid,
                    )
            })
            .map(|(i, _)| i),
    );
    out.sort_unstable_by(|&a, &b| {
        compare(
            &snapshot.processes[a],
            &snapshot.processes[b],
            sort,
            descending,
        )
    });
}

/// Shared sibling ordering; identity breaks equal values deterministically.
pub(crate) fn compare(a: &ProcessRow, b: &ProcessRow, sort: Sort, descending: bool) -> Ordering {
    compare_rows((a, None), (b, None), sort, descending)
}

pub(crate) fn compare_rows(
    (a, a_app): (&ProcessRow, Option<&Application>),
    (b, b_app): (&ProcessRow, Option<&Application>),
    sort: Sort,
    descending: bool,
) -> Ordering {
    let a_usage = a_app.and_then(|app| app.usage.as_ref());
    let b_usage = b_app.and_then(|app| app.usage.as_ref());
    let a_gpu = a_app.map_or(a.gpu.percent, |_| {
        a_usage.and_then(|usage| usage.gpu_percent)
    });
    let b_gpu = b_app.map_or(b.gpu.percent, |_| {
        b_usage.and_then(|usage| usage.gpu_percent)
    });
    let a_gpu_mem = a_app.map_or(a.gpu.memory_bytes, |_| {
        a_usage.and_then(|usage| usage.gpu_memory_bytes)
    });
    let b_gpu_mem = b_app.map_or(b.gpu.memory_bytes, |_| {
        b_usage.and_then(|usage| usage.gpu_memory_bytes)
    });
    let a_read = a_usage.map_or(a.read_bytes, |usage| usage.read_bytes);
    let b_read = b_usage.map_or(b.read_bytes, |usage| usage.read_bytes);
    let a_write = a_usage.map_or(a.write_bytes, |usage| usage.write_bytes);
    let b_write = b_usage.map_or(b.write_bytes, |usage| usage.write_bytes);
    let direction = |order: Ordering| if descending { order.reverse() } else { order };
    let order = match sort {
        Sort::Manual => Ordering::Equal,
        Sort::State => direction(a.status.cmp(&b.status)),
        Sort::Name => direction(
            a_app
                .map_or(a.name.as_str(), |app| app.name.as_str())
                .cmp(b_app.map_or(b.name.as_str(), |app| app.name.as_str())),
        ),
        Sort::Cpu => direction(
            a_usage
                .map_or(a.cpu_percent, |usage| usage.cpu_percent)
                .total_cmp(&b_usage.map_or(b.cpu_percent, |usage| usage.cpu_percent)),
        ),
        Sort::Memory => measured(
            a_app.map_or(a.memory_bytes, |_| a_usage?.memory_bytes),
            b_app.map_or(b.memory_bytes, |_| b_usage?.memory_bytes),
            |a, b| direction(a.cmp(&b)),
        ),
        Sort::Gpu => measured(a_gpu, b_gpu, |a, b| direction(a.total_cmp(&b))),
        Sort::GpuMemory => measured(a_gpu_mem, b_gpu_mem, |a, b| direction(a.cmp(&b))),
        Sort::Threads => measured(
            a_app.map_or_else(|| a.thread_count.map(u64::from), |_| a_usage?.thread_count),
            b_app.map_or_else(|| b.thread_count.map(u64::from), |_| b_usage?.thread_count),
            |a, b| direction(a.cmp(&b)),
        ),
        Sort::Read => measured(a_read, b_read, |a, b| direction(a.cmp(&b))),
        Sort::Write => measured(a_write, b_write, |a, b| direction(a.cmp(&b))),
        Sort::Io => measured(
            a_read
                .zip(a_write)
                .map(|(read, write)| read.saturating_add(write)),
            b_read
                .zip(b_write)
                .map(|(read, write)| read.saturating_add(write)),
            |a, b| direction(a.cmp(&b)),
        ),
        Sort::Pid => measured(
            a_app.is_none().then_some(a.key.pid),
            b_app.is_none().then_some(b.key.pid),
            |a, b| direction(a.cmp(&b)),
        ),
        Sort::Parent => measured(
            a_app.is_none().then_some(a.parent_pid),
            b_app.is_none().then_some(b.parent_pid),
            |a, b| direction(a.cmp(&b)),
        ),
        Sort::Uptime => measured(
            a_app.is_none().then_some(a.key.start_time),
            b_app.is_none().then_some(b.key.start_time),
            |a, b| direction(b.cmp(&a)),
        ),
    };
    order.then_with(|| a.key.cmp(&b.key))
}

fn measured<T>(a: Option<T>, b: Option<T>, cmp: impl FnOnce(T, T) -> Ordering) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => cmp(a, b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

pub fn bytes(value: u64) -> String {
    if value >= 1024 * 1024 * 1024 {
        t!(
            "{value} GiB",
            value = format_args!("{:.1}", value as f64 / (1024.0 * 1024.0 * 1024.0))
        )
    } else if value >= 1024 * 1024 {
        t!(
            "{value} MiB",
            value = format_args!("{:.1}", value as f64 / (1024.0 * 1024.0))
        )
    } else if value >= 1024 {
        t!(
            "{value} KiB",
            value = format_args!("{:.1}", value as f64 / 1024.0)
        )
    } else {
        format!("{value} B")
    }
}
pub fn synthetic(count: usize) -> Snapshot {
    Snapshot {
        sequence: 1,
        cpu_ready: true,
        processes: (0..count)
            .map(|i| ProcessRow {
                key: heresia_core::ProcessKey {
                    pid: u32::try_from(i + 1).unwrap_or(u32::MAX),
                    start_time: 1,
                },
                parent_pid: None,
                name: format!("benchmark-process-{i:05}"),
                cpu_percent: (i % 100) as f32,
                memory_bytes: Some((i as u64) * 4096),
                thread_count: None,
                read_bytes: Some(0),
                write_bytes: Some(0),
                status: t!("Running").into(),
                executable: None,
                context: heresia_core::ProcessContext::Unknown,
                gpu: heresia_core::ProcessGpu::default(),
                service: None,
            })
            .collect(),
        ..Snapshot::default()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resident_memory_sort_keeps_unknown_after_measured_zero_in_both_directions() {
        let mut samples = serde_json::to_value(synthetic(3)).unwrap();
        samples["processes"][0]["memory_bytes"] = serde_json::Value::Null;
        samples["processes"][1]["memory_bytes"] = serde_json::json!(0);
        let snapshot = serde_json::from_value(samples).unwrap();
        let mut rows = Vec::new();
        project(&snapshot, "", Sort::Memory, false, &mut rows);
        assert_eq!(rows, [1, 2, 0]);
        project(&snapshot, "", Sort::Memory, true, &mut rows);
        assert_eq!(rows, [2, 1, 0]);
    }

    #[test]
    fn gpu_sort_uses_process_values_and_keeps_unknown_last() {
        let mut snapshot = synthetic(3);
        snapshot.processes[0].gpu.percent = Some(70.0);
        snapshot.processes[1].gpu.percent = Some(20.0);
        snapshot.processes[1].gpu.memory_bytes = Some(4096);
        snapshot.processes[0].gpu.memory_bytes = Some(1024);
        let mut rows = Vec::new();
        project(&snapshot, "", Sort::Gpu, true, &mut rows);
        assert_eq!(rows, [0, 1, 2]);
        project(&snapshot, "", Sort::Gpu, false, &mut rows);
        assert_eq!(rows, [1, 0, 2]);
        project(&snapshot, "", Sort::GpuMemory, true, &mut rows);
        assert_eq!(rows, [1, 0, 2]);
    }
    #[test]
    fn filters_pid_and_orders_real_rows_without_copying() {
        let snapshot = synthetic(200);
        let mut rows = Vec::new();
        project(&snapshot, "137", Sort::Cpu, true, &mut rows);
        assert_eq!(rows, [136]);
        project(&snapshot, "", Sort::Memory, true, &mut rows);
        assert_eq!(rows[0], 199);
        assert_eq!(rows[199], 0);
        project(
            &snapshot,
            "BENCHMARK-PROCESS-001",
            Sort::Pid,
            false,
            &mut rows,
        );
        assert_eq!(rows.len(), 100);
        assert_eq!(rows[0], 100);
    }
    #[test]
    fn process_identity_distinguishes_pid_reuse() {
        let a = heresia_core::ProcessKey {
            pid: 7,
            start_time: 100,
        };
        let b = heresia_core::ProcessKey {
            pid: 7,
            start_time: 101,
        };
        assert_ne!(a, b);
    }
}
