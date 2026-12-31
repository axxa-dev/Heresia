//! The desktop owner dispatches guest operations; its lifecycle worker handles process and package I/O.
use super::{Package, desktop_catalog, discover, prepare};
use crate::{
    config::PluginConfig,
    plugin_cli::{self, InstallReview, Installation},
};
use heresia_api::api::{API_VERSION, Capability, Event, Manifest};
use heresia_plugins::{
    host::Host,
    service::{Service, ServiceCleanup, Wake},
};
use languages::title;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::Instant,
};

// A profile can hold 256 plugin records. Reserve independent catalog and package slots.
const COMMAND_LIMIT: usize = 258;
const UNAVAILABLE: &str = title!("The extension worker is unavailable");
const BUSY: &str = title!("The extension worker is busy; retry shortly");
const REAPPROVAL: &str = "package or capability grant changed; re-approval required";

/// Kept for the owner session; dropping it stops and joins the lifecycle worker.
pub struct Lifecycle {
    stop: Arc<AtomicBool>,
    signal: Wake,
    worker: Option<JoinHandle<()>>,
}

impl Lifecycle {
    pub fn start(profile: &Path, wake: Wake) -> io::Result<(Self, Runtime)> {
        let profile = profile.to_owned();
        let storage = super::storage_root(&profile);
        let credential_prefix = crate::profile::credential_prefix(&profile);
        let (command, commands) = mpsc::sync_channel(COMMAND_LIMIT);
        let (reply, replies) = mpsc::channel();
        let (ping, pings) = mpsc::sync_channel(1);
        let signal: Wake = Arc::new(move || {
            let _ = ping.try_send(());
        });
        let stop = Arc::new(AtomicBool::new(false));
        let exit = Arc::clone(&stop);
        let notify = Arc::clone(&signal);
        let redraw = Arc::clone(&wake);
        let worker = thread::Builder::new()
            .name("heresia-plugin-lifecycle".into())
            .spawn(move || {
                let mut owners = BTreeMap::<String, Owner>::new();
                while pings.recv().is_ok() {
                    loop {
                        if exit.load(Ordering::Acquire) {
                            return;
                        }
                        // Acquire queued commands before reading stop flags: submitting
                        // a replacement or removal follows retiring the old transport.
                        let job = commands.try_recv();
                        let mut stopped = Vec::new();
                        owners.retain(|id, owner| {
                            let release =
                                owner.cleanup.released() || owner.cancelled.load(Ordering::Acquire);
                            if release {
                                stopped.push((id.clone(), owner.ticket));
                            }
                            !release
                        });
                        // A Stopped receipt is sent only after the cleanup guard has reaped.
                        for (id, ticket) in stopped {
                            if reply.send(Reply::Stopped { id, ticket }).is_err() {
                                return;
                            }
                            redraw();
                        }
                        let job = match job {
                            Ok(job) => job,
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => return,
                        };
                        let result = match job {
                            Job::Discover => {
                                let (packages, mut problems) = discover(&profile);
                                let pending = plugin_cli::pending::list(&profile, &mut problems);
                                Reply::Discovered(packages, problems, pending)
                            }
                            Job::Start(job) => {
                                let StartJob {
                                    package,
                                    approval,
                                    ticket,
                                    cancelled,
                                } = *job;
                                let id = package.manifest.id.clone();
                                let result = if owners.contains_key(&id) {
                                    Err("previous plugin worker has not stopped".into())
                                } else {
                                    let cancelled_now = || {
                                        cancelled.load(Ordering::Acquire)
                                            || exit.load(Ordering::Acquire)
                                    };
                                    prepare(package, &approval, cancelled_now).and_then(
                                        |(package, grants, mut service)| {
                                            service.set_wake(Arc::clone(&redraw));
                                            let cleanup =
                                                service.manage(Arc::clone(&notify)).ok_or(
                                                    "could not transfer plugin process ownership",
                                                )?;
                                            owners.insert(
                                                id.clone(),
                                                Owner {
                                                    ticket,
                                                    cancelled,
                                                    cleanup,
                                                },
                                            );
                                            Ok(Box::new(Prepared {
                                                package,
                                                grants,
                                                service,
                                            }))
                                        },
                                    )
                                };
                                Reply::Started { id, ticket, result }
                            }
                            Job::Package(job) => Reply::Package(job.run(&profile)),
                        };
                        if reply.send(result).is_err() {
                            return;
                        }
                        redraw();
                    }
                }
            })?;
        let mut runtime = Runtime {
            queue: Some(Queue {
                command,
                replies,
                signal: Arc::clone(&signal),
                wake,
            }),
            credential_prefix: credential_prefix.clone(),
            ..Runtime::default()
        };
        runtime.host.set_storage_root(storage);
        runtime.host.set_secret_reader(move |id, key| {
            crate::secrets::read(&format!("{credential_prefix}{id}"), key)
        });
        Ok((
            Self {
                stop,
                signal,
                worker: Some(worker),
            },
            runtime,
        ))
    }
}

