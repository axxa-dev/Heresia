use super::extensions::{Intent, Update};
use super::jobs::{self, Lane};
use super::{
    COMMAND_BYTES, Command, EVENT_BYTES, Encoder, Event, MAX_CANVASES, Schedule, VERSION, read,
    read_surface, restore,
};
use crate::config::Config;
use crate::diagnostics::crash_watch::Status;
use heresia_core::performance::Catalog;
use heresia_core::{Demand, SamplingMode, Snapshot};
use heresia_plugins::host::HostedSurface;
use std::{
    io::{self, BufReader},
    path::Path,
    process::{Child, ChildStdin, Command as ProcessCommand, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

type Wake = Arc<dyn Fn() + Send + Sync>;
const UNAVAILABLE: &str =
    "Could not connect to the adjacent desktop owner. No local collector was started.";

#[derive(Default)]
struct Latest {
    processes: Option<Sample>,
    system: Option<Sample>,
}

#[derive(Clone)]
pub struct Sample {
    pub snapshot: Arc<Snapshot>,
    pub catalog: Arc<Catalog>,
}

struct Controls {
    interval: Duration,
    periodic: bool,
    mode: SamplingMode,
    demand: Demand,
    demand_dirty: bool,
    refresh: bool,
}

#[derive(Default)]
struct SurfaceFeed {
    current: Option<HostedSurface>,
    dirty: bool,
}

impl SurfaceFeed {
    fn apply(&mut self, delta: Option<HostedSurface>) -> bool {
        match (self.current.as_mut(), delta) {
            (Some((mount, frames)), Some((key, changed))) if *mount == key => {
                if frames.len()
                    + changed
                        .keys()
                        .filter(|id| !frames.contains_key(*id))
                        .count()
                    > MAX_CANVASES
                {
                    return false;
                }
                frames.extend(changed);
            }
            (_, surface) => self.current = surface,
        }
        self.dirty = true;
        true
    }
}

struct Shared {
    latest: Mutex<Latest>,
    surface: Mutex<SurfaceFeed>,
    controls: Mutex<Controls>,
    pending_capture: Mutex<Option<bool>>,
    capture_status: Mutex<Status>,
    schedule_dirty: AtomicBool,
    online: AtomicBool,
    stop: AtomicBool,
    changed: mpsc::SyncSender<()>,
    jobs: mpsc::SyncSender<jobs::Request>,
    extensions: mpsc::SyncSender<Intent>,
    replies: Mutex<[Option<mpsc::SyncSender<jobs::Reply>>; 4]>,
}

/// Nonblocking view of the owner's latest feeds and sampling controls.
pub struct Client(Arc<Shared>);

impl Client {
    pub fn online(&self) -> bool {
        self.0.online.load(Ordering::Acquire)
    }

    pub fn feeds(&self) -> (Option<Sample>, Option<Sample>) {
        self.0.latest.try_lock().map_or((None, None), |latest| {
            (latest.processes.clone(), latest.system.clone())
        })
    }

    pub fn latest(&self) -> Option<Arc<Snapshot>> {
        Some(Arc::clone(
            &self.0.latest.try_lock().ok()?.processes.as_ref()?.snapshot,
        ))
    }

    fn change(&self, edit: impl FnOnce(&mut Controls) -> bool) -> bool {
        if !self.online() {
            return false;
        }
        if edit(
            &mut self
                .0
                .controls
                .lock()
                .unwrap_or_else(|error| error.into_inner()),
        ) {
            self.0.schedule_dirty.store(true, Ordering::Release);
            let _ = self.0.changed.try_send(());
        }
        true
    }

    pub fn set_interval(&self, interval: Duration) {
        self.change(|pending| std::mem::replace(&mut pending.interval, interval) != interval);
    }

    pub fn set_sampling_mode(&self, mode: SamplingMode) {
        self.change(|pending| std::mem::replace(&mut pending.mode, mode) != mode);
    }

    pub fn set_periodic(&self, periodic: bool) {
        self.change(|pending| std::mem::replace(&mut pending.periodic, periodic) != periodic);
    }

    pub fn set_demand(&self, demand: Demand) {
        self.change(|pending| {
            if pending.demand == demand {
                return false;
            }
            pending.demand = demand;
            pending.demand_dirty = true;
            true
        });
    }

    pub fn request_refresh(&self) -> bool {
        self.change(|pending| {
            pending.refresh = true;
            true
        })
    }

    pub fn set_crash_capture(&self, enabled: bool) {
        *self
            .0
            .pending_capture
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(enabled);
        let _ = self.0.changed.try_send(());
    }

    pub fn crash_capture_status(&self) -> Status {
        *self
            .0
            .capture_status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
}

/// Nonblocking ingress for native intent and read-only owner updates.
pub struct Extensions {
    shared: Arc<Shared>,
    updates: mpsc::Receiver<Update>,
}

impl Extensions {
    pub fn send(&self, intent: Intent) -> Result<(), String> {
        if !self.shared.online.load(Ordering::Acquire) {
            return Err("The extension owner has stopped.".into());
        }
        self.shared
            .extensions
            .try_send(intent)
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => "The extension owner is busy. Try again shortly.",
                mpsc::TrySendError::Disconnected(_) => "The extension owner has stopped.",
            })?;
        let _ = self.shared.changed.try_send(());
        Ok(())
    }

    pub fn updates(&self) -> impl Iterator<Item = Update> + '_ {
        self.updates.try_iter()
    }

    pub fn take_surface(&self) -> Option<Option<HostedSurface>> {
        if !self.shared.online.load(Ordering::Acquire) {
            return Some(None);
        }
        let mut surface = self.shared.surface.try_lock().ok()?;
        std::mem::take(&mut surface.dirty).then(|| surface.current.clone())
    }
}

