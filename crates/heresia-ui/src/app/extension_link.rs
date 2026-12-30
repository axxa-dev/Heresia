use super::{UiEffects, Workbench, notifications, plugin_view::view_name};
use crate::locale::t;
use crate::plugin_host::{PluginState, PluginView, parse_reference};
use heresia_api::{
    api::{self, Cell, Item, Placement, ProcessRef},
    layout::Attachment,
    surface::{Input, raster::Bitmap},
};
use heresia_app::desktop::{
    Extensions,
    extensions::{AttachedWindow, Catalog, Confirmation, Intent, Observation, Panel, Update},
};
use heresia_plugins::host::{HostedSurface, PageMount, Presentation};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Instant,
};

#[derive(Default)]
pub(crate) struct Model {
    pub client: Option<Extensions>,
    catalog: Catalog,
    view: Presentation,
    /// The pixels of every page mounted now: the workspace page and the panels beside it.
    surface: Vec<HostedSurface>,
    confirmation: Option<Confirmation>,
    observation: Option<Observation>,
    pub activation: Option<u64>,
}

impl Model {
    pub(super) fn new(client: Option<Extensions>) -> Self {
        Self {
            client,
            ..Self::default()
        }
    }
}

pub(crate) struct Package<'a> {
    pub manifest: &'a api::Manifest,
    pub digest: &'a str,
    pub uninstallable: bool,
    pub grants: BTreeSet<api::Capability>,
}

pub(crate) enum View<'a> {
    Remote(&'a Presentation, &'a Catalog, &'a [HostedSurface]),
    #[cfg(test)]
    Fixture(&'a heresia_plugins::host::Host),
}

impl<'a> View<'a> {
    pub fn workers(&self) -> Vec<(&'a str, u64, bool)> {
        match self {
            Self::Remote(view, ..) => view
                .workers
                .iter()
                .map(|(id, worker)| (id.as_str(), worker.generation, worker.responded))
                .collect(),
            #[cfg(test)]
            Self::Fixture(host) => host.workers().collect(),
        }
    }
    pub fn items(&self, placement: Placement) -> Vec<(&'a str, &'a Item)> {
        match self {
            Self::Remote(view, ..) => {
                let mut items: Vec<_> = view
                    .workers
                    .iter()
                    .flat_map(|(id, worker)| {
                        worker
                            .items
                            .values()
                            .filter(move |item| item.placement == placement)
                            .map(move |item| (id.as_str(), item.as_ref()))
                    })
                    .collect();
                items.sort_by(|a, b| {
                    a.1.order
                        .cmp(&b.1.order)
                        .then(a.0.cmp(b.0))
                        .then(a.1.id.cmp(&b.1.id))
                });
                items
            }
            #[cfg(test)]
            Self::Fixture(host) => host.items(placement),
        }
    }
    pub fn item(&self, id: &str, item: &str) -> Option<&'a Item> {
        match self {
            Self::Remote(view, ..) => view.workers.get(id)?.items.get(item).map(Arc::as_ref),
            #[cfg(test)]
            Self::Fixture(host) => host.item(id, item),
        }
    }
    pub fn cell(&self, id: &str, column: &str, process: &ProcessRef) -> Option<&'a Cell> {
        match self {
            Self::Remote(view, ..) => view
                .workers
                .get(id)?
                .cells
                .get(column)?
                .binary_search_by_key(&(process.pid, process.start), |cell| {
                    (cell.process.pid, cell.process.start)
                })
                .ok()
                .and_then(|i| view.workers.get(id)?.cells.get(column)?.get(i)),
            #[cfg(test)]
            Self::Fixture(host) => host.cell(id, column, process),
        }
    }
    pub fn cell_count(&self) -> usize {
        match self {
            Self::Remote(view, ..) => view
                .workers
                .values()
                .flat_map(|worker| worker.cells.values())
                .map(|rows| rows.len())
                .sum(),
            #[cfg(test)]
            Self::Fixture(host) => host.cell_count(),
        }
    }
    pub fn application_tags(&self, application: &'a str) -> Vec<(&'a str, &'a str)> {
        match self {
            Self::Remote(view, catalog, _) => view
                .workers
                .iter()
                .filter_map(|(id, worker)| {
                    let label = &catalog
                        .packages
                        .iter()
                        .find(|p| &p.manifest.id == id)?
                        .manifest
                        .name;
                    Some((
                        worker.application_tags.get(application)?.as_str(),
                        label.as_str(),
                    ))
                })
                .collect(),
            #[cfg(test)]
            Self::Fixture(host) => host.application_tags(application).collect(),
        }
    }
    pub fn generation(&self, id: &str) -> Option<u64> {
        match self {
            Self::Remote(view, ..) => Some(view.workers.get(id)?.generation),
            #[cfg(test)]
            Self::Fixture(host) => host.generation(id),
        }
    }
    /// What a running extension did with its permissions since the application started.
    pub fn deeds(&self, id: &str) -> Option<&'a heresia_plugins::host::Deeds> {
        match self {
            Self::Remote(view, ..) => Some(&view.workers.get(id)?.deeds),
            #[cfg(test)]
            Self::Fixture(host) => host.deeds(id),
        }
    }
    pub fn override_of(&self, element: &str) -> Option<&'a (String, Option<String>)> {
        match self {
            Self::Remote(view, ..) => view.overrides.get(element),
            #[cfg(test)]
            Self::Fixture(host) => host.override_of(element),
        }
    }
    /// The mount of one item of one extension, while it is mounted.
    pub fn mount_of(&self, plugin: &str, item: &str) -> Option<&'a PageMount> {
        match self {
            Self::Remote(_, _, surfaces) => surfaces
                .iter()
                .map(|(key, _)| key)
                .find(|key| key.plugin == plugin && key.item == item),
            #[cfg(test)]
            Self::Fixture(host) => host.mount_of(plugin, item),
        }
    }
    pub fn canvas_frame(&self, mount: &PageMount, id: &str) -> Option<&'a Bitmap> {
        match self {
            Self::Remote(_, _, surfaces) => {
                surfaces.iter().find(|(key, _)| key == mount)?.1.get(id)
            }
            #[cfg(test)]
            Self::Fixture(host) => host.canvas_frame(mount, id),
        }
    }
    pub fn workspace_opted_in(&self, id: &str, item: &str) -> bool {
        match self {
            Self::Remote(view, ..) => view
                .workers
                .get(id)
                .is_some_and(|worker| worker.workspace_options.contains(item)),
            #[cfg(test)]
            Self::Fixture(host) => host.workspace_opted_in(id, item),
        }
    }
}

