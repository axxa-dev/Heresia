//! Optional window I/O is independent of the primary process sampler.
use super::{WindowSource, is_wayland_session, platform_windows, wayland};
use crate::ProcessKey;
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const PERIOD: Duration = Duration::from_secs(5);
type Processes = Vec<(ProcessKey, Option<u32>)>;

struct Scan {
    native: (WindowSource, HashMap<u32, Vec<String>>),
    wayland: wayland::Sample,
}

#[derive(Default)]
pub(super) struct Sample {
    pub(super) known: HashSet<ProcessKey>,
    pub(super) native: HashSet<ProcessKey>,
    pub(super) native_complete: bool,
    /// The `WM_CLASS` names of each native window owner's windows.
    pub(super) classes: HashMap<ProcessKey, Vec<String>>,
    pub(super) accessible: HashSet<ProcessKey>,
    pub(super) accessible_complete: bool,
    /// Applications whose accessible windows were all read and none was showing.
    pub(super) accessible_checked: HashSet<ProcessKey>,
    pub(super) shell: Option<ProcessKey>,
    pub(super) chrome: HashSet<ProcessKey>,
}

impl Sample {
    fn bind(processes: Processes, scan: Scan) -> Self {
        let (source, mut owners) = scan.native;
        let mut sample = Self {
            native_complete: matches!(source, WindowSource::X11 | WindowSource::XWayland),
            accessible_complete: scan.wayland.complete,
            ..Self::default()
        };
        sample.shell = scan.wayland.shell_pid.and_then(|pid| {
            processes
                .iter()
                .find(|(key, _)| key.pid == pid)
                .map(|&(key, _)| key)
        });
        let cgroup = |pid| crate::bounded::read_text(format!("/proc/{pid}/cgroup"), 16_384);
        let shell_group = sample.shell.and_then(|key| cgroup(key.pid));
        for (key, parent) in processes {
            sample.known.insert(key);
            if let Some(classes) = owners.remove(&key.pid) {
                sample.native.insert(key);
                if !classes.is_empty() {
                    sample.classes.insert(key, classes);
                }
            }
            if scan.wayland.observed.contains(&key.pid) {
                sample.accessible.insert(key);
            } else if scan.wayland.checked.contains(&key.pid) {
                sample.accessible_checked.insert(key);
            }
            if sample.shell.is_some_and(|shell| {
                parent == Some(shell.pid)
                    && key.start_time >= shell.start_time
                    && shell_group
                        .as_ref()
                        .is_some_and(|group| cgroup(key.pid).as_ref() == Some(group))
            }) {
                sample.chrome.insert(key);
            }
        }
        sample
    }
}

struct Worker {
    requests: Option<SyncSender<Processes>>,
    replies: Receiver<Sample>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn spawn(mut scan: impl FnMut() -> Scan + Send + 'static) -> std::io::Result<Self> {
        let (requests, incoming) = mpsc::sync_channel(1);
        let (outgoing, replies) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("heresia-windows".into())
            .spawn(move || {
                while let Ok(processes) = incoming.recv() {
                    if outgoing.try_send(Sample::bind(processes, scan())).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self {
            requests: Some(requests),
            replies,
            thread: Some(thread),
        })
    }

    fn desktop() -> Option<Self> {
        let wayland_session = is_wayland_session();
        if !wayland_session && std::env::var_os("DISPLAY").is_none() {
            return None;
        }
        let mut scanner = wayland::Scanner::default();
        Self::spawn(move || Scan {
            native: platform_windows(),
            wayland: if wayland_session {
                scanner.sample()
            } else {
                wayland::Sample::default()
            },
        })
        .ok()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.requests.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Default)]
pub(super) struct Cache {
    worker: Option<Worker>,
    in_flight: bool,
    next: Option<Instant>,
    cached: Sample,
}

impl Cache {
    /// Checks for one result without waiting. Only a new observation can confirm absence.
    pub(super) fn poll(
        &mut self,
        now: Instant,
        keys: impl FnOnce() -> Processes,
    ) -> (&Sample, bool) {
        let mut fresh = false;
        if let Some(worker) = &self.worker {
            match worker.replies.try_recv() {
                Ok(sample) => {
                    self.cached = sample;
                    self.in_flight = false;
                    fresh = true;
                }
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.in_flight = false;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if !self.in_flight && self.next.is_none_or(|next| now >= next) {
            self.next = Some(now + PERIOD);
            if self.worker.is_none() {
                self.worker = Worker::desktop();
            }
            self.in_flight = self
                .worker
                .as_ref()
                .and_then(|worker| worker.requests.as_ref())
                .is_some_and(|sender| sender.try_send(keys()).is_ok());
        }
        (&self.cached, fresh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_window_io_does_not_hold_sampler_and_cached_results_are_not_fresh() {
        let (began, entered) = mpsc::channel();
        let (resume, release) = mpsc::channel();
        let target = ProcessKey {
            pid: 123,
            start_time: 456,
        };
        let mut cache = Cache {
            worker: Some(
                Worker::spawn(move || {
                    began.send(()).unwrap();
                    release
                        .recv_timeout(Duration::from_secs(5))
                        .expect("primary sampler waited for probe");
                    Scan {
                        native: (WindowSource::X11, HashMap::from([(target.pid, Vec::new())])),
                        wayland: wayland::Sample::default(),
                    }
                })
                .unwrap(),
            ),
            ..Cache::default()
        };
        let now = Instant::now();
        assert!(!cache.poll(now, || vec![(target, None)]).1);
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            !cache
                .poll(now + Duration::from_secs(1), || panic!(
                    "probe is still running"
                ))
                .1
        );
        resume.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let (sample, fresh) = cache.poll(now + Duration::from_secs(2), || {
                panic!("too early to probe again")
            });
            if fresh {
                assert!(sample.native.contains(&target));
                break;
            }
            assert!(Instant::now() < deadline);
            thread::yield_now();
        }
        let (sample, fresh) = cache.poll(now + Duration::from_secs(3), || {
            panic!("too early to probe again")
        });
        assert!(!fresh);
        assert!(sample.native.contains(&target));
        assert!(!sample.native.contains(&ProcessKey {
            start_time: 457,
            ..target
        }));
    }

    #[test]
    fn an_application_read_without_a_showing_window_is_a_checked_absence() {
        let key = |pid| ProcessKey { pid, start_time: 1 };
        let sample = Sample::bind(
            vec![(key(7), None), (key(8), None), (key(9), None)],
            Scan {
                native: (
                    WindowSource::XWayland,
                    HashMap::from([(9, vec!["dev.example.App".to_owned()])]),
                ),
                wayland: wayland::Sample {
                    observed: HashSet::from([7]),
                    checked: HashSet::from([8]),
                    complete: false,
                    shell_pid: None,
                },
            },
        );
        assert!(sample.accessible.contains(&key(7)));
        assert!(!sample.accessible_checked.contains(&key(7)));
        // Another application made the scan incomplete; this one's absence is still known.
        assert!(!sample.accessible_complete);
        assert!(sample.accessible_checked.contains(&key(8)));
        assert!(sample.native.contains(&key(9)));
        assert_eq!(sample.classes[&key(9)], ["dev.example.App"]);
    }
}
