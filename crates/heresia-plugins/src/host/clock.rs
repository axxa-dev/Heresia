use super::{broker::Endpoint, services::Outcome};
use crate::service::Wake;
use std::{
    collections::BTreeMap,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAX_PENDING: usize = 256;
const PER_GENERATION: usize = 8;
const UNAVAILABLE: &str = "host timer unavailable";
const BUSY: &str = "host timer quota exhausted";

pub(super) fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

struct Alarm {
    deadline: Instant,
    wake: Wake,
    ready: Option<u64>,
}

#[derive(Default)]
struct State {
    alarms: BTreeMap<(Endpoint, u64), Alarm>,
    stopped: bool,
}

type Shared = (Mutex<State>, Condvar);

/// One host-owned thread for the opt-in timer route, regardless of the number of sleepers.
#[derive(Default)]
pub(super) struct Clock {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Clock {
    pub(super) fn pending(&self, caller: &Endpoint, id: u64) -> bool {
        self.shared
            .0
            .lock()
            .is_ok_and(|state| state.alarms.contains_key(&(caller.clone(), id)))
    }

    pub(super) fn sleep(&mut self, caller: Endpoint, id: u64, ms: u64, wake: Wake) -> Outcome<()> {
        if !(1..=3_600_000).contains(&ms) {
            return Err(super::services::REFUSED);
        }
        let (state, changed) = &*self.shared;
        let mut state = state.lock().map_err(|_| UNAVAILABLE)?;
        if state.alarms.len() >= MAX_PENDING
            || state
                .alarms
                .keys()
                .filter(|(owner, _)| *owner == caller)
                .count()
                >= PER_GENERATION
        {
            return Err(BUSY);
        }
        if self.worker.is_none() {
            let shared = Arc::clone(&self.shared);
            self.worker = Some(
                thread::Builder::new()
                    .name("heresia-timers".into())
                    .spawn(move || run(&shared))
                    .map_err(|_| UNAVAILABLE)?,
            );
        }
        state.alarms.insert(
            (caller, id),
            Alarm {
                deadline: Instant::now() + Duration::from_millis(ms),
                wake,
                ready: None,
            },
        );
        changed.notify_one();
        Ok(())
    }

    pub(super) fn cancel(&self, caller: &Endpoint, id: u64) -> bool {
        let (state, changed) = &*self.shared;
        let removed = state
            .lock()
            .is_ok_and(|mut state| state.alarms.remove(&(caller.clone(), id)).is_some());
        if removed {
            changed.notify_one();
        }
        removed
    }

    pub(super) fn revoke(&self, plugin: &str) {
        let (state, changed) = &*self.shared;
        if let Ok(mut state) = state.lock() {
            state.alarms.retain(|(caller, _), _| caller.id != plugin);
            changed.notify_one();
        }
    }

    pub(super) fn completed(&self) -> Vec<(Endpoint, u64, u64)> {
        let Ok(mut state) = self.shared.0.lock() else {
            return Vec::new();
        };
        state
            .alarms
            .extract_if(.., |_, alarm| alarm.ready.is_some())
            .filter_map(|((caller, id), alarm)| Some((caller, id, alarm.ready?)))
            .collect()
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let (state, changed) = &*self.shared;
            if let Ok(mut state) = state.lock() {
                state.stopped = true;
                changed.notify_one();
            }
            let _ = worker.join();
        }
    }
}

fn run((state, changed): &Shared) {
    let Ok(mut timers) = state.lock() else {
        return;
    };
    while !timers.stopped {
        let now = Instant::now();
        let mut wakes = Vec::new();
        let mut next = None;
        for alarm in timers
            .alarms
            .values_mut()
            .filter(|alarm| alarm.ready.is_none())
        {
            if alarm.deadline <= now {
                alarm.ready = Some(unix_ms());
                wakes.push(Arc::clone(&alarm.wake));
            } else {
                next =
                    Some(next.map_or(alarm.deadline, |other: Instant| other.min(alarm.deadline)));
            }
        }
        if !wakes.is_empty() {
            drop(timers);
            for wake in wakes {
                wake();
            }
            let Ok(guard) = state.lock() else {
                return;
            };
            timers = guard;
        } else if let Some(next) = next {
            let Ok((guard, _)) =
                changed.wait_timeout(timers, next.saturating_duration_since(Instant::now()))
            else {
                return;
            };
            timers = guard;
        } else {
            let Ok(guard) = changed.wait(timers) else {
                return;
            };
            timers = guard;
        }
    }
}
