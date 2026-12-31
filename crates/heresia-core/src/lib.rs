//! System sampling, static executable evidence and explicit process, service and container control.
//!
//! Snapshots exclude command lines, environments and account identities. Explicit
//! process-detail queries return bounded, redacted arguments. Execution scope is
//! derived without retaining cgroup paths; static imports are declarations, not calls.
#[cfg(any(target_os = "android", test))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod android;
#[cfg(any(target_os = "android", all(test, target_os = "linux")))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod android_hardware;
#[cfg(any(target_os = "android", all(test, unix)))]
mod android_services;
mod apps;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod bounded;
mod collector;
pub mod containers;
mod demand;
#[cfg(target_os = "linux")]
mod desktop_apps;
#[cfg(target_os = "linux")]
mod desktop_icons;
mod device;
mod hardware;
#[cfg(any(target_os = "android", all(test, unix)))]
pub mod helper;
pub mod history;
mod inspect;
pub mod installed;
mod monitor;
#[cfg(any(target_os = "android", test))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod network;
pub mod performance;
mod process_context;
mod process_control;
pub use process_control::{
    ControlReport, ProcessAction, ProcessPriority, control_process, current_priority, set_priority,
};
mod process_details;
mod process_general;
mod process_gpu;
pub use process_gpu::ProcessGpu;
mod service_link;
mod services;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod stagger;
pub mod window_target;
#[cfg(any(windows, test))]
mod windows_handles;

#[cfg(target_os = "android")]
pub use android::{Described, describe_packages, package_of};
pub use apps::{
    Application, ApplicationIcon, ApplicationUsage, Applications, Launcher, WindowSource,
};
pub use collector::Collector;
pub use demand::{Coverage, Demand};
pub use device::{DeviceInfo, device_info};
pub use hardware::{Drive, Gpu, Hardware, Sensor, SensorKind};
pub use inspect::{CoreError, MAX_EXECUTABLE_BYTES, inspect_executable, sha256_file};
pub use monitor::{Monitor, SamplingMode};
pub use process_context::ProcessContext;
pub use process_details::{
    DetailEntry, DetailKind, ProcessDetails, ProcessGeneral, process_details,
};
pub use process_general::{ProcessPublisher, process_publisher};
pub use service_link::{
    AppFacts, Evidence, Joined, LinkSource, LinkState, LinkedService, MAX_LINKS, ServiceLink,
    ServiceMap, Suggestion, app_facts, apply_join, join_plan, link_state, linked_apps,
    linked_services, remove_link, set_link, suggest, suggestions_for_app, suggestions_for_service,
};
pub use services::{
    SERVICE_UNKNOWN, ServiceAction, ServiceCommand, ServiceDetails, ServiceId, ServiceRow,
    ServiceScope, control_service, service_details, service_executables, services,
};

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Process identity, including its start time to distinguish reused PIDs.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessKey {
    /// Operating-system process identifier.
    pub pid: u32,
    /// Process start time in seconds since the Unix epoch.
    pub start_time: u64,
}

/// Read-only measurements and executable location for one process.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProcessRow {
    /// Stable process identity within this sample.
    pub key: ProcessKey,
    /// Parent PID when exposed by the operating system.
    pub parent_pid: Option<u32>,
    /// Operating-system process name, not a command line.
    pub name: String,
    /// Percentage of the whole machine, normalized by logical CPU count.
    pub cpu_percent: f32,
    /// Resident memory in bytes, or `None` when it could not be measured.
    pub memory_bytes: Option<u64>,
    /// Number of threads in this process; unknown if the platform cannot observe it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_count: Option<u32>,
    /// Bytes read since the previous process refresh; `None` when this process's I/O was
    /// not measured in this sample (not on screen, or the OS did not allow it).
    pub read_bytes: Option<u64>,
    /// Bytes written since the previous process refresh; `None` when not measured.
    pub write_bytes: Option<u64>,
    /// Operating-system status rendered for display.
    pub status: String,
    /// On-disk executable path when accessible; not a live-memory image.
    pub executable: Option<PathBuf>,
    /// OS execution scope, without exposing account identities.
    #[serde(default)]
    pub context: ProcessContext,
    /// Per-process GPU accounting; unknown when the driver does not expose it.
    #[serde(default)]
    pub gpu: ProcessGpu,
    /// The service this process runs in (a systemd cgroup leaf), when the platform names it in
    /// the sample. Windows names services only by process id: join the service list instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<ServiceId>,
}

