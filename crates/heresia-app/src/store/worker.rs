//! A single background worker for network and verification. It never shares the window's queue
//! for process actions, launches, or settings saves, and never applies a plugin package itself.
use crate::{
    app_update::{self, Build, Installer, UpdateService},
    store::trust::{self, Key, Refusal},
    store_branch::{self, Download, Index, Listing, Verified},
    store_runtime::{HelperFetcher, StoreFetcher},
    update_install::ProgramFolder,
};
use languages::title;
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

const UNAVAILABLE: Refusal = Refusal(title!("The store worker is unavailable"));
const REFRESH_GAP: Duration = Duration::from_secs(60);
const CHECK_GAP: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    LoadStore,
    RefreshStore,
    CheckUpdates,
    InstallUpdate,
}

pub enum Reply {
    Store(Result<Verified, Refusal>),
    Download(Result<Download, Refusal>),
    Update(app_update::UpdateState),
}

pub struct Client {
    sender: mpsc::SyncSender<Command>,
    replies: mpsc::Receiver<Reply>,
}

impl Client {
    pub fn submit(&self, request: Request) -> Result<(), Refusal> {
        self.send(Command::Run(request))
    }

    pub fn download(&self, plugin: String, approval: String) -> Result<(), Refusal> {
        self.send(Command::Download { plugin, approval })
    }

    fn send(&self, command: Command) -> Result<(), Refusal> {
        self.sender.try_send(command).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => Refusal(title!("Another store operation is pending")),
            mpsc::TrySendError::Disconnected(_) => UNAVAILABLE,
        })
    }

    pub fn take(&self) -> Option<Reply> {
        self.replies.try_recv().ok()
    }
}

enum Command {
    Run(Request),
    Download { plugin: String, approval: String },
}

pub fn extension_setup() -> Result<(), Refusal> {
    Key::store(trust::STORE_PUBLIC_KEY).map(|_| ())
}

pub fn initial_update() -> app_update::UpdateState {
    UpdateService::new(
        trust::update_key(),
        trust::channel(),
        Build::running(),
        ProgramFolder::running().target(),
        std::path::Path::new(""),
    )
    .state()
    .clone()
}

