use languages::title;
mod extensions;

use super::{COMMAND_BYTES, Command, EVENT_BYTES, Encoder, Event, VERSION, jobs, link, read};
use crate::config::Config;
use crate::diagnostics::crash_watch;
use heresia_core::Monitor;
use heresia_core::Snapshot;
use heresia_core::performance::{Catalog, build_catalog};
use std::{
    io::{self, BufReader, IsTerminal, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

/// How the owner meets its window.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The window started this owner and talks to it over the pipes it was started with; the owner ends with it.
    Pipe,
    /// The owner waits for windows to attach, one at a time, and stays running with none while it is meant to:
    /// when the system started it with the session (`service`) or the settings ask for it.
    Listen { service: bool },
    /// The owner is a thread of the window's process and ends with its window, whose end of the connection it was given.
    #[cfg_attr(
        not(any(target_os = "android", all(test, target_os = "linux"))),
        allow(dead_code)
    )]
    Within,
}

/// How often the samples are read, and the history is written, while no window is attached.
const DETACHED_INTERVAL: Duration = Duration::from_secs(5);
/// How long a window waits for the one before it to be gone. Past it the owner is in use, and the window is refused.
const LEAVING: Duration = Duration::from_millis(500);

enum Pulse {
    Sample,
    Jobs,
    Extensions,
    CrashCapture,
    Command(u64, Command),
    Closed(u64, io::Result<()>),
    Connected(link::Stream),
}

/// The window the owner talks to now.
struct Window {
    id: u64,
    output: Box<dyn Write + Send>,
    encoder: Encoder,
    sent_processes: u64,
    sent_system: u64,
    surface: Vec<heresia_plugins::host::HostedSurface>,
    capture_status: crash_watch::Status,
}

pub(crate) fn serve(path: Option<PathBuf>, mode: Mode) -> Result<(), String> {
    serve_for(path, mode, None)
}

/// Serve the window at the other end of `window` until it leaves.
#[cfg(any(target_os = "android", all(test, target_os = "linux")))]
pub(super) fn serve_within(path: PathBuf, window: link::Stream) -> Result<(), String> {
    serve_for(Some(path), Mode::Within, Some(window))
}

fn serve_for(
    path: Option<PathBuf>,
    mode: Mode,
    window: Option<link::Stream>,
) -> Result<(), String> {
    if mode == Mode::Pipe && (io::stdin().is_terminal() || io::stdout().is_terminal()) {
        return Err(title!("The desktop owner requires a private window connection.").into());
    }
    #[cfg(all(feature = "store-demo", target_os = "linux"))]
    crate::store::demo::check_profile(path.as_deref())?;
    let path = path.map_or_else(crate::config::default_path, Ok)?;
    let _lease = match crate::plugin_profile::Lease::acquire(&path) {
        Ok(lease) => lease,
        // Started with the session while an owner already runs for this profile: that one serves.
        Err(_) if matches!(mode, Mode::Listen { .. }) => return Ok(()),
        Err(error) => return Err(error),
    };
    let config = Config::open(&path)?;
    let served = run(&path, config, mode, window);
    // The window is gone, however it went, and this process no longer records: a recorder with no window takes
    // over if the person asked for one.
    crate::history::continue_without_window(&path);
    served.map_err(|_| title!("The desktop owner connection closed or failed.").into())
}

/// Ends the recording when the owner's loop ends, by any of its returns.
struct Recording(Arc<crate::history::Store>);

impl Drop for Recording {
    fn drop(&mut self) {
        self.0.shutdown();
    }
}

/// Read the commands of a window until it ends, and say so.
fn read_commands(id: u64, input: Box<dyn Read + Send>, send: mpsc::SyncSender<Pulse>) {
    let spawned = thread::Builder::new()
        .name("heresia-desktop-input".into())
        .spawn({
            let send = send.clone();
            move || {
                let mut input = BufReader::new(input);
                loop {
                    let message = match read(&mut input, COMMAND_BYTES) {
                        Ok(Some(command)) => Pulse::Command(id, command),
                        end => {
                            let _ = send.send(Pulse::Closed(id, end.map(|_| ())));
                            break;
                        }
                    };
                    if send.send(message).is_err() {
                        break;
                    }
                }
            }
        });
    if spawned.is_err() {
        let _ = send.send(Pulse::Closed(id, Err(io::ErrorKind::Other.into())));
    }
}

