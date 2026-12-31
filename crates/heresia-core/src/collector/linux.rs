//! Linux process inventory. A directory handle pins the identity behind all its
//! process-specific reads; the public key keeps the same epoch-seconds contract.
use super::executables::{REFRESH_HIDDEN, REFRESH_VISIBLE};
use crate::{Demand, ProcessKey, ProcessRow, process_context};
use std::{
    collections::{HashMap, HashSet},
    ffi::{CStr, OsStr},
    fs::{File, OpenOptions},
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::FileExt, fs::OpenOptionsExt},
    },
    path::{Path, PathBuf},
    time::Instant,
};

pub(super) struct Processes {
    boot_seconds: u64,
    page_bytes: u64,
    ticks_per_second: u64,
    cached_process_limit: usize,
    states: HashMap<u32, State>,
    pub(super) executables: super::executables::Cache,
    gpu: crate::process_gpu::Sampler,
}

impl Processes {
    pub(super) fn new() -> Self {
        // SAFETY: these scalar selectors do not reference caller memory.
        let (page_bytes, ticks_per_second, max_files) = unsafe {
            (
                libc::sysconf(libc::_SC_PAGESIZE),
                libc::sysconf(libc::_SC_CLK_TCK),
                libc::sysconf(libc::_SC_OPEN_MAX),
            )
        };
        Self {
            // Zero when the system does not say (sysinfo reported a zero itself before 0.40 made the failure visible): start
            // times are then seconds since boot. An identity checked against sysinfo's own start time either still matches
            // the same process or is refused; it never names another one.
            boot_seconds: sysinfo::System::boot_time().unwrap_or_default(),
            page_bytes: u64::try_from(page_bytes).unwrap_or_default(),
            ticks_per_second: u64::try_from(ticks_per_second).unwrap_or_default(),
            // Up to three descriptors per cached process, using at most a
            // quarter of the soft limit. Uncached processes are still sampled.
            cached_process_limit: (usize::try_from(max_files).unwrap_or_default() / 12).min(1024),
            states: HashMap::new(),
            executables: super::executables::Cache::default(),
            gpu: crate::process_gpu::Sampler::default(),
        }
    }

