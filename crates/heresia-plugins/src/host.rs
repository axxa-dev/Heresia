//! Toolkit-independent ownership and dispatch for supervised plugin services.
mod broker;
mod clock;
mod executables;
mod hash_cache;
mod http;
#[cfg(test)]
mod service_tests;
mod services;
mod storage;

use crate::service::{Service, ServiceState};
use heresia_api::{
    api::{
        self, ApplicationInfo, Capability, Cell, Event, Item, Manifest, Operation, Placement,
        ProcessCount, ProcessInfo, ProcessRef, Severity,
    },
    layout::Attachment,
    service_bus::{Delivery, HOST_PROVIDER, HostMethod, Request, Route},
    surface::{Input, MAX_MOUNTS, raster},
};
use serde_json::Value;
pub use services::{PastQuery, PastReader, SecretReader};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Effects the application applies itself (navigation, settings writes, layouts).
#[derive(Debug, PartialEq)]
pub enum Effect {
    Command {
        plugin: String,
        name: String,
        args: Value,
    },
    SetSetting {
        plugin: String,
        key: String,
        value: Value,
    },
    Layout {
        view: String,
        side: Attachment,
        panel: Option<String>,
    },
}

/// An identity valid only while this extension generation's page is mounted.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PageMount {
    pub plugin: String,
    pub item: String,
    pub generation: u64,
    pub token: u64,
}

struct Mounted {
    key: PageMount,
    size: Option<(u16, u16)>,
    canvases: BTreeSet<String>,
    focused: Option<bool>,
    sizes: BTreeMap<String, (u16, u16)>,
    frames: BTreeMap<String, (u64, raster::Bitmap)>,
}

struct UploadAuthorization {
    action: String,
    image: executables::Executable,
    expires: Instant,
}

pub struct Running {
    pub manifest: Manifest,
    /// Package identity checked at admission; not supplied by the guest.
    pub revision: String,
    pub generation: u64,
    grants: BTreeSet<Capability>,
    service: Service,
    pub items: BTreeMap<String, Arc<Item>>,
    workspace_options: BTreeSet<String>,
    pub cells: HashMap<String, HashMap<ProcessRef, Cell>>,
    application_tags: BTreeMap<String, String>,
    applications_seen: Option<u64>,
    received_processes: HashSet<ProcessRef>,
    uploads: VecDeque<UploadAuthorization>,
    started: Instant,
    responded: bool,
    /// The start event was delivered; scoped inventories follow only after that.
    ready: bool,
    /// Only elements announced to this generation may occupy the host override table.
    host_elements: BTreeSet<String>,
    demand_seen: u64,
    demand_sent: Option<Instant>,
}

impl Running {
    pub fn grants(&self) -> &BTreeSet<Capability> {
        &self.grants
    }

    /// True after an admitted, validated API operation from this worker generation.
    pub fn responded(&self) -> bool {
        self.responded
    }

    fn send_guest_event(&mut self, event: &Event) -> Result<(), &'static str> {
        let sanitized = settings_event(event, &self.manifest);
        self.service.send(sanitized.as_ref().unwrap_or(event))?;
        if self.grants.contains(&Capability::ExecutableRead)
            && let Event::Processes {
                reset,
                added,
                removed,
            } = event
        {
            if *reset {
                self.received_processes.clear();
            }
            for process in removed {
                self.received_processes.remove(process);
            }
            self.received_processes
                .extend(added.iter().map(|row| row.process.clone()));
        }
        Ok(())
    }
}

pub struct Notice {
    pub source: String,
    pub generation: u64,
    pub plugin: String,
    pub message: String,
    pub severity: Severity,
    pub lifetime: api::Lifetime,
    pub reach: api::Reach,
    pub at: Instant,
}

#[derive(Default)]
pub struct Host {
    pub running: BTreeMap<String, Running>,
    /// Plugins whose service stopped unexpectedly, with a fixed reason.
    pub failures: BTreeMap<String, String>,
    pub notices: VecDeque<Notice>,
    /// Host element id → (plugin, replacement item or None to hide).
    pub overrides: BTreeMap<String, (String, Option<String>)>,
    next_generation: u64,
    next_mount: u64,
    /// The pages mounted now, oldest first: the page shown and the panels beside it that hold canvases.
    mounted: Vec<Mounted>,
    known_processes: HashMap<ProcessRef, Option<String>>,
    applications: Vec<ApplicationInfo>,
    application_revision: u64,
    needs_process_reset: bool,
    process_count: Option<ProcessCount>,
    broker: broker::Broker,
    demand: Demand,
    presentation_dirty: bool,
    /// What each extension did with its permissions since the application started, over its restarts too.
    deeds: BTreeMap<String, Deeds>,
}

/// By permission, what was done with it.
pub type Deeds = BTreeMap<Capability, Deed>;

/// How often a permission was used, and the last time and thing.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Deed {
    pub times: u64,
    /// Unix seconds.
    pub last: u64,
    pub what: String,
}

/// Read-only, generation-scoped view with no ability to address a worker.
#[derive(Default)]
pub struct Presentation {
    pub workers: BTreeMap<String, WorkerView>,
    pub overrides: BTreeMap<String, (String, Option<String>)>,
}

pub type HostedSurface = (PageMount, BTreeMap<String, raster::Bitmap>);

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkerView {
    pub generation: u64,
    pub responded: bool,
    #[serde(skip)]
    pub items: BTreeMap<String, Arc<Item>>,
    #[serde(skip)]
    pub cells: BTreeMap<String, Arc<[Cell]>>,
    pub application_tags: BTreeMap<String, String>,
    pub workspace_options: BTreeSet<String>,
    #[serde(default)]
    pub deeds: Deeds,
}