impl Drop for Lifecycle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        (self.signal)();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Queue {
    command: SyncSender<Job>,
    replies: Receiver<Reply>,
    signal: Wake,
    wake: Wake,
}

struct Owner {
    ticket: u64,
    cancelled: Arc<AtomicBool>,
    cleanup: ServiceCleanup,
}

struct StartJob {
    ticket: u64,
    package: Package,
    approval: PluginConfig,
    cancelled: Arc<AtomicBool>,
}

struct Prepared {
    package: Package,
    grants: BTreeSet<Capability>,
    service: Service,
}

enum Job {
    Discover,
    Start(Box<StartJob>),
    Package(PackageJob),
}

enum Reply {
    Discovered(Vec<Package>, Vec<String>, Vec<plugin_cli::pending::Pending>),
    Started {
        id: String,
        ticket: u64,
        result: Result<Box<Prepared>, String>,
    },
    Stopped {
        id: String,
        ticket: u64,
    },
    Package(Result<PackageChange<PreparedReview>, String>),
}

/// A directory selected by the user, or an authenticated, privately staged Store download.
enum PackageSource {
    Local(PathBuf),
    Store {
        download: Box<crate::store_branch::Download>,
        replacing: Option<String>,
    },
}

enum PackageJob {
    Install {
        source: PackageSource,
        accept: Option<String>,
    },
    Remove {
        id: String,
        reviewed: Option<Box<Package>>,
    },
}

impl PackageJob {
    fn run(self, profile: &Path) -> Result<PackageChange<PreparedReview>, String> {
        match self {
            Self::Install { source, accept } => {
                let accepted = accept.as_deref();
                let result = match &source {
                    PackageSource::Local(path) => {
                        plugin_cli::install_package(profile, path, accepted)
                    }
                    PackageSource::Store {
                        download,
                        replacing,
                    } => plugin_cli::install_store_package(
                        profile,
                        download,
                        accepted,
                        replacing.as_deref(),
                    ),
                }?;
                match result {
                    Installation::Review(document) => {
                        Ok(PackageChange::Review(PreparedReview { source, document }))
                    }
                    Installation::Installed(id) => Ok(PackageChange::Installed(id)),
                }
            }
            Self::Remove { id, reviewed } => {
                let recovery = match reviewed {
                    Some(package) => plugin_cli::remove_reviewed(profile, &package)?,
                    None => plugin_cli::remove_package(profile, &id)?,
                };
                Ok(PackageChange::Uninstalled { id, recovery })
            }
        }
    }
}

struct PreparedReview {
    source: PackageSource,
    document: Box<InstallReview>,
}

struct PendingInstall {
    ticket: u64,
    digest: String,
    source: PackageSource,
}