    pub(super) fn collect(
        &mut self,
        contexts: &mut process_context::Cache,
        now: Instant,
        refresh_cpu: bool,
        cpu_count: f32,
        proc_root: &Path,
        demand: &Demand,
    ) -> Vec<ProcessRow> {
        let mut rows = Vec::with_capacity(self.states.len());
        let mut cached = self
            .states
            .values()
            .filter(|state| state.files.is_some())
            .count();
        let mut stat_bytes = [0; 1024];
        let machine_ticks_per_second = self.ticks_per_second as f64 * f64::from(cpu_count);
        for entry in std::fs::read_dir(proc_root).into_iter().flatten().flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            let state = self.states.entry(pid).or_default();
            let files = state.files.take();
            cached -= usize::from(files.is_some());
            let Some((mut files, stat)) = ProcFiles::sample(
                pid,
                files,
                || ProcFiles::open(&entry.path()),
                &mut stat_bytes,
            ) else {
                continue;
            };
            let Some(start_time) = stat
                .start_ticks
                .checked_div(self.ticks_per_second)
                .and_then(|start| self.boot_seconds.checked_add(start))
            else {
                continue;
            };
            let key = ProcessKey { pid, start_time };
            #[cfg(target_os = "android")]
            state.look_who(&files, stat.comm);
            if state.observe_identity(stat.start_ticks) {
                // The serialized key may be equal for two starts in the same
                // second. Do not carry any internal observations across them.
                self.executables.invalidate(key);
                self.gpu.invalidate(key);
                contexts.invalidate(key);
            }
            // Identity (executable, scope) is kept for every process; rows on screen are
            // rechecked sooner than the rest.
            let interval = if demand.watches(key) {
                REFRESH_VISIBLE
            } else {
                REFRESH_HIDDEN
            };
            let (executable, image_changed) = if stat.kernel_thread {
                (None, false)
            } else {
                let (path, changed) = self.executables.sample(
                    key,
                    stat.comm,
                    stat.stack_start,
                    now,
                    interval,
                    &files.base,
                );
                (path.map(ToOwned::to_owned), changed)
            };
            if image_changed {
                contexts.invalidate(key);
                self.gpu.rediscover(key);
                files.io_retry = None;
            }
            // Detail follows what is shown. Anything not read is "not measured": its
            // baseline is dropped so the first reading after it returns is not an average
            // over the gap.
            let disk = if demand.wants_io(key) {
                state.disk(files.io(key, now))
            } else {
                state.skip_disk();
                None
            };
            let context = contexts.sample(key, now, |_| {
                #[cfg(target_os = "android")]
                return process_context::Evidence::from_uid(state.uid, stat.kernel_thread);
                #[cfg(not(target_os = "android"))]
                process_context::collect(&files.base, stat.kernel_thread)
            });
            // Read from the same cache entry as the scope: no further /proc reads.
            let service = contexts
                .service_unit(key)
                .map(process_context::ServiceUnit::id);
            #[cfg(not(target_os = "android"))]
            self.executables.sample_script(
                key,
                !stat.kernel_thread && context == crate::ProcessContext::User,
                |exe| crate::desktop_apps::interpreter_script(&files.base, exe),
            );
            rows.push(ProcessRow {
                key,
                parent_pid: stat.parent,
                #[cfg(target_os = "android")]
                name: state
                    .name
                    .clone()
                    .unwrap_or_else(|| super::process_name(stat.comm, executable.as_deref())),
                #[cfg(not(target_os = "android"))]
                name: super::process_name(stat.comm, executable.as_deref()),
                cpu_percent: state.cpu(now, stat.cpu, refresh_cpu, machine_ticks_per_second),
                memory_bytes: stat
                    .rss_pages
                    .filter(|_| self.page_bytes != 0)
                    .and_then(|pages| pages.checked_mul(self.page_bytes)),
                thread_count: stat.threads,
                read_bytes: disk.map(|disk| disk.read),
                write_bytes: disk.map(|disk| disk.written),
                status: stat.status.to_string(),
                executable,
                context,
                gpu: if stat.kernel_thread {
                    crate::ProcessGpu::default()
                } else if demand.wants_gpu(key) {
                    self.gpu.collect(key, &files.base)
                } else {
                    self.gpu.forget(key);
                    crate::ProcessGpu::default()
                },
                service,
            });
            state.seen = true;
            if cached < self.cached_process_limit {
                state.files = Some(files);
                cached += 1;
            }
        }
        self.states
            .retain(|_, state| std::mem::take(&mut state.seen));
        let keys: HashSet<_> = rows.iter().map(|row| row.key).collect();
        self.executables.retain(&keys);
        self.gpu.retain(&keys);
        contexts.retain(now);
        rows
    }

    /// Who runs each of `rows`, for the applications they belong to.
    #[cfg(target_os = "android")]
    pub(super) fn runs(&self, rows: &[ProcessRow]) -> Vec<crate::android::Runs> {
        rows.iter()
            .filter_map(|row| {
                Some(crate::android::Runs {
                    key: row.key,
                    uid: self.states.get(&row.key.pid)?.uid?,
                    name: row.name.clone(),
                })
            })
            .collect()
    }
}

/// A permission error on `io` is not asked again for a minute (per process, staggered),
/// unless the process executes a new image: the answer is the same until then.
const IO_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

struct ProcFiles {
    dir: File,
    base: PathBuf,
    stat: File,
    io: Option<File>,
    /// Set after `io` could not be opened; no attempt is made before this time.
    io_retry: Option<Instant>,
}

impl ProcFiles {
    fn open(path: &Path) -> io::Result<Self> {
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(path)?;
        let stat = Self::open_at(&dir, c"stat")?;
        let base = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        Ok(Self {
            dir,
            base,
            stat,
            io: None,
            io_retry: None,
        })
    }