impl Host {
    /// What an extension did with its permissions since the application started.
    pub fn deeds(&self, id: &str) -> Option<&Deeds> {
        self.deeds.get(id)
    }

    pub fn take_presentation(&mut self) -> Option<Presentation> {
        if !std::mem::take(&mut self.presentation_dirty) {
            return None;
        }
        Some(self.presentation())
    }

    fn presentation(&self) -> Presentation {
        Presentation {
            workers: self
                .running
                .iter()
                .map(|(id, worker)| {
                    (
                        id.clone(),
                        WorkerView {
                            generation: worker.generation,
                            responded: worker.responded,
                            items: worker.items.clone(),
                            cells: worker
                                .cells
                                .iter()
                                .map(|(column, rows)| {
                                    let mut cells: Vec<_> = rows.values().cloned().collect();
                                    cells.sort_unstable_by_key(|cell| {
                                        (cell.process.pid, cell.process.start)
                                    });
                                    (column.clone(), cells.into())
                                })
                                .collect(),
                            application_tags: worker.application_tags.clone(),
                            workspace_options: worker
                                .manifest
                                .workspace_options
                                .keys()
                                .filter(|item| self.workspace_opted_in(id, item))
                                .cloned()
                                .collect(),
                            deeds: self.deeds.get(id).cloned().unwrap_or_default(),
                        },
                    )
                })
                .collect(),
            overrides: self.overrides.clone(),
        }
    }
}

pub const MAX_NOTICES: usize = 8;
const CONFIRMED_ACTION_WINDOW: Duration = Duration::from_secs(120);
const MAX_CONFIRMED_ACTIONS: usize = 8;
/// A demand change reaches each plugin at most this often, however fast the user scrolls.
const DEMAND_INTERVAL: Duration = Duration::from_millis(250);

struct Demand {
    visible: Vec<ProcessRef>,
    selected: Option<ProcessRef>,
    version: u64,
}

impl Default for Demand {
    fn default() -> Self {
        // Version 1 is an empty demand, so a plugin that has just started hears that nothing
        // is on screen yet before the application publishes its first view.
        Self {
            visible: Vec::new(),
            selected: None,
            version: 1,
        }
    }
}

/// Remove only the host-managed storage when the user uninstalls an extension.
pub fn remove_plugin_storage(root: &std::path::Path, plugin: &str) -> Result<(), &'static str> {
    storage::remove(root, plugin)
}

/// Transfer storage only from this exact installed program to its verified Store replacement.
pub fn prepare_plugin_storage_update(
    root: &std::path::Path,
    plugin: &str,
    current: &str,
    successor: &str,
) -> Result<(), &'static str> {
    storage::prepare_update(root, plugin, current, successor)
}

/// Bind a private staged copy of a legacy namespace to its saved review. Unattributed
/// data stays on disk but does not become accessible to the next program using the ID.
pub fn bind_migrated_plugin_storage(
    root: &std::path::Path,
    plugin: &str,
    approved: Option<&str>,
) -> Result<(), &'static str> {
    storage::bind_migrated(root, plugin, approved)
}

impl Host {
    pub fn set_storage_root(&mut self, root: std::path::PathBuf) {
        self.broker.jobs.storage_root = Some(root);
    }

    /// Install the application-owned credential reader. It runs only on service workers.
    pub fn set_secret_reader(
        &mut self,
        read: impl Fn(&str, &str) -> Option<String> + Send + Sync + 'static,
    ) {
        self.broker.jobs.secrets = std::sync::Arc::new(read);
    }

    /// Install the application's reader of recorded measurements. It runs only on service workers.
    pub fn set_history_reader(
        &mut self,
        read: impl Fn(&PastQuery) -> Option<serde_json::Value> + Send + Sync + 'static,
    ) {
        self.broker.jobs.past = Some(std::sync::Arc::new(read));
    }

    /// Attach a supervised service after the application has admitted its package.
    /// Scope every request to the host's actual grant, not to guest declarations alone.
    pub fn attach(
        &mut self,
        manifest: Manifest,
        revision: String,
        mut grants: BTreeSet<Capability>,
        service: Service,
    ) {
        let id = manifest.id.clone();
        if id.eq_ignore_ascii_case(HOST_PROVIDER) || !api::valid_id(&id) {
            return;
        }
        self.stop(&id);
        grants.retain(|capability| manifest.allows(*capability));
        service.bind_grants(grants.clone());
        self.next_generation = self
            .next_generation
            .checked_add(1)
            .expect("generation limit");
        let items = manifest
            .items
            .iter()
            .filter(|item| item.placement != Placement::Workspace && item_granted(item, &grants))
            .map(|item| (item.id.clone(), Arc::new(item.clone())))
            .collect();
        self.failures.remove(&id);
        self.presentation_dirty = true;
        self.running.insert(
            id.clone(),
            Running {
                manifest,
                revision,
                generation: self.next_generation,
                grants,
                service,
                items,
                cells: HashMap::new(),
                application_tags: BTreeMap::new(),
                applications_seen: None,
                received_processes: HashSet::new(),
                uploads: VecDeque::new(),
                workspace_options: BTreeSet::new(),
                started: Instant::now(),
                responded: false,
                ready: false,
                host_elements: BTreeSet::new(),
                demand_seen: 0,
                demand_sent: None,
            },
        );
        self.refresh_ingress_routes(&id);
        self.needs_process_reset |= self.running[&id].grants.contains(&Capability::ProcessData);
    }

    pub fn stop(&mut self, id: &str) {
        self.retire(id, false);
    }

    /// Disable access and discard queued effects before notifying the old worker.
    /// A permitted replacement starts separately with its own generation and grant set.
    pub fn retire_permissions(&mut self, id: &str) {
        self.retire(id, true);
    }

