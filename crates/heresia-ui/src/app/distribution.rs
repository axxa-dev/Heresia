use super::{UiEffects, Workbench};
use crate::locale::t;
use heresia_app::desktop::extensions::Intent;
use heresia_app::{
    app_update,
    store::worker::{self, Client, Reply, Request},
    store_branch::{Listing, Verified, version_key},
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const STORE_INTERVAL: Duration = Duration::from_secs(30 * 60);
const UPDATE_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Default)]
pub(crate) struct State {
    client: Option<Client>,
    store_demo: bool,
    next_store: Option<Instant>,
    next_update: Option<Instant>,
    loaded: bool,
    store_busy: bool,
    download_pending: bool,
    pub(crate) busy: bool,
    pub(crate) listings: Vec<Listing>,
    pub(crate) selected_entry: Option<String>,
    pending_entry: Option<String>,
    pub(crate) problems: Vec<String>,
    pub(crate) store_error: Option<String>,
    pub(crate) update: app_update::UpdateState,
    pub(crate) restart: Option<PathBuf>,
    launcher: Option<PathBuf>,
}

impl Workbench {
    /// A link can reveal a catalog row. Only a native button can request its download.
    pub(crate) fn show_store_entry(&mut self, id: String) {
        if self.demo {
            return;
        }
        // A link must not interrupt a confirmation or discard a package review. Keep only the last request.
        self.distribution.pending_entry = Some(id);
        self.present_store_entry();
    }

    pub(super) fn present_store_entry(&mut self) {
        if self.distribution.pending_entry.is_none()
            || self.plugin_permissions.management.is_some()
            || self.plugin_confirm_open()
            || self.pending_control.is_some()
            || self.busy
        {
            return;
        }
        self.set_search_query(&super::contextual_search::Scope::Settings, String::new());
        self.settings_open = true;
        self.settings_section = super::preferences::Section::Plugins;
        self.distribution.selected_entry = self.distribution.pending_entry.take();
    }

    /// Find the languages of this device, and fetch the one that is wanted where it is not here yet.
    pub(crate) fn start_languages(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        use heresia_app::languages::{Languages, device};
        let Some(home) = self.config_path.parent() else {
            return;
        };
        let languages = Arc::new(Languages::open(
            home,
            self.config.language,
            device(),
            move || wake(),
        ));
        if let Err(error) = languages.follow(home.join("languages").join("fetch")) {
            self.status = t!("Languages cannot be fetched: {error}", error = error);
        }
        self.languages = Some(languages);
    }

    pub(crate) fn start_distribution(
        &mut self,
        store_demo: bool,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) {
        let state = &mut self.distribution;
        state.store_demo = store_demo;
        if !store_demo {
            state.update = worker::initial_update();
        }
        let store = state.store_setup().is_ok();
        let updates = state.update.status == app_update::UpdateStatus::Idle;
        state.next_store = store.then(Instant::now);
        if updates {
            match worker::start(&self.config_path, wake) {
                Ok(client) => {
                    state.client = Some(client);
                    state.next_update = Some(Instant::now());
                    state.launcher =
                        heresia_app::update_install::ProgramFolder::running().launcher();
                }
                Err(error) => {
                    state.update.status = app_update::UpdateStatus::Failed;
                    state.update.error = Some(error.to_string());
                }
            }
        }
    }

    pub(crate) fn refresh_store(&mut self) {
        if self.distribution.store_busy || self.distribution.store_setup().is_err() {
            return;
        }
        self.distribution.next_store = Some(Instant::now() + STORE_INTERVAL);
        match self.send_extension(Intent::StoreRefresh) {
            Ok(()) => {
                self.distribution.store_busy = true;
                self.distribution.store_error = None;
            }
            Err(error) => self.distribution.store_error = Some(error),
        }
    }

    pub(crate) fn check_updates(&mut self) {
        use app_update::UpdateStatus;
        let state = &mut self.distribution;
        if matches!(
            state.update.status,
            UpdateStatus::NotConfigured | UpdateStatus::Unsupported | UpdateStatus::Installed
        ) {
            return;
        }
        if state.send(Request::CheckUpdates) {
            state.next_update = Some(Instant::now() + UPDATE_INTERVAL);
            state.update.status = UpdateStatus::Checking;
            state.update.error = None;
        }
    }