/// Whether this snapshot refreshed the process inventory and its counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessSample {
    /// Processes and system totals share a sampling interval.
    #[default]
    AlongsideSystem,
    /// Process deltas cover a different interval from system deltas.
    SeparateInterval {
        /// Milliseconds since the previous process collection began.
        interval_millis: u64,
    },
    /// System totals were sampled without refreshing any process data.
    Skipped,
}

impl ProcessSample {
    fn is_alongside_system(&self) -> bool {
        *self == Self::AlongsideSystem
    }
}

/// Immutable, serializable system sample; byte values are not rates.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Snapshot {
    /// Monotonically increasing sample number within one collector.
    pub sequence: u64,
    /// Sample timestamp in milliseconds since the Unix epoch.
    pub unix_millis: u64,
    /// Time spent collecting the sample, in microseconds.
    pub collection_micros: u64,
    /// False until two CPU measurements separated by sysinfo's minimum interval.
    /// Per-process values for newly appearing processes still start at zero.
    pub cpu_ready: bool,
    /// Whole-machine CPU utilization percentage.
    pub cpu_percent: f32,
    /// Utilization percentage for each logical CPU.
    pub per_cpu: Vec<f32>,
    /// Physical memory currently used, in bytes.
    pub memory_used: u64,
    /// Total physical memory, in bytes.
    pub memory_total: u64,
    /// Swap currently used, in bytes.
    pub swap_used: u64,
    /// Total swap capacity, in bytes.
    pub swap_total: u64,
    /// Current process measurements; empty when this tick skipped the inventory.
    pub processes: Vec<ProcessRow>,
    /// Per-interface network deltas.
    pub networks: Vec<NetworkRow>,
    /// Mounted-disk capacity measurements.
    pub disks: Vec<DiskRow>,
    /// Window ownership evidence; absence is not proof that a process has no UI.
    #[serde(default)]
    pub applications: Applications,
    /// Process collection timing; omitted from serialized ordinary full snapshots.
    #[serde(default, skip_serializing_if = "ProcessSample::is_alongside_system")]
    pub process_sample: ProcessSample,
    /// How widely per-process I/O was measured in this sample. Totals over all processes
    /// mean something only when this is `All`.
    #[serde(default)]
    pub io_coverage: Coverage,
    /// Milliseconds since the preceding system collection; not necessarily
    /// the interval of the per-process I/O deltas.
    #[serde(default)]
    pub interval_millis: u64,
    #[serde(default)]
    pub hardware: Hardware,
}

impl Snapshot {
    /// Interval covered by process I/O deltas. `None` means no process sample;
    /// `Some(0)` means a process sample with no preceding measurement interval.
    pub fn process_interval_millis(&self) -> Option<u64> {
        match self.process_sample {
            ProcessSample::AlongsideSystem => Some(self.interval_millis),
            ProcessSample::SeparateInterval { interval_millis } => Some(interval_millis),
            ProcessSample::Skipped => None,
        }
    }
}

/// Network-interface counters since the preceding refresh.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NetworkRow {
    /// Interface name.
    pub name: String,
    /// Bytes received since the previous refresh.
    pub received_bytes: u64,
    /// Bytes transmitted since the previous refresh.
    pub transmitted_bytes: u64,
}

/// Mounted-disk capacity measurement.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiskRow {
    /// Operating-system disk name.
    pub name: String,
    /// Total capacity in bytes.
    pub total_bytes: u64,
    /// Available capacity in bytes.
    pub available_bytes: u64,
}

/// Bounded static evidence from an on-disk file, not a malware verdict.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExecutableReport {
    /// Parsed object format, or `Unknown`.
    pub format: String,
    /// Parsed target architecture, or `Unknown`.
    pub architecture: String,
    /// Lowercase SHA-256 of the bytes inspected.
    pub sha256: String,
    /// Number of bytes inspected.
    pub size_bytes: u64,
    /// Declared static imports, not observed runtime calls.
    pub imports: Vec<Import>,
    /// Exact markers, parser evidence or declared section permissions.
    pub findings: Vec<Finding>,
}

/// A statically declared imported symbol.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Import {
    /// Declaring library, possibly empty when unavailable in the format.
    pub library: String,
    /// Imported symbol name.
    pub name: String,
}

/// A static observation with an explanatory, non-verdict description.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finding {
    /// Stable identifier of the observation rule.
    pub rule: String,
    /// Human-readable evidence and its limitations.
    pub description: String,
}
