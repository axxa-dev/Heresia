use super::{
    broker::Endpoint,
    executables::Executable,
    hash_cache::{Digests, Pacing},
    http, storage,
};
use crate::service::{EventFrame, Wake, encode_reply};
use heresia_api::{
    api::{Manifest, ProcessRef},
    service_bus::HostMethod,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub(super) const REFUSED: &str = "host service request refused";
pub(super) const TOO_LARGE: &str = "host service data exceeds limits";
pub(super) const TIMED_OUT: &str = "host service request timed out";
const CANCELLED: &str = "host service request cancelled";
const BUSY: &str = "host service quota exhausted";
pub(super) const UNAVAILABLE: &str = "host service unavailable";
const DEADLINE: Duration = Duration::from_secs(30);
/// Hashing runs at a bounded share of one core, so the largest permitted image needs minutes.
const HASH_DEADLINE: Duration = Duration::from_secs(180);
const RATE_WINDOW: Duration = Duration::from_secs(60);
const MAX_WORKERS: usize = 32;
const MAX_RATE_ENTRIES: usize = 1024;
const REVOKED: u8 = 1;
const COMMITTING: u8 = 2;

pub(super) type Outcome<T> = Result<T, &'static str>;
pub type SecretReader = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;
/// Answers a question about the recorded measurements; `None` when it cannot be answered.
pub type PastReader = Arc<dyn Fn(&PastQuery) -> Option<Value> + Send + Sync>;

/// The longest time one question may span.
const PAST_SPAN_MS: u64 = 31 * 86_400_000;
const PAST_METRICS: usize = 16;
const PAST_METRIC_BYTES: usize = 128;
const PAST_POINTS: u16 = 240;

/// What an extension asks about the recorded measurements, already within the host's bounds.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PastQuery {
    /// Milliseconds since the Unix epoch.
    pub from_ms: u64,
    pub to_ms: u64,
    /// The measurements to trace, by the identifier the application gives them.
    pub metrics: Vec<String>,
    /// How many points each trace has.
    pub points: u16,
}

impl PastQuery {
    fn bounded(self) -> Outcome<Self> {
        let span = self.to_ms.checked_sub(self.from_ms).ok_or(REFUSED)?;
        if span == 0 || span > PAST_SPAN_MS || self.points == 0 || self.metrics.is_empty() {
            return Err(REFUSED);
        }
        if self.points > PAST_POINTS
            || self.metrics.len() > PAST_METRICS
            || self
                .metrics
                .iter()
                .any(|metric| metric.len() > PAST_METRIC_BYTES)
        {
            return Err(TOO_LARGE);
        }
        if self
            .metrics
            .iter()
            .any(|metric| metric.is_empty() || metric.chars().any(char::is_control))
        {
            return Err(REFUSED);
        }
        Ok(self)
    }
}

pub(super) struct Control {
    deadline: Instant,
    state: AtomicU8,
    agent: Mutex<Option<ureq::Agent>>,
}

impl Control {
    #[cfg(test)]
    pub(super) fn new(now: Instant) -> Self {
        Self::with_limit(now, DEADLINE)
    }

    pub(super) fn with_limit(now: Instant, limit: Duration) -> Self {
        Self {
            deadline: now + limit,
            state: AtomicU8::new(0),
            agent: Mutex::new(None),
        }
    }

    pub(super) fn check(&self) -> Outcome<()> {
        self.remaining().map(|_| ())
    }

    pub(super) fn remaining(&self) -> Outcome<Duration> {
        if self.state.load(Ordering::Acquire) & REVOKED != 0 {
            return Err(CANCELLED);
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|duration| !duration.is_zero())
            .ok_or(TIMED_OUT)
    }

    pub(super) fn before_side_effect(&self) -> Outcome<()> {
        self.check()?;
        // Linearizes a final storage rename/removal against cancellation. A local write that
        // already started cannot be undone, but no new write starts once the call is cancelled.
        self.state
            .compare_exchange(0, COMMITTING, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| CANCELLED)
    }

    pub(super) fn register_agent(&self, agent: ureq::Agent) -> Outcome<()> {
        let mut slot = self.agent.lock().map_err(|_| UNAVAILABLE)?;
        self.check()?;
        *slot = Some(agent);
        Ok(())
    }

