//! Recording what is measured and answering about the past.
//!
//! The process that samples (the desktop owner while a window is open, `heresia record` after it closes) gives every
//! sample to a [`Store`]. The store makes frames of them, keeps the last hour in memory and hands each frame to a
//! thread of its own that writes the day's file, so sampling never waits for the disk: a frame the thread has no
//! room for is dropped and shows as a gap.
//!
//! One process writes at a time, decided by two locks in the history folder. `writer.lock` is held by whoever
//! writes. `claim.lock` is held by an owner with a window for as long as it lives: a recorder with no window that
//! sees the claim stops writing and lets go, and takes up again when the claim is gone.
use crate::config::{Config, HistoryConfig};
use heresia_core::{
    Monitor, Snapshot,
    history::{self, Aggregator, Answer, COARSE_MILLIS, FRAME_MILLIS, Frame, Query, Ring, log},
    performance::{Catalog, build_catalog},
};
use languages::title;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FOLDER: &str = "history";
const WRITER: &str = "writer.lock";
const CLAIM: &str = "claim.lock";
const RECORDER: &str = "recorder.lock";
/// What memory answers for without the disk.
pub const MEMORY_MILLIS: u64 = 3_600_000;
/// The days kept as they were recorded; older ones are made of one frame a minute.
const FINE_DAYS: u64 = 7;
/// The frames that may wait for the disk: about twenty minutes.
const QUEUE: usize = 256;
/// How often the folder is looked after while the day does not change.
const UPKEEP: Duration = Duration::from_secs(3600);
/// How often the writer looks again when it could not write.
const AGAIN: Duration = Duration::from_secs(2);
const BUSY: &str = title!("Another Heresia process is writing the history. Try again in a moment.");
const NOT_CLEARED: &str = title!("The history could not be removed.");

/// The folder the history of the profile at `config_path` is kept in.
pub fn folder(config_path: &Path) -> PathBuf {
    crate::config::profile_dir(config_path).join(FOLDER)
}

/// What is being done with the frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum State {
    /// Kept in memory only: writing to disk is switched off.
    Memory,
    /// Written to disk.
    Recording,
    /// Not written yet: another process is writing and has been asked to let go.
    Waiting,
    /// Not written: the folder or the day's file could not be written.
    Failed,
}

/// What there is of the past.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub state: State,
    /// The days on disk.
    pub days: u32,
    /// The bytes they take.
    pub bytes: u64,
    /// The first millisecond of the oldest day on disk.
    pub oldest_millis: Option<u64>,
}

struct Memory {
    aggregator: Aggregator,
    ring: Ring,
}