    fn retire(&mut self, id: &str, permissions_changed: bool) {
        if let Some(running) = self.running.get(id) {
            running.service.retire();
        }
        self.retire_service(id);
        self.close_mounts(id);
        if let Some(mut running) = self.running.remove(id) {
            self.presentation_dirty = true;
            self.refresh_ingress_routes(id);
            if permissions_changed {
                let _ = running.service.send(&Event::Permissions {
                    active: false,
                    granted: BTreeSet::new(),
                    revoked: running.grants,
                });
                running.service.shutdown_after_notice();
            } else {
                running.service.shutdown();
            }
        }
        self.overrides.retain(|_, (owner, _)| owner != id);
    }

    /// Sends a host event, enforcing the same permission as the directed path.
    pub fn broadcast(&mut self, event: &Event) {
        if matches!(
            event,
            Event::Page { .. }
                | Event::DeviceSelected { .. }
                | Event::Applications { .. }
                | Event::ProcessCount { .. }
                | Event::ProcessDemand { .. }
                | Event::Service { .. }
                | Event::Permissions { .. }
                | Event::OperationDenied
                | Event::Start { .. }
        ) {
            return;
        }
        for running in self.running.values_mut() {
            if event_permission(event).is_none_or(|c| running.grants.contains(&c)) {
                let _ = running.send_guest_event(event);
            }
        }
    }

    pub fn send_to(&mut self, plugin: &str, event: &Event) -> Result<(), String> {
        if matches!(
            event,
            Event::Page { .. }
                | Event::Applications { .. }
                | Event::ProcessCount { .. }
                | Event::ProcessDemand { .. }
                | Event::Service { .. }
                | Event::Permissions { .. }
                | Event::OperationDenied
        ) {
            return Err("event must be dispatched through its authorized route".into());
        }
        let running = self
            .running
            .get_mut(plugin)
            .ok_or("plugin is not running")?;
        if event_permission(event).is_some_and(|capability| !running.grants.contains(&capability)) {
            return Err("plugin event permission denied".into());
        }
        if let Event::DeviceSelected { item } = event
            && running
                .items
                .get(item)
                .is_none_or(|item| item.placement != Placement::DeviceCard)
        {
            return Err("device card is not available".into());
        }
        if matches!(event, Event::Start { .. }) {
            running
                .service
                .send(&Event::Permissions {
                    active: true,
                    granted: running.grants.clone(),
                    revoked: BTreeSet::new(),
                })
                .map_err(str::to_owned)?;
        }
        running.send_guest_event(event).map_err(str::to_owned)?;
        if let Event::Start { elements, .. } = event {
            running.host_elements = elements.iter().map(|element| element.id.clone()).collect();
            running.ready = true;
        }
        Ok(())
    }

    /// Origins a native confirmation must name before authorizing an executable upload.
    pub fn executable_action_origins(&self, plugin: &str) -> Option<&[String]> {
        executable_network(self.running.get(plugin)?)
    }

    /// Dispatch after native confirmation. Any executable authorization is single-use, private
    /// to the current generation, and limited to this declared action and process.
    pub fn send_confirmed_action(
        &mut self,
        plugin: &str,
        action: String,
        target: Value,
        image: Option<(ProcessRef, PathBuf)>,
    ) -> Result<(), String> {
        let running = self
            .running
            .get_mut(plugin)
            .ok_or("plugin is not running")?;
        let declared = running
            .manifest
            .action(&action)
            .filter(|action| action.confirm.is_some())
            .ok_or("confirmed action is not available")?;
        let upload = declared.executable == Some(api::ExecutableAction::Upload);
        if upload != image.is_some()
            || (upload
                && (executable_network(running).is_none()
                    || !running.grants.contains(&Capability::ProcessData)))
        {
            return Err("executable transfer was not authorized".into());
        }
        if let Some((process, path)) = image {
            let event_process = target
                .get("process")
                .and_then(|value| serde_json::from_value::<ProcessRef>(value.clone()).ok());
            if event_process.as_ref() != Some(&process) || !path.is_absolute() {
                return Err("the process target changed".into());
            }
            let now = Instant::now();
            running
                .uploads
                .retain(|authorization| authorization.expires > now);
            if running.uploads.len() >= MAX_CONFIRMED_ACTIONS {
                return Err("too many confirmed executable actions are pending".into());
            }
            running.service.send(&Event::Action {
                action: action.clone(),
                target,
            })?;
            running.uploads.push_back(UploadAuthorization {
                action,
                image: executables::Executable { process, path },
                expires: now + CONFIRMED_ACTION_WINDOW,
            });
            return Ok(());
        }
        running
            .service
            .send(&Event::Action { action, target })
            .map_err(str::to_owned)
    }

    /// Apply only native user choices. A guest's settings/operations cannot publish a closed page.
    pub fn set_workspace_options(&mut self, plugin: &str, choices: &BTreeSet<String>) {
        let Some(running) = self.running.get_mut(plugin) else {
            return;
        };
        if running.workspace_options == *choices {
            return;
        }
        self.presentation_dirty = true;
        let previous = std::mem::replace(&mut running.workspace_options, choices.clone());
        running.items.retain(|_, item| {
            item.placement != Placement::Workspace
                || workspace_allowed(&running.manifest, &running.workspace_options, item)
        });
        for item in &running.manifest.items {
            if item.placement == Placement::Workspace
                && workspace_allowed(&running.manifest, choices, item)
                && !workspace_allowed(&running.manifest, &previous, item)
                && item_granted(item, &running.grants)
                && running.items.len() < api::MAX_ITEMS_PER_PLUGIN
            {
                running
                    .items
                    .insert(item.id.clone(), Arc::new(item.clone()));
            }
        }
        retire_changed_pages(&mut self.mounted, plugin, running);
    }

