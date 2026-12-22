//! A supervised plugin service for API v2: the host writes events, the plugin pushes
//! operations at any time. Both directions are bounded; a framing violation, an
//! oversized frame or a flood of operations terminates the service (fail closed).
//! The UI thread never blocks: it polls `try_operation` and queues with `send`.
use crate::containment;
use heresia_api::{
    MAX_EVENT_FRAME_BYTES, MAX_FRAME_BYTES, MAX_OPERATION_FRAME_BYTES,
    api::{Capability, Event, Operation},
    service_bus::{Delivery, ROUTE_DENIED, Request, Route},
    surface::{Input, MAX_CANVASES, MAX_MOUNTS, raster},
};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Pending operations the host has not drained yet. Beyond this the plugin is flooding.
const OPERATION_BACKLOG: usize = 1024;
const EVENT_BACKLOG: usize = 256;
const DENIED_PER_SECOND: usize = 32;
const LARGE_EVENT_BYTES: usize = 2 * MAX_EVENT_FRAME_BYTES;
/// Lifetime stderr byte budget; bytes are discarded rather than retained.
const MAX_STDERR_BYTES: usize = 1024 * 1024;
const CANVAS_FRAMES_PER_SECOND: usize = 36;

pub(crate) struct EventFrame {
    bytes: Vec<u8>,
    after_retirement: bool,
    large_bytes: Option<Arc<AtomicUsize>>,
}

impl Drop for EventFrame {
    fn drop(&mut self) {
        if let Some(counter) = &self.large_bytes {
            counter.fetch_sub(self.bytes.len(), Ordering::Relaxed);
        }
    }
}

#[derive(Default)]
struct Admission {
    grants: Option<BTreeSet<Capability>>,
    methods: BTreeSet<Route>,
    subscriptions: BTreeSet<Route>,
    pending: HashSet<u64>,
    retired: bool,
    /// The pages mounted now, oldest first. Each takes pixels only for its own page, mount and sizes.
    canvases: Vec<CanvasRoute>,
    /// The latest accepted frame of each canvas, by its page, mount and id.
    pixels: BTreeMap<PixelKey, raster::Frame>,
}

/// A canvas of a mounted page: the page, the mount and the canvas id.
pub(crate) type PixelKey = (String, u64, String);

struct CanvasRoute {
    page: String,
    mount: u64,
    sizes: BTreeMap<String, (u16, u16)>,
}

enum Ingress {
    Forward,
    Denied,
    DeniedCall(u64),
    Ignore,
}

impl Admission {
    fn admit(&mut self, operation: &Operation) -> Ingress {
        if matches!(operation, Operation::CanvasFrame { .. }) {
            return Ingress::Denied;
        }
        if !self.retired && self.grants.is_none() {
            return Ingress::Forward;
        }
        let allowed = !self.retired
            && self
                .grants
                .as_ref()
                .is_some_and(|grants| operation.allowed_by(grants));
        match operation {
            Operation::Service {
                request: Request::Call { id, route, .. },
            } => {
                if self.pending.contains(id) {
                    return Ingress::Ignore;
                }
                if !allowed || !self.methods.contains(route) {
                    return Ingress::DeniedCall(*id);
                }
                self.pending.insert(*id);
                Ingress::Forward
            }
            Operation::Service {
                request: Request::Subscribe { route },
            } if !self.subscriptions.contains(route) => Ingress::Denied,
            Operation::Service {
                request: Request::Cancel { id },
            } if !self.pending.contains(id) => Ingress::Ignore,
            _ if !allowed => Ingress::Denied,
            _ => Ingress::Forward,
        }
    }

    fn allows_pixels(&self) -> bool {
        !self.retired
            && self.grants.as_ref().is_some_and(|grants| {
                grants.contains(&Capability::Canvas) && grants.contains(&Capability::HostedPage)
            })
    }

    fn accepts_pixels(&self, header: &raster::Header) -> bool {
        self.allows_pixels()
            && self.canvases.iter().any(|canvas| {
                canvas.mount == header.mount
                    && canvas.page == header.page
                    && canvas.sizes.get(&header.canvas) == Some(&header.viewport)
            })
    }

    /// Forget a page's route and the pixels it was given.
    fn unmount(&mut self, page: &str, mount: u64) {
        self.canvases
            .retain(|canvas| !(canvas.page == page && canvas.mount == mount));
        self.pixels
            .retain(|(old, token, _), _| !(old == page && *token == mount));
    }