    pub(crate) fn install_update(&mut self) {
        use app_update::UpdateStatus;
        let state = &mut self.distribution;
        if state.update.status == UpdateStatus::Available && state.send(Request::InstallUpdate) {
            state.update.status = UpdateStatus::Downloading;
            state.update.error = None;
        }
    }

    pub(crate) fn restart_to_update(&mut self) {
        let state = &mut self.distribution;
        if state.update.status == app_update::UpdateStatus::Installed {
            state.restart.clone_from(&state.launcher);
        }
    }

    pub(crate) fn download_extension(&mut self, listing: &Listing) {
        if self.distribution.store_busy || self.plugin_permissions.management.is_some() || self.demo
        {
            return;
        }
        if self.plugin_package(&listing.plugin).is_some_and(|current| {
            !current.uninstallable
                || version_key(&current.manifest.version)
                    .zip(version_key(&listing.version))
                    .is_none_or(|(old, new)| old >= new)
        }) {
            return;
        }
        match self.send_extension(Intent::StoreDownload {
            plugin: listing.plugin.clone(),
            approval: listing.approval.clone(),
        }) {
            Ok(()) => {
                self.distribution.store_busy = true;
                self.distribution.download_pending = true;
                self.distribution.store_error = None;
            }
            Err(error) => self.distribution.store_error = Some(error),
        }
    }

    pub(crate) fn distribution_tick(&mut self, ui: &impl UiEffects) {
        use app_update::UpdateStatus;
        self.present_store_entry();
        let state = &mut self.distribution;
        if let Some(Reply::Update(update)) = state.client.as_ref().and_then(Client::take) {
            state.busy = false;
            state.update = update;
        }
        let active = self.busy
            || self.pending_control.is_some()
            || self.plugin_permissions.management.is_some();
        let now = Instant::now();
        if state.busy || state.store_busy || active {
            return;
        }
        if !state.loaded && state.next_store.is_some() {
            state.loaded = true;
            match self.send_extension(Intent::StoreLoad) {
                Ok(()) => self.distribution.store_busy = true,
                Err(error) => self.distribution.store_error = Some(error),
            }
            return;
        }
        if state.update.status == UpdateStatus::Installed {
            state.next_update = None;
            if self.config.restart_after_update && self.config.update_automatically {
                self.restart_to_update();
                ui.request_repaint();
                return;
            }
        }
        if self.config.update_automatically && state.update.status == UpdateStatus::Available {
            self.install_update();
            return;
        }
        if state.next_update.is_some_and(|at| at <= now) {
            self.check_updates();
        } else if state.next_store.is_some_and(|at| at <= now) {
            self.refresh_store();
        } else if let Some(next) = [state.next_store, state.next_update]
            .into_iter()
            .flatten()
            .min()
        {
            ui.request_repaint_after(next.saturating_duration_since(now));
        }
    }
}

impl State {
    pub(crate) fn store_setup(&self) -> Result<(), heresia_app::store::trust::Refusal> {
        if self.store_demo {
            Ok(())
        } else {
            worker::extension_setup()
        }
    }

    pub(crate) fn store_finished(&mut self) {
        if std::mem::take(&mut self.download_pending) {
            self.store_busy = false;
        }
    }

    pub(crate) fn store_loading(&self) -> bool {
        self.store_busy
    }

    pub(crate) fn store_listing(&mut self, reply: Result<Verified, String>) {
        self.store_busy = false;
        match reply {
            Ok(store) => {
                self.listings = store.listings;
                self.problems = store.problems;
                self.store_error = None;
            }
            Err(error) => self.store_error = Some(error),
        }
    }

    pub(crate) fn store_download_failed(&mut self, error: String) {
        self.store_finished();
        self.store_error = Some(error);
    }

    fn send(&mut self, request: Request) -> bool {
        if self.busy {
            return false;
        }
        self.busy = self
            .client
            .as_ref()
            .is_some_and(|client| client.submit(request).is_ok());
        self.busy
    }
}