    /// An opted-in page can be pending while its worker publishes its first content.
    pub fn workspace_opted_in(&self, plugin: &str, item: &str) -> bool {
        self.running.get(plugin).is_some_and(|running| {
            running.grants.contains(&Capability::Workspace)
                && running
                    .manifest
                    .workspace_options
                    .get(item)
                    .is_some_and(|option| running.workspace_options.contains(option))
                && running
                    .manifest
                    .items
                    .iter()
                    .find(|template| template.id == item)
                    .is_none_or(|template| item_granted(template, &running.grants))
        })
    }

    /// Reconcile the pages the window shows with the live, approved owners: the page of the workspace and the panels
    /// beside it, at most [`MAX_MOUNTS`]. A page that is shown and was mounted stays mounted; one that went is closed;
    /// one that came is opened. A panel is mounted only while it holds a canvas.
    pub fn set_pages(&mut self, selected: &[(&str, &str)]) {
        let mut desired: Vec<(&str, &str, u64)> = Vec::with_capacity(MAX_MOUNTS);
        for &(plugin, item) in selected {
            let Some(running) = self.running.get(plugin) else {
                continue;
            };
            let mountable = running.grants.contains(&Capability::HostedPage)
                && running.items.get(item).is_some_and(|item| mountable(item));
            if mountable
                && desired.len() < MAX_MOUNTS
                && !desired.iter().any(|(p, i, _)| (*p, *i) == (plugin, item))
            {
                desired.push((plugin, item, running.generation));
            }
        }
        let wanted = |page: &Mounted| {
            desired.iter().any(|(plugin, item, generation)| {
                (
                    page.key.plugin.as_str(),
                    page.key.item.as_str(),
                    page.key.generation,
                ) == (*plugin, *item, *generation)
            })
        };
        let (kept, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.mounted)
            .into_iter()
            .partition(|page| wanted(page));
        self.mounted = kept;
        for old in gone {
            self.send_close(&old.key);
        }
        for (plugin, item, generation) in desired {
            if self
                .mounted
                .iter()
                .any(|page| (page.key.plugin.as_str(), page.key.item.as_str()) == (plugin, item))
            {
                continue;
            }
            if let Some(token) = self.next_mount.checked_add(1)
                && let Some(owner) = self.running.get_mut(plugin)
                && owner
                    .service
                    .send(&Event::Page {
                        page: item.into(),
                        mount: token,
                        input: Input::Open,
                    })
                    .is_ok()
            {
                self.next_mount = token;
                let canvases = owner.items[item].canvas_ids().map(str::to_owned).collect();
                self.mounted.push(Mounted {
                    key: PageMount {
                        plugin: plugin.into(),
                        item: item.into(),
                        generation,
                        token,
                    },
                    size: None,
                    canvases,
                    focused: None,
                    sizes: BTreeMap::new(),
                    frames: BTreeMap::new(),
                });
            }
        }
    }

    /// Tell the owner of a mount that it is over, if that owner is still the generation that opened it.
    fn send_close(&mut self, key: &PageMount) {
        if let Some(owner) = self.running.get_mut(&key.plugin)
            && owner.generation == key.generation
        {
            let _ = owner.service.send(&Event::Page {
                page: key.item.clone(),
                mount: key.token,
                input: Input::Close,
            });
        }
    }

