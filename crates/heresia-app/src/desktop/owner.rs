mod extensions;

use super::{COMMAND_BYTES, Command, EVENT_BYTES, Encoder, Event, VERSION, jobs, read};
use crate::config::Config;
use crate::diagnostics::crash_watch;
use heresia_core::Monitor;
use heresia_core::Snapshot;
use heresia_core::performance::{Catalog, build_catalog};
use std::{
    io::{self, BufReader, IsTerminal},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

enum Pulse {
    Sample,
    Jobs,
    Extensions,
    CrashCapture,
    Command(Command),
    Closed(io::Result<()>),
}

pub(crate) fn serve(path: Option<PathBuf>) -> Result<(), String> {
    if io::stdin().is_terminal() || io::stdout().is_terminal() {
        return Err("The desktop owner requires a private window connection.".into());
    }
    #[cfg(all(feature = "store-demo", target_os = "linux"))]
    crate::store::demo::check_profile(path.as_deref())?;
    let path = path.map_or_else(crate::config::default_path, Ok)?;
    let _lease = crate::plugin_profile::Lease::acquire(&path)?;
    let config = Config::open(&path)?;
    run(&path, config).map_err(|_| "The desktop owner connection closed or failed.".into())
}

fn run(profile: &Path, config: Config) -> io::Result<()> {
    let (send, receive) = mpsc::sync_channel(8);
    let capture = crash_watch::Controller::new("heresia", crash_watch::folder(profile), {
        let send = send.clone();
        move |_| {
            let _ = send.try_send(Pulse::CrashCapture);
        }
    });
    capture.set(config.crash_capture);
    let mut capture_status = crash_watch::Status::Off;
    let mut output = io::stdout().lock();
    let mut encoder = Encoder::new(EVENT_BYTES);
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
    let mut extensions = extensions::Extensions::start(
        profile,
        &config,
        Arc::new({
            let send = send.clone();
            move || {
                let _ = send.try_send(Pulse::Extensions);
            }
        }),
    )?;
    let mut workers = Vec::with_capacity(jobs::Lane::ALL.len());
    let mut clients = Vec::with_capacity(jobs::Lane::ALL.len());
    for _ in jobs::Lane::ALL {
        let (worker, client) = jobs::Runtime::start(Arc::clone(&wake_jobs))?;
        workers.push(worker);
        clients.push(client);
    }
    thread::Builder::new()
        .name("heresia-desktop-input".into())
        .spawn(move || {
            let mut input = BufReader::new(io::stdin().lock());
            loop {
                let message = match read(&mut input, COMMAND_BYTES) {
                    Ok(Some(command)) => Pulse::Command(command),
                    end => {
                        let _ = send.send(Pulse::Closed(end.map(|_| ())));
                        break;
                    }
                };
                if send.send(message).is_err() {
                    break;
                }
            }
        })?;
    encoder.send(
        &mut output,
        &Event::Hello {
            version: VERSION,
            pid: std::process::id(),
            profile: toml::to_string(&config).map_err(io::Error::other)?,
        },
    )?;
    let mut sent_processes = 0;
    let mut sent_system = 0;
    let mut catalog = Arc::new(Catalog::default());
    let empty = Snapshot::default();
    let mut inventory = None;
    let mut updates = Vec::new();
    let mut surface = None;
    loop {
        let next = match extensions.deadline() {
            Some(wait) => receive.recv_timeout(wait),
            None => receive
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        let message = match next {
            Ok(pulse) => pulse,
            Err(mpsc::RecvTimeoutError::Timeout) => Pulse::Extensions,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        };
        let (latest_inventory, system) = monitor.latest_feeds();
        if let Some(latest) = &latest_inventory {
            inventory = Some(Arc::clone(latest));
        }
        let snapshot = inventory.as_deref().unwrap_or(&empty);
        match message {
            Pulse::Closed(status) => return status,
            Pulse::Sample | Pulse::Jobs | Pulse::Extensions | Pulse::CrashCapture => {}
            Pulse::Command(Command::SetCrashCapture { enabled }) => capture.set(enabled),
            Pulse::Command(Command::Schedule(schedule)) => {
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
            Pulse::Command(Command::Extension { intent }) => {
                extensions.intent(*intent, snapshot, &mut updates);
            }
            Pulse::Command(Command::Job { mut request }) => {
                if !request.matches_profile(profile) {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                if let jobs::Request::Save(config, path) = *request {
                    *request = jobs::Request::SaveWindow(config, path);
                }
                if let jobs::Request::PerformanceApply { catalog: input, .. } = request.as_mut() {
                    *input = Some(Arc::clone(&catalog));
                }
                clients[request.lane() as usize]
                    .sender
                    .try_send(*request)
                    .map_err(|_| io::ErrorKind::WouldBlock)?;
            }
        }
        let status = capture.status();
        if status != capture_status {
            encoder.send(&mut output, &Event::CrashCapture { status })?;
            capture_status = status;
        }
        for lane in jobs::Lane::ALL {
            for reply in clients[lane as usize].replies.try_iter().take(2) {
                encoder.send(
                    &mut output,
                    &Event::Job {
                        lane,
                        reply: Box::new(reply),
                    },
                )?;
            }
        }
        // Send a fresh inventory first when wakeups coalesce. A full sample also contains the
        // system tick; the window must never replace the inventory with a system-only tick.
        if let Some(snapshot) = latest_inventory.filter(|sample| sample.sequence > sent_processes) {
            catalog = Arc::new(build_catalog(&snapshot));
            encoder.send(
                &mut output,
                &Event::snapshot(&snapshot, Arc::clone(&catalog)),
            )?;
            sent_processes = snapshot.sequence;
            sent_system = sent_system.max(snapshot.sequence);
        }
        if let Some(snapshot) = system.filter(|sample| sample.sequence > sent_system) {
            catalog = Arc::new(build_catalog(&snapshot));
            encoder.send(
                &mut output,
                &Event::snapshot(&snapshot, Arc::clone(&catalog)),
            )?;
            sent_system = snapshot.sequence;
        }
        extensions.poll(snapshot, &mut updates);
        for update in updates.drain(..) {
            encoder.send(
                &mut output,
                &Event::Extension {
                    update: Box::new(update),
                },
            )?;
        }
        encoder.surface(&mut output, &mut surface, extensions.surface())?;
    }
}
