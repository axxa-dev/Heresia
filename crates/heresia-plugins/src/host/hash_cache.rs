//! Digests of running executable images, shared by every plugin and process.
//!
//! One file usually backs many processes (a browser's helpers, a shell's children), and
//! hashing it again for each of them is the most expensive thing a plugin can ask the host
//! for. A digest is therefore keyed by the identity of the image on disk rather than by the
//! process or the plugin that asked. Images that are not known yet are hashed by a single
//! lane at a time, on a low-priority thread, using a bounded share of one core, so a burst
//! of requests never turns into a burst of CPU use.
use super::services::{Control, Outcome, REFUSED, UNAVAILABLE};
use sha2::{Digest as _, Sha256};
use std::{
    collections::HashMap,
    fs::{File, Metadata},
    io::Read,
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

/// Distinct images remembered. A desktop session rarely runs more than a few hundred.
const CAPACITY: usize = 2048;
const CHUNK: usize = 256 * 1024;
/// Share of one core the hash lane may use, in percent.
const DUTY_PERCENT: u32 = 3;
/// A single pause stays short so cancellation and deadlines are noticed promptly.
const MAX_PAUSE: Duration = Duration::from_millis(250);
/// How often a request waiting for the lane looks at its deadline again.
const QUEUE_POLL: Duration = Duration::from_millis(100);

/// What makes two opened files the same bytes: the same inode, unchanged since it was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Identity {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Identity {
    /// `None` where the platform cannot name an inode, so nothing is shared by guesswork.
    #[cfg(unix)]
    pub(super) fn of(metadata: &Metadata) -> Option<Self> {
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.size(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }

    #[cfg(not(unix))]
    pub(super) fn of(_: &Metadata) -> Option<Self> {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Digest {
    pub(super) sha256: String,
    pub(super) size: u64,
}

/// How much of a core hashing may take: after every chunk the lane sleeps long enough that
/// the CPU time it just used is `duty_percent` of the elapsed time.
#[derive(Clone, Copy)]
pub(super) struct Pacing {
    duty_percent: u32,
}

impl Pacing {
    pub(super) const fn background() -> Self {
        Self {
            duty_percent: DUTY_PERCENT,
        }
    }

    #[cfg(test)]
    pub(super) const fn unthrottled() -> Self {
        Self { duty_percent: 100 }
    }

    #[cfg(test)]
    pub(super) const fn share(duty_percent: u32) -> Self {
        Self { duty_percent }
    }

    /// Sleep that follows `busy` CPU time of work.
    pub(super) fn pause(self, busy: Duration) -> Duration {
        if self.duty_percent >= 100 {
            return Duration::ZERO;
        }
        let duty = self.duty_percent.max(1);
        (busy * (100 - duty) / duty).min(MAX_PAUSE)
    }
}

#[derive(Default)]
struct State {
    entries: HashMap<Identity, (Digest, u64)>,
    stamp: u64,
    lane_busy: bool,
    hits: u64,
    hashed_bytes: u64,
}

impl State {
    fn hit(&mut self, id: &Identity) -> Option<Digest> {
        self.stamp += 1;
        let stamp = self.stamp;
        let (digest, used) = self.entries.get_mut(id)?;
        *used = stamp;
        self.hits += 1;
        Some(digest.clone())
    }

    fn remember(&mut self, id: Identity, digest: Digest) {
        if self.entries.len() >= CAPACITY
            && !self.entries.contains_key(&id)
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| *key)
        {
            self.entries.remove(&oldest);
        }
        self.stamp += 1;
        self.entries.insert(id, (digest, self.stamp));
    }
}

pub(super) struct Digests {
    state: Mutex<State>,
    lane_freed: Condvar,
    pacing: Pacing,
}

impl Default for Digests {
    fn default() -> Self {
        Self::new(Pacing::background())
    }
}

enum Entry<'a> {
    Known(Digest),
    Lane(Lane<'a>),
}

/// Exclusive right to hash. Releasing it wakes the next request, which first looks at what
/// this one learned.
struct Lane<'a>(&'a Digests);

impl Drop for Lane<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.0.state.lock() {
            state.lane_busy = false;
        }
        self.0.lane_freed.notify_all();
    }
}