    fn canvas_input(&mut self, page: &str, mount: u64, input: &Input) {
        if !self.allows_pixels() {
            return;
        }
        if *input == Input::Open {
            // A page is mounted once: opening it again starts over. The host never mounts more than
            // `MAX_MOUNTS` at a time; were it to, the oldest goes.
            let stale: Vec<_> = self
                .canvases
                .iter()
                .filter(|canvas| canvas.page == page)
                .map(|canvas| (canvas.page.clone(), canvas.mount))
                .collect();
            for (old, token) in stale {
                self.unmount(&old, token);
            }
            if self.canvases.len() >= MAX_MOUNTS {
                let oldest = (self.canvases[0].page.clone(), self.canvases[0].mount);
                self.unmount(&oldest.0, oldest.1);
            }
            self.canvases.push(CanvasRoute {
                page: page.into(),
                mount,
                sizes: BTreeMap::new(),
            });
        } else if let Some(canvas) = self
            .canvases
            .iter_mut()
            .find(|key| key.page == page && key.mount == mount)
        {
            match input {
                Input::Close => self.unmount(page, mount),
                Input::CanvasResize {
                    canvas: id,
                    width,
                    height,
                } if canvas.sizes.contains_key(id) || canvas.sizes.len() < MAX_CANVASES => {
                    let size = (*width, *height);
                    if canvas.sizes.insert(id.clone(), size) != Some(size) {
                        self.pixels.remove(&(page.to_owned(), mount, id.clone()));
                    }
                }
                _ => {}
            }
        }
    }

    fn latest_pixels(&mut self, frame: raster::Frame) -> bool {
        let header = &frame.header;
        if !self.accepts_pixels(header) {
            return false;
        }
        let key = (header.page.clone(), header.mount, header.canvas.clone());
        // A mount holds at most `MAX_CANVASES` canvases, so the frames kept stay bounded by the mounts.
        let held = self
            .pixels
            .keys()
            .filter(|(page, mount, _)| *page == header.page && *mount == header.mount)
            .count();
        if self
            .pixels
            .get(&key)
            .map_or(held < MAX_CANVASES, |old| header.serial > old.header.serial)
        {
            self.pixels.insert(key, frame);
            true
        } else {
            false
        }
    }
}

type Gate = Arc<Mutex<Admission>>;

fn policy(gate: &Gate) -> std::sync::MutexGuard<'_, Admission> {
    gate.lock().unwrap_or_else(|error| error.into_inner())
}

/// One decoded line from the plugin: an operation, or why the line was rejected.
pub type Incoming = Result<Operation, String>;

/// Nonblocking notification used by the UI after a batch of operations or a transport error.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

struct Lifetime {
    child: std::process::Child,
    containment: containment::Containment,
}

const RELEASE: u8 = 1;
const RELEASE_AFTER_NOTICE: u8 = 2;

struct Release {
    request: AtomicU8,
    wake: Wake,
}

/// The process, transport joins and verified snapshot of a managed service.
/// Holding this on the lifecycle worker keeps all reaping off the event-loop thread.
pub struct ServiceCleanup {
    lifetime: Option<Lifetime>,
    workers: Vec<JoinHandle<()>>,
    _package: Option<tempfile::TempDir>,
    release: Arc<Release>,
    reader_closed: Arc<AtomicBool>,
    writer_stop: Arc<AtomicBool>,
    events: SyncSender<EventFrame>,
}

impl ServiceCleanup {
    pub fn released(&self) -> bool {
        self.release.request.load(Ordering::Acquire) != 0
    }
}

impl Drop for ServiceCleanup {
    fn drop(&mut self) {
        if self.release.request.load(Ordering::Acquire) == RELEASE_AFTER_NOTICE {
            let deadline = Instant::now() + Duration::from_millis(150);
            while !self.reader_closed.load(Ordering::Acquire) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(5));
            }
        }
        self.writer_stop.store(true, Ordering::Release);
        // Also wake a writer asleep on an empty queue, even if the event-loop
        // handle still exists (e.g. a cancelled start with a queued reply).
        let _ = self.events.try_send(EventFrame {
            bytes: Vec::new(),
            after_retirement: true,
            large_bytes: None,
        });
        reap(&mut self.lifetime, &mut self.workers);
    }
}

pub struct Service {
    lifetime: Option<Lifetime>,
    release: Option<Arc<Release>>,
    reader_closed: Arc<AtomicBool>,
    writer_stop: Arc<AtomicBool>,
    events: Option<SyncSender<EventFrame>>,
    operations: Receiver<Incoming>,
    large_bytes: Arc<AtomicUsize>,
    gate: Gate,
    failed: Arc<AtomicBool>,
    wake: Arc<OnceLock<Wake>>,
    workers: Vec<JoinHandle<()>>,
    package: Option<tempfile::TempDir>,
}