    fn open_at(dir: &File, name: &CStr) -> io::Result<File> {
        // SAFETY: the borrowed directory and the NUL-terminated name outlive
        // the call. No mode argument is needed because this cannot create a file.
        let fd = unsafe {
            libc::openat(
                dir.as_raw_fd(),
                name.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            )
        };
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            // SAFETY: a successful openat returns a new owned descriptor.
            Ok(unsafe { File::from_raw_fd(fd) })
        }
    }

    fn sample<'a>(
        pid: u32,
        cached: Option<Self>,
        open: impl FnOnce() -> io::Result<Self>,
        bytes: &'a mut [u8],
    ) -> Option<(Self, Stat<'a>)> {
        let (files, size) = if let Some(files) = cached
            && let Ok(size) = files.stat.read_at(bytes, 0)
            && size != 0
        {
            (files, size)
        } else {
            // A dead process's procfs handles do not retarget to a reused PID.
            let files = open().ok()?;
            let size = files.stat.read_at(bytes, 0).ok()?;
            (files, size)
        };
        let stat = Stat::parse(pid, &bytes[..size])?;
        Some((files, stat))
    }

    fn io(&mut self, key: ProcessKey, now: Instant) -> Option<DiskBytes> {
        if self.io.is_none() {
            if self.io_retry.is_some_and(|retry| now < retry) {
                return None;
            }
            // Opening and reading io are separate kernel checks; keeping the handle does not
            // preserve stale access, and a refusal is remembered rather than repeated at once.
            match Self::open_at(&self.dir, c"io") {
                Ok(file) => {
                    self.io = Some(file);
                    self.io_retry = None;
                }
                Err(_) => {
                    self.io_retry = Some(now + IO_RETRY + crate::stagger::offset(key, IO_RETRY));
                    return None;
                }
            }
        }
        let mut bytes = [0; 256];
        DiskBytes::parse(crate::bounded::read_proc_record(
            self.io.as_ref()?,
            &mut bytes,
        )?)
    }
}

struct Stat<'a> {
    comm: &'a OsStr,
    status: sysinfo::ProcessStatus,
    parent: Option<u32>,
    kernel_thread: bool,
    cpu: CpuTicks,
    threads: Option<u32>,
    start_ticks: u64,
    rss_pages: Option<u64>,
    stack_start: u64,
}