    fn cancel(&self) {
        self.state.fetch_or(REVOKED, Ordering::AcqRel);
        let agent = self.agent.lock().ok().and_then(|mut slot| slot.take());
        if let Some(agent) = agent {
            agent.shutdown();
        }
    }
}

pub(super) enum Request {
    Http(http::Plan),
    Sha256(ProcessRef),
    Storage(storage::Request),
    TimeNow,
    TimeSleep(u64),
    History(PastQuery),
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Sleep {
    ms: u64,
}

impl Request {
    pub(super) fn parse(method: HostMethod, payload: Value, manifest: &Manifest) -> Outcome<Self> {
        fn parse<T: serde::de::DeserializeOwned>(value: Value) -> Outcome<T> {
            serde_json::from_value(value).map_err(|_| REFUSED)
        }
        Ok(match method {
            HostMethod::Http => Self::Http(http::Plan::parse(payload, manifest)?),
            HostMethod::Sha256 => Self::Sha256(parse(payload)?),
            HostMethod::StorageGet => {
                Self::Storage(storage::Request::Get(parse::<storage::Key>(payload)?.key))
            }
            HostMethod::StoragePut => {
                let storage::Put { key, value, expect } = parse(payload)?;
                Self::Storage(storage::Request::Put(key, value, expect))
            }
            HostMethod::StorageDelete => {
                let storage::Delete { key, expect } = parse(payload)?;
                Self::Storage(storage::Request::Delete(key, expect))
            }
            HostMethod::StorageList => {
                let _: Empty = parse(payload)?;
                Self::Storage(storage::Request::List)
            }
            HostMethod::TimeNow => {
                let _: Empty = parse(payload)?;
                Self::TimeNow
            }
            HostMethod::TimeSleep => Self::TimeSleep(parse::<Sleep>(payload)?.ms),
            HostMethod::HistoryRead => Self::History(parse::<PastQuery>(payload)?.bounded()?),
        })
    }
}

pub(super) enum Work {
    Http(http::Plan, Option<Executable>),
    Sha256(Executable),
    Storage(storage::Request, String),
    History(PastQuery),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Resource {
    Http = 0,
    Files = 1,
    Storage = 2,
    History = 3,
}

impl Work {
    fn resource(&self) -> Resource {
        match self {
            Self::Http(..) => Resource::Http,
            Self::Sha256(_) => Resource::Files,
            Self::Storage(..) => Resource::Storage,
            Self::History(_) => Resource::History,
        }
    }
}

impl Resource {
    fn limits(self) -> (usize, usize) {
        // (simultaneous work, starts per rolling minute)
        match self {
            Self::Http => (2, 30),
            Self::Files | Self::Storage => (1, 256),
            // A question may read days of files.
            Self::History => (1, 30),
        }
    }

    fn deadline(self) -> Duration {
        match self {
            Self::Files => HASH_DEADLINE,
            Self::Http | Self::Storage | Self::History => DEADLINE,
        }
    }
}

struct RunningJob {
    caller: Endpoint,
    id: u64,
    resource: Resource,
    control: Arc<Control>,
    reply: bool,
}

pub(super) struct Completed {
    pub(super) caller: Endpoint,
    pub(super) id: u64,
    pub(super) frame: EventFrame,
}

pub(super) struct Jobs {
    active: BTreeMap<u64, RunningJob>,
    rates: BTreeMap<String, [VecDeque<Instant>; 4]>,
    next: u64,
    send: mpsc::Sender<(u64, Option<EventFrame>)>,
    receive: mpsc::Receiver<(u64, Option<EventFrame>)>,
    pub(super) secrets: SecretReader,
    /// Digests and the single hashing lane, shared by every plugin and process.
    pub(super) digests: Arc<Digests>,
    pub(super) transport: Arc<dyn http::Transport>,
    pub(super) storage_root: Option<PathBuf>,
    /// Absent where nothing is recorded, as in a command-line run.
    pub(super) past: Option<PastReader>,
}

impl Default for Jobs {
    fn default() -> Self {
        let (send, receive) = mpsc::channel();
        Self {
            active: BTreeMap::new(),
            rates: BTreeMap::new(),
            next: 0,
            send,
            receive,
            secrets: Arc::new(|_, _| None),
            digests: Arc::new(Digests::new(Pacing::background())),
            transport: Arc::new(http::Https),
            storage_root: None,
            past: None,
        }
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        for job in self.active.values() {
            job.control.cancel();
        }
    }
}

impl Jobs {
    pub(super) fn pending(&self, caller: &Endpoint, id: u64) -> bool {
        self.active
            .values()
            .any(|job| job.reply && &job.caller == caller && job.id == id)
    }

