use crate::{Applications, Demand, DiskRow, NetworkRow, ProcessRow, ProcessSample, Snapshot};
use languages::title;
use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[cfg(not(target_os = "android"))]
use sysinfo::Networks;
use sysinfo::{DiskRefreshKind, Disks, System};

/// Mounted-disk capacity changes slowly; reading every mount each tick is not worth it. A phone has over a hundred mounts.
const DISK_INTERVAL: Duration =
    Duration::from_secs(if cfg!(target_os = "android") { 30 } else { 5 });

#[cfg(not(any(target_os = "linux", target_os = "android")))]
use crate::ProcessKey;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate};

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) mod executables;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod linux;

/// Persistent platform sampler. CPU utilization needs two sufficiently spaced samples.
pub struct Collector {
    system: System,
    #[cfg(not(target_os = "android"))]
    networks: Networks,
    #[cfg(target_os = "android")]
    networks: crate::network::Interfaces,
    disks: Disks,
    sequence: u64,
    last_cpu: Option<Instant>,
    cpu_ready: bool,
    #[cfg(not(target_os = "android"))]
    network_ready: bool,
    last_process_cpu: Option<Instant>,
    process_cpu_ready: bool,
    last_process_sample: Option<Instant>,
    applications: crate::apps::Tracker,
    hardware: crate::hardware::Sampler,
    last_sample: Option<Instant>,
    last_disks: Option<Instant>,
    demand: Arc<Demand>,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    contexts: crate::process_context::Cache,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    linux: Option<linux::Processes>,
}

const NO_SYSTEM_INFORMATION: &str = title!("System information is not available on this platform.");

/// A sysinfo handle with nothing loaded. sysinfo refuses to make one where it has no implementation for the platform; every
/// caller says so with the same fixed sentence instead of sampling nothing in silence.
pub(crate) fn system() -> Result<System, String> {
    System::new().map_err(|_| NO_SYSTEM_INFORMATION.to_owned())
}