impl Digests {
    pub(super) fn new(pacing: Pacing) -> Self {
        Self {
            state: Mutex::new(State::default()),
            lane_freed: Condvar::new(),
            pacing,
        }
    }

    /// The digest of the opened image: remembered, learned by another request while this one
    /// waited, or computed here under the lane's priority and CPU budget.
    pub(super) fn digest(
        &self,
        id: Option<Identity>,
        file: File,
        size: u64,
        control: &Control,
    ) -> Outcome<Digest> {
        let lane = match self.enter(id.as_ref(), control)? {
            Entry::Known(digest) => return Ok(digest),
            Entry::Lane(lane) => lane,
        };
        lower_priority();
        let mut stream = file.take(size + 1);
        let mut sha = Sha256::new();
        let mut buffer = vec![0_u8; CHUNK];
        let mut read = 0_u64;
        loop {
            control.check()?;
            let started = Mark::now();
            let count = stream.read(&mut buffer).map_err(|_| REFUSED)?;
            if count == 0 {
                break;
            }
            read += count as u64;
            if read > size {
                return Err(REFUSED);
            }
            sha.update(&buffer[..count]);
            let pause = self.pacing.pause(started.busy());
            if !pause.is_zero() {
                std::thread::sleep(pause);
            }
        }
        control.check()?;
        if read != size {
            return Err(REFUSED);
        }
        let digest = Digest {
            sha256: hex::encode(sha.finalize()),
            size,
        };
        // Only an image still identical to the one that was opened is worth remembering.
        let unchanged = stream
            .get_ref()
            .metadata()
            .ok()
            .and_then(|metadata| Identity::of(&metadata))
            == id;
        let mut state = self.state.lock().map_err(|_| UNAVAILABLE)?;
        state.hashed_bytes += size;
        if let Some(id) = id.filter(|_| unchanged) {
            state.remember(id, digest.clone());
        }
        drop(state);
        drop(lane);
        Ok(digest)
    }

    fn enter(&self, id: Option<&Identity>, control: &Control) -> Outcome<Entry<'_>> {
        let mut state = self.state.lock().map_err(|_| UNAVAILABLE)?;
        loop {
            if let Some(digest) = id.and_then(|id| state.hit(id)) {
                return Ok(Entry::Known(digest));
            }
            if !state.lane_busy {
                state.lane_busy = true;
                return Ok(Entry::Lane(Lane(self)));
            }
            control.check()?;
            state = self
                .lane_freed
                .wait_timeout(state, QUEUE_POLL)
                .map_err(|_| UNAVAILABLE)?
                .0;
        }
    }

    #[cfg(test)]
    pub(super) fn stats(&self) -> (u64, u64) {
        let state = self.state.lock().unwrap();
        (state.hits, state.hashed_bytes)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.state.lock().unwrap().entries.len()
    }
}

/// CPU time of the calling thread, so waiting for the disk does not slow the lane further.
struct Mark {
    cpu: Option<Duration>,
    wall: Instant,
}

impl Mark {
    fn now() -> Self {
        Self {
            cpu: thread_cpu(),
            wall: Instant::now(),
        }
    }

    fn busy(&self) -> Duration {
        match (self.cpu, thread_cpu()) {
            (Some(before), Some(after)) => after.saturating_sub(before),
            _ => self.wall.elapsed(),
        }
    }
}

#[cfg(unix)]
fn thread_cpu() -> Option<Duration> {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid, writable timespec for the whole call.
    let status = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
    (status == 0).then(|| {
        Duration::new(
            u64::try_from(now.tv_sec).unwrap_or(0),
            u32::try_from(now.tv_nsec).unwrap_or(0),
        )
    })
}

#[cfg(not(unix))]
fn thread_cpu() -> Option<Duration> {
    None
}