    /// End every mount of one extension, before it is retired.
    fn close_mounts(&mut self, plugin: &str) {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.mounted)
            .into_iter()
            .partition(|page| page.key.plugin == plugin);
        self.mounted = kept;
        for old in gone {
            self.send_close(&old.key);
        }
    }

    /// Every mount now, oldest first.
    pub fn pages(&self) -> impl Iterator<Item = &PageMount> {
        self.mounted.iter().map(|page| &page.key)
    }

    /// The mount of one item of one extension, if it is mounted.
    pub fn mount_of(&self, plugin: &str, item: &str) -> Option<&PageMount> {
        self.pages()
            .find(|key| key.plugin == plugin && key.item == item)
    }

    pub fn canvas_frame(&self, key: &PageMount, canvas: &str) -> Option<&raster::Bitmap> {
        let page = self.mounted.iter().find(|page| page.key == *key)?;
        page.frames.get(canvas).map(|(_, bitmap)| bitmap)
    }

    /// The pixels of every mount, in the order they were mounted.
    pub fn surfaces(&self) -> Vec<HostedSurface> {
        self.mounted
            .iter()
            .map(|page| {
                (
                    page.key.clone(),
                    page.frames
                        .iter()
                        .map(|(id, (_, bitmap))| (id.clone(), bitmap.clone()))
                        .collect(),
                )
            })
            .collect()
    }

    /// Forwards a local event from the same mount, coalescing repeated metrics.
    pub fn page_input(&mut self, key: &PageMount, input: Input) {
        let Some(page) = self.mounted.iter_mut().find(|page| page.key == *key) else {
            return;
        };
        let Some(owner) = self
            .running
            .get_mut(&key.plugin)
            .filter(|owner| owner.generation == key.generation)
        else {
            return;
        };
        if !input.valid()
            || input.canvas().is_some_and(|id| {
                !owner.grants.contains(&Capability::Canvas) || !page.canvases.contains(id)
            })
        {
            return;
        }
        match &input {
            Input::Open | Input::Close => return,
            Input::Resize { width, height } => {
                if page.size.replace((*width, *height)) == Some((*width, *height)) {
                    return;
                }
            }
            Input::Focus { focused } => {
                if page.focused.replace(*focused) == Some(*focused) {
                    return;
                }
            }
            Input::CanvasResize {
                canvas,
                width,
                height,
            } => {
                if page.sizes.insert(canvas.clone(), (*width, *height)) == Some((*width, *height)) {
                    return;
                }
            }
            Input::Activate { .. } => {}
        }
        let _ = owner.service.send(&Event::Page {
            page: key.item.clone(),
            mount: key.token,
            input,
        });
    }

    /// Diffs the process set and sends bounded `processes` events to `process-data` plugins.
    pub fn sync_processes(&mut self, current: &[ProcessInfo]) {
        if !self
            .running
            .values()
            .any(|r| r.grants.contains(&Capability::ProcessData))
        {
            self.known_processes.clear();
            return;
        }
        let reset =
            std::mem::take(&mut self.needs_process_reset) || self.known_processes.is_empty();
        let now: HashMap<ProcessRef, Option<String>> = current
            .iter()
            .map(|row| (row.process.clone(), row.executable.clone()))
            .collect();
        self.process_count = Some(ProcessCount {
            sequence: self
                .process_count
                .map_or(1, |sample| sample.sequence.saturating_add(1)),
            total: now.len() as u64,
        });
        let added: Vec<ProcessInfo> = current
            .iter()
            .filter(|row| reset || self.known_processes.get(&row.process) != Some(&row.executable))
            .cloned()
            .collect();
        let removed: Vec<ProcessRef> = if reset {
            Vec::new()
        } else {
            self.known_processes
                .keys()
                .filter(|key| !now.contains_key(*key))
                .cloned()
                .collect()
        };
        if added.is_empty() && removed.is_empty() && !reset {
            return;
        }
        let mut reset = reset;
        self.known_processes = now;
        let mut send = |added, removed| {
            self.broadcast(&Event::Processes {
                reset,
                added,
                removed,
            });
            reset = false;
        };
        // A valid wire frame can still exhaust the WASM guest's per-event
        // budget. Bound both the work per row and the text payload per turn.
        const MAX_ROWS: usize = 192;
        const MAX_PAYLOAD_WEIGHT: usize = 48 * 1024;
        for chunk in removed.chunks(MAX_ROWS) {
            send(Vec::new(), chunk.to_vec());
        }
        let empty = added.is_empty() && removed.is_empty();
        let mut batch = Vec::with_capacity(added.len().min(MAX_ROWS));
        let mut weight = 0;
        for row in added {
            let row_weight = 128 + row.name.len() + row.executable.as_ref().map_or(0, String::len);
            if !batch.is_empty()
                && (batch.len() == MAX_ROWS || weight + row_weight > MAX_PAYLOAD_WEIGHT)
            {
                send(std::mem::take(&mut batch), Vec::new());
                weight = 0;
            }
            weight += row_weight;
            batch.push(row);
        }
        if !batch.is_empty() || empty {
            send(batch, Vec::new());
        }
    }

    /// Publish active application groups independently of the process inventory. IDs are
    /// opaque and never shortened; sorting avoids new events on a change in UI ordering.
    pub fn sync_applications(&mut self, current: impl IntoIterator<Item = ApplicationInfo>) {
        let mut applications: Vec<_> = current
            .into_iter()
            .filter(|app| !app.id.is_empty() && app.id.len() <= api::MAX_APPLICATION_ID_BYTES)
            .collect();
        applications.sort_unstable_by(|a, b| a.id.cmp(&b.id).then_with(|| a.name.cmp(&b.name)));
        applications.dedup_by(|a, b| a.id == b.id);
        applications.truncate(api::MAX_APPLICATION_TAGS);
        for app in &mut applications {
            app.name.truncate(app.name.floor_char_boundary(256));
        }
        if self.applications == applications {
            return;
        }
        self.applications = applications;
        self.application_revision += 1;
        for running in self.running.values_mut() {
            let before = running.application_tags.len();
            running
                .application_tags
                .retain(|id, _| has_application(&self.applications, id));
            self.presentation_dirty |= running.application_tags.len() != before;
        }
    }

    fn flush_applications(&mut self) {
        let mut event = None;
        for running in self.running.values_mut() {
            if !running.ready
                || !running.grants.contains(&Capability::ApplicationTag)
                || running.applications_seen == Some(self.application_revision)
            {
                continue;
            }
            let event = event.get_or_insert_with(|| Event::Applications {
                applications: self.applications.clone(),
            });
            if running.send_guest_event(event).is_ok() {
                running.applications_seen = Some(self.application_revision);
            }
        }
    }

    /// Drains pushed operations, applies the plugin-local ones and returns host effects.
    pub fn poll(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        let mut stopped = Vec::new();
        let mut messages = Vec::new();
        for (id, running) in &mut self.running {
            if running.service.protocol_failed() {
                stopped.push((id.clone(), "protocol violation or flood"));
                continue;
            }
            // Bounded per frame so a busy plugin cannot stall rendering.
            const MAX_OPERATIONS_PER_FRAME: usize = 256;
            for index in 0..MAX_OPERATIONS_PER_FRAME {
                let Some(incoming) = running.service.try_operation() else {
                    break;
                };
                if index + 1 == MAX_OPERATIONS_PER_FRAME {
                    running.service.schedule_drain();
                }
                let operation = match incoming {
                    Ok(operation) => operation,
                    Err(_) => continue,
                };
                if !operation.allowed_by(&running.grants)
                    || running.manifest.check_operation(&operation).is_err()
                    || matches!(&operation, Operation::Upsert { item }
                        if item.placement == Placement::Workspace
                            && !workspace_allowed(&running.manifest, &running.workspace_options, item))
                    || matches!(&operation, Operation::Override { element, .. }
                        if !running.host_elements.contains(element))
                {
                    continue;
                }
                self.presentation_dirty |= !running.responded;
                running.responded = true;
                if let Some((permissions, what)) = operation.deed() {
                    let now = clock::unix_ms() / 1000;
                    let deeds = self.deeds.entry(id.clone()).or_default();
                    for &permission in permissions {
                        let deed = deeds.entry(permission).or_default();
                        // Told once a second at most, however busy the extension is.
                        self.presentation_dirty |= deed.last != now;
                        *deed = Deed {
                            times: deed.times.saturating_add(1),
                            last: now,
                            what: what.clone(),
                        };
                    }
                }
                // Only accepted, presentation-relevant operations can request a new projection.
                self.presentation_dirty |= matches!(
                    &operation,
                    Operation::Upsert { .. }
                        | Operation::Remove { .. }
                        | Operation::SetCells { .. }
                        | Operation::SetApplicationTags { .. }
                        | Operation::Override { .. }
                );
                match operation {
                    Operation::Upsert { item } => {
                        if running.items.len() < api::MAX_ITEMS_PER_PLUGIN
                            || running.items.contains_key(&item.id)
                        {
                            running.items.insert(item.id.clone(), Arc::new(item));
                            retire_changed_pages(&mut self.mounted, id, running);
                        }
                    }
                    Operation::Remove { id: item } => {
                        running.items.remove(&item);
                        running.cells.remove(&item);
                        retire_changed_pages(&mut self.mounted, id, running);
                    }
                    Operation::CanvasFrame { .. } => {} // Display lists never cross the worker boundary.
                    Operation::SetCells { column, cells } => {
                        if running
                            .items
                            .get(&column)
                            .is_some_and(|item| item.placement == Placement::ProcessColumn)
                        {
                            running.cells.insert(
                                column,
                                cells
                                    .into_iter()
                                    .map(|cell| (cell.process.clone(), cell))
                                    .collect(),
                            );
                        }
                    }
                    Operation::SetApplicationTags { tags } => {
                        if running.applications_seen.is_some() {
                            running.application_tags = tags
                                .into_iter()
                                .filter(|tag| has_application(&self.applications, &tag.application))
                                .map(|tag| (tag.application, tag.text))
                                .collect();
                        }
                    }
                    Operation::ReadProcessCount => {
                        let _ = running.service.send(&Event::ProcessCount {
                            sample: self.process_count,
                        });
                    }
                    Operation::Notify {
                        message,
                        severity,
                        lifetime,
                        reach,
                    } => {
                        if self.notices.len() >= MAX_NOTICES {
                            self.notices.pop_front();
                        }
                        self.notices.push_back(Notice {
                            source: id.clone(),
                            generation: running.generation,
                            plugin: running.manifest.name.clone(),
                            message,
                            severity,
                            lifetime,
                            reach,
                            at: Instant::now(),
                        });
                    }
                    Operation::SetSetting { key, value } => effects.push(Effect::SetSetting {
                        plugin: id.clone(),
                        key,
                        value,
                    }),
                    Operation::Override {
                        element,
                        with,
                        reset,
                    } => {
                        if reset {
                            if self
                                .overrides
                                .get(&element)
                                .is_some_and(|(owner, _)| owner == id)
                            {
                                self.overrides.remove(&element);
                            }
                        } else {
                            self.overrides.insert(element, (id.clone(), with));
                        }
                    }
                    Operation::Layout { view, side, panel } => {
                        effects.push(Effect::Layout { view, side, panel })
                    }
                    Operation::Command { name, args } => effects.push(Effect::Command {
                        plugin: id.clone(),
                        name,
                        args,
                    }),
                    Operation::Service { request } => {
                        if messages.len() < 128 {
                            messages.push((id.clone(), running.generation, request));
                        } else if let Request::Call { id, .. } = request {
                            let _ = running.service.send(&Event::Service {
                                delivery: Delivery::Reply {
                                    id,
                                    result: Err("service broker is busy".into()),
                                },
                            });
                        }
                    }
                }
            }
            if running.grants.contains(&Capability::Canvas)
                && running.grants.contains(&Capability::HostedPage)
                && self.mounted.iter().any(|page| page.key.plugin == *id)
            {
                for frame in running.service.take_pixels().into_values() {
                    // A frame belongs to one mount: its page and token say which, and that mount checks the rest.
                    if let Some(page) = self.mounted.iter_mut().find(|page| {
                        page.key.plugin == *id
                            && page.key.item == frame.header.page
                            && page.key.token == frame.header.mount
                    }) && accept_frame(page, id, running.generation, frame)
                    {
                        self.presentation_dirty |= !running.responded;
                        running.responded = true;
                    }
                }
            }
            if let ServiceState::Stopped(reason) = running.service.state() {
                stopped.push((id.clone(), reason));
            }
        }
        for (id, reason) in stopped {
            let quick = self
                .running
                .get(&id)
                .is_some_and(|r| r.started.elapsed() < Duration::from_secs(2));
            self.stop(&id);
            self.failures.insert(
                id,
                if quick {
                    format!("{reason} right after starting")
                } else {
                    reason.to_owned()
                },
            );
        }
        for (id, generation, request) in messages {
            self.route_service(id, generation, request);
        }
        self.expire_service_calls();
        self.flush_demand();
        self.flush_applications();
        // A temporary notice goes stale while it waits for the window; a permanent one must still
        // reach the list.
        let expiry = Duration::from_secs(6);
        self.notices
            .retain(|notice| notice.lifetime.is_permanent() || notice.at.elapsed() < expiry);
        effects
    }

    /// Items at a placement across running plugins, ordered.
    pub fn items(&self, placement: Placement) -> Vec<(&str, &Item)> {
        let mut items: Vec<_> = self
            .running
            .iter()
            .flat_map(|(id, running)| {
                running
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

    pub fn item(&self, plugin: &str, item: &str) -> Option<&Item> {
        self.running.get(plugin)?.items.get(item).map(Arc::as_ref)
    }

    pub fn cell(&self, plugin: &str, column: &str, process: &ProcessRef) -> Option<&Cell> {
        self.running.get(plugin)?.cells.get(column)?.get(process)
    }

    /// Display text and author for tags on an active application, in stable plugin order.
    pub fn application_tags<'a>(
        &'a self,
        application: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'a str)> + 'a {
        self.running.values().filter_map(move |running| {
            let text = running.application_tags.get(application)?;
            Some((text.as_str(), running.manifest.name.as_str()))
        })
    }

    pub fn action(&self, plugin: &str, action: &str) -> Option<&api::Action> {
        self.running.get(plugin)?.manifest.action(action)
    }

    /// Resolves only exact submitted aliases from running extensions with an effective grant.
    /// Ambiguity is rejected without delivering the query to any extension.
    pub fn search_command(
        &self,
        input: &str,
    ) -> Result<Option<(&str, &api::SearchCommand)>, &'static str> {
        let alias = input.trim();
        if alias.is_empty() || alias.len() > 32 || !alias.is_ascii() {
            return Ok(None);
        }
        let mut matches = self
            .running
            .values()
            .filter(|running| running.grants.contains(&Capability::SearchCommands))
            .filter_map(|running| {
                let command = running
                    .manifest
                    .search_commands
                    .iter()
                    .find(|command| command.alias.eq_ignore_ascii_case(alias))?;
                Some((running.manifest.id.as_str(), command))
            });
        let command = matches.next();
        if matches.next().is_some() {
            return Err("More than one plugin registered this search command.");
        }
        Ok(command)
    }

    /// Who replaces or hides a host element right now.
    pub fn override_of(&self, element: &str) -> Option<&(String, Option<String>)> {
        self.overrides.get(element)
    }

    /// Immutable identity and response status of services present in this host.
    pub fn workers(&self) -> impl ExactSizeIterator<Item = (&str, u64, bool)> + '_ {
        self.running
            .iter()
            .map(|(id, worker)| (id.as_str(), worker.generation, worker.responded()))
    }

    pub fn generation(&self, id: &str) -> Option<u64> {
        self.running.get(id).map(|worker| worker.generation)
    }

    pub fn grants(&self, id: &str) -> Option<&BTreeSet<Capability>> {
        self.running.get(id).map(Running::grants)
    }

    pub fn has_grant(&self, capability: Capability) -> bool {
        self.running
            .values()
            .any(|worker| worker.grants.contains(&capability))
    }

    pub fn cell_count(&self) -> usize {
        self.running
            .values()
            .flat_map(|worker| worker.cells.values())
            .map(HashMap::len)
            .sum()
    }

    /// Publish which process rows the user can see (in on-screen order) and which one is
    /// selected. Plugins that opted in with `process_demand` hear about a change through
    /// [`Self::poll`], at most [`DEMAND_INTERVAL`] apart. Returns whether anything changed.
    pub fn set_demand(
        &mut self,
        visible: impl IntoIterator<Item = ProcessRef>,
        selected: Option<ProcessRef>,
    ) -> bool {
        let mut seen = HashSet::new();
        let visible: Vec<ProcessRef> = visible
            .into_iter()
            .filter(|process| seen.insert(process.clone()))
            .take(api::MAX_DEMAND_ROWS)
            .collect();
        if self.demand.visible == visible && self.demand.selected == selected {
            return false;
        }
        self.demand.visible = visible;
        self.demand.selected = selected;
        self.demand.version += 1;
        true
    }

    /// How long until a pending demand change can be delivered to some plugin (zero when it
    /// can go now), or `None` when every plugin already has the current demand.
    pub fn demand_due(&self) -> Option<Duration> {
        let now = Instant::now();
        self.running
            .values()
            .filter(|running| wants_demand(running) && running.demand_seen != self.demand.version)
            .map(|running| {
                running.demand_sent.map_or(Duration::ZERO, |at| {
                    DEMAND_INTERVAL.saturating_sub(now.duration_since(at))
                })
            })
            .min()
    }

    fn flush_demand(&mut self) {
        let now = Instant::now();
        let version = self.demand.version;
        let mut event = None;
        for running in self.running.values_mut() {
            if !wants_demand(running)
                || running.demand_seen == version
                || running
                    .demand_sent
                    .is_some_and(|at| now.duration_since(at) < DEMAND_INTERVAL)
            {
                continue;
            }
            let event = event.get_or_insert_with(|| Event::ProcessDemand {
                visible: self.demand.visible.clone(),
                selected: self.demand.selected.clone(),
            });
            if running.send_guest_event(event).is_ok() {
                running.demand_seen = version;
                running.demand_sent = Some(now);
            }
        }
    }
}