pub fn start(
    profile: &std::path::Path,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Result<Client, Refusal> {
    start_with(Runtime::production(profile)?, wake)
}

#[cfg(all(feature = "store-demo", target_os = "linux"))]
pub(crate) fn start_demo(
    profile: &std::path::Path,
    wake: Arc<dyn Fn() + Send + Sync>,
) -> Result<Client, Refusal> {
    const DISABLED: Refusal = Refusal(title!("Application updates are disabled in the store demo"));
    if !super::demo::requested() || super::demo::check_profile(Some(profile)).is_err() {
        return Err(UNAVAILABLE);
    }
    let state = super::state_dir(profile);
    let (key, fetcher) = super::demo::catalog()?;
    start_with(
        Runtime::new(state.clone(), state, Ok(key), Ok(fetcher), Err(DISABLED)),
        wake,
    )
}

fn start_with(mut runtime: Runtime, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Client, Refusal> {
    let (sender, commands) = mpsc::sync_channel(1);
    let (done, replies) = mpsc::sync_channel(1);
    thread::Builder::new()
        .name("heresia-store".into())
        .spawn(move || {
            while let Ok(command) = commands.recv() {
                let reply = match command {
                    Command::Run(Request::LoadStore) => Reply::Store(runtime.load()),
                    Command::Run(Request::RefreshStore) => Reply::Store(runtime.refresh()),
                    Command::Run(Request::CheckUpdates) => Reply::Update(runtime.check()),
                    Command::Run(Request::InstallUpdate) => Reply::Update(runtime.install()),
                    Command::Download { plugin, approval } => {
                        Reply::Download(runtime.download(&plugin, &approval))
                    }
                };
                if done.send(reply).is_err() {
                    break;
                }
                wake();
            }
        })
        .map_err(|_| UNAVAILABLE)?;
    Ok(Client { sender, replies })
}

pub(super) struct Runtime {
    extended: Result<Key, Refusal>,
    fetched: Result<Box<dyn StoreFetcher>, Refusal>,
    update: UpdateService,
    installer: Box<dyn Installer>,
    state: PathBuf,
    update_state: PathBuf,
    cached: Option<Index>,
    listings: Vec<Listing>,
    refreshed: Option<Instant>,
    checked: Option<Instant>,
    inspected: bool,
}

impl Runtime {
    pub(super) fn production(profile: &std::path::Path) -> Result<Self, Refusal> {
        let state = super::state_dir(profile);
        let update_state = super::update_state_dir().ok_or(UNAVAILABLE)?;
        let fetched =
            HelperFetcher::beside(update_state.clone()).map(|helper| Box::new(helper) as _);
        Ok(Self::new(
            state,
            update_state,
            Key::store(trust::STORE_PUBLIC_KEY),
            fetched,
            trust::update_key(),
        ))
    }

    fn new(
        state: PathBuf,
        update_state: PathBuf,
        extended: Result<Key, Refusal>,
        fetched: Result<Box<dyn StoreFetcher>, Refusal>,
        update_key: Result<Key, Refusal>,
    ) -> Self {
        let installer = ProgramFolder::running();
        Self {
            extended,
            fetched,
            update: UpdateService::new(
                update_key,
                trust::channel(),
                Build::running(),
                installer.target(),
                &update_state,
            ),
            installer: Box::new(installer),
            state,
            update_state,
            cached: None,
            listings: Vec::new(),
            refreshed: None,
            checked: None,
            inspected: false,
        }
    }

    pub(super) fn load(&mut self) -> Result<Verified, Refusal> {
        let key = self.extended?;
        let _lock = super::try_lock(&self.state)?;
        let Some(index) = store_branch::load_cache(&self.state) else {
            return Ok(Verified {
                listings: Vec::new(),
                problems: Vec::new(),
            });
        };
        let verified = store_branch::verify(&key, &index, &self.state)?;
        self.listings.clone_from(&verified.listings);
        self.cached = Some(index);
        Ok(verified)
    }

    pub(super) fn refresh(&mut self) -> Result<Verified, Refusal> {
        let key = self.extended?;
        let _lock = super::try_lock(&self.state)?;
        let fetcher = self.fetched.as_deref().map_err(|error| *error)?;
        if self
            .refreshed
            .is_some_and(|time| time.elapsed() < REFRESH_GAP)
        {
            return Err(Refusal(title!(
                "Wait a minute before refreshing the store again"
            )));
        }
        self.refreshed = Some(Instant::now());
        self.cached = store_branch::load_cache(&self.state);
        let bounded = Discovery {
            fetcher,
            start: Instant::now(),
        };
        let (index, mut problems) = store_branch::discover(&bounded, self.cached.as_ref())?;
        let mut verified = store_branch::verify(&key, &index, &self.state)?;
        store_branch::save_cache(&self.state, &index)?;
        self.cached = Some(index);
        self.listings.clone_from(&verified.listings);
        verified.problems.append(&mut problems);
        Ok(verified)
    }

    pub(super) fn download(&self, plugin: &str, approval: &str) -> Result<Download, Refusal> {
        self.extended?;
        let listing = self
            .listings
            .iter()
            .find(|listing| listing.plugin == plugin && listing.approval == approval)
            .ok_or(Refusal(title!(
                "This extension listing changed; choose it again"
            )))?;
        store_branch::download(
            self.fetched.as_deref().map_err(|error| *error)?,
            listing,
            &self.state,
        )
    }

    pub(super) fn check(&mut self) -> app_update::UpdateState {
        if !self.update.usable() {
            return self.update.state().clone();
        }
        let _lock = match super::try_lock(&self.update_state) {
            Ok(lock) => lock,
            Err(error) => {
                self.update.failed(error.0);
                return self.update.state().clone();
            }
        };
        if self.checked.is_some_and(|time| time.elapsed() < CHECK_GAP)
            || self.update.begin_check().is_err()
        {
            return self.update.state().clone();
        }
        self.checked = Some(Instant::now());
        if !self.inspected {
            self.inspected = true;
            if let Some((key, channel, target)) = self.update.inspector()
                && !app_update::inspect(&key, channel, &target, self.installer.as_ref()).is_empty()
            {
                self.update.damaged();
            }
        }
        let found = self
            .fetched
            .as_deref()
            .map_err(|error| *error)
            .and_then(|fetcher| app_update::discover(fetcher, self.update.state().channel));
        let _ = self.update.finish_check(found);
        self.update.state().clone()
    }

    pub(super) fn install(&mut self) -> app_update::UpdateState {
        if !self.update.available() {
            return self.update.state().clone();
        }
        let _lock = match super::try_lock(&self.update_state) {
            Ok(lock) => lock,
            Err(error) => {
                self.update.failed(error.0);
                return self.update.state().clone();
            }
        };
        if let Ok(fetch) = self.update.begin_download() {
            let bytes = self
                .fetched
                .as_deref()
                .map_err(|error| *error)
                .and_then(|fetcher| fetcher.fetch(&fetch.name, fetch.limit));
            if let Ok(verified) = self.update.finish_download(bytes) {
                match self.installer.install(verified) {
                    Ok(()) => self.update.installed(),
                    Err(error) => self.update.failed(error),
                }
            }
        }
        self.update.state().clone()
    }
}

struct Discovery<'a> {
    fetcher: &'a dyn StoreFetcher,
    start: Instant,
}

impl StoreFetcher for Discovery<'_> {
    fn fetch(&self, name: &str, limit: usize) -> Result<Vec<u8>, Refusal> {
        if self.start.elapsed() > Duration::from_secs(180) {
            return Err(Refusal(title!("Store discovery timed out")));
        }
        self.fetcher.fetch(name, limit)
    }
}