/// Lowest ordinary CPU and disk priority for the calling worker thread, so hashing yields to
/// the interface and to every other program. Failure leaves the defaults.
#[cfg(target_os = "linux")]
fn lower_priority() {
    const IOPRIO_WHO_PROCESS: libc::c_long = 1;
    const IOPRIO_CLASS_BEST_EFFORT: libc::c_long = 2;
    const IOPRIO_CLASS_SHIFT: libc::c_long = 13;
    // SAFETY: both calls take scalar arguments and affect only the calling thread (a zero
    // target means "me"); a refusal is reported through the return value, which is ignored.
    unsafe {
        let _ = libc::setpriority(libc::PRIO_PROCESS, 0, 19);
        let _ = libc::syscall(
            libc::SYS_ioprio_set,
            IOPRIO_WHO_PROCESS,
            0 as libc::c_long,
            (IOPRIO_CLASS_BEST_EFFORT << IOPRIO_CLASS_SHIFT) | 7,
        );
    }
}

#[cfg(not(target_os = "linux"))]
fn lower_priority() {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::Arc;

    fn image(bytes: &[u8]) -> (tempfile::NamedTempFile, File, Metadata) {
        let mut temporary = tempfile::NamedTempFile::new().unwrap();
        temporary.write_all(bytes).unwrap();
        temporary.flush().unwrap();
        let file = File::open(temporary.path()).unwrap();
        let metadata = file.metadata().unwrap();
        (temporary, file, metadata)
    }

    fn control() -> Control {
        Control::new(Instant::now())
    }

    #[test]
    fn pause_keeps_cpu_use_at_the_configured_share_and_stays_short() {
        let busy = Duration::from_millis(1);
        assert_eq!(Pacing::unthrottled().pause(busy), Duration::ZERO);
        assert_eq!(Pacing::share(50).pause(busy), Duration::from_millis(1));
        assert_eq!(Pacing::share(25).pause(busy), Duration::from_millis(3));
        let pause = Pacing::background().pause(busy);
        let share = busy.as_secs_f64() / (busy + pause).as_secs_f64();
        assert!(
            (share - f64::from(DUTY_PERCENT) / 100.0).abs() < 0.001,
            "{share}"
        );
        // A slow disk or a stalled clock never produces a pause that outlasts a deadline check.
        assert_eq!(
            Pacing::background().pause(Duration::from_secs(5)),
            MAX_PAUSE
        );
        assert_eq!(Pacing::share(0).pause(busy), (busy * 99).min(MAX_PAUSE));
    }

    #[test]
    fn a_repeated_request_reuses_bytes_only_with_a_stable_identity() {
        let digests = Digests::new(Pacing::unthrottled());
        let bytes = vec![7_u8; CHUNK * 2 + 17];
        let (_keep, file, metadata) = image(&bytes);
        let id = Identity::of(&metadata);
        let first = digests
            .digest(id, file, bytes.len() as u64, &control())
            .unwrap();
        assert_eq!(first.sha256, hex::encode(Sha256::digest(&bytes)));
        assert_eq!(first.size, bytes.len() as u64);
        assert_eq!(digests.stats(), (0, bytes.len() as u64));
        // Reopen the very same file. Without a stable identity every request must read it again.
        let file = File::open(_keep.path()).unwrap();
        let again = digests
            .digest(id, file, bytes.len() as u64, &control())
            .unwrap();
        assert_eq!(again, first);
        let expected = if cfg!(unix) {
            (1, bytes.len() as u64)
        } else {
            (0, 2 * bytes.len() as u64)
        };
        assert_eq!(digests.stats(), expected);
    }

    #[test]
    fn a_changed_or_different_file_is_never_answered_from_another_identity() {
        let digests = Digests::new(Pacing::unthrottled());
        let (_one, file, metadata) = image(b"first");
        let one = Identity::of(&metadata);
        digests.digest(one, file, 5, &control()).unwrap();
        let (_two, file, metadata) = image(b"other");
        let two = Identity::of(&metadata);
        if cfg!(unix) {
            assert_ne!(one, two, "distinct inodes");
        } else {
            assert_eq!((one, two), (None, None));
        }
        let hashed = digests.digest(two, file, 5, &control()).unwrap();
        assert_eq!(hashed.sha256, hex::encode(Sha256::digest(b"other")));
        assert_eq!(digests.stats(), (0, 10));
        assert_eq!(digests.len(), if cfg!(unix) { 2 } else { 0 });
    }

    #[test]
    fn changing_an_image_cannot_return_the_previous_digest() {
        let digests = Digests::new(Pacing::unthrottled());
        let (temporary, file, before) = image(b"abc");
        let before = Identity::of(&before);
        let old = digests.digest(before, file, 3, &control()).unwrap();
        std::fs::write(temporary.path(), b"abcd").unwrap();
        let file = File::open(temporary.path()).unwrap();
        let after = Identity::of(&file.metadata().unwrap());
        if cfg!(unix) {
            assert_ne!(before, after);
        }
        let new = digests.digest(after, file, 4, &control()).unwrap();
        assert_ne!(old, new);
        assert_eq!(new.sha256, hex::encode(Sha256::digest(b"abcd")));
        assert_eq!(digests.stats(), (0, 7));
    }

    #[test]
    fn memory_is_bounded_and_evicts_the_least_recently_used_image() {
        let mut state = State::default();
        let id = |inode| Identity {
            device: 1,
            inode,
            size: 1,
            modified: (0, 0),
            changed: (0, 0),
        };
        let digest = |n: u64| Digest {
            sha256: format!("{n:064x}"),
            size: n,
        };
        for inode in 0..CAPACITY as u64 {
            state.remember(id(inode), digest(inode));
        }
        assert!(state.hit(&id(0)).is_some(), "refreshes the oldest entry");
        state.remember(id(CAPACITY as u64), digest(0));
        assert_eq!(state.entries.len(), CAPACITY);
        assert!(state.hit(&id(0)).is_some());
        assert!(state.hit(&id(1)).is_none(), "the least recently used went");
        state.remember(id(0), digest(1));
        assert_eq!(state.entries.len(), CAPACITY, "replacing never grows");
    }

    #[test]
    fn concurrent_requests_share_a_hash_only_with_a_stable_identity() {
        let digests = Arc::new(Digests::new(Pacing::share(50)));
        let bytes = vec![3_u8; CHUNK * 8];
        let (_keep, _file, metadata) = image(&bytes);
        let id = Identity::of(&metadata);
        let path = _keep.path().to_owned();
        let workers: Vec<_> = (0..4)
            .map(|_| {
                let digests = Arc::clone(&digests);
                let path = path.clone();
                let size = bytes.len() as u64;
                std::thread::spawn(move || {
                    let file = File::open(path).unwrap();
                    digests.digest(id, file, size, &control()).unwrap()
                })
            })
            .collect();
        let results: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
        assert!(results.windows(2).all(|pair| pair[0] == pair[1]));
        let (hits, hashed) = digests.stats();
        if cfg!(unix) {
            assert_eq!(hashed, bytes.len() as u64, "read the image exactly once");
            assert_eq!(hits, 3);
        } else {
            assert_eq!(hashed, 4 * bytes.len() as u64);
            assert_eq!(hits, 0);
            assert_eq!(digests.len(), 0);
        }
    }

    #[test]
    fn a_request_waiting_for_the_lane_honors_cancellation() {
        let digests = Digests::new(Pacing::unthrottled());
        let held = digests.enter(None, &control()).unwrap();
        assert!(matches!(held, Entry::Lane(_)));
        let (_keep, file, metadata) = image(b"queued");
        let waiting = Control::with_limit(Instant::now(), Duration::from_millis(150));
        let started = Instant::now();
        let result = digests.digest(Identity::of(&metadata), file, 6, &waiting);
        assert!(result.is_err(), "the deadline applies while queued");
        assert!(started.elapsed() < Duration::from_secs(2));
        drop(held);
        let (_keep, file, metadata) = image(b"queued");
        assert!(
            digests
                .digest(Identity::of(&metadata), file, 6, &control())
                .is_ok()
        );
    }

    #[test]
    fn a_file_longer_than_announced_or_shorter_is_refused_and_not_remembered() {
        let digests = Digests::new(Pacing::unthrottled());
        let (_keep, file, metadata) = image(b"twelve bytes");
        let id = Identity::of(&metadata);
        assert!(digests.digest(id, file, 11, &control()).is_err());
        let (_keep2, file, _) = image(b"twelve bytes");
        assert!(digests.digest(id, file, 13, &control()).is_err());
        assert_eq!(digests.len(), 0);
        // The lane was released on both failures.
        let (_keep3, file, metadata) = image(b"ok");
        assert!(
            digests
                .digest(Identity::of(&metadata), file, 2, &control())
                .is_ok()
        );
    }
}