impl Collector {
    /// Create an unprimed sampler without performing system I/O. Refused where the platform offers no system information.
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            system: system()?,
            #[cfg(not(target_os = "android"))]
            networks: Networks::new().map_err(|_| NO_SYSTEM_INFORMATION.to_owned())?,
            #[cfg(target_os = "android")]
            networks: crate::network::Interfaces::default(),
            disks: Disks::new().map_err(|_| NO_SYSTEM_INFORMATION.to_owned())?,
            sequence: 0,
            last_cpu: None,
            cpu_ready: false,
            #[cfg(not(target_os = "android"))]
            network_ready: false,
            last_process_cpu: None,
            process_cpu_ready: false,
            last_process_sample: None,
            applications: crate::apps::Tracker::default(),
            hardware: crate::hardware::Sampler::default(),
            last_sample: None,
            last_disks: None,
            demand: Arc::new(Demand::everything()),
            #[cfg(any(target_os = "linux", target_os = "android"))]
            contexts: crate::process_context::Cache::default(),
            #[cfg(any(target_os = "linux", target_os = "android"))]
            linux: None,
        })
    }

    /// Say which processes and measurements the interface shows. Until this is called, and
    /// for one-shot snapshots, everything is measured for every process.
    pub fn set_demand(&mut self, demand: Arc<Demand>) {
        self.demand = demand;
    }

    /// Collect real system state synchronously. Call from a worker, not a UI closure.
    /// Measurements that can be unavailable are reported separately from measured zero.
    pub fn sample(&mut self) -> Snapshot {
        self.sample_inner(true)
    }

    pub(crate) fn sample_system(&mut self) -> Snapshot {
        self.sample_inner(false)
    }

    #[cfg(target_os = "android")]
    fn network_rows(&mut self) -> Vec<NetworkRow> {
        self.networks.rows()
    }

    #[cfg(not(target_os = "android"))]
    fn network_rows(&mut self) -> Vec<NetworkRow> {
        self.networks.refresh(true);
        let mut networks: Vec<_> = self
            .networks
            .iter()
            .map(|(name, data)| NetworkRow {
                name: name.to_string_lossy().into_owned(),
                received_bytes: if self.network_ready {
                    data.received()
                } else {
                    0
                },
                transmitted_bytes: if self.network_ready {
                    data.transmitted()
                } else {
                    0
                },
            })
            .collect();
        networks.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        self.network_ready = true;
        networks
    }

    fn sample_inventory(&mut self, started: Instant) -> (Vec<ProcessRow>, Applications) {
        let refresh_cpu = self.last_process_cpu.is_none_or(|last| {
            started.duration_since(last) >= sysinfo::MINIMUM_CPU_UPDATE_INTERVAL
        });
        if refresh_cpu {
            self.process_cpu_ready =
                self.last_process_cpu.replace(started).is_some() && !self.system.cpus().is_empty();
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let mut process_kind = ProcessRefreshKind::nothing()
            .without_tasks()
            .with_disk_usage()
            .with_memory()
            .with_exe(sysinfo::UpdateKind::Always);
        #[cfg(windows)]
        let (threads_at, threads) = windows_thread_counts();
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        if refresh_cpu {
            process_kind = process_kind.with_cpu();
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        self.system
            .refresh_processes_specifics(ProcessesToUpdate::All, true, process_kind);
        let cpu_count = self.system.cpus().len().max(1) as f32;
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let linux = self.linux.get_or_insert_with(linux::Processes::new);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let mut processes = linux.collect(
            &mut self.contexts,
            started,
            refresh_cpu,
            cpu_count,
            std::path::Path::new("/proc"),
            &self.demand,
        );
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let mut processes: Vec<ProcessRow> = self
            .system
            .processes()
            .iter()
            .map(|(pid, process)| {
                let disk = process.disk_usage();
                let key = ProcessKey {
                    pid: pid.as_u32(),
                    start_time: process.start_time(),
                };
                let executable = process.exe();
                let context = crate::process_context::collect(key.pid);
                let memory_bytes = Some(process.memory());
                #[cfg(windows)]
                let thread_count = (key.start_time != 0 && key.start_time < threads_at)
                    .then(|| threads.get(&key.pid).copied())
                    .flatten();
                #[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
                let thread_count = None;
                ProcessRow {
                    key,
                    parent_pid: process.parent().map(|pid| pid.as_u32()),
                    name: process_name(process.name(), executable),
                    cpu_percent: if self.process_cpu_ready {
                        percent(process.cpu_usage() / cpu_count)
                    } else {
                        0.0
                    },
                    memory_bytes,
                    thread_count,
                    read_bytes: Some(disk.read_bytes),
                    write_bytes: Some(disk.written_bytes),
                    status: process.status().to_string(),
                    executable: executable.map(ToOwned::to_owned),
                    context,
                    gpu: crate::ProcessGpu::default(),
                    // Windows names services only by process id; the service list joins them.
                    service: None,
                }
            })
            .collect();
        processes.sort_unstable_by_key(|process| process.key);
        if !self.process_cpu_ready {
            for row in &mut processes {
                row.cpu_percent = 0.0;
            }
        }
        let mut applications = self.applications.collect(
            &processes,
            #[cfg(target_os = "linux")]
            &self.contexts,
            #[cfg(target_os = "linux")]
            &linux.executables,
        );
        #[cfg(target_os = "android")]
        {
            applications.source = crate::WindowSource::DesktopApplications;
            let runs = linux.runs(&processes);
            applications.entries = crate::android::applications(&runs);
            applications.uids = crate::android::uids(&applications.entries, &runs);
        }
        applications.update_usage(&processes);
        (processes, applications)
    }

    fn sample_inner(&mut self, include_processes: bool) -> Snapshot {
        let started = Instant::now();
        let refresh_cpu = self
            .last_cpu
            .is_none_or(|last| last.elapsed() >= sysinfo::MINIMUM_CPU_UPDATE_INTERVAL);
        if refresh_cpu {
            self.system.refresh_cpu_usage();
            #[cfg(not(target_os = "linux"))]
            self.system.refresh_cpu_frequency();
        }
        self.system.refresh_memory();
        if refresh_cpu {
            self.cpu_ready = self.last_cpu.is_some() && !self.system.cpus().is_empty();
            #[cfg(target_os = "android")]
            {
                // Android keeps it from an application; sysinfo then says that nothing works.
                self.cpu_ready &= std::fs::File::open("/proc/stat").is_ok();
            }
            self.last_cpu = Some(Instant::now());
        }
        if self
            .last_disks
            .is_none_or(|at| started.duration_since(at) >= DISK_INTERVAL)
        {
            // Only the space is shown: the kind and the traffic of each mount would be looked up for nothing.
            self.disks
                .refresh_specifics(true, DiskRefreshKind::nothing().with_storage());
            self.last_disks = Some(started);
        }
        let interval_millis = elapsed_millis(&mut self.last_sample, started);
        let (processes, applications, process_sample) = if include_processes {
            let process_interval = elapsed_millis(&mut self.last_process_sample, started);
            let timing = if process_interval == interval_millis {
                ProcessSample::AlongsideSystem
            } else {
                ProcessSample::SeparateInterval {
                    interval_millis: process_interval,
                }
            };
            let (processes, applications) = self.sample_inventory(started);
            (processes, applications, timing)
        } else {
            (Vec::new(), Applications::default(), ProcessSample::Skipped)
        };
        let networks = self.network_rows();
        let mut disks: Vec<_> = self
            .disks
            .iter()
            .filter_map(|disk| Some((disk, storage_name(disk)?)))
            .map(|(disk, name)| DiskRow {
                name,
                total_bytes: disk.total_space(),
                available_bytes: disk.available_space(),
            })
            .collect();
        disks.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        disks.dedup_by(|a, b| a.name == b.name);
        disks.retain(|disk| !disk.name.starts_with("/dev/loop"));
        let mut hardware = self.hardware.collect();
        if let Some(cpu) = self.system.cpus().first() {
            hardware.cpu_name = cpu.brand().to_owned();
            #[cfg(not(target_os = "linux"))]
            {
                hardware.cpu_frequency_mhz = (cpu.frequency() > 0).then_some(cpu.frequency());
            }
        }
        self.sequence = self.sequence.saturating_add(1);
        hardware.uptime_seconds = System::uptime().ok();
        let mut snapshot = Snapshot {
            sequence: self.sequence,
            unix_millis: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |duration| {
                    duration.as_millis().min(u128::from(u64::MAX)) as u64
                }),
            collection_micros: 0,
            cpu_ready: self.cpu_ready,
            cpu_percent: if self.cpu_ready {
                percent(self.system.global_cpu_usage())
            } else {
                0.0
            },
            per_cpu: self
                .system
                .cpus()
                .iter()
                .map(|cpu| {
                    if self.cpu_ready {
                        percent(cpu.usage())
                    } else {
                        0.0
                    }
                })
                .collect(),
            memory_used: self.system.used_memory(),
            memory_total: self.system.total_memory(),
            swap_used: self.system.used_swap(),
            swap_total: self.system.total_swap(),
            processes,
            networks,
            disks,
            applications,
            process_sample,
            io_coverage: self.demand.io,
            hardware,
            interval_millis,
        };
        snapshot.collection_micros = started.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
        snapshot
    }
}