/// An approved package entry. Library worker identity is supplied by the application.
pub enum PackageEntry<'a> {
    Executable {
        program: &'a Path,
        args: &'a [String],
    },
    NativeLibrary {
        worker: &'a Path,
        module: &'a Path,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum ServiceState {
    Running,
    /// Exited, crashed, flooded or broke framing. The reason is fixed text, never plugin output.
    Stopped(&'static str),
}

impl Service {
    pub fn spawn(
        program: &Path,
        args: &[String],
        directory: Option<&Path>,
        grants: Option<&BTreeSet<Capability>>,
    ) -> io::Result<Self> {
        Self::spawn_inner(program, args, directory, grants)
    }

    /// Starts an interpreter worker with OS paths but without inherited session variables.
    pub fn spawn_with_os_args(
        program: &Path,
        args: &[OsString],
        directory: Option<&Path>,
        grants: Option<&BTreeSet<Capability>>,
    ) -> io::Result<Self> {
        let mut command = Command::new(program);
        command.args(args).env_clear();
        if let Some(directory) = directory {
            command.current_dir(directory);
        }
        Self::spawn_command(command, grants)
    }

    /// Start installed native code without the user's filesystem, network or session access.
    /// Unsupported or failed sandbox setup never falls back to an ambient execution.
    pub fn spawn_isolated_package(
        directory: &Path,
        entry: PackageEntry<'_>,
        grants: Option<&BTreeSet<Capability>>,
        canvas_worker: Option<&Path>,
    ) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            Self::spawn_command(
                crate::sandbox::command(directory, entry, canvas_worker)?,
                grants,
            )
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (directory, entry, grants, canvas_worker);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "OS isolation for native plugins is unavailable",
            ))
        }
    }

    fn spawn_inner(
        program: &Path,
        args: &[impl AsRef<OsStr>],
        directory: Option<&Path>,
        grants: Option<&BTreeSet<Capability>>,
    ) -> io::Result<Self> {
        let mut command = Command::new(program);
        command.args(args);
        if let Some(directory) = directory {
            command.current_dir(directory);
        }
        Self::spawn_command(command, grants)
    }

    fn spawn_command(command: Command, grants: Option<&BTreeSet<Capability>>) -> io::Result<Self> {
        // The owner starts each worker directly; the window never owns its process or pipes.
        let (mut child, containment) = containment::spawn_in(command)?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            containment.terminate();
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::other("missing piped child transport"));
        };
        Self::start_io(
            Lifetime { child, containment },
            stdin,
            stdout,
            Some(stderr),
            grants,
        )
    }

    fn start_io(
        lifetime: Lifetime,
        mut stdin: impl Write + Send + 'static,
        stdout: impl Read + Send + 'static,
        stderr: Option<impl Read + Send + 'static>,
        grants: Option<&BTreeSet<Capability>>,
    ) -> io::Result<Self> {
        let gate = Arc::new(Mutex::new(Admission {
            grants: grants.cloned(),
            ..Admission::default()
        }));
        let failed = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(OnceLock::<Wake>::new());
        let (events, event_queue) = mpsc::sync_channel::<EventFrame>(EVENT_BACKLOG);
        let (operation_sender, operations) = mpsc::sync_channel::<Incoming>(OPERATION_BACKLOG);
        let reader_closed = Arc::new(AtomicBool::new(false));
        let writer_stop = Arc::new(AtomicBool::new(false));
        let mut service = Self {
            lifetime: Some(lifetime),
            release: None,
            reader_closed: reader_closed.clone(),
            writer_stop: Arc::clone(&writer_stop),
            events: Some(events),
            operations,
            large_bytes: Arc::new(AtomicUsize::new(0)),
            gate: gate.clone(),
            failed: failed.clone(),
            wake: wake.clone(),
            workers: Vec::new(),
            package: None,
        };
        let writer_failed = failed.clone();
        let writer_wake = Arc::clone(&wake);
        let writer_gate = gate.clone();
        service.workers.push(
            thread::Builder::new()
                .name("heresia-service-in".into())
                .spawn(move || {
                    while let Ok(frame) = event_queue.recv() {
                        if writer_stop.load(Ordering::Acquire) {
                            break;
                        }
                        if !frame.after_retirement && policy(&writer_gate).retired {
                            continue;
                        }
                        if stdin
                            .write_all(&frame.bytes)
                            .and_then(|()| stdin.flush())
                            .is_err()
                        {
                            writer_failed.store(true, Ordering::Release);
                            signal(&writer_wake);
                            break;
                        }
                    }
                })?,
        );
        let reader_failed = failed.clone();
        let reader_wake = Arc::clone(&wake);
        let reader_gate = gate.clone();
        let reader_events = service
            .events
            .as_ref()
            .expect("new service has a sender")
            .clone();
        service.workers.push(
            thread::Builder::new()
                .name("heresia-service-out".into())
                .spawn(move || {
                    read_operations(
                        stdout,
                        &operation_sender,
                        &reader_events,
                        &reader_gate,
                        &reader_failed,
                        &reader_wake,
                    );
                    reader_closed.store(true, Ordering::Release);
                    signal(&reader_wake);
                })?,
        );
        if let Some(mut stderr) = stderr {
            service.workers.push(
                thread::Builder::new()
                    .name("heresia-service-err".into())
                    .spawn(move || {
                        let mut buffer = [0_u8; 4096];
                        let mut total = 0_usize;
                        while let Ok(count) = stderr.read(&mut buffer) {
                            if count == 0 {
                                break;
                            }
                            total += count;
                            if total > MAX_STDERR_BYTES {
                                break;
                            }
                        }
                    })?,
            );
        }
        Ok(service)
    }

    /// Install the host's cooperative wake callback before sending the Start event.
    pub fn set_wake(&self, wake: Wake) {
        let _ = self.wake.set(wake);
    }

    /// Keeps the private verified package snapshot until the service stops.
    pub fn retain_package(&mut self, directory: tempfile::TempDir) {
        self.package = Some(directory);
    }

    /// Hand off the blocking half to a worker before exposing this service to the window.
    /// `shutdown` and drop then only retire its transport and wake that worker.
    pub fn manage(&mut self, wake: Wake) -> Option<ServiceCleanup> {
        let events = self.events.as_ref()?.clone();
        let lifetime = self.lifetime.take()?;
        let release = Arc::new(Release {
            request: AtomicU8::new(0),
            wake,
        });
        self.release = Some(Arc::clone(&release));
        Some(ServiceCleanup {
            lifetime: Some(lifetime),
            workers: std::mem::take(&mut self.workers),
            _package: self.package.take(),
            release,
            reader_closed: Arc::clone(&self.reader_closed),
            writer_stop: Arc::clone(&self.writer_stop),
            events,
        })
    }

    pub(crate) fn schedule_drain(&self) {
        signal(&self.wake);
    }

    pub(crate) fn wake_callback(&self) -> Wake {
        let wake = Arc::clone(&self.wake);
        Arc::new(move || signal(&wake))
    }

    pub(crate) fn bind_grants(&self, grants: BTreeSet<Capability>) {
        policy(&self.gate).grants = Some(grants);
    }

    pub(crate) fn set_routes(&self, methods: BTreeSet<Route>, subscriptions: BTreeSet<Route>) {
        let mut policy = policy(&self.gate);
        policy.methods = methods;
        policy.subscriptions = subscriptions;
    }

    pub(crate) fn complete_call(&self, id: u64) {
        policy(&self.gate).pending.remove(&id);
    }

    pub(crate) fn retire(&self) {
        let mut gate = policy(&self.gate);
        gate.retired = true;
        gate.pending.clear();
        gate.canvases.clear();
        gate.pixels.clear();
    }

    pub(crate) fn protocol_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    /// Access has already been retired; allow a short, bounded window for the
    /// worker to receive the final permission event and Stop, off the UI thread.
    pub(crate) fn shutdown_after_notice(mut self) {
        if self.release_managed(RELEASE_AFTER_NOTICE) {
            return;
        }
        let _ = thread::Builder::new()
            .name("heresia-retired-plugin".into())
            .spawn(move || {
                let deadline = Instant::now() + Duration::from_millis(150);
                while Instant::now() < deadline {
                    if self.state() != ServiceState::Running {
                        break;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                self.shutdown();
            });
    }

    /// Queues an event without blocking. A full queue means the plugin stopped reading.
    pub fn send(&mut self, event: &Event) -> Result<(), &'static str> {
        let reply = match event {
            Event::Service {
                delivery: Delivery::Reply { id, .. },
            } => Some(*id),
            _ => None,
        };
        let frame = encode_event(event)?;
        if let Event::Page { page, mount, input } = event {
            let gate = Arc::clone(&self.gate);
            let mut admission = policy(&gate);
            self.send_prepared(frame, None)?;
            admission.canvas_input(page, *mount, input);
            return Ok(());
        }
        self.send_prepared(frame, reply)
    }

    pub(crate) fn send_prepared(
        &mut self,
        mut frame: EventFrame,
        reply: Option<u64>,
    ) -> Result<(), &'static str> {
        let sender = self.events.as_ref().ok_or("service stopped")?;
        if frame.bytes.len() > MAX_FRAME_BYTES {
            if self
                .large_bytes
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |queued| {
                    (queued + frame.bytes.len() <= LARGE_EVENT_BYTES)
                        .then_some(queued + frame.bytes.len())
                })
                .is_err()
            {
                self.fail();
                return Err("service is not reading events");
            }
            frame.large_bytes = Some(Arc::clone(&self.large_bytes));
        }
        let result = if let Some(id) = reply {
            // Free the id when admitting the reply, atomically with new outgoing requests.
            let mut gate = policy(&self.gate);
            let result = queue_frame(sender, frame);
            if result.is_ok() {
                gate.pending.remove(&id);
            }
            result
        } else {
            queue_frame(sender, frame)
        };
        if result == Err("service is not reading events") {
            self.fail();
        }
        result
    }

    /// Next pushed operation, if any. Never blocks.
    pub fn try_operation(&mut self) -> Option<Incoming> {
        self.operations.try_recv().ok()
    }

    pub(crate) fn take_pixels(&self) -> BTreeMap<PixelKey, raster::Frame> {
        if let Ok(mut gate) = self.gate.try_lock() {
            std::mem::take(&mut gate.pixels)
        } else {
            self.schedule_drain();
            BTreeMap::new()
        }
    }

    pub fn state(&mut self) -> ServiceState {
        if self.failed.load(Ordering::Acquire) {
            return ServiceState::Stopped("protocol violation or flood");
        }
        if self.release.is_some() {
            return if self.reader_closed.load(Ordering::Acquire) {
                ServiceState::Stopped("exited")
            } else {
                ServiceState::Running
            };
        }
        match self.lifetime.as_mut() {
            Some(Lifetime { child, .. }) => match child.try_wait() {
                Ok(None) => ServiceState::Running,
                Ok(Some(_)) => ServiceState::Stopped("exited"),
                Err(_) => ServiceState::Stopped("stopped"),
            },
            None => ServiceState::Stopped("stopped"),
        }
    }

    fn fail(&mut self) {
        self.failed.store(true, Ordering::Release);
    }

    /// Stop the transport. Unmanaged services also reap synchronously.
    pub fn shutdown(&mut self) {
        if !self.release_managed(RELEASE) {
            self.close_transport();
            reap(&mut self.lifetime, &mut self.workers);
            self.package.take();
        }
    }

    fn release_managed(&mut self, request: u8) -> bool {
        let Some(release) = self.release.take() else {
            return false;
        };
        self.close_transport();
        release.request.store(request, Ordering::Release);
        (release.wake)();
        true
    }

    fn close_transport(&mut self) {
        self.retire();
        if self.events.is_some() {
            let _ = self.send(&Event::Stop);
        }
        self.events.take();
    }
}