/// Owns the child and its window-presence channel; the executable is never searched for on PATH.
pub struct Session {
    child: Child,
    shared: Arc<Shared>,
    extensions: Option<mpsc::Receiver<Update>>,
}

impl Session {
    pub fn extensions(&mut self) -> Option<Extensions> {
        Some(Extensions {
            shared: Arc::clone(&self.shared),
            updates: self.extensions.take()?,
        })
    }

    pub fn jobs(&self, wake: Wake) -> io::Result<[jobs::Client; 4]> {
        let [general, detail, settings, containers] = Lane::ALL;
        Ok([
            self.job_lane(general, wake.clone())?,
            self.job_lane(detail, wake.clone())?,
            self.job_lane(settings, wake.clone())?,
            self.job_lane(containers, wake)?,
        ])
    }

    fn job_lane(&self, lane: Lane, wake: Wake) -> io::Result<jobs::Client> {
        let (sender, requests) = mpsc::sync_channel::<jobs::Request>(2);
        let (done, replies) = mpsc::sync_channel(2);
        let (response, responses) = mpsc::sync_channel(1);
        let shared = Arc::clone(&self.shared);
        {
            let mut handlers = shared
                .replies
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if handlers[lane as usize].is_some() || !shared.online.load(Ordering::Acquire) {
                return Err(io::ErrorKind::NotConnected.into());
            }
            handlers[lane as usize] = Some(response);
        }
        thread::Builder::new()
            .name("heresia-desktop-job-link".into())
            .spawn(move || {
                while let Ok(request) = requests.recv() {
                    if shared.stop.load(Ordering::Acquire)
                        || request.lane() as usize != lane as usize
                    {
                        break;
                    }
                    let previous = match &request {
                        jobs::Request::PerformanceLoad(_, current) => current.clone(),
                        _ => None,
                    };
                    // One request in flight per lane; slow OS calls cannot stall any other lane.
                    if shared.jobs.send(request).is_err() {
                        break;
                    }
                    let _ = shared.changed.try_send(());
                    let Ok(reply) = responses.recv() else {
                        break;
                    };
                    let redraw = !matches!(&reply, jobs::Reply::PerformanceLoaded(Ok(next))
                        if previous.as_ref() == Some(next));
                    if done.send(reply).is_err() {
                        break;
                    }
                    if redraw {
                        wake();
                    }
                }
            })?;
        Ok(jobs::Client { sender, replies })
    }