fn has_application(applications: &[ApplicationInfo], id: &str) -> bool {
    applications
        .binary_search_by(|app| app.id.as_str().cmp(id))
        .is_ok()
}

fn wants_demand(running: &Running) -> bool {
    running.ready
        && running.manifest.process_demand
        && running.grants.contains(&Capability::ProcessData)
}

fn executable_network(running: &Running) -> Option<&[String]> {
    let route = Route {
        provider: HOST_PROVIDER.into(),
        service: "http".into(),
        version: 1,
        member: "request".into(),
    };
    if !running.grants.contains(&Capability::ExecutableRead)
        || HostMethod::permitted(&running.manifest, &running.grants, &route).is_none()
    {
        return None;
    }
    running
        .manifest
        .network
        .as_ref()
        .map(|net| net.origins.as_slice())
}

fn settings_event(event: &Event, manifest: &Manifest) -> Option<Event> {
    if !matches!(event, Event::Start { .. } | Event::Settings { .. }) {
        return None;
    }
    let mut secrets = manifest
        .settings
        .iter()
        .filter(|setting| setting.is_secret())
        .peekable();
    secrets.peek()?;
    let mut event = event.clone();
    if let Event::Start { settings, .. } | Event::Settings { settings } = &mut event {
        for setting in secrets {
            let present = settings
                .get(&setting.key)
                .and_then(Value::as_bool)
                .unwrap_or(false);
            settings.insert(setting.key.clone(), Value::Bool(present));
        }
    }
    Some(event)
}