fn reap(lifetime: &mut Option<Lifetime>, workers: &mut Vec<JoinHandle<()>>) {
    if let Some(Lifetime {
        mut child,
        containment,
    }) = lifetime.take()
    {
        containment.terminate();
        let _ = child.kill();
        let _ = child.wait();
    }
    for worker in workers.drain(..) {
        let _ = worker.join();
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn signal(wake: &OnceLock<Wake>) {
    if let Some(wake) = wake.get() {
        wake();
    }
}

fn send_refusal(sender: &SyncSender<EventFrame>, event: &Event) -> Result<(), &'static str> {
    let mut frame = encode_event(event)?;
    frame.after_retirement = true;
    queue_frame(sender, frame)
}

fn encode_event(event: &Event) -> Result<EventFrame, &'static str> {
    let mut frame = serde_json::to_vec(event).map_err(|_| "event encoding failed")?;
    frame.push(b'\n');
    let limit = if matches!(
        event,
        Event::Service {
            delivery: Delivery::Reply { .. }
        }
    ) {
        MAX_EVENT_FRAME_BYTES
    } else {
        MAX_FRAME_BYTES
    };
    if frame.len() > limit {
        return Err("event too large");
    }
    let after_retirement = match event {
        Event::Permissions { active, .. } => !active,
        Event::Stop => true,
        _ => false,
    };
    Ok(EventFrame {
        bytes: frame,
        after_retirement,
        large_bytes: None,
    })
}

