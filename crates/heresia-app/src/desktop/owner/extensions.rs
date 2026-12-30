use super::super::extensions::{
    Catalog, Confirmation, Intent, Notice, Observation, PackageView, Update,
};
use crate::{
    config::{Config, PluginConfig},
    plugin_host::{
        self, Inventory, Lifecycle, PackageChange, PendingConfirm, Runtime, SettingSource,
        Settings, Trigger,
    },
    store::worker,
    store_branch::version_key,
};
use heresia_api::api::{Event, Placement, SearchEffect};
use heresia_core::Snapshot;
use heresia_plugins::{
    host::{HostedSurface, Presentation},
    service::Wake,
};
use languages::title;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
mod cli;

pub(super) struct Extensions {
    path: PathBuf,
    runtime: Runtime,
    _lifecycle: Lifecycle,
    #[cfg(target_os = "linux")]
    cli: cli::Control,
    approvals: BTreeMap<String, PluginConfig>,
    dirty_settings: BTreeSet<String>,
    save_at: Option<Instant>,
    settings: Settings,
    inventory: Inventory,
    observed: Observation,
    panels: BTreeMap<(String, u64, String), Vec<heresia_api::api::PanelPlacement>>,
    attached: BTreeMap<(String, u64, String), Option<heresia_api::layout::Attached>>,
    initial: bool,
    catalog: Catalog,
    presentation: Presentation,
    confirmation: Option<PendingConfirm>,
    shown_confirmation: Option<Confirmation>,
    search: Option<SearchEffect>,
    store: Result<worker::Client, crate::store::trust::Refusal>,
    download: Option<Option<String>>,
}

impl Extensions {
    pub(super) fn start(
        path: &Path,
        config: &Config,
        history: Arc<crate::history::Store>,
        wake: Wake,
    ) -> io::Result<Self> {
        #[cfg(target_os = "linux")]
        let control = cli::Control::start(path, Arc::clone(&wake)).map_err(io::Error::other)?;
        let (lifecycle, mut runtime) = Lifecycle::start(path, Arc::clone(&wake))?;
        runtime.host.set_history_reader(move |query| {
            Some(history.measurements(query.from_ms, query.to_ms, &query.metrics, query.points))
        });
        runtime.discover().map_err(io::Error::other)?;
        #[cfg(all(feature = "store-demo", target_os = "linux"))]
        let store = if crate::store::demo::requested() {
            worker::start_demo(path, wake)
        } else {
            worker::extension_setup().and_then(|()| worker::start(path, wake))
        };
        #[cfg(not(all(feature = "store-demo", target_os = "linux")))]
        let store = worker::extension_setup().and_then(|()| worker::start(path, wake));
        Ok(Self {
            path: path.to_owned(),
            runtime,
            _lifecycle: lifecycle,
            #[cfg(target_os = "linux")]
            cli: control,
            approvals: config.plugins.clone(),
            dirty_settings: BTreeSet::new(),
            save_at: None,
            settings: Settings::default(),
            inventory: Inventory::default(),
            observed: Observation::default(),
            panels: BTreeMap::new(),
            attached: BTreeMap::new(),
            initial: true,
            catalog: Catalog::default(),
            presentation: Presentation::default(),
            confirmation: None,
            shown_confirmation: None,
            search: None,
            store,
            download: None,
        })
    }

