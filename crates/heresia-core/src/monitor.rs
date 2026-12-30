use crate::{Collector, Demand, Snapshot};
use std::{
    io,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const MIN_INTERVAL: Duration = Duration::from_millis(250);
const MAX_INTERVAL: Duration = Duration::from_secs(60);
const BACKGROUND_PROCESS_MULTIPLIER: u32 = 5;

/// Process sampling cadence. System totals use the configured interval in either mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SamplingMode {
    /// Refresh process and application data on each system tick.
    #[default]
    Foreground,
    /// Refresh process and application data every five configured system intervals.
    Background,
}

struct Control {
    stop: bool,
    interval: Duration,
    refresh: bool,
    periodic: bool,
    mode: SamplingMode,
    foreground_refresh: bool,
    demand: Arc<Demand>,
}

#[derive(Default)]
struct Latest {
    inventory: Option<Arc<Snapshot>>,
    system: Option<Arc<Snapshot>>,
}

struct Shared {
    latest: Mutex<Latest>,
    control: Mutex<Control>,
    changed: Condvar,
}

/// Owns a single sampling thread and a bounded, replacing latest-value slot.
///
/// `latest` never waits. `shutdown` and `Drop` join the worker: keep ownership
/// outside UI closures and explicitly shut down after the event loop returns.
/// The wake callback must be quick/nonblocking (for example a repaint request),
/// and must not attempt to join its own worker.
pub struct Monitor {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Monitor {
    /// Start sampling immediately; subsequent sample starts respect a 250ms–60s interval.
    pub fn start(interval: Duration, wake: Arc<dyn Fn() + Send + Sync>) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            latest: Mutex::new(Latest::default()),
            control: Mutex::new(Control {
                stop: false,
                interval: interval.clamp(MIN_INTERVAL, MAX_INTERVAL),
                refresh: false,
                periodic: true,
                mode: SamplingMode::Foreground,
                foreground_refresh: false,
                demand: Arc::new(Demand::everything()),
            }),
            changed: Condvar::new(),
        });
        let state = Arc::clone(&shared);
        // Made here and not in the worker, so that a platform with no system information is an error of starting, not a
        // thread that ends at once and a window that never shows anything.
        let mut collector = Collector::new().map_err(io::Error::other)?;
        let worker = thread::Builder::new()
            .name("heresia-sampler".into())
            .spawn(move || {
                let mut include_processes = true;
                let mut sequence = 0_u64;
                let mut last_inventory = None;
                #[cfg(target_os = "android")]
                let mut names = crate::android::Names::default();
                loop {
                    let demand = {
                        let control = state
                            .control
                            .lock()
                            .unwrap_or_else(|error| error.into_inner());
                        if control.stop {
                            break;
                        }
                        Arc::clone(&control.demand)
                    };
                    #[cfg(target_os = "android")]
                    let asked = Arc::clone(&demand);
                    collector.set_demand(demand);
                    let started = Instant::now();
                    if include_processes {
                        last_inventory = Some(started);
                    }
                    let mut here = || {
                        if include_processes {
                            collector.sample()
                        } else {
                            collector.sample_system()
                        }
                    };
                    #[cfg(target_os = "android")]
                    let mut snapshot =
                        crate::helper::sample(include_processes, &asked).unwrap_or_else(here);
                    #[cfg(not(target_os = "android"))]
                    let mut snapshot = here();
                    // Samples of two processes are numbered as those of one.
                    sequence = sequence.saturating_add(1);
                    snapshot.sequence = sequence;
                    #[cfg(target_os = "android")]
                    if include_processes && let Some(describe) = crate::android::describer() {
                        names.give(
                            &mut snapshot.applications,
                            describe,
                            crate::helper::profiles,
                        );
                    }
                    let snapshot = Arc::new(snapshot);
                    let collected = Instant::now();
                    {
                        let mut latest = state
                            .latest
                            .lock()
                            .unwrap_or_else(|error| error.into_inner());
                        if include_processes {
                            latest.inventory = Some(Arc::clone(&snapshot));
                        }
                        latest.system = Some(snapshot);
                    }
                    // A client callback panic must not orphan the owned sampler.
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| wake()));
                    let mut control = state
                        .control
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    loop {
                        if control.stop {
                            return;
                        }
                        let forced =
                            control.refresh || (control.periodic && control.foreground_refresh);
                        let remaining = if forced {
                            MIN_INTERVAL.saturating_sub(collected.elapsed())
                        } else if !control.periodic {
                            control = state
                                .changed
                                .wait(control)
                                .unwrap_or_else(|error| error.into_inner());
                            continue;
                        } else {
                            control.interval.saturating_sub(started.elapsed())
                        };
                        if remaining.is_zero() {
                            include_processes = forced
                                || control.mode == SamplingMode::Foreground
                                || last_inventory.is_none_or(|last| {
                                    last.elapsed()
                                        >= control
                                            .interval
                                            .saturating_mul(BACKGROUND_PROCESS_MULTIPLIER)
                                });
                            control.refresh = false;
                            control.foreground_refresh = false;
                            break;
                        }
                        let result = state
                            .changed
                            .wait_timeout(control, remaining)
                            .unwrap_or_else(|error| error.into_inner());
                        control = result.0;
                    }
                }
            })?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }

    /// Return the latest full inventory, or `None` if unready/contended.
    /// System-only ticks never replace it. No I/O or blocking lock is involved.
    pub fn latest(&self) -> Option<Arc<Snapshot>> {
        self.shared
            .latest
            .try_lock()
            .ok()
            .and_then(|slot| slot.inventory.clone())
    }

    /// Return the newest system tick for performance history, or `None` if
    /// unready/contended. Process fields are absent when
    /// [`Snapshot::process_interval_millis`] reports `None`. For inventory and app
    /// projection use [`Self::latest`] instead.
    pub fn latest_system(&self) -> Option<Arc<Snapshot>> {
        self.shared
            .latest
            .try_lock()
            .ok()
            .and_then(|slot| slot.system.clone())
    }

    /// Read the two time-aligned latest-value slots under one lock for a transport relay.
    pub fn latest_feeds(&self) -> (Option<Arc<Snapshot>>, Option<Arc<Snapshot>>) {
        self.shared
            .latest
            .try_lock()
            .ok()
            .map_or((None, None), |slot| {
                (slot.inventory.clone(), slot.system.clone())
            })
    }

    /// Change inventory cadence without pausing system sampling. A return to
    /// foreground while periodic sampling is enabled requests a full sample
    /// without waiting for the next periodic deadline, subject to the same
    /// 250 ms guard as an explicit refresh. Does not override an explicit pause.
    pub fn set_sampling_mode(&self, mode: SamplingMode) {
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if control.mode != mode {
            control.mode = mode;
            control.foreground_refresh = control.periodic && mode == SamplingMode::Foreground;
            self.shared.changed.notify_all();
        }
    }

    /// Say which processes and measurements the interface shows. Per-process detail
    /// (disk I/O, GPU accounting) is gathered only for what is shown, and reported as not
    /// measured elsewhere, from the next process sample on. Returns whether anything changed;
    /// publishing an unchanged demand costs only the comparison.
    pub fn set_demand(&self, demand: Demand) -> bool {
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if *control.demand == demand {
            return false;
        }
        control.demand = Arc::new(demand);
        true
    }

    /// Suspend periodic collection without disabling explicit refresh or shutdown.
    pub fn set_periodic(&self, periodic: bool) {
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if control.periodic != periodic {
            control.periodic = periodic;
            if !periodic {
                control.foreground_refresh = false;
            }
            self.shared.changed.notify_all();
        }
    }

    /// Change the cadence and wake the sleeper. Out-of-range intervals are clamped.
    pub fn set_interval(&self, interval: Duration) {
        self.shared
            .control
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .interval = interval.clamp(MIN_INTERVAL, MAX_INTERVAL);
        self.shared.changed.notify_all();
    }

    /// Request one full sample promptly, even in background or paused mode,
    /// respecting the minimum CPU sampling interval.
    /// Returns false if the worker is stopping. The mutex protects only scheduling
    /// flags; it is never held during collection or a client callback.
    pub fn request_refresh(&self) -> bool {
        let mut control = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if control.stop {
            return false;
        }
        control.refresh = true;
        self.shared.changed.notify_all();
        true
    }

    /// Stop and join the sampler. Call only outside the UI event loop.
    /// An in-progress OS collection completes before this returns.
    pub fn shutdown(mut self) {
        self.stop_and_join();
    }

    fn stop_and_join(&mut self) {
        self.shared
            .control
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .stop = true;
        self.shared.changed.notify_all();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periodic_sampling_sleeps_while_suspended_but_allows_one_manual_sample() {
        let (sent, received) = std::sync::mpsc::channel();
        let monitor = Monitor::start(
            MIN_INTERVAL,
            Arc::new(move || {
                let _ = sent.send(());
            }),
        )
        .unwrap();
        monitor.set_periodic(false);
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(received.recv_timeout(Duration::from_millis(500)).is_err());
        assert!(monitor.request_refresh());
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(received.recv_timeout(Duration::from_millis(500)).is_err());
        monitor.set_periodic(true);
        received.recv_timeout(Duration::from_secs(5)).unwrap();
    }
}