/// Prepare potentially large host replies on the service worker, not on the UI thread.
pub(crate) fn encode_reply(
    id: u64,
    result: Result<serde_json::Value, &'static str>,
) -> Option<EventFrame> {
    let event = |result| Event::Service {
        delivery: Delivery::Reply { id, result },
    };
    encode_event(&event(result.map_err(str::to_owned)))
        .or_else(|_| encode_event(&event(Err("host service reply exceeds limits".into()))))
        .ok()
}

fn queue_frame(sender: &SyncSender<EventFrame>, frame: EventFrame) -> Result<(), &'static str> {
    sender.try_send(frame).map_err(|error| match error {
        TrySendError::Full(_) => "service is not reading events",
        TrySendError::Disconnected(_) => "service stopped",
    })
}

fn read_operations(
    stdout: impl Read,
    sink: &SyncSender<Incoming>,
    events: &SyncSender<EventFrame>,
    gate: &Gate,
    failed: &AtomicBool,
    wake: &OnceLock<Wake>,
) {
    let mut stdout = BufReader::new(stdout);
    let mut frame = Vec::new();
    let mut denied_window = Instant::now();
    let mut denied = 0_usize;
    let mut pixel_window = Instant::now();
    let mut pixels = 0_usize;
    let mut pixel_bytes = 0_usize;
    let fail = || failed.store(true, Ordering::Release);
    loop {
        match stdout.fill_buf() {
            Ok([]) => return,
            Ok(bytes) if bytes[0] == raster::MARKER => {
                stdout.consume(1);
                let now = Instant::now();
                if now.duration_since(pixel_window) >= Duration::from_secs(1) {
                    pixel_window = now;
                    pixels = 0;
                    pixel_bytes = 0;
                }
                pixels += 1;
                if pixels > CANVAS_FRAMES_PER_SECOND || !policy(gate).allows_pixels() {
                    fail();
                    return;
                }
                let Ok(header) = raster::Header::read(&mut stdout) else {
                    fail();
                    return;
                };
                let Some(layout) = header.layout() else {
                    fail();
                    return;
                };
                let Some(len) = layout.byte_len() else {
                    fail();
                    return;
                };
                pixel_bytes += len;
                if pixel_bytes > raster::BYTES_PER_SECOND + raster::MAX_BITMAP_BYTES {
                    fail();
                    return;
                }
                if !policy(gate).accepts_pixels(&header) {
                    if io::copy(&mut (&mut stdout).take(len as u64), &mut io::sink()).ok()
                        != Some(len as u64)
                    {
                        fail();
                        return;
                    }
                    continue;
                }
                let Ok(bitmap) = raster::Bitmap::read(layout, &mut stdout) else {
                    fail();
                    return;
                };
                if policy(gate).latest_pixels(raster::Frame { header, bitmap }) {
                    signal(wake);
                }
                continue;
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        }
        frame.clear();
        if (&mut stdout)
            .take(MAX_OPERATION_FRAME_BYTES as u64)
            .read_until(b'\n', &mut frame)
            .is_err()
            || frame.pop() != Some(b'\n')
        {
            fail();
            return;
        }
        let incoming = serde_json::from_slice::<Operation>(&frame);
        let admission = {
            let mut gate = policy(gate);
            match &incoming {
                Ok(operation) => gate.admit(operation),
                // Managed workers must not wake the desktop with invalid operations.
                Err(_) if gate.grants.is_some() || gate.retired => Ingress::Denied,
                Err(_) => Ingress::Forward,
            }
        };
        if !matches!(admission, Ingress::Forward) {
            let now = Instant::now();
            if now.duration_since(denied_window) >= Duration::from_secs(1) {
                denied_window = now;
                denied = 0;
            }
            denied += 1;
            if denied > DENIED_PER_SECOND {
                fail();
                return;
            }
            let reply = match admission {
                Ingress::Denied => Some(Event::OperationDenied),
                Ingress::DeniedCall(id) => Some(Event::Service {
                    delivery: Delivery::Reply {
                        id,
                        result: Err(ROUTE_DENIED.into()),
                    },
                }),
                Ingress::Forward | Ingress::Ignore => None,
            };
            if let Some(reply) = reply
                && send_refusal(events, &reply).is_err()
            {
                fail();
                return;
            }
            continue;
        }
        let incoming = incoming.map_err(|error| {
            // Only the serde category, never echoed plugin text.
            format!("rejected operation ({:?})", error.classify())
        });
        match sink.try_send(incoming) {
            Ok(()) => signal(wake),
            Err(TrySendError::Full(_)) => {
                fail();
                return;
            }
            Err(TrySendError::Disconnected(_)) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn raster_admission_coalesces_only_the_current_viewport() {
        let mut admission = Admission {
            grants: Some(BTreeSet::from([
                Capability::Canvas,
                Capability::HostedPage,
                Capability::Notifications,
            ])),
            ..Admission::default()
        };
        admission.canvas_input("plot", 2, &Input::Open);
        admission.canvas_input(
            "plot",
            2,
            &Input::CanvasResize {
                canvas: "ink".into(),
                width: 3,
                height: 1,
            },
        );
        let gate = Arc::new(Mutex::new(admission));
        let (operations, work) = mpsc::sync_channel(8);
        let (events, _replies) = mpsc::sync_channel(8);
        let failed = AtomicBool::new(false);
        let mut wire = Vec::new();
        for (mount, serial, viewport, value) in [
            (2, 1, (3, 1), 1),
            (2, 3, (3, 1), 3),
            (2, 8, (2, 1), 8),
            (2, 2, (3, 1), 2),
            (1, 100, (3, 1), 9),
        ] {
            let header = raster::Header {
                page: "plot".into(),
                mount,
                canvas: "ink".into(),
                serial,
                viewport,
            };
            // NUL and newline are not frame separators inside a bitmap.
            let bytes = [0, 10, value, 255].repeat(usize::from(viewport.0));
            header.write(&mut wire, &bytes).unwrap();
        }
        wire.extend(b"{\"op\":\"notify\",\"message\":\"after pixels\",\"severity\":\"success\"}\n");
        read_operations(
            &wire[..],
            &operations,
            &events,
            &gate,
            &failed,
            &OnceLock::new(),
        );
        assert!(!failed.load(Ordering::Acquire));
        assert!(
            matches!(work.try_recv().unwrap().unwrap(), Operation::Notify { message, .. } if message == "after pixels")
        );
        let mut state = policy(&gate);
        assert_eq!(
            state.pixels[&("plot".to_owned(), 2, "ink".to_owned())]
                .bitmap
                .bytes(),
            &[0, 10, 3, 255].repeat(3)
        );
        state.canvas_input("plot", 2, &Input::Close);
        assert!(state.pixels.is_empty());
    }

    fn frame(page: &str, mount: u64, canvas: &str, serial: u64) -> raster::Frame {
        let header = raster::Header {
            page: page.into(),
            mount,
            canvas: canvas.into(),
            serial,
            viewport: (1, 1),
        };
        let layout = header.layout().unwrap();
        raster::Frame {
            header,
            bitmap: raster::Bitmap::read(layout, &[0, 0, 0, 255][..]).unwrap(),
        }
    }

    fn mounted(admission: &mut Admission, page: &str, mount: u64) {
        admission.canvas_input(page, mount, &Input::Open);
        admission.canvas_input(
            page,
            mount,
            &Input::CanvasResize {
                canvas: "ink".into(),
                width: 1,
                height: 1,
            },
        );
    }

    #[test]
    fn pages_mounted_together_each_take_only_their_own_pixels() {
        let mut admission = Admission {
            grants: Some(BTreeSet::from([Capability::Canvas, Capability::HostedPage])),
            ..Admission::default()
        };
        mounted(&mut admission, "plot", 2);
        mounted(&mut admission, "side", 3);
        assert!(admission.latest_pixels(frame("plot", 2, "ink", 1)));
        assert!(admission.latest_pixels(frame("side", 3, "ink", 1)));
        // The same canvas id is two canvases when the pages differ, and a mount that is not open takes nothing.
        assert_eq!(admission.pixels.len(), 2);
        assert!(!admission.latest_pixels(frame("side", 2, "ink", 9)));
        assert!(!admission.latest_pixels(frame("plot", 3, "ink", 9)));
        assert!(!admission.latest_pixels(frame("other", 4, "ink", 9)));
        // Closing one leaves the other's pixels and route.
        admission.canvas_input("plot", 2, &Input::Close);
        assert_eq!(admission.pixels.len(), 1);
        assert!(admission.latest_pixels(frame("side", 3, "ink", 2)));
        assert!(!admission.latest_pixels(frame("plot", 2, "ink", 10)));
        // Opening a page again replaces its earlier mount, with its pixels.
        mounted(&mut admission, "side", 5);
        assert!(admission.pixels.is_empty());
        assert!(!admission.latest_pixels(frame("side", 3, "ink", 11)));
        assert!(admission.latest_pixels(frame("side", 5, "ink", 1)));
    }

    #[test]
    fn no_more_than_the_most_mounts_are_held_and_the_oldest_goes_first() {
        let mut admission = Admission {
            grants: Some(BTreeSet::from([Capability::Canvas, Capability::HostedPage])),
            ..Admission::default()
        };
        for (index, page) in ["a", "b", "c", "d"].into_iter().enumerate() {
            mounted(&mut admission, page, index as u64 + 1);
            assert!(admission.latest_pixels(frame(page, index as u64 + 1, "ink", 1)));
        }
        assert_eq!(admission.canvases.len(), MAX_MOUNTS);
        assert!(
            !admission.latest_pixels(frame("a", 1, "ink", 2)),
            "the oldest was let go"
        );
        assert!(admission.pixels.keys().all(|(page, ..)| page != "a"));
        assert!(admission.latest_pixels(frame("d", 4, "ink", 2)));
    }

    fn request(id: u64) -> Operation {
        Operation::Service {
            request: Request::Call {
                id,
                route: Route {
                    provider: "provider".into(),
                    service: "data".into(),
                    version: 1,
                    member: "read".into(),
                },
                payload: serde_json::json!({"must-not-round-trip": true}),
            },
        }
    }

    #[test]
    fn a_denied_burst_has_no_ui_wakes_no_work_and_bounded_no_data_replies() {
        for grants in [BTreeSet::new(), BTreeSet::from([Capability::ServiceBridge])] {
            let gate = Arc::new(Mutex::new(Admission {
                grants: Some(grants),
                ..Admission::default()
            }));
            let (operations, work) = mpsc::sync_channel(1024);
            let (events, replies) = mpsc::sync_channel(256);
            let failed = AtomicBool::new(false);
            let wakes = Arc::new(AtomicUsize::new(0));
            let counter = wakes.clone();
            let wake = OnceLock::<Wake>::from(Arc::new(move || {
                counter.fetch_add(1, Ordering::Relaxed);
            }) as Wake);
            let mut frames = Vec::new();
            for id in 1..=200 {
                serde_json::to_writer(&mut frames, &request(id)).unwrap();
                frames.push(b'\n');
            }
            read_operations(
                frames.as_slice(),
                &operations,
                &events,
                &gate,
                &failed,
                &wake,
            );
            assert!(
                failed.load(Ordering::Acquire),
                "repeated unauthorized I/O fails closed"
            );
            assert!(
                work.try_recv().is_err(),
                "no denied operation reached the application queue"
            );
            assert_eq!(wakes.load(Ordering::Relaxed), 0);
            let replies: Vec<_> = replies.try_iter().collect();
            assert_eq!(replies.len(), DENIED_PER_SECOND);
            for (index, reply) in replies.iter().enumerate() {
                let event: Event = serde_json::from_slice(&reply.bytes).unwrap();
                assert_eq!(
                    event,
                    Event::Service {
                        delivery: Delivery::Reply {
                            id: index as u64 + 1,
                            result: Err(ROUTE_DENIED.into()),
                        }
                    }
                );
            }
        }
    }

    #[test]
    fn malformed_traffic_shares_the_denial_limit_without_reaching_the_host() {
        let gate = Arc::new(Mutex::new(Admission {
            grants: Some(BTreeSet::new()),
            ..Admission::default()
        }));
        let (operations, work) = mpsc::sync_channel(256);
        let (events, replies) = mpsc::sync_channel(256);
        let failed = AtomicBool::new(false);
        let on_wake: Wake = Arc::new(|| panic!("malformed traffic woke the host"));
        let wake = OnceLock::from(on_wake);
        let mut bytes = serde_json::to_vec(&request(101)).unwrap();
        bytes.push(b'\n');
        bytes.extend(b"{}\n".repeat(DENIED_PER_SECOND));
        read_operations(
            bytes.as_slice(),
            &operations,
            &events,
            &gate,
            &failed,
            &wake,
        );
        assert!(work.try_recv().is_err());
        assert!(failed.load(Ordering::Acquire));
        let frames: Vec<_> = replies.try_iter().collect();
        assert_eq!(frames.len(), DENIED_PER_SECOND);
        assert_eq!(
            serde_json::from_slice::<Event>(&frames[0].bytes).unwrap(),
            Event::Service {
                delivery: Delivery::Reply {
                    id: 101,
                    result: Err(ROUTE_DENIED.into()),
                },
            }
        );
        assert!(frames[1..].iter().all(|frame| {
            serde_json::from_slice::<Event>(&frame.bytes).unwrap() == Event::OperationDenied
        }));
    }

    #[test]
    fn a_duplicate_may_not_inject_a_refusal_for_an_existing_call() {
        let permitted = request(17);
        let Operation::Service {
            request: Request::Call { route, .. },
        } = &permitted
        else {
            unreachable!()
        };
        let mut admission = Admission {
            grants: Some(BTreeSet::from([Capability::ServiceBridge])),
            methods: BTreeSet::from([route.clone()]),
            ..Admission::default()
        };
        assert!(matches!(admission.admit(&permitted), Ingress::Forward));
        admission.methods.clear();
        assert!(matches!(admission.admit(&request(17)), Ingress::Ignore));
        assert!(matches!(
            admission.admit(&request(18)),
            Ingress::DeniedCall(18)
        ));
    }

    #[test]
    fn only_a_pending_host_call_can_be_cancelled_without_grants() {
        let clock = Route {
            provider: heresia_api::service_bus::HOST_PROVIDER.into(),
            service: "time".into(),
            version: 1,
            member: "sleep".into(),
        };
        let mut admission = Admission {
            grants: Some(BTreeSet::new()),
            methods: BTreeSet::from([clock.clone()]),
            ..Admission::default()
        };
        let cancel = Operation::Service {
            request: Request::Cancel { id: 1 },
        };
        assert!(matches!(admission.admit(&cancel), Ingress::Ignore));
        let sleep = Operation::Service {
            request: Request::Call {
                id: 1,
                route: clock,
                payload: serde_json::json!({"ms": 1000}),
            },
        };
        assert!(matches!(admission.admit(&sleep), Ingress::Forward));
        assert!(matches!(admission.admit(&cancel), Ingress::Forward));
        assert!(admission.pending.remove(&1));
        assert!(matches!(admission.admit(&cancel), Ingress::Ignore));
    }

    #[test]
    fn a_one_way_denial_is_explicit_and_old_provider_errors_are_not_terminal_frames() {
        let gate = Arc::new(Mutex::new(Admission {
            grants: Some(BTreeSet::new()),
            retired: true,
            ..Admission::default()
        }));
        let (operations, work) = mpsc::sync_channel(1);
        let (events, replies) = mpsc::sync_channel(1);
        let failed = AtomicBool::new(false);
        let on_wake: Wake = Arc::new(|| panic!("denial woke the host"));
        let wake = OnceLock::from(on_wake);
        read_operations(
            &b"{\"op\":\"notify\",\"message\":\"must not be forwarded\"}\n"[..],
            &operations,
            &events,
            &gate,
            &failed,
            &wake,
        );
        assert!(work.try_recv().is_err());
        assert!(!failed.load(Ordering::Acquire));
        let refusal = replies.try_recv().unwrap();
        assert_eq!(refusal.bytes, b"{\"event\":\"operation-denied\"}\n");
        assert!(refusal.after_retirement);
        let previously_queued = encode_event(&Event::Service {
            delivery: Delivery::Reply {
                id: 1,
                result: Err("provider details".into()),
            },
        })
        .unwrap();
        assert!(!previously_queued.after_retirement);
    }
}