/// The native review receives the document, not the authority to reopen the source.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct InstallPrompt {
    pub ticket: u64,
    pub verified_store: bool,
    pub document: Box<InstallReview>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub enum PackageChange<Review = InstallPrompt> {
    Review(Review),
    Installed(String),
    Uninstalled { id: String, recovery: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PluginState {
    Stopped,
    Starting,
    Running { responded: bool },
    Stopping,
}

/// The catalog and permissions pages consume this projection, not live host maps.
pub struct PluginView<'a> {
    pub manifest: &'a Manifest,
    pub revision: &'a str,
    pub uninstallable: bool,
    pub reviewed: bool,
    pub enabled: bool,
    pub grant_count: usize,
    pub state: PluginState,
    /// The last measured time from queueing the start to the worker's first answer, in milliseconds.
    pub started_in_ms: Option<u64>,
    pub failure: Option<&'a str>,
}

struct Flight {
    ticket: u64,
    start: Option<Arc<AtomicBool>>,
}

#[derive(Default)]
pub struct Updates {
    pub discovered: bool,
    pub started: Vec<String>,
    pub package: Option<Result<PackageChange, String>>,
}

#[derive(Default)]
pub struct Runtime {
    packages: Vec<Package>,
    problems: Vec<String>,
    pub(crate) pending_reviews: Vec<plugin_cli::pending::Pending>,
    pub host: Host,
    credential_prefix: String,
    queue: Option<Queue>,
    flights: BTreeMap<String, Flight>,
    /// When each queued start went in, until its worker first answers.
    starts: BTreeMap<String, Instant>,
    /// The last measured start-to-first-answer time of each extension, in milliseconds.
    starts_ms: BTreeMap<String, u64>,
    last_ticket: u64,
    outstanding: usize,
    discovering: bool,
    package_busy: bool,
    last_review: u64,
    pending_install: Option<PendingInstall>,
    removing: Option<String>,
}

impl Runtime {
    pub fn wake(&self) -> Option<Wake> {
        self.queue.as_ref().map(|queue| Arc::clone(&queue.wake))
    }

    pub(super) fn credential_account(&self, id: &str) -> String {
        format!("{}{id}", self.credential_prefix)
    }

    fn ready_for_command(&self) -> Result<&Queue, String> {
        if self.outstanding >= COMMAND_LIMIT {
            return Err(BUSY.into());
        }
        self.queue.as_ref().ok_or_else(|| UNAVAILABLE.into())
    }

    fn submit(&mut self, job: Job) -> Result<(), String> {
        let queue = self.ready_for_command()?;
        queue.command.try_send(job).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => BUSY,
            mpsc::TrySendError::Disconnected(_) => UNAVAILABLE,
        })?;
        (queue.signal)();
        self.outstanding += 1;
        Ok(())
    }

    pub fn discover(&mut self) -> Result<(), String> {
        if !self.discovering {
            self.submit(Job::Discover)?;
            self.discovering = true;
        }
        Ok(())
    }

    pub fn discovering(&self) -> bool {
        self.discovering
    }

    pub fn package(&self, id: &str) -> Option<&Package> {
        self.packages
            .iter()
            .find(|package| package.manifest.id == id)
    }

    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn set_fixture_packages(&mut self, packages: Vec<Package>) {
        self.packages = packages;
    }

    /// A measured load time for tests and previews, as if the worker had answered.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn set_fixture_start_ms(&mut self, id: &str, millis: u64) {
        self.starts_ms.insert(id.to_owned(), millis);
    }

    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    #[cfg(target_os = "linux")]
    pub fn cli_listing(&self, approvals: &BTreeMap<String, PluginConfig>) -> Value {
        Value::Array(
            self.packages
                .iter()
                .map(|package| {
                    let id = &package.manifest.id;
                    plugin_cli::entry(package, approvals.get(id), Some(self.state(id)))
                })
                .collect(),
        )
    }

    pub fn views<'a>(
        &'a self,
        approvals: &'a BTreeMap<String, PluginConfig>,
    ) -> impl Iterator<Item = PluginView<'a>> + 'a {
        self.packages.iter().map(|package| {
            let id = &package.manifest.id;
            let saved = approvals.get(id);
            let grants = saved.and_then(|saved| package.saved_grants(saved).ok());
            PluginView {
                manifest: &package.manifest,
                revision: &package.digest,
                uninstallable: package.directory.is_some(),
                reviewed: grants.is_some(),
                enabled: grants.is_some() && saved.is_some_and(|saved| saved.enabled),
                grant_count: grants.map_or(0, |grants| {
                    package
                        .manifest
                        .capabilities
                        .iter()
                        .filter(|c| grants.contains(c))
                        .count()
                }),
                state: self.state(id),
                started_in_ms: self.starts_ms.get(id).copied(),
                failure: self.host.failures.get(id).map(String::as_str),
            }
        })
    }

    pub fn state(&self, id: &str) -> PluginState {
        if self.removing.as_deref() == Some(id) {
            PluginState::Stopping
        } else if let Some(running) = self.host.running.get(id) {
            PluginState::Running {
                responded: running.responded(),
            }
        } else if let Some(flight) = self.flights.get(id) {
            if flight.start.is_some() {
                PluginState::Starting
            } else {
                PluginState::Stopping
            }
        } else {
            PluginState::Stopped
        }
    }

    /// Identifies one queued start and the transport it prepared, until reaping.
    #[cfg(target_os = "linux")]
    pub fn lifecycle_ticket(&self, id: &str) -> Option<u64> {
        self.flights.get(id).map(|flight| flight.ticket)
    }

    pub fn approved(&self, id: &str, saved: Option<&PluginConfig>) -> bool {
        self.package(id)
            .zip(saved)
            .is_some_and(|(package, saved)| package.approved(saved))
    }

    pub fn fail(&mut self, id: &str, reason: String) {
        self.host.failures.insert(id.into(), reason);
    }

    pub fn clear_failure(&mut self, id: &str) {
        self.host.failures.remove(id);
    }

    pub fn apply_permission_review(
        &mut self,
        id: &str,
        revision: String,
        grants: BTreeSet<Capability>,
        saved: &mut BTreeMap<String, PluginConfig>,
    ) -> Result<(), String> {
        let package = self.package(id).ok_or("plugin not installed")?;
        let previous = saved.get(id).cloned().unwrap_or_default();
        let mut reviewed = previous.clone();
        package.review(&revision, grants, &mut reviewed)?;
        if reviewed != previous {
            self.stop(id, true);
        }
        saved.insert(id.to_owned(), reviewed);
        Ok(())
    }

    pub fn enforce_approvals(&mut self, approvals: &BTreeMap<String, PluginConfig>) {
        let revoked: Vec<_> = self
            .host
            .running
            .iter()
            .filter(|(id, running)| {
                !self
                    .package(id)
                    .zip(approvals.get(*id))
                    .is_some_and(|(package, saved)| package.matches_running(saved, running))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in revoked {
            self.stop(&id, true);
            self.fail(&id, REAPPROVAL.into());
        }
    }

    /// A Start only ensures the requested revision is running; Restart replaces it once.
    pub fn start(
        &mut self,
        id: &str,
        approval: &PluginConfig,
        restart: bool,
    ) -> Result<(), String> {
        let package = self.package(id).ok_or("plugin not installed")?;
        package
            .active_grants(approval)
            .map_err(|error| error.to_string())?;
        if self.removing.as_deref() == Some(id) {
            return Err("plugin is being uninstalled".into());
        }
        if self.state(id) == PluginState::Starting
            || (!restart
                && self
                    .host
                    .running
                    .get(id)
                    .is_some_and(|running| package.matches_running(approval, running)))
        {
            return Ok(());
        }
        self.ready_for_command()?;
        let package = package.clone();
        let ticket = self
            .last_ticket
            .checked_add(1)
            .ok_or("plugin lifecycle ticket limit")?;
        let cancelled = Arc::new(AtomicBool::new(false));
        // Release the old generation before the new command is visible to the worker.
        self.stop(id, false);
        self.submit(Job::Start(Box::new(StartJob {
            ticket,
            package,
            approval: approval.clone(),
            cancelled: Arc::clone(&cancelled),
        })))?;
        self.last_ticket = ticket;
        self.clear_failure(id);
        // Measured from here to the worker's first answer: what the Extensions page shows as its start time.
        self.starts.insert(id.into(), Instant::now());
        self.flights.insert(
            id.into(),
            Flight {
                ticket,
                start: Some(cancelled),
            },
        );
        Ok(())
    }

    /// Withdraw authority and contributions immediately. The worker performs the reap.
    pub fn stop(&mut self, id: &str, permissions_changed: bool) {
        self.starts.remove(id);
        if let Some(cancelled) = self
            .flights
            .get_mut(id)
            .and_then(|flight| flight.start.take())
        {
            cancelled.store(true, Ordering::Release);
            if let Some(queue) = &self.queue {
                (queue.signal)();
            }
        }
        if permissions_changed {
            self.host.retire_permissions(id);
        } else {
            self.host.stop(id);
        }
    }

    pub fn install(&mut self, source: PathBuf, accept: Option<String>) -> Result<(), String> {
        self.install_source(PackageSource::Local(source), accept)
    }

    pub fn review_store_download(
        &mut self,
        download: crate::store_branch::Download,
        replacing: Option<String>,
    ) -> Result<(), String> {
        self.install_source(
            PackageSource::Store {
                download: Box::new(download),
                replacing,
            },
            None,
        )
    }

    fn install_source(
        &mut self,
        source: PackageSource,
        accept: Option<String>,
    ) -> Result<(), String> {
        if self.package_busy {
            return Err("another plugin package operation is pending".into());
        }
        self.ready_for_command()?;
        if accept.is_some()
            && let PackageSource::Store {
                download,
                replacing: Some(revision),
            } = &source
        {
            let id = &download.listing.plugin;
            if self
                .package(id)
                .is_none_or(|package| &package.digest != revision)
            {
                return Err("the installed extension changed; review the update again".into());
            }
            self.stop(id, false);
        }
        self.submit_package(PackageJob::Install { source, accept })
    }

    /// Accept only the currently presented review, once, for the exact displayed digest.
    pub fn accept_install(&mut self, ticket: u64, digest: &str) -> Result<(), String> {
        let pending = self
            .pending_install
            .take_if(|pending| pending.ticket == ticket && pending.digest == digest)
            .ok_or("plugin install review is no longer current")?;
        self.install_source(pending.source, Some(pending.digest))
    }

    /// The stage is released immediately on decline, including a verified Store download.
    pub fn cancel_install(&mut self, ticket: u64) {
        self.pending_install
            .take_if(|pending| pending.ticket == ticket);
    }

    fn present_install(&mut self, prepared: PreparedReview) -> Result<InstallPrompt, String> {
        self.last_review = self
            .last_review
            .checked_add(1)
            .ok_or("plugin review limit reached")?;
        let verified_store = matches!(prepared.source, PackageSource::Store { .. });
        self.pending_install = Some(PendingInstall {
            ticket: self.last_review,
            digest: prepared.document.digest.clone(),
            source: prepared.source,
        });
        Ok(InstallPrompt {
            ticket: self.last_review,
            verified_store,
            document: prepared.document,
        })
    }

    pub fn uninstall(&mut self, id: &str, revision: Option<&str>) -> Result<(), String> {
        let reviewed = if let Some(revision) = revision {
            Some(Box::new(
                self.package(id)
                    .filter(|package| package.digest == revision && package.directory.is_some())
                    .ok_or(
                        "package changed since confirmation was opened; rescan the plugin folder",
                    )?
                    .clone(),
            ))
        } else {
            None
        };
        if self.package_busy {
            return Err("another plugin package operation is pending".into());
        }
        self.ready_for_command()?;
        self.stop(id, false);
        self.submit_package(PackageJob::Remove {
            id: id.into(),
            reviewed,
        })?;
        self.removing = Some(id.into());
        Ok(())
    }

    fn submit_package(&mut self, job: PackageJob) -> Result<(), String> {
        if self.package_busy {
            return Err("another plugin package operation is pending".into());
        }
        self.submit(Job::Package(job))?;
        self.pending_install = None;
        self.package_busy = true;
        Ok(())
    }

    pub fn poll(
        &mut self,
        approvals: &BTreeMap<String, PluginConfig>,
        settings: impl Fn(&Package, &PluginConfig) -> BTreeMap<String, Value>,
    ) -> Updates {
        let mut updates = Updates::default();
        while let Some(reply) = self.queue.as_ref().map(|queue| queue.replies.try_recv()) {
            match reply {
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.queue = None;
                    self.problems.push(UNAVAILABLE.into());
                    self.starts.clear();
                    for id in std::mem::take(&mut self.flights).into_keys() {
                        self.host.stop(&id);
                        self.fail(&id, UNAVAILABLE.into());
                    }
                    self.discovering = false;
                    self.removing = None;
                    self.pending_install = None;
                    if std::mem::take(&mut self.package_busy) {
                        updates.package = Some(Err(UNAVAILABLE.into()));
                    }
                    break;
                }
                Ok(Reply::Stopped { id, ticket }) => {
                    // A late stop of an older generation must not forget a newer queued start.
                    if self
                        .flights
                        .get(&id)
                        .is_some_and(|flight| flight.ticket == ticket)
                    {
                        self.flights.remove(&id);
                        self.starts.remove(&id);
                    }
                }
                Ok(Reply::Discovered(packages, problems, pending)) => {
                    self.outstanding -= 1;
                    self.discovering = false;
                    self.packages = packages;
                    self.problems = problems;
                    self.pending_reviews = pending;
                    self.enforce_approvals(approvals);
                    updates.discovered = true;
                }
                Ok(Reply::Package(result)) => {
                    self.outstanding -= 1;
                    self.package_busy = false;
                    self.removing = None;
                    updates.package = Some(result.and_then(|change| match change {
                        PackageChange::Review(prepared) => {
                            self.present_install(prepared).map(PackageChange::Review)
                        }
                        PackageChange::Installed(id) => Ok(PackageChange::Installed(id)),
                        PackageChange::Uninstalled { id, recovery } => {
                            self.packages.retain(|package| package.manifest.id != id);
                            self.clear_failure(&id);
                            Ok(PackageChange::Uninstalled { id, recovery })
                        }
                    }));
                }
                Ok(Reply::Started { id, ticket, result }) => {
                    self.outstanding -= 1;
                    let Some(flight) = self
                        .flights
                        .get_mut(&id)
                        .filter(|flight| flight.ticket == ticket)
                    else {
                        continue;
                    };
                    let start = flight.start.take();
                    match (start, result) {
                        (Some(_), Ok(prepared)) => {
                            let Prepared {
                                package,
                                grants,
                                service,
                            } = *prepared;
                            let Some(approval) = approvals.get(&id).filter(|approval| {
                                self.package(&id)
                                    .is_some_and(|installed| installed.digest == package.digest)
                                    && package
                                        .active_grants(approval)
                                        .is_ok_and(|current| current == grants)
                            }) else {
                                self.fail(&id, REAPPROVAL.into());
                                continue;
                            };
                            let settings = settings(&package, approval);
                            self.host
                                .attach(package.manifest, package.digest, grants, service);
                            self.host
                                .set_workspace_options(&id, &approval.workspace_options);
                            match self.host.send_to(
                                &id,
                                &Event::Start {
                                    api: API_VERSION,
                                    host_version: env!("CARGO_PKG_VERSION").into(),
                                    settings,
                                    elements: desktop_catalog::elements(),
                                    commands: desktop_catalog::commands(),
                                },
                            ) {
                                Ok(()) => updates.started.push(id),
                                Err(error) => {
                                    self.stop(&id, false);
                                    self.fail(&id, error);
                                }
                            }
                        }
                        (start, Err(error)) => {
                            self.flights.remove(&id);
                            self.starts.remove(&id);
                            if start.is_some() {
                                self.fail(&id, error);
                            }
                        }
                        (None, Ok(_)) => {} // dropping the transport schedules its reap
                    }
                }
            }
        }
        updates
    }

    /// Records the first answer of every extension whose start was queued, which is what the Extensions page shows
    /// as its start time. Called after the host has drained its operations, so `responded` is current; the answer is
    /// seen on the frame that follows it, which bounds the reading to one frame.
    pub fn observe_answers(&mut self) {
        if self.starts.is_empty() {
            return;
        }
        let answered: Vec<String> = self
            .host
            .workers()
            .filter(|(_, _, responded)| *responded)
            .map(|(id, _, _)| (*id).to_owned())
            .collect();
        let now = Instant::now();
        for id in answered {
            self.record_answer(&id, now);
        }
    }

    fn record_answer(&mut self, id: &str, answered: Instant) {
        if let Some(queued) = self.starts.remove(id) {
            let millis = answered
                .saturating_duration_since(queued)
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX);
            self.starts_ms.insert(id.to_owned(), millis);
        }
    }

    /// The extension that took longest from its queued start to its first answer, and that time in milliseconds.
    pub fn slowest_start(&self) -> Option<(&str, u64)> {
        self.starts_ms
            .iter()
            .max_by_key(|(_, millis)| **millis)
            .map(|(id, millis)| (id.as_str(), *millis))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::plugin_host::{Launch, load};
    use std::time::{Duration, Instant};

    fn install_fixture(runtime: &mut Runtime) -> BTreeMap<String, PluginConfig> {
        let manifest = Manifest::parse(
            "api_version = 2\nid = 'probe'\nname = 'Probe'\nversion = '1.0.0'\n\
             capabilities = ['notifications']\n[service]\ncommand = ['cat']",
        )
        .unwrap();
        runtime.set_fixture_packages(vec![Package {
            manifest,
            directory: None,
            digest: "reviewed".into(),
            launch: Launch::Fixture("cat".into()),
        }]);
        BTreeMap::from([(
            "probe".into(),
            PluginConfig {
                enabled: true,
                digest: "reviewed".into(),
                granted_capabilities: Some([Capability::Notifications].into()),
                ..Default::default()
            },
        )])
    }

    fn worker() -> (Lifecycle, Runtime) {
        Lifecycle::start(Path::new("settings.toml"), Arc::new(|| {})).unwrap()
    }

    fn settle(
        runtime: &mut Runtime,
        approvals: &BTreeMap<String, PluginConfig>,
        state: PluginState,
    ) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            runtime.poll(approvals, |_, _| BTreeMap::new());
            if runtime.state("probe") == state {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "lifecycle did not reach {state:?}"
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn a_start_is_timed_from_its_queueing_to_the_first_answer_and_nothing_is_shown_before_it() {
        let (_worker, mut runtime) = worker();
        let approvals = install_fixture(&mut runtime);
        runtime.start("probe", &approvals["probe"], false).unwrap();
        settle(
            &mut runtime,
            &approvals,
            PluginState::Running { responded: false },
        );
        // A worker that has not answered has no load time, even though it is running.
        runtime.observe_answers();
        assert_eq!(
            runtime.views(&approvals).next().unwrap().started_in_ms,
            None
        );
        assert_eq!(runtime.slowest_start(), None);
        // The reading is the queued instant to the answer, and the last one is kept per extension.
        runtime
            .starts
            .insert("probe".into(), Instant::now() - Duration::from_millis(180));
        runtime.record_answer("probe", Instant::now());
        let measured = runtime.views(&approvals).next().unwrap().started_in_ms;
        let measured = measured.expect("the answer was recorded");
        assert!((180..1_000).contains(&measured), "{measured}");
        assert_eq!(
            runtime.slowest_start().map(|(id, _)| id),
            Some("probe"),
            "the slowest extension is named"
        );
        // A later start overwrites the reading only once that start is answered too.
        runtime.start("probe", &approvals["probe"], true).unwrap();
        assert_eq!(
            runtime.views(&approvals).next().unwrap().started_in_ms,
            Some(measured)
        );
        runtime.observe_answers();
        assert_eq!(
            runtime.views(&approvals).next().unwrap().started_in_ms,
            Some(measured)
        );
    }

    #[test]
    fn cancelling_a_queued_start_cannot_publish_a_worker() {
        let (_worker, mut runtime) = worker();
        let mut approvals = install_fixture(&mut runtime);
        runtime.start("probe", &approvals["probe"], false).unwrap();
        assert_eq!(
            runtime.views(&approvals).next().unwrap().state,
            PluginState::Starting
        );
        assert_eq!(runtime.host.generation("probe"), None);
        approvals.get_mut("probe").unwrap().enabled = false;
        runtime.stop("probe", false);
        runtime.stop("probe", false);
        assert_eq!(runtime.state("probe"), PluginState::Stopping);
        settle(&mut runtime, &approvals, PluginState::Stopped);
        assert_eq!(runtime.host.generation("probe"), None);
    }

    #[test]
    fn enable_and_inflight_restart_are_idempotent_and_late_stop_leaves_new_generation_alive() {
        let (_worker, mut runtime) = worker();
        let approvals = install_fixture(&mut runtime);
        let running = PluginState::Running { responded: false };
        let saved = &approvals["probe"];
        runtime.start("probe", saved, false).unwrap();
        settle(&mut runtime, &approvals, running);
        let first = runtime.host.generation("probe").unwrap();
        runtime.start("probe", saved, false).unwrap();
        assert_eq!(runtime.host.generation("probe"), Some(first));
        runtime.start("probe", saved, true).unwrap();
        runtime.start("probe", saved, true).unwrap();
        assert_eq!(runtime.state("probe"), PluginState::Starting);
        assert_eq!(runtime.host.generation("probe"), None);
        settle(&mut runtime, &approvals, running);
        assert_eq!(runtime.host.generation("probe"), Some(first + 1));
        runtime.stop("probe", true);
        assert_eq!(runtime.state("probe"), PluginState::Stopping);
        assert_eq!(runtime.host.generation("probe"), None);
        settle(&mut runtime, &approvals, PluginState::Stopped);
    }

    #[test]
    fn a_prepared_service_never_attaches_with_an_old_grant_set() {
        let (_worker, mut runtime) = worker();
        let mut approvals = install_fixture(&mut runtime);
        runtime.start("probe", &approvals["probe"], false).unwrap();
        approvals.get_mut("probe").unwrap().granted_capabilities = Some(BTreeSet::new());
        settle(&mut runtime, &approvals, PluginState::Stopped);
        assert_eq!(runtime.host.generation("probe"), None);
        assert_eq!(
            runtime.views(&approvals).next().unwrap().failure,
            Some(REAPPROVAL)
        );
    }

    #[test]
    fn a_local_package_review_is_bound_to_one_ticket_and_digest() {
        let (_worker, mut runtime) = worker();
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("probe");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(
            source.join("heresia-plugin.toml"),
            "api_version = 2\nid = 'probe'\nname = 'Probe'\nversion = '1.0.0'\n\
             [service]\nkind = 'wasm'\nabi = 1\nfile = 'module.wasm'",
        )
        .unwrap();
        std::fs::write(source.join("module.wasm"), b"\0asm\x01\0\0\0").unwrap();
        std::fs::write(source.join("LICENSE"), "Test licence").unwrap();
        std::fs::write(source.join("NOTICE"), "Test notice").unwrap();
        let preview = |runtime: &mut Runtime| {
            runtime.install(source.clone(), None).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(reply) = runtime
                    .poll(&BTreeMap::new(), |_, _| BTreeMap::new())
                    .package
                {
                    let PackageChange::Review(prompt) = reply.unwrap() else {
                        panic!("a preview must not install a package");
                    };
                    return prompt;
                }
                assert!(Instant::now() < deadline, "the preview did not finish");
                std::thread::sleep(Duration::from_millis(1));
            }
        };

        let first = preview(&mut runtime);
        assert!(!first.verified_store);
        runtime.cancel_install(first.ticket);
        let expired = "plugin install review is no longer current";
        assert_eq!(
            runtime.accept_install(first.ticket, &first.document.digest),
            Err(expired.into())
        );

        let second = preview(&mut runtime);
        assert_eq!(first.document.digest, second.document.digest);
        runtime.cancel_install(first.ticket);
        assert_eq!(
            runtime.accept_install(first.ticket, &first.document.digest),
            Err(expired.into())
        );
        assert_eq!(
            runtime.accept_install(second.ticket, "different digest"),
            Err(expired.into())
        );
        // Inspect admission without allowing the worker to write to the real plugin root.
        runtime.queue = None;
        assert_eq!(
            runtime.accept_install(second.ticket, &second.document.digest),
            Err(UNAVAILABLE.into())
        );
        assert_eq!(
            runtime.accept_install(second.ticket, &second.document.digest),
            Err(expired.into())
        );
    }

    #[test]
    fn staging_rejects_changed_bytes_and_exposes_the_failure_in_the_catalog() {
        let (_worker, mut runtime) = worker();
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(
            folder.path().join("heresia-plugin.toml"),
            "api_version = 2\nid = 'probe'\nname = 'Probe'\nversion = '1.0.0'\n\
             [service]\nkind = 'wasm'\nabi = 1\nfile = 'module.wasm'",
        )
        .unwrap();
        let module = folder.path().join("module.wasm");
        std::fs::write(&module, b"\0asm\x01\0\0\0").unwrap();
        let package = load(folder.path()).unwrap();
        let approval = PluginConfig {
            enabled: true,
            digest: package.digest.clone(),
            granted_capabilities: Some(BTreeSet::new()),
            ..Default::default()
        };
        runtime.set_fixture_packages(vec![package]);
        std::fs::write(module, b"changed").unwrap();
        runtime.start("probe", &approval, false).unwrap();
        let approvals = BTreeMap::from([("probe".into(), approval)]);
        settle(&mut runtime, &approvals, PluginState::Stopped);
        let view = runtime.views(&approvals).next().unwrap();
        assert_eq!(
            view.failure,
            Some("package changed; rescan and re-approve before starting")
        );
        assert_eq!(runtime.host.generation("probe"), None);
    }
}