    pub(super) fn deadline(&self) -> Option<Duration> {
        [
            self.runtime.host.demand_due(),
            self.save_at
                .map(|at| at.saturating_duration_since(Instant::now())),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn save_record(&mut self, id: &str, next: PluginConfig) -> Result<(), String> {
        Config::edit_plugins(&self.path, |saved| {
            saved.insert(id.into(), next.clone());
            Ok(())
        })?;
        self.dirty_settings.remove(id);
        self.approvals.insert(id.into(), next);
        Ok(())
    }

    fn save_settings(&mut self) -> Result<(), String> {
        self.save_at = None;
        if self.dirty_settings.is_empty() {
            return Ok(());
        }
        Config::edit_plugins(&self.path, |saved| {
            for id in &self.dirty_settings {
                if let Some(record) = self.approvals.get(id) {
                    saved.insert(id.clone(), record.clone());
                }
            }
            Ok(())
        })?;
        self.dirty_settings.clear();
        Ok(())
    }

    fn start_plugin(&mut self, id: &str, restart: bool) -> Result<(), String> {
        self.settings
            .start(&mut self.runtime, id, self.approvals.get(id), restart)
    }

    fn retire(&mut self, id: &str, permissions: bool) {
        self.settings.cancel_start(id);
        self.runtime.stop(id, permissions);
        self.cancel_action_for(id);
    }

    fn cancel_action_for(&mut self, id: &str) {
        if self
            .confirmation
            .as_ref()
            .is_some_and(|pending| pending.trigger.plugin == id)
        {
            self.confirmation = None;
            self.search = None;
        }
    }

    fn start_enabled(&mut self, id: &str) {
        if let Err(error) = self.start_plugin(id, false) {
            self.runtime.fail(id, error);
        }
    }

    pub(super) fn intent(&mut self, input: Intent, snapshot: &Snapshot, out: &mut Vec<Update>) {
        let package = matches!(
            &input,
            Intent::Stage(_) | Intent::AcceptInstall { .. } | Intent::Uninstall { .. }
        );
        let store = matches!(&input, Intent::StoreDownload { .. });
        if let Err(error) = self.apply(input, snapshot, out) {
            out.push(if package {
                Update::Package(Err(error))
            } else if store {
                Update::StoreDownloadError(error)
            } else {
                Update::Status(error)
            });
        }
    }

    fn apply(
        &mut self,
        input: Intent,
        snapshot: &Snapshot,
        out: &mut Vec<Update>,
    ) -> Result<(), String> {
        match input {
            Intent::Discover => self.runtime.discover()?,
            Intent::Start { id, restart } => self.start_plugin(&id, restart)?,
            Intent::Enable {
                id,
                revision,
                enabled,
            } => {
                let package = self
                    .runtime
                    .package(&id)
                    .filter(|package| package.digest == revision)
                    .ok_or("plugin changed; review the current package")?;
                let mut next = self.approvals.get(&id).cloned().unwrap_or_default();
                if enabled && !package.reviewed(&next) {
                    return Err("review this package before enabling it".into());
                }
                next.enabled = enabled;
                self.save_record(&id, next)?;
                if enabled {
                    self.start_enabled(&id);
                } else {
                    self.retire(&id, false);
                    self.runtime.clear_failure(&id);
                }
            }
            Intent::Review {
                id,
                revision,
                grants,
            } => {
                let mut next = self.approvals.get(&id).cloned().unwrap_or_default();
                self.runtime
                    .package(&id)
                    .ok_or("plugin not installed")?
                    .review(&revision, grants, &mut next)?;
                if self.approvals.get(&id) != Some(&next) {
                    let enabled = next.enabled;
                    self.save_record(&id, next)?;
                    self.retire(&id, true);
                    if enabled {
                        self.start_enabled(&id);
                    }
                }
            }
            Intent::Setting {
                id,
                revision,
                key,
                value,
            } => {
                if self
                    .runtime
                    .package(&id)
                    .is_none_or(|package| package.digest != revision)
                {
                    return Err("plugin changed; edit the current package".into());
                }
                self.settings.change(
                    &mut self.runtime,
                    &mut self.approvals,
                    &id,
                    key,
                    value,
                    SettingSource::Native,
                )?;
            }
            Intent::Stage(path) => self.runtime.install(path.into(), None)?,
            Intent::AcceptInstall { ticket, digest } => {
                self.runtime.accept_install(ticket, &digest)?
            }
            Intent::CancelInstall(ticket) => self.runtime.cancel_install(ticket),
            Intent::Uninstall { id, revision } => {
                self.runtime.uninstall(&id, Some(&revision))?;
                self.settings.cancel_start(&id);
                self.cancel_action_for(&id);
            }
            Intent::StoreLoad | Intent::StoreRefresh => {
                let request = if matches!(input, Intent::StoreLoad) {
                    worker::Request::LoadStore
                } else {
                    worker::Request::RefreshStore
                };
                if let Err(error) = self
                    .store
                    .as_ref()
                    .map_err(|error| *error)
                    .and_then(|client| client.submit(request))
                {
                    out.push(Update::Store(Err(error.to_string())));
                }
            }
            Intent::StoreDownload { plugin, approval } => {
                if self.download.is_some() {
                    return Err(title!("Another store operation is pending").into());
                }
                let replacing = self
                    .runtime
                    .package(&plugin)
                    .map(|package| {
                        if package.directory.is_none() {
                            Err(title!("This extension is not managed by the store"))
                        } else {
                            Ok(package.digest.clone())
                        }
                    })
                    .transpose()?;
                self.store
                    .as_ref()
                    .map_err(|error| error.to_string())?
                    .download(plugin, approval)
                    .map_err(|error| error.to_string())?;
                self.download = Some(replacing);
            }
            Intent::Action {
                generation,
                trigger,
            } => {
                if self.runtime.host.generation(&trigger.plugin) != Some(generation) {
                    return Err("plugin restarted; select the action again".into());
                }
                self.request_action(snapshot, trigger)?;
            }
            Intent::Search(alias) => {
                if let Some((plugin, command)) = self.runtime.host.search_command(&alias)? {
                    let trigger = Trigger {
                        plugin: plugin.into(),
                        action: command.action.clone(),
                        target: serde_json::Value::Null,
                    };
                    let search = command.effect;
                    if self.request_action(snapshot, trigger)?.is_some() {
                        self.search = search;
                    } else if let Some(effect) = search {
                        out.push(Update::SearchEffect(effect));
                    }
                }
            }
            Intent::Answer { ticket, accept } => self.answer(snapshot, ticket, accept, out)?,
            Intent::Device {
                plugin,
                generation,
                item,
            } => {
                if self.runtime.host.generation(&plugin) == Some(generation) {
                    self.runtime
                        .host
                        .send_to(&plugin, &Event::DeviceSelected { item })?;
                }
            }
            Intent::PageInput { mount, input } => self.runtime.host.page_input(&mount, input),
            Intent::Present(observed) => self.observed = *observed,
            Intent::ActivationAnswered { ticket, raised } => {
                #[cfg(target_os = "linux")]
                self.cli.activated(ticket, raised);
                #[cfg(not(target_os = "linux"))]
                let _ = (ticket, raised);
            }
        }
        Ok(())
    }

    fn request_action(
        &mut self,
        snapshot: &Snapshot,
        trigger: Trigger,
    ) -> Result<Option<u64>, String> {
        plugin_host::request_action(
            &mut self.runtime.host,
            snapshot,
            &mut self.confirmation,
            trigger,
        )
    }

    fn answer(
        &mut self,
        snapshot: &Snapshot,
        ticket: u64,
        accept: bool,
        out: &mut Vec<Update>,
    ) -> Result<(), String> {
        let current = self
            .confirmation
            .as_ref()
            .is_some_and(|pending| pending.id == ticket);
        let result = plugin_host::answer_action(
            &mut self.runtime.host,
            snapshot,
            &mut self.confirmation,
            ticket,
            accept,
        );
        if current
            && let Some(effect) = self.search.take()
            && accept
            && result.is_ok()
        {
            out.push(Update::SearchEffect(effect));
        }
        result
    }

    pub(super) fn poll(&mut self, snapshot: &Snapshot, out: &mut Vec<Update>) {
        if self.save_at.is_some_and(|at| Instant::now() >= at)
            && let Err(error) = self.save_settings()
        {
            out.push(Update::Status(error));
            self.save_at = Some(Instant::now() + Duration::from_secs(5));
        }
        if let Some(error) = self
            .settings
            .poll(&mut self.runtime, &self.approvals, |_| false)
        {
            out.push(Update::Status(error.into()));
        }
        let updates = self.runtime.poll(&self.approvals, |package, saved| {
            self.settings.values(package, Some(saved))
        });
        if self.initial && updates.discovered {
            self.initial = false;
            let ids: Vec<_> = self
                .approvals
                .iter()
                .filter(|(_, record)| record.enabled)
                .map(|(id, _)| id.clone())
                .collect();
            for id in ids {
                if self.runtime.package(&id).is_some() {
                    self.start_enabled(&id);
                }
            }
        }
        if !updates.started.is_empty() {
            self.inventory.worker_started();
        }
        if let Some(result) = updates.package {
            if matches!(&result, Ok(PackageChange::Installed(_))) {
                let _ = self.runtime.discover();
            }
            #[cfg(target_os = "linux")]
            self.cli.package(&result);
            out.push(Update::Package(result));
        }
        if let Ok(client) = &self.store
            && let Some(reply) = client.take()
        {
            match reply {
                worker::Reply::Store(store) => {
                    out.push(Update::Store(store.map_err(|error| error.to_string())))
                }
                worker::Reply::Download(result) => {
                    let replacing = self.download.take().flatten();
                    let result = result
                        .map_err(|error| error.to_string())
                        .and_then(|download| {
                            if let Some(current) = self.runtime.package(&download.listing.plugin)
                                && version_key(&current.manifest.version)
                                    .zip(version_key(&download.listing.version))
                                    .is_none_or(|(old, new)| old >= new)
                            {
                                return Err(title!(
                                    "This extension is already installed at this version or newer"
                                )
                                .into());
                            }
                            self.runtime.review_store_download(download, replacing)
                        });
                    if let Err(error) = result {
                        out.push(Update::StoreDownloadError(error));
                    }
                }
                worker::Reply::Update(_) => {}
            }
        }
        self.runtime.enforce_approvals(&self.approvals);
        self.inventory
            .sync_applications(&mut self.runtime.host, snapshot);
        self.inventory
            .sync_processes(&mut self.runtime.host, snapshot);
        self.inventory.report_view(
            &mut self.runtime.host,
            snapshot,
            &self.observed.workspace,
            self.observed.settings_open,
            self.observed.selected,
        );
        let host = &mut self.runtime.host;
        let pages: Vec<_> = self
            .observed
            .pages
            .iter()
            .map(|(id, item)| (id.as_str(), item.as_str()))
            .collect();
        host.set_pages(&pages);
        // Equality is filtered before IPC; the host retains its existing guest delivery rate.
        host.set_demand(
            self.observed.visible.iter().cloned(),
            self.observed.demand_selected.clone(),
        );
        self.panels.retain(|(id, generation, item), _| {
            host.generation(id) == Some(*generation) && host.item(id, item).is_some()
        });
        for panel in &self.observed.panels {
            if host.generation(&panel.plugin) == Some(panel.generation)
                && host
                    .item(&panel.plugin, &panel.item)
                    .is_some_and(|item| item.placement == Placement::SidePanel)
            {
                let key = (panel.plugin.clone(), panel.generation, panel.item.clone());
                if self.panels.get(&key) != Some(&panel.placements) {
                    let _ = host.send_to(
                        &panel.plugin,
                        &Event::Panel {
                            item: panel.item.clone(),
                            placements: panel.placements.clone(),
                        },
                    );
                    self.panels.insert(key, panel.placements.clone());
                }
            }
        }
        self.attached.retain(|(id, generation, item), _| {
            host.generation(id) == Some(*generation) && host.item(id, item).is_some()
        });
        for window in &self.observed.attached {
            if host.generation(&window.plugin) == Some(window.generation)
                && host
                    .item(&window.plugin, &window.item)
                    .is_some_and(|item| item.placement == Placement::AttachedWindow)
            {
                let key = (
                    window.plugin.clone(),
                    window.generation,
                    window.item.clone(),
                );
                if self.attached.get(&key) != Some(&window.at) {
                    let _ = host.send_to(
                        &window.plugin,
                        &Event::AttachedWindow {
                            item: window.item.clone(),
                            at: window.at,
                        },
                    );
                    self.attached.insert(key, window.at);
                }
            }
        }
        for update in
            self.runtime
                .poll_window_updates(&mut self.settings, &mut self.approvals, snapshot)
        {
            out.push(Update::Window(update));
        }
        self.dirty_settings.extend(self.settings.take_changed());
        if !self.dirty_settings.is_empty() && self.save_at.is_none() {
            self.save_at = Some(Instant::now() + Duration::from_millis(500));
        }
        self.runtime.observe_answers();
        #[cfg(target_os = "linux")]
        self.poll_cli(snapshot, updates.discovered, out);
        if !self.runtime.host.notices.is_empty() {
            out.push(Update::Notices(
                self.runtime
                    .host
                    .notices
                    .drain(..)
                    .map(|notice| Notice {
                        source: notice.source,
                        generation: notice.generation,
                        plugin: notice.plugin,
                        severity: notice.severity,
                        lifetime: notice.lifetime,
                        reach: notice.reach,
                        message: notice.message,
                    })
                    .collect(),
            ));
        }
        self.project(out);
    }

    fn project(&mut self, out: &mut Vec<Update>) {
        let catalog = Catalog {
            packages: self
                .runtime
                .views(&self.approvals)
                .filter_map(|view| {
                    let id = &view.manifest.id;
                    let package = self.runtime.package(id)?;
                    let approval = self.approvals.get(id);
                    Some(PackageView {
                        manifest: view.manifest.clone(),
                        digest: view.revision.into(),
                        uninstallable: view.uninstallable,
                        reviewed: view.reviewed,
                        enabled: view.enabled,
                        grants: approval
                            .map(|approval| package.reviewed_grants(approval))
                            .unwrap_or_default(),
                        state: view.state,
                        loading: self.settings.loading(id),
                        started_in_ms: view.started_in_ms,
                        failure: view.failure.map(str::to_owned),
                        values: self.settings.values(package, approval),
                    })
                })
                .collect(),
            pending_reviews: self.runtime.pending_reviews.clone(),
            problems: self.runtime.problems().to_vec(),
            discovering: self.runtime.discovering(),
            ready: !self.initial,
        };
        if catalog != self.catalog {
            out.push(Update::Catalog(catalog.clone()));
            self.catalog = catalog;
        }
        if let Some(presentation) = self.runtime.host.take_presentation() {
            self.project_contributions(presentation, out);
        }
        let confirmation = self.confirmation.as_ref().map(|pending| Confirmation {
            id: pending.id,
            trigger: pending.trigger.clone(),
            label: pending.label.clone(),
            text: pending.text.clone(),
            destructive: pending.destructive,
        });
        if confirmation != self.shown_confirmation {
            out.push(Update::Confirmation(confirmation.clone()));
            self.shown_confirmation = confirmation;
        }
    }
    pub(super) fn surfaces(&self) -> Vec<HostedSurface> {
        self.runtime.host.surfaces()
    }
    fn project_contributions(&mut self, next: Presentation, out: &mut Vec<Update>) {
        let previous = &self.presentation;
        for id in previous
            .workers
            .keys()
            .filter(|id| !next.workers.contains_key(*id))
        {
            out.push(Update::Worker {
                id: id.clone(),
                view: None,
            });
        }
        for (id, worker) in &next.workers {
            let before = previous
                .workers
                .get(id)
                .filter(|before| before.generation == worker.generation);
            if before.is_none_or(|before| {
                before.responded != worker.responded
                    || before.application_tags != worker.application_tags
                    || before.workspace_options != worker.workspace_options
                    || before.deeds != worker.deeds
            }) {
                let mut view = worker.clone();
                view.items.clear();
                view.cells.clear();
                out.push(Update::Worker {
                    id: id.clone(),
                    view: Some(Box::new(view)),
                });
            }
            for (key, item) in &worker.items {
                if before
                    .and_then(|before| before.items.get(key))
                    .is_none_or(|old| !Arc::ptr_eq(old, item) && old != item)
                {
                    out.push(Update::Item {
                        id: id.clone(),
                        generation: worker.generation,
                        key: key.clone(),
                        item: Some(Arc::clone(item)),
                    });
                }
            }
            if let Some(before) = before {
                for key in before
                    .items
                    .keys()
                    .filter(|key| !worker.items.contains_key(*key))
                {
                    out.push(Update::Item {
                        id: id.clone(),
                        generation: worker.generation,
                        key: key.clone(),
                        item: None,
                    });
                }
            }
            for (column, rows) in &worker.cells {
                if before.and_then(|before| before.cells.get(column)) != Some(rows) {
                    out.push(Update::Cells {
                        id: id.clone(),
                        generation: worker.generation,
                        column: column.clone(),
                        rows: Some(Arc::clone(rows)),
                    });
                }
            }
            if let Some(before) = before {
                for column in before
                    .cells
                    .keys()
                    .filter(|column| !worker.cells.contains_key(*column))
                {
                    out.push(Update::Cells {
                        id: id.clone(),
                        generation: worker.generation,
                        column: column.clone(),
                        rows: None,
                    });
                }
            }
        }
        if next.overrides != previous.overrides {
            out.push(Update::Overrides(next.overrides.clone()));
        }
        self.presentation = next;
    }
}

impl Drop for Extensions {
    fn drop(&mut self) {
        let _ = self.save_settings();
    }
}