/// Wait for windows at the address of this profile and hand each connection to the loop. `None` when another process
/// serves this profile already; otherwise what lets windows find this owner, which is held for as long as it runs.
fn listen(profile: &Path, send: mpsc::SyncSender<Pulse>) -> io::Result<Option<link::Listening>> {
    let Some((acceptor, listening)) = link::serve(profile)? else {
        return Ok(None);
    };
    thread::Builder::new()
        .name("heresia-desktop-accept".into())
        .spawn(move || {
            loop {
                match acceptor.accept() {
                    Ok(stream) => {
                        if send.send(Pulse::Connected(stream)).is_err() {
                            break;
                        }
                    }
                    // A connection that was not a window, or that failed: the next one.
                    Err(_) => thread::sleep(Duration::from_millis(10)),
                }
            }
        })?;
    Ok(Some(listening))
}

fn run(profile: &Path, config: Config, mode: Mode, within: Option<link::Stream>) -> io::Result<()> {
    let (send, receive) = mpsc::sync_channel(8);
    if let Some(stream) = within {
        send.send(Pulse::Connected(stream))
            .map_err(|_| io::ErrorKind::BrokenPipe)?;
    }
    let capture = crash_watch::Controller::new("heresia", crash_watch::folder(profile), {
        let send = send.clone();
        move |_| {
            let _ = send.try_send(Pulse::CrashCapture);
        }
    });
    capture.set(config.crash_capture);
    let recording = Recording(crate::history::Store::start(
        crate::history::folder(profile),
        &config.history,
        crate::history::MEMORY_MILLIS,
        true,
    )?);
    let history = &recording.0;
    let mut interval_millis = config.interval_ms;
    let monitor = Monitor::start(
        Duration::from_millis(config.interval_ms),
        Arc::new({
            let send = send.clone();
            move || {
                let _ = send.try_send(Pulse::Sample);
            }
        }),
    )?;
    let wake_jobs: Arc<dyn Fn() + Send + Sync> = Arc::new({
        let send = send.clone();
        move || {
            let _ = send.try_send(Pulse::Jobs);
        }
    });
    let wake_extensions: Arc<dyn Fn() + Send + Sync> = Arc::new({
        let send = send.clone();
        move || {
            let _ = send.try_send(Pulse::Extensions);
        }
    });
    let mut workers = Vec::with_capacity(jobs::Lane::ALL.len());
    let mut clients = Vec::with_capacity(jobs::Lane::ALL.len());
    for _ in jobs::Lane::ALL {
        let (worker, client) = jobs::Runtime::start(Arc::clone(&wake_jobs))?;
        workers.push(worker);
        clients.push(client);
    }
    let service = matches!(mode, Mode::Listen { service: true });
    let _listening = if let Mode::Listen { .. } = mode {
        let Some(listening) = listen(profile, send.clone())? else {
            // Another owner serves this profile.
            return Ok(());
        };
        Some(listening)
    } else {
        None
    };
    let mut next_window = 0;
    let mut window: Option<Window> = None;
    // A window that connected before the end of the one before it was heard of.
    let mut waiting: Option<(link::Stream, Instant)> = None;
    let mut extensions: Option<extensions::Extensions> = None;
    // What the settings say now, as the window last saved them.
    let mut latest_config = config;
    let mut catalog = Arc::new(Catalog::default());
    let empty = Snapshot::default();
    let mut inventory = None;
    let mut updates = Vec::new();
    let mut sampled_processes = 0;
    let mut sampled_system = 0;
    if mode == Mode::Pipe {
        next_window += 1;
        read_commands(next_window, Box::new(io::stdin()), send.clone());
        window = Some(start_window(
            next_window,
            Box::new(io::stdout()),
            &latest_config,
        )?);
        extensions = Some(start_extensions(
            profile,
            &latest_config,
            history,
            &wake_extensions,
        )?);
    }
    loop {
        // Whatever the order in which the two were heard of, a window that comes as another leaves takes its place.
        if window.is_some() {
            waiting = waiting.filter(|(_, until)| Instant::now() < *until);
        }
        let message = if window.is_none()
            && let Some((stream, _)) = waiting.take()
        {
            Pulse::Connected(stream)
        } else {
            let wait = [
                extensions
                    .as_ref()
                    .and_then(extensions::Extensions::deadline),
                waiting
                    .as_ref()
                    .map(|(_, until)| until.saturating_duration_since(Instant::now())),
            ]
            .into_iter()
            .flatten()
            .min();
            let next = match wait {
                Some(wait) => receive.recv_timeout(wait),
                None => receive
                    .recv()
                    .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
            };
            match next {
                Ok(pulse) => pulse,
                Err(mpsc::RecvTimeoutError::Timeout) => Pulse::Extensions,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            }
        };
        let (latest_inventory, system) = monitor.latest_feeds();
        if let Some(latest) = &latest_inventory {
            inventory = Some(Arc::clone(latest));
        }
        let snapshot = inventory.as_deref().unwrap_or(&empty);
        // A window that ended or whose connection failed, and what to answer the caller with.
        let mut ended: Option<io::Result<()>> = None;
        match message {
            Pulse::Closed(id, status) => {
                if window.as_ref().is_some_and(|open| open.id == id) {
                    crate::dev_trace!(code = "window-left", window = id, clean = status.is_ok());
                    ended = Some(status);
                }
            }
            Pulse::Connected(stream) => {
                crate::dev_trace!(code = "window-connected", busy = window.is_some());
                if window.is_none() {
                    next_window += 1;
                    let attached = (|| {
                        let reader = stream.try_clone()?;
                        let id = next_window;
                        let mut opened = start_window(id, Box::new(stream), &latest_config)?;
                        // What the new window has not seen: the processes and the system as they are now.
                        if let Some(current) = &inventory {
                            catalog = Arc::new(build_catalog(current));
                            opened.encoder.send(
                                &mut opened.output,
                                &Event::snapshot(current, Arc::clone(&catalog)),
                            )?;
                            opened.sent_processes = current.sequence;
                            opened.sent_system = current.sequence;
                        }
                        monitor.set_interval(Duration::from_millis(latest_config.interval_ms));
                        monitor.request_refresh();
                        interval_millis = latest_config.interval_ms;
                        crate::dev_trace!(code = "extensions-starting", window = id);
                        extensions = Some(start_extensions(
                            profile,
                            &Config::load(profile).unwrap_or_else(|_| latest_config.clone()),
                            history,
                            &wake_extensions,
                        )?);
                        crate::dev_trace!(code = "extensions-started", window = id);
                        read_commands(id, Box::new(reader), send.clone());
                        io::Result::Ok(opened)
                    })();
                    match attached {
                        Ok(opened) => window = Some(opened),
                        // Gone while it was greeted: it ends as any window that leaves, or the owner it started would
                        // stay for nobody.
                        Err(error) => {
                            tracing::warn!(code = "window-attach-failed", reason = ?error.kind());
                            ended = Some(Err(error));
                        }
                    }
                } else if waiting.is_none() {
                    waiting = Some((stream, Instant::now() + LEAVING));
                }
            }
            Pulse::Sample | Pulse::Jobs | Pulse::Extensions | Pulse::CrashCapture => {}
            Pulse::Command(id, command) => {
                if window.as_ref().is_some_and(|open| open.id == id) {
                    match command {
                        Command::SetCrashCapture { enabled } => capture.set(enabled),
                        Command::Schedule(schedule) => {
                            interval_millis = schedule.interval.as_millis() as u64;
                            monitor.set_interval(schedule.interval);
                            monitor.set_periodic(schedule.periodic);
                            monitor.set_sampling_mode(schedule.mode);
                            if let Some(demand) = schedule.demand {
                                monitor.set_demand(demand);
                            }
                            if schedule.refresh {
                                monitor.request_refresh();
                            }
                        }
                        Command::Extension { intent } => {
                            if let Some(extensions) = &mut extensions {
                                extensions.intent(*intent, snapshot, &mut updates);
                            }
                        }
                        Command::Job { mut request } => {
                            if !request.matches_profile(profile) {
                                return Err(io::ErrorKind::InvalidInput.into());
                            }
                            if let jobs::Request::Save(config, path) = *request {
                                history.configure(&config.history);
                                latest_config = (*config).clone();
                                *request = jobs::Request::SaveWindow(config, path);
                            }
                            if let jobs::Request::History { store, .. }
                            | jobs::Request::HistoryStatus { store }
                            | jobs::Request::HistoryClear { store } = request.as_mut()
                            {
                                *store = Some(Arc::clone(history));
                            }
                            if let jobs::Request::PerformanceApply { catalog: input, .. } =
                                request.as_mut()
                            {
                                *input = Some(Arc::clone(&catalog));
                            }
                            clients[request.lane() as usize]
                                .sender
                                .try_send(*request)
                                .map_err(|_| io::ErrorKind::WouldBlock)?;
                        }
                    }
                }
            }
        }
        // What the window is sent, and what a failure of its connection means.
        if let Some(open) = window.as_mut().filter(|_| ended.is_none()) {
            let sent = (|| -> io::Result<()> {
                let status = capture.status();
                if status != open.capture_status {
                    open.encoder
                        .send(&mut open.output, &Event::CrashCapture { status })?;
                    open.capture_status = status;
                }
                for lane in jobs::Lane::ALL {
                    for reply in clients[lane as usize].replies.try_iter().take(2) {
                        open.encoder.send(
                            &mut open.output,
                            &Event::Job {
                                lane,
                                reply: Box::new(reply),
                            },
                        )?;
                    }
                }
                Ok(())
            })();
            if let Err(error) = sent {
                ended = Some(Err(error));
            }
        } else if window.is_none() {
            // Nobody asked for these.
            for client in &clients {
                client.replies.try_iter().for_each(drop);
            }
        }
        // The samples: written to the history whether or not a window is attached, and sent to the window if so.
        let records =
            window.is_some() || (latest_config.history.enabled && latest_config.history.background);
        if let Some(sample) = latest_inventory.filter(|sample| sample.sequence > sampled_processes)
        {
            catalog = Arc::new(build_catalog(&sample));
            if records {
                history.sample(&catalog, Some(&sample), interval_millis);
            }
            sampled_processes = sample.sequence;
            sampled_system = sampled_system.max(sample.sequence);
            if let Some(open) = window.as_mut().filter(|_| ended.is_none())
                && let Err(error) = open.encoder.send(
                    &mut open.output,
                    &Event::snapshot(&sample, Arc::clone(&catalog)),
                )
            {
                ended = Some(Err(error));
            } else if let Some(open) = &mut window {
                open.sent_processes = sample.sequence;
                open.sent_system = open.sent_system.max(sample.sequence);
            }
        }
        if let Some(sample) = system.filter(|sample| sample.sequence > sampled_system) {
            catalog = Arc::new(build_catalog(&sample));
            if records {
                history.sample(&catalog, None, interval_millis);
            }
            sampled_system = sample.sequence;
            if let Some(open) = window.as_mut().filter(|_| ended.is_none()) {
                match open.encoder.send(
                    &mut open.output,
                    &Event::snapshot(&sample, Arc::clone(&catalog)),
                ) {
                    Ok(()) => open.sent_system = sample.sequence,
                    Err(error) => ended = Some(Err(error)),
                }
            }
        }
        if let Some(extensions) = &mut extensions {
            extensions.poll(snapshot, &mut updates);
        }
        if let Some(open) = window.as_mut().filter(|_| ended.is_none()) {
            let sent = (|| -> io::Result<()> {
                for update in updates.drain(..) {
                    open.encoder.send(
                        &mut open.output,
                        &Event::Extension {
                            update: Box::new(update),
                        },
                    )?;
                }
                open.encoder.surface(
                    &mut open.output,
                    &mut open.surface,
                    extensions
                        .as_ref()
                        .map(extensions::Extensions::surfaces)
                        .unwrap_or_default(),
                )
            })();
            if let Err(error) = sent {
                ended = Some(Err(error));
            }
        } else {
            updates.clear();
        }
        let Some(status) = ended else {
            continue;
        };
        // The window is gone: the extensions end with it, and this process goes on only where it is meant to.
        window = None;
        extensions = None;
        let stay = service || latest_config.keep_running;
        if matches!(mode, Mode::Pipe | Mode::Within) {
            return status;
        }
        // A window that went away is how a window ends, however its connection broke.
        if !stay && waiting.is_none() {
            return Ok(());
        }
        interval_millis = DETACHED_INTERVAL.as_millis() as u64;
        monitor.set_interval(DETACHED_INTERVAL);
        monitor.set_periodic(true);
    }
}