// These capabilities are owned by the application, the only provider of host events
// and operations. A guest id, request or payload can never stand in for a host grant.
fn event_permission(event: &Event) -> Option<Capability> {
    match event {
        Event::Processes { .. } | Event::ProcessDemand { .. } => Some(Capability::ProcessData),
        Event::Select { .. } => Some(Capability::InspectorTab),
        Event::Panel { .. } => Some(Capability::SidePanel),
        Event::AttachedWindow { .. } => Some(Capability::AttachedWindow),
        Event::DeviceSelected { .. } => Some(Capability::DeviceCard),
        _ => None,
    }
}

fn workspace_allowed(manifest: &Manifest, choices: &BTreeSet<String>, item: &Item) -> bool {
    if !manifest
        .workspace_options
        .get(&item.id)
        .is_some_and(|option| choices.contains(option))
    {
        return false;
    }
    if item.canvas_ids().next().is_none() {
        return true;
    }
    // Consent to a plain page does not authorize a canvas the guest adds later.
    manifest.items.iter().any(|template| {
        template.id == item.id
            && template.placement == Placement::Workspace
            && template.canvas_ids().eq(item.canvas_ids())
    })
}

fn item_granted(item: &Item, grants: &BTreeSet<Capability>) -> bool {
    grants.contains(&Capability::for_placement(item.placement))
        && (item.canvas_ids().next().is_none()
            || (grants.contains(&Capability::HostedPage) && grants.contains(&Capability::Canvas)))
}