    pub fn open(
        path: &Path,
        wake: Wake,
        sample_ready: Wake,
    ) -> Result<(Self, Client, Config), String> {
        let owner = std::env::current_exe()
            .map_err(|_| UNAVAILABLE)?
            .with_file_name(format!("heresia{}", std::env::consts::EXE_SUFFIX));
        Self::start(&owner, path, wake, sample_ready).map_err(|_| UNAVAILABLE.into())
    }

    fn start(
        owner: &Path,
        path: &Path,
        wake: Wake,
        sample_ready: Wake,
    ) -> io::Result<(Self, Client, Config)> {
        let mut command = ProcessCommand::new(owner);
        command
            .arg("--config")
            .arg(path)
            .arg("owner")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let child = command.spawn()?;
        let (changed, changes) = mpsc::sync_channel(1);
        let (jobs, queued) = mpsc::sync_channel(4);
        let (extensions, intents) = mpsc::sync_channel(32);
        let (update, updates) = mpsc::sync_channel(16);
        let shared = Arc::new(Shared {
            latest: Mutex::default(),
            surface: Mutex::default(),
            controls: Mutex::new(Controls {
                interval: Duration::ZERO,
                periodic: true,
                mode: SamplingMode::Foreground,
                demand: Demand::everything(),
                demand_dirty: false,
                refresh: false,
            }),
            pending_capture: Mutex::default(),
            capture_status: Mutex::default(),
            online: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            schedule_dirty: AtomicBool::new(false),
            changed,
            jobs,
            extensions,
            replies: Mutex::default(),
        });
        let mut session = Self {
            child,
            shared: Arc::clone(&shared),
            extensions: Some(updates),
        };
        let mut output = BufReader::new(
            session
                .child
                .stdout
                .take()
                .ok_or(io::ErrorKind::BrokenPipe)?,
        );
        let input = session
            .child
            .stdin
            .take()
            .ok_or(io::ErrorKind::BrokenPipe)?;
        let expected_pid = session.child.id();
        let (accepted, handshake) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("heresia-desktop-read".into())
            .spawn({
                let shared = Arc::clone(&shared);
                let wake = Arc::clone(&wake);
                move || {
                    let Ok(Some(Event::Hello {
                        version: VERSION,
                        pid,
                        profile,
                    })) = read(&mut output, EVENT_BYTES)
                    else {
                        return;
                    };
                    if pid != expected_pid {
                        return;
                    }
                    let Ok(profile) = Config::parse(&profile) else {
                        return;
                    };
                    shared
                        .controls
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .interval = Duration::from_millis(profile.interval_ms);
                    shared.online.store(true, Ordering::Release);
                    if accepted.send(profile).is_err() {
                        return;
                    }
                    let mut previous = 0;
                    while let Ok(Some(event)) = read(&mut output, EVENT_BYTES) {
                        let (snapshot, catalog, windows, native_paths) = match event {
                            Event::Snapshot {
                                snapshot,
                                catalog,
                                windows,
                                native_paths,
                            } => (snapshot, catalog, windows, native_paths),
                            Event::CrashCapture { status } => {
                                *shared
                                    .capture_status
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner()) = status;
                                wake();
                                continue;
                            }
                            Event::Job { lane, reply } => {
                                let handlers = shared
                                    .replies
                                    .lock()
                                    .unwrap_or_else(|error| error.into_inner());
                                if let Some(response) = &handlers[lane as usize]
                                    && response.try_send(*reply).is_ok()
                                {
                                    continue;
                                }
                                break;
                            }
                            Event::Extension { update: reply } => {
                                wake();
                                if update.send(*reply).is_err() {
                                    break;
                                }
                                wake();
                                continue;
                            }
                            Event::Surface { mount, changed } => {
                                let Ok(delta) = read_surface(&mut output, mount, changed) else {
                                    break;
                                };
                                if !shared
                                    .surface
                                    .lock()
                                    .unwrap_or_else(|error| error.into_inner())
                                    .apply(delta)
                                {
                                    break;
                                }
                                wake();
                                continue;
                            }
                            Event::Hello { .. } => break,
                        };
                        let Ok(snapshot) = restore(snapshot, windows, native_paths) else {
                            break;
                        };
                        if snapshot.sequence <= previous || catalog.sequence != snapshot.sequence {
                            break;
                        }
                        previous = snapshot.sequence;
                        let processes = snapshot.process_interval_millis().is_some();
                        let sample = Sample { snapshot, catalog };
                        let mut latest = shared
                            .latest
                            .lock()
                            .unwrap_or_else(|error| error.into_inner());
                        if processes {
                            latest.processes = Some(sample.clone());
                        }
                        latest.system = Some(sample);
                        drop(latest);
                        sample_ready();
                    }
                    disconnected(&shared, &wake);
                }
            })?;
        thread::Builder::new()
            .name("heresia-desktop-write".into())
            .spawn({
                let shared = Arc::clone(&shared);
                move || {
                    write_commands(&shared, changes, queued, intents, input);
                    disconnected(&shared, &wake);
                }
            })?;
        let profile = handshake
            .recv_timeout(Duration::from_secs(5))
            .map_err(io::Error::other)?;
        Ok((session, Client(shared), profile))
    }
}