fn elapsed_millis(last_sample: &mut Option<Instant>, now: Instant) -> u64 {
    last_sample.replace(now).map_or(0, |previous| {
        now.duration_since(previous)
            .as_millis()
            .min(u128::from(u64::MAX)) as u64
    })
}

fn process_name(name: &std::ffi::OsStr, executable: Option<&std::path::Path>) -> String {
    let basename = executable.and_then(std::path::Path::file_name);
    if cfg!(any(target_os = "linux", target_os = "android"))
        && let Some(basename) = basename
    {
        // Linux comm is capped at 15 bytes. Preserve custom names unless the
        // kernel name is consistent with truncation of the executable basename.
        let truncated = name.len() == 15
            && basename.len() > name.len()
            && basename
                .as_encoded_bytes()
                .starts_with(name.as_encoded_bytes());
        // A program that re-executes itself through /proc/self/exe gets the comm "exe".
        let reexecuted = name == "exe" && basename != "exe";
        if truncated || reexecuted {
            return basename.to_string_lossy().into_owned();
        }
    }
    name.to_string_lossy().into_owned()
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
mod name_tests {
    use std::{ffi::OsStr, path::Path};

    #[test]
    fn names_follow_the_executable_when_comm_is_truncated_or_a_self_reexec() {
        let name = |comm: &str, exe: Option<&str>| {
            super::process_name(OsStr::new(comm), exe.map(Path::new))
        };
        assert_eq!(
            name("exe", Some("/home/u/.local/lib/peersus/peersus-ui")),
            "peersus-ui"
        );
        assert_eq!(name("exe", Some("/usr/bin/exe")), "exe");
        assert_eq!(name("exe", None), "exe");
        assert_eq!(
            name(
                "gnome-terminal-",
                Some("/usr/libexec/gnome-terminal-server")
            ),
            "gnome-terminal-server"
        );
        assert_eq!(name("worker", Some("/usr/bin/python3")), "worker");
    }
}

fn percent(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

#[cfg(windows)]
fn windows_thread_counts() -> (u64, std::collections::HashMap<u32, u32>) {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
    };
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let mut counts = std::collections::HashMap::new();
    // SAFETY: this is a synchronous process inventory, not a per-thread query.
    // The buffer is correctly sized and the checked handle is closed exactly once.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot != INVALID_HANDLE_VALUE {
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut available = Process32FirstW(snapshot, &mut entry) != 0;
            while available {
                counts.insert(entry.th32ProcessID, entry.cntThreads);
                available = Process32NextW(snapshot, &mut entry) != 0;
            }
            CloseHandle(snapshot);
        }
    }
    (started, counts)
}
/// The name a disk is shown with; on Android a mount that is no storage of the person has none and is left out.
#[cfg_attr(not(target_os = "android"), allow(clippy::unnecessary_wraps))]
fn storage_name(disk: &sysinfo::Disk) -> Option<String> {
    #[cfg(target_os = "android")]
    return crate::android::storage(disk.mount_point());
    #[cfg(not(target_os = "android"))]
    Some(disk.name().to_string_lossy().into_owned())
}