fn start_window(id: u64, mut output: Box<dyn Write + Send>, config: &Config) -> io::Result<Window> {
    let mut encoder = Encoder::new(EVENT_BYTES);
    encoder.send(
        &mut output,
        &Event::Hello {
            version: VERSION,
            pid: std::process::id(),
            profile: toml::to_string(config).map_err(io::Error::other)?,
        },
    )?;
    Ok(Window {
        id,
        output,
        encoder,
        sent_processes: 0,
        sent_system: 0,
        surface: Vec::new(),
        capture_status: crash_watch::Status::Off,
    })
}

fn start_extensions(
    profile: &Path,
    config: &Config,
    history: &Arc<crate::history::Store>,
    wake: &Arc<dyn Fn() + Send + Sync>,
) -> io::Result<extensions::Extensions> {
    extensions::Extensions::start(profile, config, Arc::clone(history), Arc::clone(wake))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello(stream: &mut link::Stream) -> serde_json::Value {
        let mut header = [0; 4];
        stream.read_exact(&mut header).unwrap();
        let mut bytes = vec![0; u32::from_be_bytes(header) as usize];
        stream.read_exact(&mut bytes).unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    fn attach(profile: &Path) -> link::Stream {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(stream) = link::connect(profile) {
                return stream;
            }
            assert!(Instant::now() < deadline, "the owner never listened");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn profile(keep_running: bool) -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        let config = Config {
            keep_running,
            ..Config::default()
        };
        config.save(&path).unwrap();
        (folder, path)
    }

    fn ended(handle: &thread::JoinHandle<Result<(), String>>) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !handle.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        handle.is_finished()
    }

    #[test]
    fn an_owner_the_system_started_outlives_each_window_and_greets_the_next() {
        let (_folder, path) = profile(false);
        let serving = path.clone();
        let handle = thread::spawn(move || serve(Some(serving), Mode::Listen { service: true }));
        for _ in 0..2 {
            let mut stream = attach(&path);
            assert!(hello(&mut stream)["kind"] == "hello");
            drop(stream);
            // The window left; the owner stays for the next one.
            thread::sleep(Duration::from_millis(300));
            assert!(!handle.is_finished(), "the owner ended with its window");
        }
    }

    #[test]
    fn an_owner_a_window_started_ends_with_it_unless_the_settings_keep_it() {
        let _diagnostics = crate::diagnostics::log::init("test").ok();
        let (_folder, path) = profile(false);
        let serving = path.clone();
        let handle = thread::spawn(move || serve(Some(serving), Mode::Listen { service: false }));
        let mut stream = attach(&path);
        assert!(hello(&mut stream)["kind"] == "hello");
        drop(stream);
        assert!(
            ended(&handle),
            "the owner stayed though nothing asks for it"
        );
        handle.join().unwrap().unwrap();

        let (_folder, path) = profile(true);
        let serving = path.clone();
        let handle = thread::spawn(move || serve(Some(serving), Mode::Listen { service: false }));
        let mut stream = attach(&path);
        assert!(hello(&mut stream)["kind"] == "hello");
        drop(stream);
        thread::sleep(Duration::from_millis(300));
        assert!(!handle.is_finished(), "the settings keep it running");
        // A window that comes while one is attached is turned away: the first keeps the connection.
        let mut first = attach(&path);
        assert!(hello(&mut first)["kind"] == "hello");
        // A window reads what the owner sends; one that does not would hold the owner at its write.
        let mut reading = first.try_clone().unwrap();
        thread::spawn(move || {
            let _ = io::copy(&mut reading, &mut io::sink());
        });
        let mut second = attach(&path);
        let mut byte = [0; 1];
        assert!(matches!(second.read(&mut byte), Ok(0) | Err(_)));
    }

    #[test]
    fn an_owner_ends_with_a_window_that_was_gone_before_it_was_greeted() {
        let (_folder, path) = profile(false);
        let serving = path.clone();
        let handle = thread::spawn(move || serve(Some(serving), Mode::Listen { service: false }));
        drop(attach(&path));
        assert!(ended(&handle), "the owner stayed for nobody");
        handle.join().unwrap().unwrap();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn an_owner_within_the_process_ends_with_its_window_and_the_next_has_one_of_its_own() {
        let (_folder, path) = profile(true);
        for _ in 0..2 {
            let (session, client, config) =
                super::super::client::Session::within(&path, Arc::new(|| {}), Arc::new(|| {}))
                    .unwrap();
            assert!(config.interval_ms > 0);
            let deadline = Instant::now() + Duration::from_secs(10);
            while client
                .latest()
                .is_none_or(|sample| sample.processes.is_empty())
            {
                assert!(Instant::now() < deadline, "the owner sent no processes");
                thread::sleep(Duration::from_millis(20));
            }
            drop(session);
            assert!(!client.online());
        }
    }

    #[test]
    fn a_window_that_comes_as_another_leaves_takes_its_place_and_one_beside_it_is_refused() {
        let (_folder, path) = profile(false);
        let serving = path.clone();
        let _owner = thread::spawn(move || serve(Some(serving), Mode::Listen { service: true }));
        let mut first = attach(&path);
        assert!(hello(&mut first)["kind"] == "hello");

        // Connected while the first is still there, which then leaves.
        let mut next = attach(&path);
        thread::sleep(Duration::from_millis(100));
        drop(first);
        assert!(hello(&mut next)["kind"] == "hello");

        // The one that is there stays, and reads as a window does: another is closed without a word, and soon.
        let staying = next.try_clone().unwrap();
        thread::spawn(move || io::copy(&mut next, &mut io::sink()));
        let mut beside = attach(&path);
        beside
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        match beside.read(&mut [0; 4]) {
            Ok(read) => assert_eq!(read, 0, "a second window was greeted"),
            Err(error) => assert_eq!(error.kind(), io::ErrorKind::ConnectionReset),
        }
        drop(staying);
    }

    #[test]
    fn a_window_session_attaches_to_a_running_owner_and_leaves_it_running() {
        let (_folder, path) = profile(false);
        let serving = path.clone();
        let handle = thread::spawn(move || serve(Some(serving), Mode::Listen { service: true }));
        // Wait until the owner listens: a first connection that leaves again.
        drop(attach(&path));
        let (session, client, config) =
            super::super::client::Session::open(&path, Arc::new(|| {}), Arc::new(|| {})).unwrap();
        assert!(config.interval_ms > 0);
        drop(client);
        drop(session);
        thread::sleep(Duration::from_millis(300));
        assert!(
            !handle.is_finished(),
            "the owner ended with the window that attached to it"
        );
        // The next window attaches to the same owner.
        let again = super::super::client::Session::open(&path, Arc::new(|| {}), Arc::new(|| {}));
        assert!(again.is_ok(), "the next window: {:?}", again.err());
    }
}