fn disconnected(shared: &Shared, wake: &Wake) {
    shared.stop.store(true, Ordering::Release);
    let _ = shared.changed.try_send(());
    shared
        .replies
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .fill_with(|| None);
    if shared.online.swap(false, Ordering::AcqRel) {
        wake();
    }
}

fn write_commands(
    shared: &Shared,
    changes: mpsc::Receiver<()>,
    jobs: mpsc::Receiver<jobs::Request>,
    extensions: mpsc::Receiver<Intent>,
    mut input: ChildStdin,
) {
    let mut encoder = Encoder::new(COMMAND_BYTES);
    while changes.recv().is_ok() && !shared.stop.load(Ordering::Acquire) {
        let capture = shared
            .pending_capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(enabled) = capture
            && encoder
                .send(&mut input, &Command::SetCrashCapture { enabled })
                .is_err()
        {
            break;
        }
        if shared.schedule_dirty.swap(false, Ordering::AcqRel) {
            let pending = {
                let mut control = shared
                    .controls
                    .lock()
                    .unwrap_or_else(|error| error.into_inner());
                Schedule {
                    interval: control.interval,
                    periodic: control.periodic,
                    mode: control.mode,
                    demand: std::mem::take(&mut control.demand_dirty)
                        .then(|| control.demand.clone()),
                    refresh: std::mem::take(&mut control.refresh),
                }
            };
            if encoder
                .send(&mut input, &Command::Schedule(pending))
                .is_err()
            {
                break;
            }
        }
        for request in jobs.try_iter().take(4) {
            if encoder
                .send(
                    &mut input,
                    &Command::Job {
                        request: Box::new(request),
                    },
                )
                .is_err()
            {
                return;
            }
        }
        for intent in extensions.try_iter().take(32) {
            if encoder
                .send(
                    &mut input,
                    &Command::Extension {
                        intent: Box::new(intent),
                    },
                )
                .is_err()
            {
                return;
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        let _ = self.shared.changed.try_send(());
        let deadline = Instant::now() + Duration::from_secs(2);
        while matches!(self.child.try_wait(), Ok(None)) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