impl Workbench {
    pub(crate) fn extension_view(&self) -> View<'_> {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            return View::Fixture(&self.plugins.host);
        }
        View::Remote(
            &self.extensions.view,
            &self.extensions.catalog,
            &self.extensions.surface,
        )
    }

    pub(crate) fn plugin_package(&self, id: &str) -> Option<Package<'_>> {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            let package = self.plugins.package(id)?;
            return Some(Package {
                manifest: &package.manifest,
                digest: &package.digest,
                uninstallable: package.directory.is_some(),
                grants: self
                    .config
                    .plugins
                    .get(id)
                    .map(|saved| package.reviewed_grants(saved))
                    .unwrap_or_default(),
            });
        }
        let package = self
            .extensions
            .catalog
            .packages
            .iter()
            .find(|p| p.manifest.id == id)?;
        Some(Package {
            manifest: &package.manifest,
            digest: &package.digest,
            uninstallable: package.uninstallable,
            grants: package.grants.clone(),
        })
    }

    pub(crate) fn plugin_views(&self) -> Vec<PluginView<'_>> {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            return self.plugins.views(&self.config.plugins).collect();
        }
        self.extensions
            .catalog
            .packages
            .iter()
            .map(|package| PluginView {
                manifest: &package.manifest,
                revision: &package.digest,
                uninstallable: package.uninstallable,
                reviewed: package.reviewed,
                enabled: package.enabled,
                grant_count: package.grants.len(),
                state: package.state,
                started_in_ms: package.started_in_ms,
                failure: package.failure.as_deref(),
            })
            .collect()
    }

    pub(crate) fn pending_reviews(&self) -> &[heresia_app::plugin_cli::pending::Pending] {
        &self.extensions.catalog.pending_reviews
    }

    pub(crate) fn plugin_problems(&self) -> &[String] {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            return self.plugins.problems();
        }
        &self.extensions.catalog.problems
    }

    pub(crate) fn plugin_discovering(&self) -> bool {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            return self.plugins.discovering();
        }
        self.extensions.catalog.discovering
    }

    pub(crate) fn plugin_loading(&self, id: &str) -> bool {
        self.extensions
            .catalog
            .packages
            .iter()
            .find(|p| p.manifest.id == id)
            .is_some_and(|p| p.loading || p.state == PluginState::Starting)
    }

    pub(crate) fn extensions_catalog_ready(&self) -> bool {
        self.extensions.catalog.ready
    }

    pub(crate) fn slowest_extension_start(&self) -> Option<(&str, u64)> {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            return self.plugins.slowest_start();
        }
        self.extensions
            .catalog
            .packages
            .iter()
            .filter_map(|p| Some((p.manifest.id.as_str(), p.started_in_ms?)))
            .max_by_key(|(_, millis)| *millis)
    }

    pub(crate) fn plugin_device_selected(&mut self, plugin: &str, generation: u64, item: &str) {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            let _ = self
                .plugins
                .host
                .send_to(plugin, &api::Event::DeviceSelected { item: item.into() });
            return;
        }
        if let Err(error) = self.send_extension(Intent::Device {
            plugin: plugin.into(),
            generation,
            item: item.into(),
        }) {
            self.status = error;
        }
    }

    pub(crate) fn owner_settings(&self, id: &str) -> BTreeMap<String, serde_json::Value> {
        self.extensions
            .catalog
            .packages
            .iter()
            .find(|p| p.manifest.id == id)
            .map(|p| p.values.clone())
            .unwrap_or_default()
    }

    pub(crate) fn send_extension(&self, intent: Intent) -> Result<(), String> {
        self.extensions
            .client
            .as_ref()
            .ok_or(t!("The extension owner is not connected."))?
            .send(intent)
    }

    pub(crate) fn page_input(&mut self, mount: &PageMount, input: Input) {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            self.plugins.host.page_input(mount, input);
            return;
        }
        let _ = self.send_extension(Intent::PageInput {
            mount: mount.clone(),
            input,
        });
    }

    pub(crate) fn plugin_confirmation(&self) -> Option<Confirmation> {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            return self.plugin_ui.confirm.as_ref().map(|p| Confirmation {
                id: p.id,
                trigger: p.trigger.clone(),
                label: p.label.clone(),
                text: p.text.clone(),
                destructive: p.destructive,
            });
        }
        self.extensions.confirmation.clone()
    }

    pub(crate) fn owner_search(&mut self, input: &str) -> bool {
        let alias = input.trim();
        if alias.is_empty() || alias.len() > 32 || !alias.is_ascii() {
            return false;
        }
        let Some(package) = self.extensions.catalog.packages.iter().find(|p| {
            p.grants.contains(&api::Capability::SearchCommands)
                && self.extension_view().generation(&p.manifest.id).is_some()
                && p.manifest
                    .search_commands
                    .iter()
                    .any(|command| command.alias.eq_ignore_ascii_case(alias))
        }) else {
            return false;
        };
        let _ = package;
        if let Err(error) = self.send_extension(Intent::Search(alias.to_owned())) {
            self.status = error;
        }
        true
    }

    /// The pages the window shows now, as (extension, item): the windows attached to it, the workspace page when one is
    /// open, then the extension panels beside the view, left before right. Settings covers all but the first. The owner
    /// mounts those that draw.
    pub(crate) fn shown_pages(&self) -> Vec<(String, String)> {
        let mut pages: Vec<(String, String)> = Vec::new();
        // The windows attached to this one are beside it, whatever it shows.
        if self.beside.stands() {
            let attached = self.attached_items().into_iter();
            pages.extend(attached.map(|(plugin, item, _)| (plugin, item.id)));
        }
        if self.settings_open {
            return pages;
        }
        let page = self.config.plugin_view.as_deref().and_then(parse_reference);
        if self.config.last_workspace == super::Workspace::PluginView
            && let Some((plugin, item)) = page
        {
            pages.push((plugin.into(), item.into()));
        }
        let view = view_name(
            self.config.last_workspace,
            self.config.plugin_view.as_deref(),
        );
        for side in [Attachment::Left, Attachment::Right] {
            if let Some(panel) = self.side_panel_at(&view, side)
                && let Some((plugin, item)) = parse_reference(&panel)
                && !pages.iter().any(|(p, i)| p == plugin && i == item)
            {
                pages.push((plugin.into(), item.into()));
            }
        }
        pages
    }

    pub(crate) fn present_to_owner(&mut self) {
        if self.extensions.client.is_none() {
            return;
        }
        let mut placements: BTreeMap<(String, String), Vec<api::PanelPlacement>> = BTreeMap::new();
        for view in self.config.side_panels.keys() {
            for side in [Attachment::Left, Attachment::Right] {
                if let Some(panel) = self.side_panel_at(view, side)
                    && let Some((plugin, item)) = parse_reference(&panel)
                {
                    placements
                        .entry((plugin.into(), item.into()))
                        .or_default()
                        .push(api::PanelPlacement {
                            view: view.clone(),
                            side,
                        });
                }
            }
        }
        let host = self.extension_view();
        let panels = host
            .items(Placement::SidePanel)
            .into_iter()
            .filter_map(|(id, item)| {
                let key = (id.to_owned(), item.id.clone());
                Some(Panel {
                    generation: host.generation(id)?,
                    placements: placements.remove(&key).unwrap_or_default(),
                    plugin: key.0,
                    item: key.1,
                })
            })
            .collect();
        let standing = self.beside.stands();
        let attached = self
            .attached_choices()
            .into_iter()
            .filter_map(|(reference, _, at)| {
                let (plugin, item) = parse_reference(&reference)?;
                Some(AttachedWindow {
                    generation: host.generation(plugin)?,
                    plugin: plugin.into(),
                    item: item.into(),
                    at: at.filter(|_| standing),
                })
            })
            .collect();
        let (mut visible, demand_selected) = self.plugin_demand();
        visible.truncate(api::MAX_DEMAND_ROWS);
        let observation = Observation {
            workspace: view_name(
                self.config.last_workspace,
                self.config.plugin_view.as_deref(),
            ),
            settings_open: self.settings_open,
            selected: self.selected,
            pages: self.shown_pages(),
            visible,
            demand_selected,
            panels,
            attached,
        };
        if self.extensions.observation.as_ref() != Some(&observation)
            && self
                .send_extension(Intent::Present(Box::new(observation.clone())))
                .is_ok()
        {
            self.extensions.observation = Some(observation);
        }
    }

    pub(crate) fn poll_extensions(&mut self, ui: &impl UiEffects) {
        let Some(client) = &self.extensions.client else {
            return;
        };
        if let Some(surface) = client.take_surface() {
            self.extensions.surface = surface;
        }
        let updates: Vec<_> = client.updates().take(16).collect();
        if updates.len() == 16 {
            ui.request_repaint();
        }
        for update in updates {
            match update {
                Update::Catalog(catalog) => {
                    self.extensions.catalog = catalog;
                    self.permission_review_reported();
                }
                Update::Worker { id, view } => {
                    let previous = self.extensions.view.workers.remove(&id);
                    if let Some(mut view) = view {
                        if let Some(previous) = previous.filter(|p| p.generation == view.generation)
                        {
                            view.items = previous.items;
                            view.cells = previous.cells;
                        }
                        self.extensions.view.workers.insert(id, *view);
                    }
                }
                Update::Item {
                    id,
                    generation,
                    key,
                    item,
                } => {
                    if let Some(worker) = self
                        .extensions
                        .view
                        .workers
                        .get_mut(&id)
                        .filter(|w| w.generation == generation)
                    {
                        if let Some(item) = item {
                            worker.items.insert(key, item);
                        } else {
                            worker.items.remove(&key);
                        }
                    }
                }
                Update::Cells {
                    id,
                    generation,
                    column,
                    rows,
                } => {
                    if let Some(worker) = self
                        .extensions
                        .view
                        .workers
                        .get_mut(&id)
                        .filter(|w| w.generation == generation)
                    {
                        if let Some(rows) = rows {
                            worker.cells.insert(column, rows);
                        } else {
                            worker.cells.remove(&column);
                        }
                    }
                }
                Update::Overrides(value) => self.extensions.view.overrides = value,
                Update::Confirmation(value) => self.extensions.confirmation = value,
                Update::Window(value) => self.apply_plugin_update(ui, value),
                Update::SearchEffect(effect) => self.start_search_effect(Some(effect)),
                Update::Notices(notices) => {
                    for notice in notices {
                        self.notifications.post(
                            notifications::Source::Extension {
                                id: notice.source,
                                generation: notice.generation,
                                label: notice.plugin,
                            },
                            notice.message,
                            notice.severity,
                            notice.lifetime,
                            notice.reach,
                            Instant::now(),
                        );
                    }
                }
                Update::Package(result) => {
                    self.distribution.store_finished();
                    self.package_change(result, ui);
                }
                Update::Store(result) => self.distribution.store_listing(result),
                Update::StoreDownloadError(error) => self.distribution.store_download_failed(error),
                Update::Status(status) => {
                    if self.permission_review_waiting() {
                        self.permission_review_refused(status);
                    } else {
                        self.status = status;
                    }
                }
                Update::Activate(ticket) => self.extensions.activation = Some(ticket),
                Update::ShowStoreEntry(id) => {
                    self.show_store_entry(id);
                    ui.request_repaint();
                }
            }
        }
        self.present_store_entry();
    }
}