impl<'a> Stat<'a> {
    fn parse(pid: u32, bytes: &'a [u8]) -> Option<Self> {
        // comm can contain spaces, parentheses and non-UTF-8. The prefix and
        // all numbered fields after the final ')' are ASCII.
        let open = bytes.iter().position(|&byte| byte == b'(')?;
        let close = bytes.iter().rposition(|&byte| byte == b')')?;
        let stat_pid = std::str::from_utf8(&bytes[..open])
            .ok()?
            .trim_end()
            .parse::<u32>()
            .ok()?;
        if stat_pid != pid {
            return None;
        }
        let comm = OsStr::from_bytes(bytes.get(open + 1..close)?);
        let mut fields = std::str::from_utf8(&bytes[close + 1..])
            .ok()?
            .split_ascii_whitespace();
        let [state] = *fields.next()?.as_bytes() else {
            return None;
        };
        let status = sysinfo::ProcessStatus::from(state);
        let parent = fields.next()?.parse::<u32>().ok().filter(|pid| *pid != 0);
        let flags = fields.nth(4)?.parse::<libc::c_ulong>().ok()?;
        let kernel_thread = flags & libc::PF_KTHREAD as libc::c_ulong != 0;
        let user = fields.nth(4)?.parse().ok()?;
        let system = fields.next()?.parse().ok()?;
        let threads = fields.nth(4)?.parse().ok();
        let start_ticks = fields.nth(1)?.parse().ok()?;
        let rss_pages = fields.nth(1).and_then(|pages| pages.parse().ok());
        // A following field distinguishes a complete RSS value from a clipped token.
        let complete_rss = fields.next().is_some();
        let rss_pages = rss_pages.filter(|_| complete_rss);
        // startstack (field 28) is an exec hint when the kernel exposes it.
        // It is not an identity or a guarantee of detecting a same-image exec.
        let stack_start = fields
            .nth(2)
            .and_then(|field| field.parse().ok())
            .unwrap_or_default();
        Some(Self {
            comm,
            status,
            parent,
            kernel_thread,
            cpu: CpuTicks { user, system },
            threads,
            start_ticks,
            rss_pages,
            stack_start,
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CpuTicks {
    user: u64,
    system: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DiskBytes {
    read: u64,
    written: u64,
}

impl DiskBytes {
    fn parse(text: &str) -> Option<Self> {
        let mut read = None;
        let mut written = None;
        for line in text.lines() {
            if let Some(value) = line.strip_prefix("read_bytes:") {
                read = value.trim().parse().ok();
            } else if let Some(value) = line.strip_prefix("write_bytes:") {
                written = value.trim().parse().ok();
            }
            if let (Some(read), Some(written)) = (read, written) {
                return Some(Self { read, written });
            }
        }
        None
    }
}

#[derive(Default)]
struct State {
    files: Option<ProcFiles>,
    start_ticks: Option<u64>,
    cpu_observation: Option<(Instant, CpuTicks)>,
    cpu_percent: f32,
    /// Counters at the last measurement; `None` while there is no baseline to measure from.
    disk_totals: Option<DiskBytes>,
    seen: bool,
    #[cfg(target_os = "android")]
    uid: Option<u32>,
    /// What the process calls itself, and what the kernel called it when that was read.
    #[cfg(target_os = "android")]
    name: Option<String>,
    #[cfg(target_os = "android")]
    comm: std::ffi::OsString,
}

impl State {
    /// Who runs the process and what it calls itself. Every application there begins as a copy of the zygote and gets
    /// its uid and its name a moment later, so both are asked again until it has them, and whenever one changes.
    #[cfg(target_os = "android")]
    fn look_who(&mut self, files: &ProcFiles, comm: &OsStr) {
        use std::os::unix::fs::MetadataExt;
        let uid = files.dir.metadata().ok().map(|about| about.uid());
        if uid == self.uid && comm == self.comm && self.name.is_some() {
            return;
        }
        self.uid = uid;
        self.comm = comm.to_owned();
        let mut bytes = [0; 512];
        self.name = ProcFiles::open_at(&files.dir, c"cmdline")
            .and_then(|file| file.read_at(&mut bytes, 0))
            .ok()
            .and_then(|size| crate::android::command_name(&bytes[..size]));
    }

    fn observe_identity(&mut self, start_ticks: u64) -> bool {
        if self
            .start_ticks
            .replace(start_ticks)
            .is_some_and(|previous| previous != start_ticks)
        {
            self.cpu_observation = None;
            self.cpu_percent = 0.0;
            self.disk_totals = None;
            true
        } else {
            false
        }
    }

    fn cpu(
        &mut self,
        now: Instant,
        ticks: CpuTicks,
        refresh: bool,
        machine_ticks_per_second: f64,
    ) -> f32 {
        if let Some((at, old)) = self.cpu_observation {
            let elapsed = now.saturating_duration_since(at);
            if refresh && elapsed >= sysinfo::MINIMUM_CPU_UPDATE_INTERVAL {
                let delta = ticks
                    .user
                    .saturating_sub(old.user)
                    .saturating_add(ticks.system.saturating_sub(old.system));
                self.cpu_percent = super::percent(
                    (100.0 * delta as f64 / (elapsed.as_secs_f64() * machine_ticks_per_second))
                        as f32,
                );
                self.cpu_observation = Some((now, ticks));
            }
        } else {
            self.cpu_observation = Some((now, ticks));
        }
        self.cpu_percent
    }

    /// Bytes since the last measurement. The first reading of a process, and the first one
    /// after readings stopped, has no interval to report and is "not measured". A reading
    /// the OS refused is not measured either, and leaves the baseline as it was.
    fn disk(&mut self, totals: Option<DiskBytes>) -> Option<DiskBytes> {
        let totals = totals?;
        let previous = self.disk_totals.replace(totals)?;
        Some(DiskBytes {
            read: totals.read.saturating_sub(previous.read),
            written: totals.written.saturating_sub(previous.written),
        })
    }

    /// This process's I/O is not being measured: the next reading starts from scratch.
    fn skip_disk(&mut self) {
        self.disk_totals = None;
    }
}

#[cfg(test)]
mod tests;