    pub(super) fn start(
        &mut self,
        caller: Endpoint,
        id: u64,
        work: Work,
        wake: Wake,
    ) -> Outcome<()> {
        let resource = work.resource();
        let (concurrent, per_minute) = resource.limits();
        if self.active.len() >= MAX_WORKERS
            || self
                .active
                .values()
                .filter(|job| job.caller.id == caller.id && job.resource == resource)
                .count()
                >= concurrent
        {
            return Err(BUSY);
        }
        let now = Instant::now();
        self.rates.retain(|_, trackers| {
            trackers.iter().any(|tracker| {
                tracker
                    .back()
                    .is_some_and(|at| now.duration_since(*at) < RATE_WINDOW)
            })
        });
        if self.rates.len() >= MAX_RATE_ENTRIES && !self.rates.contains_key(&caller.id) {
            return Err(BUSY);
        }
        let ledger = &mut self.rates.entry(caller.id.clone()).or_default()[resource as usize];
        while ledger
            .front()
            .is_some_and(|at| now.duration_since(*at) >= RATE_WINDOW)
        {
            ledger.pop_front();
        }
        if ledger.len() >= per_minute {
            return Err(BUSY);
        }
        let ticket = self.next.checked_add(1).ok_or(UNAVAILABLE)?;
        let control = Arc::new(Control::with_limit(now, resource.deadline()));
        let worker_control = Arc::clone(&control);
        let transport = Arc::clone(&self.transport);
        let storage_root = self.storage_root.clone();
        let plugin = caller.id.clone();
        let secrets = Arc::clone(&self.secrets);
        let digests = Arc::clone(&self.digests);
        let past = self.past.clone();
        let send = self.send.clone();
        std::thread::Builder::new()
            .name("heresia-host-service".into())
            .spawn(move || {
                let control = &worker_control;
                let result = control.check().and_then(|()| match work {
                    Work::Http(plan, image) => {
                        http::run(plan, image, &plugin, secrets, &*transport, control)
                    }
                    Work::Sha256(image) => super::executables::hash(&image, &digests, control),
                    Work::Storage(request, program) => storage::run(
                        storage_root.as_deref().ok_or(UNAVAILABLE)?,
                        &plugin,
                        &program,
                        request,
                        control,
                    ),
                    Work::History(query) => past
                        .as_ref()
                        .and_then(|read| read(&query))
                        .ok_or(UNAVAILABLE),
                });
                let result = control.check().and(result);
                let reply = encode_reply(id, result);
                if send.send((ticket, reply)).is_ok() {
                    wake();
                }
            })
            .map_err(|_| UNAVAILABLE)?;
        self.next = ticket;
        ledger.push_back(now);
        self.active.insert(
            ticket,
            RunningJob {
                caller,
                id,
                resource,
                control,
                reply: true,
            },
        );
        Ok(())
    }

    pub(super) fn cancel(&mut self, caller: &Endpoint, id: u64) -> bool {
        let Some(job) = self
            .active
            .values_mut()
            .find(|job| job.reply && job.caller == *caller && job.id == id)
        else {
            return false;
        };
        job.reply = false;
        job.control.cancel();
        true
    }

    pub(super) fn revoke(&mut self, plugin: &str) {
        for job in self
            .active
            .values_mut()
            .filter(|job| job.caller.id == plugin)
        {
            job.reply = false;
            job.control.cancel();
        }
    }

    pub(super) fn completed(&mut self) -> Vec<Completed> {
        let mut replies = Vec::new();
        for (ticket, frame) in self.receive.try_iter() {
            if let Some(job) = self.active.remove(&ticket)
                && job.reply
                && let Some(frame) = frame
            {
                replies.push(Completed {
                    caller: job.caller,
                    id: job.id,
                    frame,
                });
            }
        }
        let now = Instant::now();
        for job in self
            .active
            .values_mut()
            .filter(|job| job.reply && job.control.deadline <= now)
        {
            job.reply = false;
            job.control.cancel();
            if let Some(frame) = encode_reply(job.id, Err(TIMED_OUT)) {
                replies.push(Completed {
                    caller: job.caller.clone(),
                    id: job.id,
                    frame,
                });
            }
        }
        replies
    }
}