enum Message {
    Frame(Frame),
    Configure(HistoryConfig),
    Clear(mpsc::SyncSender<Result<(), &'static str>>),
    Stop,
}

struct Shared {
    folder: PathBuf,
    memory: Mutex<Memory>,
    state: AtomicU8,
}

impl Shared {
    fn memory(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.memory
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn set(&self, state: State) {
        self.state.store(state as u8, Ordering::Release);
    }
}

/// The frames of this process: the last hour in memory and, when switched on, the days on disk.
pub struct Store {
    shared: Arc<Shared>,
    enabled: Mutex<bool>,
    queue: mpsc::SyncSender<Message>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

fn lock_file(folder: &Path, name: &str) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(name))
}

fn make_folder(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Whether an owner with a window says it records into `folder`.
fn claimed(folder: &Path) -> bool {
    let Ok(file) = OpenOptions::new().read(true).open(folder.join(CLAIM)) else {
        return false;
    };
    // Shared, so that two that look at the same moment never take each other for a claim.
    match heresia_plugins::file_lock::try_lock_shared(&file) {
        // It goes with the file, at the end of this.
        Ok(()) => false,
        Err(TryLockError::WouldBlock) => true,
        Err(TryLockError::Error(_)) => false,
    }
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}

struct Writer {
    shared: Arc<Shared>,
    settings: HistoryConfig,
    claims: bool,
    claim: Option<File>,
    /// The lock of whoever writes, with the files it guards.
    journal: Option<(File, log::Journal)>,
    pending: VecDeque<Frame>,
    upkept: Option<(u64, Instant)>,
}

impl Writer {
    fn take_locks(&mut self) -> Result<(), State> {
        if self.journal.is_some() {
            return Ok(());
        }
        make_folder(&self.shared.folder).map_err(|_| State::Failed)?;
        if self.claims && self.claim.is_none() {
            let file = lock_file(&self.shared.folder, CLAIM).map_err(|_| State::Failed)?;
            // A recorder that looks at the claim holds it for an instant; the next round takes it.
            if crate::file_lock::acquire(&file).is_ok() {
                self.claim = Some(file);
            }
        }
        let file = lock_file(&self.shared.folder, WRITER).map_err(|_| State::Failed)?;
        match crate::file_lock::acquire(&file) {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(State::Waiting),
            Err(TryLockError::Error(_)) => return Err(State::Failed),
        }
        let journal = log::Journal::open(&self.shared.folder).map_err(|_| State::Failed)?;
        self.journal = Some((file, journal));
        self.upkept = None;
        Ok(())
    }

    fn release(&mut self) {
        if let Some((file, mut journal)) = self.journal.take() {
            journal.close();
            let _ = file.unlock();
        }
    }

    fn upkeep(&mut self) {
        let today = log::day_of(now_millis());
        if self
            .upkept
            .is_some_and(|(day, at)| day == today && at.elapsed() < UPKEEP)
        {
            return;
        }
        self.upkept = Some((today, Instant::now()));
        // A day that cannot be made smaller or removed now is tried again at the next upkeep.
        let _ = log::keep(
            &self.shared.folder,
            today,
            FINE_DAYS,
            COARSE_MILLIS,
            usize::from(self.settings.top),
            u64::from(self.settings.days),
            u64::from(self.settings.megabytes) << 20,
        );
    }

    fn write(&mut self) {
        if !self.settings.enabled {
            self.pending.clear();
            self.release();
            self.shared.set(State::Memory);
            return;
        }
        if self.pending.is_empty() && self.journal.is_some() {
            return;
        }
        if let Err(state) = self.take_locks() {
            self.shared.set(state);
            return;
        }
        self.shared.set(State::Recording);
        while let Some(frame) = self.pending.pop_front() {
            let shared = &self.shared;
            let Some((_, journal)) = &mut self.journal else {
                return;
            };
            let written = journal.append_lent(&frame, |encode| {
                // Held for as long as it takes to put one frame into bytes, never across a write.
                encode(shared.memory().aggregator.names());
            });
            if written.is_err() {
                // The frame is not tried again: what could not be written is a gap, and the next frame starts a
                // new attempt at the file.
                self.release();
                self.shared.set(State::Failed);
                return;
            }
        }
        self.upkeep();
    }

    fn clear(&mut self) -> Result<(), &'static str> {
        self.pending.clear();
        // Whoever writes must be this process, or nobody: a file removed under another writer would go on being
        // written to with no name.
        match self.take_locks() {
            Ok(()) => {}
            Err(State::Waiting) => return Err(BUSY),
            Err(_) if !self.shared.folder.exists() => return Ok(()),
            Err(_) => return Err(NOT_CLEARED),
        }
        let lock = self.journal.take().map(|(file, mut journal)| {
            journal.close();
            file
        });
        let cleared = log::clear(&self.shared.folder);
        if let Some(file) = lock {
            let _ = file.unlock();
        }
        self.shared.memory().ring.clear();
        cleared.map(|_| ()).map_err(|_| NOT_CLEARED)
    }

    fn run(mut self, messages: mpsc::Receiver<Message>) {
        self.write();
        loop {
            let waits = self.settings.enabled && self.journal.is_none();
            let message = if waits {
                match messages.recv_timeout(AGAIN) {
                    Ok(message) => Some(message),
                    Err(mpsc::RecvTimeoutError::Timeout) => None,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match messages.recv() {
                    Ok(message) => Some(message),
                    Err(_) => break,
                }
            };
            match message {
                Some(Message::Frame(frame)) => {
                    if self.settings.enabled {
                        if self.pending.len() == QUEUE {
                            self.pending.pop_front();
                        }
                        self.pending.push_back(frame);
                    }
                }
                Some(Message::Configure(settings)) => {
                    self.settings = settings;
                    self.upkept = None;
                }
                Some(Message::Clear(reply)) => {
                    let _ = reply.send(self.clear());
                }
                Some(Message::Stop) => {
                    self.write();
                    break;
                }
                None => {}
            }
            self.write();
        }
        self.release();
    }
}

impl Store {
    /// Start keeping frames for the profile whose history is in `folder`. `memory_millis` is how much of the past
    /// memory answers for; `claims` says this process records for a window, before any process without one.
    pub fn start(
        folder: PathBuf,
        settings: &HistoryConfig,
        memory_millis: u64,
        claims: bool,
    ) -> io::Result<Arc<Self>> {
        let shared = Arc::new(Shared {
            folder,
            memory: Mutex::new(Memory {
                aggregator: Aggregator::new(usize::from(settings.top), &settings.follow),
                ring: Ring::new(memory_millis),
            }),
            state: AtomicU8::new(State::Memory as u8),
        });
        let (queue, messages) = mpsc::sync_channel(QUEUE);
        let writer = Writer {
            shared: Arc::clone(&shared),
            settings: settings.clone(),
            claims,
            claim: None,
            journal: None,
            pending: VecDeque::new(),
            upkept: None,
        };
        let worker = thread::Builder::new()
            .name("heresia-history".into())
            .spawn(move || writer.run(messages))?;
        Ok(Arc::new(Self {
            shared,
            enabled: Mutex::new(settings.enabled),
            queue,
            worker: Mutex::new(Some(worker)),
        }))
    }

    /// Follow settings the person changed.
    pub fn configure(&self, settings: &HistoryConfig) {
        self.shared
            .memory()
            .aggregator
            .set_processes(usize::from(settings.top), &settings.follow);
        *self
            .enabled
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = settings.enabled;
        // Settings are never dropped for a full queue: the writer empties it within moments.
        let _ = self.queue.send(Message::Configure(settings.clone()));
    }

    /// Take one sample in. Never waits for the disk.
    pub fn sample(&self, catalog: &Catalog, inventory: Option<&Snapshot>, interval_millis: u64) {
        let frame = {
            let mut memory = self.shared.memory();
            let frame = memory
                .aggregator
                .accept(catalog, inventory, interval_millis);
            if let Some(frame) = &frame {
                memory.ring.push(frame.clone());
            }
            frame
        };
        self.hand(frame);
    }

    fn hand(&self, frame: Option<Frame>) {
        if let Some(frame) = frame
            && *self
                .enabled
                .lock()
                .unwrap_or_else(|error| error.into_inner())
        {
            // No room means the disk is slower than the samples: the frame is a gap on disk, not a wait here.
            let _ = self.queue.try_send(Message::Frame(frame));
        }
    }

    /// What `query` asks about, from memory and, when writing is switched on, from the days on disk.
    pub fn answer(&self, query: &Query) -> Answer {
        // A list of processes for a moment may come from a little before or after the time asked about.
        let reach = 120_000;
        let (names, frames, start_millis) = {
            let memory = self.shared.memory();
            (
                memory.aggregator.names().clone(),
                memory.ring.between(
                    query.from_millis.saturating_sub(reach),
                    query.to_millis.saturating_add(reach),
                ),
                memory.ring.start_millis(),
            )
        };
        let on_disk = *self
            .enabled
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        history::answer(
            query,
            on_disk.then_some(self.shared.folder.as_path()),
            Some(history::Memory {
                names: &names,
                frames: &frames,
                start_millis,
            }),
        )
    }

    /// The measurements of a time as plain data for a reader outside the application: traces and the times
    /// nothing was recorded, never a process. The caller bounds what is asked.
    pub fn measurements(
        &self,
        from_millis: u64,
        to_millis: u64,
        metrics: &[String],
        points: u16,
    ) -> serde_json::Value {
        /// The gaps told at most: the most recent ones.
        const GAPS: usize = 256;
        // The shortest decimal of the recorded `f32`, not the digits of its widening.
        let number = |value: f32| value.to_string().parse::<f64>().ok();
        let answer = self.answer(&Query {
            from_millis,
            to_millis,
            metrics: metrics.to_vec(),
            points,
            ..Default::default()
        });
        let traces: Vec<serde_json::Value> = answer
            .traces
            .iter()
            .map(|trace| {
                let points: Vec<Option<[Option<f64>; 2]>> = trace
                    .points
                    .iter()
                    .map(|point| point.map(|(mean, peak)| [number(mean), number(peak)]))
                    .collect();
                serde_json::json!({
                    "metric": trace.series.id,
                    "device": trace.series.device,
                    "name": trace.series.name,
                    "unit": trace.series.unit,
                    "maximum": trace.series.maximum,
                    "points": points,
                })
            })
            .collect();
        let gaps = &answer.gaps[answer.gaps.len().saturating_sub(GAPS)..];
        serde_json::json!({
            "from_ms": answer.from_millis,
            "to_ms": answer.to_millis,
            "step_ms": answer.step_millis,
            "oldest_ms": answer.oldest_millis,
            "traces": traces,
            "gaps": gaps,
        })
    }

    pub fn state(&self) -> State {
        match self.shared.state.load(Ordering::Acquire) {
            1 => State::Recording,
            2 => State::Waiting,
            3 => State::Failed,
            _ => State::Memory,
        }
    }

    pub fn status(&self) -> Status {
        status(&self.shared.folder, self.state())
    }

    /// Remove every day on disk and what memory holds.
    pub fn clear(&self) -> Result<Status, String> {
        let (reply, done) = mpsc::sync_channel(1);
        self.queue
            .send(Message::Clear(reply))
            .map_err(|_| NOT_CLEARED.to_owned())?;
        done.recv_timeout(Duration::from_secs(30))
            .map_err(|_| NOT_CLEARED.to_owned())?
            .map_err(str::to_owned)?;
        Ok(self.status())
    }

    /// Whether an owner with a window says it records here.
    pub fn claimed(&self) -> bool {
        claimed(&self.shared.folder)
    }

    /// End the frame being filled, write what waits and let the files go.
    pub fn shutdown(&self) {
        let last = self.shared.memory().aggregator.close();
        self.hand(last);
        let worker = self
            .worker
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        if let Some(worker) = worker {
            let _ = self.queue.send(Message::Stop);
            let _ = worker.join();
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn status(folder: &Path, state: State) -> Status {
    let days = log::days(folder).unwrap_or_default();
    Status {
        state,
        days: days.len() as u32,
        bytes: days.iter().map(|day| day.bytes).sum(),
        oldest_millis: days.first().map(|day| log::day_start(day.day)),
    }
}

fn records(config: &Config) -> bool {
    config.history.enabled && config.history.background
}

/// After the window of the profile at `config_path` closed: go on recording in a process with no window, if the
/// person asked for that. The process is this program, started apart from whoever started the window. Android has no
/// such processes: there the recording ends with the window.
pub(crate) fn continue_without_window(config_path: &Path) {
    if cfg!(target_os = "android")
        || !Config::load(config_path).is_ok_and(|config| records(&config))
    {
        return;
    }
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let mut command = std::process::Command::new(program);
    command
        .arg("--config")
        .arg(config_path)
        .arg("record")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // A group of its own: what ends the window's group does not end it.
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    // Not waited for: it outlives this process.
    let _ = command.spawn();
}

/// Record with no window for as long as the person's settings ask for it: `heresia record`. While a window is
/// open it records itself and this process only waits. Returns when recording in the background is switched off,
/// or when another process already does this.
pub fn record(config_path: Option<PathBuf>) -> Result<(), String> {
    let path = config_path.map_or_else(crate::config::default_path, Ok)?;
    let folder = folder(&path);
    if !records(&Config::load(&path)?) {
        return Ok(());
    }
    make_folder(&folder).map_err(|_| title!("The history folder could not be made."))?;
    let instance = lock_file(&folder, RECORDER)
        .map_err(|_| title!("The history folder could not be written."))?;
    if crate::file_lock::acquire(&instance).is_err() {
        // Another process with no window already records for this profile.
        return Ok(());
    }
    loop {
        while claimed(&folder) {
            thread::sleep(AGAIN);
        }
        let config = Config::load(&path)?;
        if !records(&config) {
            return Ok(());
        }
        record_until_claimed(&path, &folder, config.history)?;
    }
}

fn record_until_claimed(path: &Path, folder: &Path, settings: HistoryConfig) -> Result<(), String> {
    const UNAVAILABLE: &str = title!("The system could not be sampled.");
    let store = Store::start(folder.to_owned(), &settings, 0, false).map_err(|_| UNAVAILABLE)?;
    let (wake, woken) = mpsc::sync_channel(1);
    let monitor = Monitor::start(
        Duration::from_millis(FRAME_MILLIS),
        Arc::new(move || {
            let _ = wake.try_send(());
        }),
    )
    .map_err(|_| UNAVAILABLE)?;
    let mut settings = settings;
    let mut taken = 0;
    let mut read = Instant::now();
    let outcome = loop {
        let _ = woken.recv_timeout(Duration::from_millis(2 * FRAME_MILLIS));
        if store.claimed() {
            break Ok(());
        }
        if let Some(snapshot) = monitor
            .latest()
            .filter(|snapshot| snapshot.sequence > taken)
        {
            taken = snapshot.sequence;
            store.sample(&build_catalog(&snapshot), Some(&snapshot), FRAME_MILLIS);
        }
        if read.elapsed() >= Duration::from_secs(30) {
            read = Instant::now();
            // Settings that cannot be read for a moment (being saved) are read again later.
            if let Ok(config) = Config::load(path) {
                if !records(&config) {
                    break Ok(());
                }
                if config.history != settings {
                    settings = config.history;
                    store.configure(&settings);
                }
            }
        }
    };
    monitor.shutdown();
    store.shutdown();
    outcome
}

/// What `heresia history` prints: the days on disk and the answer to one question, read without any other process.
pub fn report(config_path: Option<PathBuf>, query: &Query) -> Result<serde_json::Value, String> {
    let path = config_path.map_or_else(crate::config::default_path, Ok)?;
    let folder = folder(&path);
    let days: Vec<serde_json::Value> = log::days(&folder)
        .map_err(|_| title!("The history folder could not be read."))?
        .into_iter()
        .map(|day| {
            let (year, month, of_month) = log::date_of(day.day);
            serde_json::json!({
                "date": format!("{year:04}-{month:02}-{of_month:02}"),
                "bytes": day.bytes,
            })
        })
        .collect();
    let answer = history::answer(query, Some(&folder), None);
    Ok(serde_json::json!({"api_version": 1, "days": days, "answer": answer}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use heresia_core::performance::{Metric, Unit};

    fn catalog(second: u64, cpu: f64) -> Catalog {
        let mut catalog = Catalog {
            sequence: second,
            time_millis: second * 1000,
            ..Default::default()
        };
        catalog.metrics.insert(
            "cpu/utilization".into(),
            Metric {
                id: "cpu/utilization".into(),
                device_id: "cpu".into(),
                name: "Utilization".into(),
                unit: Unit::Percent,
                value: Some(cpu),
                maximum: Some(100.),
            },
        );
        catalog
    }

    fn query(from: u64, to: u64) -> Query {
        Query {
            from_millis: from * 1000,
            to_millis: to * 1000,
            metrics: vec!["cpu/utilization".into()],
            points: ((to - from) / 5) as u16,
            ..Default::default()
        }
    }

    fn settings(enabled: bool) -> HistoryConfig {
        HistoryConfig {
            enabled,
            ..Default::default()
        }
    }

    /// A day far from today, so that looking after the folder never touches what a test wrote.
    const DAY: u64 = 40_000 * 86_400;

    fn feed(store: &Store, from: u64, seconds: u64, cpu: f64) {
        for second in from..from + seconds {
            store.sample(&catalog(DAY + second, cpu), None, 1000);
        }
    }

    #[test]
    fn what_is_recorded_is_answered_from_memory_and_after_a_restart_from_the_disk() {
        let profile = tempfile::tempdir().unwrap();
        let folder = profile.path().join(FOLDER);
        let store = Store::start(folder.clone(), &settings(true), MEMORY_MILLIS, true).unwrap();
        feed(&store, 0, 20, 40.);
        // The frame being filled is not the past yet; the three before it are.
        let live = store.answer(&query(DAY, DAY + 20));
        assert_eq!(
            live.traces[0].points,
            [Some((40., 40.)), Some((40., 40.)), Some((40., 40.)), None]
        );
        store.shutdown();
        assert_eq!(store.state(), State::Recording);
        let status = store.status();
        assert_eq!((status.days, status.oldest_millis), (1, Some(DAY * 1000)));
        assert!(status.bytes > 0);
        drop(store);
        // Another run of the program knows what the first one wrote, with nothing in memory.
        let again = Store::start(folder.clone(), &settings(true), MEMORY_MILLIS, true).unwrap();
        let past = again.answer(&query(DAY, DAY + 20));
        assert_eq!(past.traces[0].points, [Some((40., 40.)); 4]);
        assert!(past.gaps.is_empty());
        // Removed, there is nothing left on disk or in memory.
        feed(&again, 20, 10, 60.);
        assert_eq!(again.clear().unwrap().days, 0);
        assert!(again.answer(&query(DAY, DAY + 30)).traces.is_empty());
    }

    #[test]
    fn a_reader_outside_is_told_measurements_and_gaps_and_no_process() {
        let profile = tempfile::tempdir().unwrap();
        let store = Store::start(
            profile.path().join(FOLDER),
            &settings(false),
            MEMORY_MILLIS,
            true,
        )
        .unwrap();
        feed(&store, 0, 11, 12.5);
        feed(&store, 30, 11, 50.);
        let told = store.measurements(
            DAY * 1000,
            (DAY + 40) * 1000,
            &["cpu/utilization".into(), "never/recorded".into()],
            8,
        );
        assert_eq!(
            told,
            serde_json::json!({
                "from_ms": DAY * 1000,
                "to_ms": (DAY + 40) * 1000,
                "step_ms": 5000,
                "oldest_ms": DAY * 1000,
                "traces": [{
                    "metric": "cpu/utilization",
                    "device": "",
                    "name": "Utilization",
                    "unit": "percent",
                    "maximum": 100.0,
                    "points": [[12.5, 12.5], [12.5, 12.5], [12.5, 12.5], null, null, null, [50.0, 50.0], [50.0, 50.0]],
                }],
                "gaps": [[(DAY + 15) * 1000, (DAY + 30) * 1000]],
            })
        );
    }

    #[test]
    fn switched_off_nothing_is_written_and_the_last_hour_is_still_answered() {
        let profile = tempfile::tempdir().unwrap();
        let folder = profile.path().join(FOLDER);
        let store = Store::start(folder.clone(), &settings(false), MEMORY_MILLIS, true).unwrap();
        feed(&store, 0, 11, 10.);
        store.shutdown();
        assert_eq!(store.state(), State::Memory);
        assert!(
            !folder.exists(),
            "nothing is made on disk while switched off"
        );
        assert_eq!(
            store.answer(&query(DAY, DAY + 10)).traces[0].points,
            [Some((10., 10.)); 2]
        );
    }

    #[test]
    fn a_recorder_without_a_window_lets_go_when_a_window_claims_and_only_one_writes() {
        let profile = tempfile::tempdir().unwrap();
        let folder = profile.path().join(FOLDER);
        let background = Store::start(folder.clone(), &settings(true), 0, false).unwrap();
        feed(&background, 0, 6, 10.);
        let deadline = Instant::now() + Duration::from_secs(10);
        while background.state() != State::Recording && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(background.state(), State::Recording);
        assert!(!background.claimed());
        // A window opens: its owner claims, and waits for the file while the other still holds it.
        let window = Store::start(folder.clone(), &settings(true), MEMORY_MILLIS, true).unwrap();
        feed(&window, 10, 6, 20.);
        let deadline = Instant::now() + Duration::from_secs(10);
        while window.state() != State::Waiting && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(window.state(), State::Waiting);
        assert!(background.claimed(), "the recorder sees the claim");
        // The recorder lets go, as `record` does when it sees the claim; the window then writes what it kept.
        background.shutdown();
        let deadline = Instant::now() + Duration::from_secs(10);
        while window.state() != State::Recording && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(window.state(), State::Recording);
        window.shutdown();
        drop((background, window));
        let both = history::answer(&query(DAY, DAY + 15), Some(&folder), None);
        // Each wrote its own frames, the second after the first, into the same day.
        assert_eq!(
            both.traces[0].points,
            [Some((10., 10.)), Some((10., 10.)), Some((20., 20.))]
        );
    }

    #[test]
    fn recording_without_a_window_is_only_what_the_person_switched_on() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join("settings.toml");
        // No settings, the default ones, and writing switched on alone: none of them records without a window.
        assert_eq!(record(Some(path.clone())), Ok(()));
        Config::default().save(&path).unwrap();
        assert_eq!(record(Some(path.clone())), Ok(()));
        assert!(!folder(&path).exists());
        assert!(!records(&Config::default()));
        let mut config = Config::default();
        config.history.background = true;
        assert!(records(&config));
        config.history.enabled = false;
        assert!(!records(&config));
    }
}