/// Whether an item can be mounted as a page: a workspace, or a side panel or an attached window that holds a canvas.
fn mountable(item: &Item) -> bool {
    match item.placement {
        Placement::Workspace => true,
        Placement::SidePanel | Placement::AttachedWindow => item.canvas_ids().next().is_some(),
        _ => false,
    }
}

/// Close the mounts of one extension whose item went, changed where it is, or changed its canvases.
fn retire_changed_pages(mounted: &mut Vec<Mounted>, plugin: &str, running: &mut Running) {
    let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(mounted).into_iter().partition(|page| {
        page.key.plugin == plugin
            && running.items.get(&page.key.item).is_none_or(|item| {
                if !mountable(item) {
                    return true;
                }
                let ids = item.canvas_ids().collect::<Vec<_>>();
                ids.len() != page.canvases.len()
                    || ids.iter().any(|id| !page.canvases.contains(*id))
            })
    });
    *mounted = kept;
    for page in gone {
        let _ = running.service.send(&Event::Page {
            page: page.key.item,
            mount: page.key.token,
            input: Input::Close,
        });
    }
}

fn accept_frame(page: &mut Mounted, plugin: &str, generation: u64, frame: raster::Frame) -> bool {
    let header = frame.header;
    if page.key.plugin != plugin
        || page.key.generation != generation
        || page.key.token != header.mount
        || page.key.item != header.page
        || !page.canvases.contains(&header.canvas)
        || page.sizes.get(&header.canvas) != Some(&header.viewport)
        || header.layout() != Some(frame.bitmap.layout)
        || page
            .frames
            .get(&header.canvas)
            .is_some_and(|(serial, _)| *serial >= header.serial)
    {
        return false;
    }
    page.frames
        .insert(header.canvas, (header.serial, frame.bitmap));
    true
}

#[cfg(test)]
mod surface_tests {
    use super::*;

    #[test]
    fn only_the_current_owner_and_latest_sequence_can_replace_pixels() {
        let mut page = Mounted {
            key: PageMount {
                plugin: "owner".into(),
                item: "plot".into(),
                generation: 7,
                token: 12,
            },
            canvases: ["sample".into()].into(),
            size: None,
            focused: None,
            sizes: [("sample".into(), (4, 2))].into(),
            frames: BTreeMap::new(),
        };
        let header = raster::Header {
            page: "plot".into(),
            mount: 12,
            canvas: "sample".into(),
            serial: 2,
            viewport: (4, 2),
        };
        let frame = |header: raster::Header, pixel| raster::Frame {
            bitmap: raster::Bitmap::read(header.layout().unwrap(), &[pixel; 32][..]).unwrap(),
            header,
        };
        for (owner, generation, header) in [
            ("other", 7, header.clone()),
            ("owner", 6, header.clone()),
            (
                "owner",
                7,
                raster::Header {
                    mount: 11,
                    ..header.clone()
                },
            ),
            (
                "owner",
                7,
                raster::Header {
                    page: "other-page".into(),
                    ..header.clone()
                },
            ),
            (
                "owner",
                7,
                raster::Header {
                    canvas: "missing".into(),
                    ..header.clone()
                },
            ),
            (
                "owner",
                7,
                raster::Header {
                    viewport: (2, 4),
                    ..header.clone()
                },
            ),
        ] {
            assert!(!accept_frame(
                &mut page,
                owner,
                generation,
                frame(header, 255)
            ));
        }
        assert!(page.frames.is_empty());
        assert!(accept_frame(
            &mut page,
            "owner",
            7,
            frame(header.clone(), 255)
        ));
        for serial in [1, 2] {
            let stale = frame(
                raster::Header {
                    serial,
                    ..header.clone()
                },
                0,
            );
            assert!(!accept_frame(&mut page, "owner", 7, stale));
        }
        assert_eq!(page.frames["sample"].1.bytes(), &[255; 32]);
        assert!(accept_frame(
            &mut page,
            "owner",
            7,
            frame(
                raster::Header {
                    serial: 3,
                    ..header
                },
                0
            )
        ));
        assert_eq!(page.frames["sample"].1.bytes(), &[0; 32]);
    }
}
