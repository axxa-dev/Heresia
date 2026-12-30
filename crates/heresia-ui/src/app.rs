//! Native workbench state and rules, independent of the toolkit: what is shown, what each action does, what is kept.
//! OS collection, file access and plugins never run here or in drawing code. The window that draws it is `crate::window`.
use crate::locale::{t, tr};
#[cfg(test)]
use crate::view;
use crate::{
    config::{Config, Workspace},
    hierarchy,
    jobs::{Client, Reply, Request},
    projection,
    view::Sort,
};
use heresia_core::{ExecutableReport, ProcessKey, Snapshot};
use lifecycle::UiEffects;
pub(crate) use lifecycle::start_services;
use sample_feed::Feed as Monitor;
use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) mod containers;
pub(crate) mod contextual_search;
pub(crate) mod demand;
pub(crate) mod demo;
pub(crate) mod details;
pub(crate) mod distribution;
pub(crate) mod extension_link;
pub(crate) mod graph_widget;
pub(crate) mod installed;
pub(crate) mod layout;
pub(crate) mod lifecycle;
pub(crate) mod navigation;
pub(crate) mod notice_panel;
pub(crate) mod notifications;
pub(crate) mod panel_link;
pub(crate) mod past;
pub(crate) mod performance;
pub(crate) mod performance_control;
pub(crate) mod plugin_control;
pub(crate) mod plugin_view;
pub(crate) mod preferences;
pub(crate) mod preferences_control;
pub(crate) mod process_actions;
pub(crate) mod process_view;
pub(crate) mod publishers;
pub(crate) mod sample_feed;
pub(crate) mod service_link;
pub(crate) mod service_view;
pub(crate) mod shortcuts;
pub(crate) mod window_target;
#[cfg(target_os = "linux")]
mod x_authority;

#[derive(Default)]
pub struct Services {
    pub monitor: Option<Arc<Monitor>>,
    pub detail_jobs: Option<Client>,
    pub jobs: Option<Client>,
    pub settings_jobs: Option<Client>,
    pub container_jobs: Option<Client>,
    pub installed_jobs: Option<Client>,
    pub history_jobs: Option<Client>,
    pub target_jobs: Option<Client>,
    pub projection: Option<projection::Client>,
    pub extensions: Option<heresia_app::desktop::Extensions>,
}

#[derive(Default)]
pub(crate) enum Inspection {
    #[default]
    Idle,
    Pending {
        hash: bool,
    },
    Report(ExecutableReport),
    Checksum(String),
    Failed(String),
}

#[derive(Default)]
pub(crate) struct InventoryView {
    pub(crate) sort: Option<(usize, bool)>,
    pub(crate) state: Option<String>,
}

/// How long a phone that nobody touches waits between two measurements, unless the person chose longer.
const RESTING_INTERVAL: Duration = Duration::from_secs(5);

/// Which right-click menu the shared "Customize menu…" popover arranges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum MenuLayoutKind {
    #[default]
    Process,
    Application,
}

impl InventoryView {
    pub(crate) fn matches(&self, state: &str) -> bool {
        self.state.as_deref().is_none_or(|value| value == state)
    }

    pub(crate) fn cycle_sort(&mut self, column: usize) {
        self.sort = match self.sort {
            Some((current, true)) if current == column => None,
            Some((current, false)) if current == column => Some((column, true)),
            _ => Some((column, false)),
        };
    }
}

impl Workbench {
    pub(crate) fn inventory_grid_mut(&mut self, workspace: Workspace) -> &mut InventoryView {
        match workspace {
            Workspace::Services => &mut self.service_state.grid,
            Workspace::Containers => &mut self.containers.grid,
            _ => unreachable!("only inventories provide this table"),
        }
    }
}

/// Whether windows can stand beside the Heresia window, attached to one of its sides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Beside {
    /// The desktop shows windows attached to this one: they are the window's to draw.
    pub hosted: bool,
    /// The window leaves room beside it: not while it fills the screen.
    pub room: bool,
}

impl Beside {
    pub(crate) fn stands(self) -> bool {
        self.hosted && self.room
    }
}

pub struct Workbench {
    pub(crate) config: Config,
    pub(crate) demo: bool,
    pub(crate) config_path: PathBuf,
    pub(crate) renderer: String,
    /// The graphics API the window reported when it was created (`Vulkan`, `OpenGL`, …).
    pub(crate) renderer_backend: Option<&'static str>,
    pub(crate) monitor: Option<Arc<Monitor>>,
    pub(crate) jobs: Option<Client>,
    pub(crate) detail_jobs: Option<Client>,
    pub(crate) publishers: publishers::State,
    pub(crate) demand: demand::State,
    pub(crate) settings_jobs: Option<Client>,
    pub(crate) container_jobs: Option<Client>,
    pub(crate) installed_jobs: Option<Client>,
    pub(crate) history_jobs: Option<Client>,
    pub(crate) target_jobs: Option<Client>,
    /// The screen as a target: what is being picked, and what the window is to do with the answer.
    pub(crate) window_target: window_target::State,
    /// What is shown of the past: the time the plots cover and the moment the Apps page lists.
    pub(crate) past: past::State,
    pub(crate) containers: containers::State,
    pub(crate) installed: installed::State,
    pub(crate) projection: Option<projection::Client>,
    pub(crate) pending_projection: Option<projection::Request>,
    pub(crate) projection_generation: u64,
    pub(crate) requested_sequence: u64,
    pub(crate) projecting: bool,
    #[cfg(test)]
    pub(crate) plugins: crate::plugin_host::Runtime,
    pub(crate) extensions: extension_link::Model,
    pub(crate) distribution: distribution::State,
    pub(crate) notifications: notifications::State,
    pub(crate) debug_trail: crate::diagnostics::trail::Trail,
    /// The languages of this device; none in the demo.
    pub(crate) languages: Option<Arc<heresia_app::languages::Languages>>,
    /// Crash capture of this window (`Config::crash_capture`); none in the demo.
    pub(crate) crash_capture: Option<crate::diagnostics::crash_watch::Controller>,
    pub(crate) diagnostic_reports:
        Option<Result<Vec<crate::diagnostics::crash_watch::Report>, String>>,
    pub(crate) diagnostic_reports_pending: bool,
    diagnostics_open: bool,
    pub(crate) plugin_permissions: plugin_control::State,
    pub(crate) plugin_ui: plugin_view::State,
    pub(crate) snapshot: Arc<Snapshot>,
    pub(crate) rows: Vec<usize>,
    pub(crate) depths: Vec<usize>,
    pub(crate) branches: Vec<bool>,
    pub(crate) siblings: Vec<hierarchy::Siblings>,
    pub(crate) apps: Vec<hierarchy::AppSource>,
    pub(crate) display_rows: Rc<Vec<hierarchy::DisplayRow>>,
    unfolded_display_rows: Rc<Vec<hierarchy::DisplayRow>>,
    pub(crate) collapsed_groups: [bool; hierarchy::Category::COUNT],
    pub(crate) collapsed: HashSet<ProcessKey>,
    pub(crate) expanded_apps: HashSet<String>,
    /// Applications collapsed while the process list is filtered; cleared when the filter changes.
    pub(crate) filter_collapsed_apps: HashSet<String>,
    /// Processes whose children were folded while the list is filtered; cleared when the filter changes.
    pub(crate) filter_collapsed: HashSet<ProcessKey>,
    pub(crate) search: String,
    pub(crate) process_status: Option<String>,
    pub(crate) queries: contextual_search::Queries,
    pub(crate) sort: Sort,
    pub(crate) descending: bool,
    pub(crate) selected: Option<ProcessKey>,
    /// The application group row selected by a click or a typed jump. It is shown selected only
    /// while no process is (`selected` above), because a group row is not a subject.
    pub(crate) selected_app: Option<String>,
    pub(crate) process_menu: Option<(ProcessKey, [f32; 2])>,
    pub(crate) menu_priority: Option<heresia_core::ProcessPriority>,
    menu_priority_request: u64,
    /// The application group menu: the application's identity and where the pointer was.
    pub(crate) app_menu: Option<(String, [f32; 2])>,
    pub(crate) launch_process: Option<process_view::LaunchDialog>,
    pub(crate) launched_process: Option<(ProcessKey, u64)>,
    pub(crate) pending_control: Option<process_actions::PendingControl>,
    /// The process keys a pending group action would touch; set only while `pending_control` is,
    /// so every confirmation path keeps working unchanged.
    pub(crate) pending_group: Option<process_actions::PendingGroup>,
    /// Which right-click menu the shared "Customize" popover arranges.
    pub(crate) menu_layout: MenuLayoutKind,
    pub(crate) shortcuts: shortcuts::State,
    pub(crate) recording_shortcut: Option<shortcuts::Slot>,
    /// Set when a row was selected by right-click: the selection exists for the menu only.
    pub(crate) inspector_suppressed: bool,
    pub(crate) shortcut_error: Option<String>,
    pub(crate) details: details::State,
    /// Whether a pinned measurement can be detached into a window of its own here: where that window can stand.
    pub(crate) graphs_widget: bool,
    /// Whether windows can stand beside this one.
    pub(crate) beside: Beside,
    /// Where the graph widgets stand, as they say.
    pub(crate) graph_widgets: graph_widget::State,
    /// What the processes and applications measured over the last samples.
    pub(crate) recent: heresia_core::history::Recent,
    pub(crate) service_state: service_view::State,
    pub(crate) service_links: service_link::State,
    pub(crate) performance_state: performance::State,
    pub(crate) performance_control: performance_control::State,
    pub(crate) settings_section: preferences::Section,
    pub(crate) settings_open: bool,
    pub(crate) settings_saving: bool,
    pub(crate) preferences_control: preferences_control::State,
    pub(crate) device_sidebar: Option<bool>,
    pub(crate) selected_plugin_device: Option<String>,
    pub(crate) edit_devices: bool,
    pub(crate) pending_workspace: Option<Workspace>,
    pub(crate) workspace_saves: usize,
    pub(crate) close_after_workspace: bool,
    pub(crate) paused: bool,
    pub(crate) window_hidden: bool,
    pub(crate) refresh_after: Option<u64>,
    pub(crate) inspect_path: String,
    pub(crate) inspection: Inspection,
    pub(crate) busy: bool,
    pub(crate) status: String,
    pub(crate) started: Instant,
    pub(crate) smoke: Option<Duration>,
    pub(crate) first_ui_ms: Option<f64>,
    /// When the first sample with processes reached the window (smoke timing).
    pub(crate) first_content_ms: Option<f64>,
    /// How many times the whole window was built (smoke timing).
    pub(crate) ui_builds: u64,
    pub(crate) frame_times: VecDeque<f64>,
}
impl Workbench {
    pub fn new(
        config: Config,
        path: PathBuf,
        renderer: String,
        services: Services,
        smoke: Option<Duration>,
    ) -> Self {
        let device_sidebar = if config.last_workspace == Workspace::Resources {
            Some(true)
        } else {
            config.hardware_panel_open
        };
        Self {
            preferences_control: preferences_control::State::new(&config),
            config,
            demo: false,
            config_path: path,
            renderer,
            renderer_backend: None,
            monitor: services.monitor,
            jobs: services.jobs,
            projection: services.projection,
            detail_jobs: services.detail_jobs,
            publishers: publishers::State::default(),
            settings_jobs: services.settings_jobs,
            container_jobs: services.container_jobs,
            installed_jobs: services.installed_jobs,
            history_jobs: services.history_jobs,
            target_jobs: services.target_jobs,
            window_target: window_target::State::default(),
            past: past::State::default(),
            containers: containers::State::default(),
            installed: installed::State::default(),
            pending_projection: None,
            projection_generation: 0,
            requested_sequence: 0,
            projecting: false,
            #[cfg(test)]
            plugins: crate::plugin_host::Runtime::default(),
            extensions: extension_link::Model::new(services.extensions),
            distribution: distribution::State::default(),
            notifications: notifications::State::default(),
            debug_trail: crate::diagnostics::trail::Trail::default(),
            languages: None,
            crash_capture: None,
            diagnostic_reports: None,
            diagnostic_reports_pending: false,
            diagnostics_open: false,
            plugin_permissions: plugin_control::State::default(),
            plugin_ui: plugin_view::State::default(),
            demand: demand::State::default(),
            snapshot: Arc::new(Snapshot::default()),
            rows: Vec::new(),
            depths: Vec::new(),
            branches: Vec::new(),
            siblings: Vec::new(),
            apps: Vec::new(),
            unfolded_display_rows: Rc::default(),
            collapsed_groups: [false; hierarchy::Category::COUNT],
            display_rows: Rc::default(),
            collapsed: HashSet::new(),
            expanded_apps: HashSet::new(),
            filter_collapsed_apps: HashSet::new(),
            filter_collapsed: HashSet::new(),
            search: String::new(),
            queries: contextual_search::Queries::default(),
            process_status: None,
            sort: Sort::Manual,
            descending: false,
            selected: None,
            selected_app: None,
            process_menu: None,
            menu_priority: None,
            menu_priority_request: 0,
            app_menu: None,
            launch_process: None,
            launched_process: None,
            pending_control: None,
            pending_group: None,
            menu_layout: MenuLayoutKind::Process,
            shortcuts: shortcuts::State::default(),
            recording_shortcut: None,
            inspector_suppressed: false,
            shortcut_error: None,
            details: details::State::default(),
            graphs_widget: false,
            beside: Beside::default(),
            graph_widgets: graph_widget::State::default(),
            recent: heresia_core::history::Recent::default(),
            service_state: service_view::State::default(),
            service_links: service_link::State::default(),
            performance_state: performance::State::default(),
            performance_control: performance_control::State::default(),
            settings_section: preferences::Section::default(),
            settings_open: false,
            settings_saving: false,
            device_sidebar,
            selected_plugin_device: None,
            edit_devices: false,
            pending_workspace: None,
            workspace_saves: 0,
            close_after_workspace: false,
            paused: false,
            window_hidden: false,
            refresh_after: None,
            inspect_path: String::new(),
            inspection: Inspection::default(),
            busy: false,
            status: String::new(),
            started: Instant::now(),
            smoke,
            first_ui_ms: None,
            first_content_ms: None,
            ui_builds: 0,
            frame_times: VecDeque::with_capacity(240),
        }
    }
    #[cfg(test)]
    pub fn set_snapshot(&mut self, snapshot: Snapshot) {
        self.project_snapshot(Arc::new(snapshot));
    }
    pub(crate) fn reindex(&mut self) {
        if !self.search.trim().is_empty() {
            self.collapsed_groups.fill(false);
        }
        self.project_snapshot(self.raw_snapshot());
    }
    pub(crate) fn project_snapshot(&mut self, snapshot: Arc<Snapshot>) -> bool {
        let snapshot = self.join_services(snapshot);
        if !self.collapsed.is_empty() {
            // The default layout has no individually collapsed processes. Avoid
            // indexing the entire snapshot on every refresh just to retain none.
            let live: HashSet<_> = snapshot
                .processes
                .iter()
                .map(|process| process.key)
                .collect();
            self.collapsed.retain(|key| live.contains(key));
        }
        if !self.filter_collapsed.is_empty() {
            let live: HashSet<_> = snapshot
                .processes
                .iter()
                .map(|process| process.key)
                .collect();
            self.filter_collapsed.retain(|key| live.contains(key));
        }
        if !self.expanded_apps.is_empty() {
            let active: HashSet<_> = snapshot
                .applications
                .entries
                .iter()
                .map(|app| app.id.as_str())
                .collect();
            self.expanded_apps.retain(|id| active.contains(id.as_str()));
        }
        if !self.filter_collapsed_apps.is_empty() {
            let active: HashSet<_> = snapshot
                .applications
                .entries
                .iter()
                .map(|app| app.id.as_str())
                .collect();
            self.filter_collapsed_apps
                .retain(|id| active.contains(id.as_str()));
        }
        self.requested_sequence = snapshot.sequence;
        self.projection_generation = self.projection_generation.wrapping_add(1);
        let request = projection::Request {
            generation: self.projection_generation,
            snapshot,
            search: self.search.clone(),
            status: self.process_status.clone(),
            sort: self.sort,
            descending: self.descending,
            collapsed: self.collapsed.clone(),
            tree: self.config.tree_view,
            order: if self.sort == Sort::Manual {
                self.config
                    .process_row_order
                    .get(self.config.tree_view)
                    .clone()
            } else {
                Vec::new()
            },
        };
        if self.projection.is_some() {
            self.pending_projection = Some(request);
            self.projecting = true;
            self.pump_projection()
        } else {
            self.accept_projection(projection::project(request))
        }
    }
    fn pump_projection(&mut self) -> bool {
        if let Some(client) = &self.projection {
            client.try_submit(&mut self.pending_projection);
            if let Some(completion) = client.take()
                && completion.generation == self.projection_generation
            {
                self.projecting = false;
                return self.accept_projection(completion);
            }
        }
        false
    }
    fn accept_projection(&mut self, completion: projection::Completion) -> bool {
        if Arc::ptr_eq(&self.snapshot, &completion.snapshot)
            && self.rows == completion.rows
            && self.depths == completion.depths
            && self.branches == completion.branches
            && self.siblings == completion.siblings
            && self.apps == completion.apps
            && *self.unfolded_display_rows == completion.display
        {
            let visible = self.visible_process_groups();
            if self.display_rows == visible {
                return false;
            }
            self.display_rows = visible;
            return true;
        }
        if self.selected.is_some_and(|key| {
            !completion
                .snapshot
                .processes
                .iter()
                .any(|row| row.key == key)
        }) {
            self.selected = None;
        }
        self.record_sample(&completion.snapshot);
        self.snapshot = completion.snapshot;
        if self.first_content_ms.is_none() && !self.snapshot.processes.is_empty() {
            self.first_content_ms = Some(self.started.elapsed().as_secs_f64() * 1000.);
        }
        self.rows = completion.rows;
        self.depths = completion.depths;
        self.branches = completion.branches;
        self.siblings = completion.siblings;
        self.apps = completion.apps;
        self.unfolded_display_rows = Rc::new(completion.display);
        self.rebuild_display_rows();
        if let Some((key, before)) = self.launched_process
            && self.snapshot.sequence > before
        {
            self.launched_process = None;
            if self.snapshot.processes.iter().any(|row| row.key == key) {
                self.selected = Some(key);
                self.config.show_details = true;
                self.inspector_suppressed = false;
                self.details.tab = details::Tab::Overview;
            }
        }
        true
    }

    fn rebuild_display_rows(&mut self) {
        self.display_rows = self.visible_process_groups();
    }

    fn visible_process_groups(&self) -> Rc<Vec<hierarchy::DisplayRow>> {
        let all = &self.unfolded_display_rows;
        let applications = &self.snapshot.applications.entries;
        let folded = self.filtering_processes() && !self.filter_collapsed.is_empty();
        if !folded
            && !self.collapsed_groups.contains(&true)
            && applications
                .iter()
                .all(|app| self.application_expanded(&app.id))
        {
            return Rc::clone(all);
        }
        let mut visible =
            process_view::visible_groups(all, self.collapsed_groups, applications, |id| {
                self.application_expanded(id)
            });
        if folded {
            visible = process_view::fold_branches(&visible, &self.depths, |row| {
                self.rows
                    .get(row)
                    .and_then(|&index| self.snapshot.processes.get(index))
                    .is_some_and(|process| self.filter_collapsed.contains(&process.key))
            });
        }
        if visible.len() == all.len() {
            Rc::clone(all)
        } else {
            Rc::new(visible)
        }
    }
    fn record_sample(&mut self, snapshot: &Snapshot) {
        if snapshot.sequence == self.snapshot.sequence {
            return;
        }
        // Demos and headless layouts have no live system feed.
        if self.monitor.is_none() {
            self.performance_state.refresh(snapshot);
        }
        let keep = self.history_kept();
        self.recent.record(snapshot, keep);
        self.record_service_history(snapshot);
    }
    pub(crate) fn set_window_hidden(&mut self, hidden: bool) -> bool {
        if self.window_hidden == hidden {
            return false;
        }
        self.window_hidden = hidden;
        if let Some(monitor) = &self.monitor {
            monitor.set_sampling_mode(self.sampling_mode());
            // A phone sleeps: nothing is asked for a window that is not on its screen.
            #[cfg(target_os = "android")]
            monitor.set_periodic(!hidden && !self.paused);
        }
        true
    }

    /// How often to measure: as often as the person chose, and on a phone that nobody touches as seldom as
    /// [`RESTING_INTERVAL`], for its battery. Graphs are watched without a touch, so their page keeps its pace.
    pub(crate) fn rhythm(&self, touched: bool) -> Duration {
        let chosen = Duration::from_millis(self.config.interval_ms);
        let graphs = !self.settings_open && self.config.last_workspace == Workspace::Resources;
        if touched || graphs {
            chosen
        } else {
            chosen.max(RESTING_INTERVAL)
        }
    }

    pub(crate) fn toggle_pause(&mut self) {
        self.paused = !self.paused;
        if let Some(monitor) = &self.monitor {
            monitor.set_periodic(!self.paused);
        }
        if self.paused {
            self.projection_generation = self.projection_generation.wrapping_add(1);
            self.pending_projection = None;
            self.requested_sequence = self.snapshot.sequence;
            self.projecting = false;
        } else {
            self.reindex();
        }
    }
    pub(crate) fn request_manual_refresh(&mut self) {
        if let Some(monitor) = &self.monitor {
            let sequence = monitor
                .latest()
                .map_or(self.requested_sequence, |snapshot| snapshot.sequence);
            if monitor.request_refresh() {
                self.refresh_after = Some(sequence);
            } else {
                self.status = t!("Sampler is busy; retry refresh.").into();
            }
        }
    }
    pub(crate) fn send(&mut self, request: Request) {
        let inspection = match &request {
            Request::Inspect(_) => Some(false),
            Request::Hash(_) => Some(true),
            _ => None,
        };
        let save_preferences = matches!(&request, Request::Save(..));
        let passive = matches!(
            &request,
            Request::SaveNavigation(..)
                | Request::Save(..)
                | Request::PerformanceLoad(..)
                | Request::PerformanceApply { .. }
                | Request::Services(..)
        );
        let client = if matches!(
            &request,
            Request::Save(..)
                | Request::SaveNavigation(..)
                | Request::PerformanceLoad(..)
                | Request::PerformanceApply { .. }
        ) {
            &self.settings_jobs
        } else {
            &self.jobs
        };
        let failure = if let Some(client) = client {
            match client.sender.try_send(request) {
                Ok(()) => {
                    if save_preferences {
                        self.settings_saving = true;
                        self.status = t!("Saving preferences…").into();
                    }
                    if !passive {
                        self.busy = true;
                        self.status = t!("Working in background…").into();
                    }
                    if let Some(hash) = inspection {
                        self.inspection = Inspection::Pending { hash };
                    }
                    return;
                }
                Err(_) => {
                    t!(
                        "Background worker is busy or unavailable. Retry after the current operation."
                    )
                }
            }
        } else {
            t!("Background operations are unavailable in this session.")
        };
        self.status = failure.into();
        if inspection.is_some() {
            self.inspection = Inspection::Failed(failure.into());
        }
    }
    pub(crate) fn poll_sample(&mut self) -> bool {
        let (inventory, system) = self.monitor.as_deref().map_or((None, None), Monitor::feeds);
        let inventory = inventory.filter(|sample| {
            let sequence = sample.snapshot.sequence;
            sequence != self.requested_sequence
                && (!self.paused || self.refresh_after.is_some_and(|before| sequence > before))
        });
        // Manual refresh is the only feed that advances Performance while paused.
        // Keep the catalog and its originating measurement together when the reader advances.
        let telemetry = if self.paused {
            inventory.as_ref()
        } else {
            system.as_ref()
        };
        let mut redraw_system_only = false;
        if let Some(sample) = telemetry
            && sample.catalog.sequence > self.performance_state.model.catalog().sequence
        {
            self.performance_state
                .model
                .accept_catalog(Arc::clone(&sample.catalog));
            redraw_system_only =
                !self.window_hidden && sample.snapshot.process_interval_millis().is_none();
        }
        let projection_changed = if let Some(sample) = inventory {
            let snapshot = sample.snapshot;
            if self
                .refresh_after
                .is_some_and(|sequence| snapshot.sequence > sequence)
            {
                self.refresh_after = None;
            }
            self.project_snapshot(snapshot)
        } else {
            self.pump_projection()
        };
        projection_changed || redraw_system_only
    }

    pub(crate) fn poll(&mut self) -> bool {
        self.poll_sample();
        let details = self.drain_replies(
            |app| app.detail_jobs.as_ref(),
            |app, reply| match reply {
                Reply::Publisher(key, result) => app.publisher_received(key, result),
                Reply::ProcessDetails(key, kind, result) => {
                    app.accept_process_details(key, kind, result);
                }
                reply @ Reply::ProcessPriority(..) => app.accept_job_reply(reply),
                Reply::ServiceDetails(id, result) => app.service_links.accept_details(id, result),
                Reply::ServiceExecutables(scope, result) => {
                    app.service_links.accept_executables(scope, result)
                }
                _ => {}
            },
            Self::detail_worker_disconnected,
        );
        let settings = self.drain_replies(
            |app| app.settings_jobs.as_ref(),
            Self::accept_job_reply,
            |app| {
                app.settings_jobs = None;
                app.preferences_disconnected();
                app.performance_worker_disconnected();
                if app.diagnostic_reports_pending {
                    app.diagnostic_reports_pending = false;
                    app.diagnostic_reports =
                        Some(Err(t!("The diagnostics worker has stopped.").into()));
                }
                app.pending_workspace = None;
                app.workspace_saves = 0;
                app.settings_saving = false;
                app.status =
                    t!("Settings worker disconnected; the latest changes may not be saved.").into();
            },
        );
        let jobs = self.drain_replies(
            |app| app.jobs.as_ref(),
            Self::accept_job_reply,
            |app| {
                app.jobs = None;
                app.busy = false;
                if let Some(dialog) = &mut app.launch_process
                    && dialog.running
                {
                    dialog.running = false;
                    dialog.error = Some(t!("The worker disconnected. Verify whether the process started before retrying.").into());
                }
                app.status =
                    t!("Background worker disconnected; no operation is still running.").into();
                if matches!(app.inspection, Inspection::Pending { .. }) {
                    app.inspection = Inspection::Failed(app.status.clone());
                }
                app.service_state.unavailable();
            },
        );
        details || settings || jobs
    }

    fn drain_replies(
        &mut self,
        worker: impl Fn(&Self) -> Option<&Client>,
        accept: impl Fn(&mut Self, Reply),
        disconnected: impl FnOnce(&mut Self),
    ) -> bool {
        use std::sync::mpsc::TryRecvError;
        const PER_WORKER_BUDGET: usize = 8;
        for _ in 0..PER_WORKER_BUDGET {
            match worker(self).map(|client| client.replies.try_recv()) {
                Some(Ok(reply)) => accept(self, reply),
                Some(Err(TryRecvError::Disconnected)) => {
                    disconnected(self);
                    return false;
                }
                None | Some(Err(TryRecvError::Empty)) => return false,
            }
        }
        // A wake represents readiness, not one reply. Re-arm if we could not
        // prove the queue empty without exceeding this turn's work budget.
        true
    }

    fn accept_job_reply(&mut self, reply: Reply) {
        if matches!(&reply, Reply::Saved(_)) {
            self.settings_saving = false;
        }
        if !matches!(
            &reply,
            Reply::NavigationSaved(_)
                | Reply::Saved(_)
                | Reply::PerformanceLoaded(_)
                | Reply::PerformanceApplied(..)
                | Reply::Services(..)
                | Reply::ProcessPriority(..)
                | Reply::ServiceDetails(..)
                | Reply::ServiceExecutables(..)
                | Reply::DiagnosticReports(_)
        ) {
            self.busy = false;
        }
        match reply {
            Reply::Services(scope, result) => {
                self.service_state.accept(scope, result);
                self.services_listed();
            }
            Reply::ServiceDetails(id, result) => self.service_links.accept_details(id, result),
            Reply::ServiceExecutables(scope, result) => {
                self.service_links.accept_executables(scope, result)
            }
            Reply::ProcessLaunched(result) => self.process_launched(result),
            Reply::ProcessControlled(action, result) => self.process_controlled(action, result),
            Reply::ProcessesControlled(action, named, result) => {
                self.processes_controlled(action, named, result)
            }
            Reply::ProcessPriority(key, request, priority) => {
                if self.menu_priority_request == request
                    && self
                        .process_menu
                        .is_some_and(|(selected, _)| selected == key)
                {
                    self.menu_priority = priority;
                }
            }
            Reply::PrioritySet(result) => {
                self.status = match result {
                    Ok(()) => t!("Priority changed.").into(),
                    Err(error) => error,
                };
            }
            Reply::ServiceControlled(scope, action, result) => {
                self.report_control(crate::diagnostics::trail::Event::ServiceControlFinished(
                    result.is_ok(),
                ));
                self.status = match result {
                    Ok(()) => t!("Service: {action} done.", action = tr(action.label())),
                    Err(error) => error,
                };
                self.send(Request::Services(scope));
            }
            Reply::PerformanceLoaded(result) => self.performance_loaded(result),
            Reply::PerformanceApplied(generation, result) => {
                self.performance_applied(generation, result)
            }
            Reply::NavigationSaved(result) => {
                self.workspace_saves = self.workspace_saves.saturating_sub(1);
                if let Err(error) = result {
                    self.status = error;
                    self.close_after_workspace = false;
                }
            }
            Reply::Publisher(key, result) => self.publisher_received(key, result),
            Reply::ProcessDetails(key, kind, result) => {
                self.accept_process_details(key, kind, result)
            }
            Reply::Inspected(Ok(report)) => {
                self.inspection = Inspection::Report(report);
                self.status =
                    t!("Local inspection complete. Absence of findings is not a clean verdict.")
                        .into();
            }
            Reply::Inspected(Err(error)) | Reply::Hashed(Err(error)) => {
                self.inspection = Inspection::Failed(error);
                self.status = t!("File inspection operation failed.").into();
            }
            Reply::Hashed(Ok(hash)) => {
                self.inspection = Inspection::Checksum(hash);
                self.status = t!("Checksum ready.").into();
            }
            Reply::Saved(result) => self.preferences_saved(result),
            Reply::DiagnosticReports(result) => {
                self.diagnostic_reports_pending = false;
                self.diagnostic_reports = Some(result);
            }
            Reply::Containers(_) => unreachable!("container replies have a dedicated worker"),
            Reply::Installed(_) => unreachable!("installed replies have a dedicated worker"),
            reply @ (Reply::History(..)
            | Reply::HistoryStatus(_)
            | Reply::RecordingService(_)
            | Reply::OwnerService(_)) => self.accept_history_reply(reply),
            // A pick has a worker of its own; one that arrives here was not asked for.
            Reply::CurrentWindow(..)
            | Reply::WindowReach(_)
            | Reply::WindowPicked(..)
            | Reply::WindowGivenUp => {}
        }
    }
    pub(crate) fn can_inspect(&self) -> bool {
        !self.busy && !matches!(self.inspection, Inspection::Pending { .. })
    }

    pub(crate) fn open_executable(&mut self, ctx: &impl UiEffects, path: PathBuf, hash: bool) {
        if !self.can_inspect() {
            return;
        }
        self.inspect_path = path.display().to_string();
        self.send(if hash {
            Request::Hash(path)
        } else {
            Request::Inspect(path)
        });
        self.switch_workspace(ctx, Workspace::Inspect);
    }
    pub fn timing(&self) -> serde_json::Value {
        let mut samples: Vec<_> = self.frame_times.iter().copied().collect();
        samples.sort_by(f64::total_cmp);
        serde_json::json!({
            "first_ui_cpu_completion_ms":self.first_ui_ms,
            "first_content_ms":self.first_content_ms,
            "ui_builds":self.ui_builds,
            "ui_cpu_p99_ms":samples.get(samples.len().saturating_sub(1)*99/100),
            "frames":samples.len(),"snapshot_sequence":self.snapshot.sequence,
            "note":t!("CPU UI construction only; not input latency or GPU presentation"),
            "ui_state":{
                "workspace":self.config.last_workspace,"settings_open":self.settings_open,
                "scale":self.config.scale,"dark":self.config.dark,
                "inspector_visible":self.config.show_details&&!self.inspector_suppressed&&self.selected.is_some()&&!self.settings_open&&self.config.last_workspace==Workspace::Processes,
                "apps":self.snapshot.applications.entries.len(),
                "application_icons":self.snapshot.applications.entries.iter().filter(|app|app.icon.is_some()).count() + self.snapshot.applications.window_icons.len(),
                "collapsed_groups":self.collapsed_groups,
                "container_rows":self.containers.rows.len(),
                "container_engines":self.containers.connected,
                "demo":self.demo,
                "notices":self.notifications.entries().len(),
                "history_span":self.past.span.label(),
                "history_traces":self.past.answer().map_or(0,|answer|answer.traces.len()),
                "history_gaps":self.past.answer().map_or(0,|answer|answer.gaps.len()),
                "past_interval":self.past.moment.is_some_and(|moment|moment.is_interval()),
                "past_rows":self.past.people.as_ref().and_then(|(_,past)|past.as_ref()).map_or(0,|past|past.rows.len()),
                "plugins_running":self.extension_view().workers().into_iter().map(|(id, _, _)| id).collect::<Vec<_>>(),
                "plugin_workspaces":self.extension_view().items(heresia_api::api::Placement::Workspace).iter().map(|(plugin,item)|crate::plugin_host::reference(plugin,&item.id)).collect::<Vec<_>>(),
                "plugin_columns_filled":self.extension_view().cell_count(),
                "selected_metadata_ready":self.details.general.as_ref().is_some_and(|(key,_)|Some(*key)==self.selected),
                "selected_publisher_available":self.details.general.as_ref().is_some_and(|(key,general)|Some(*key)==self.selected&&general.publisher.is_some()),
            }
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_file_operation_replaces_the_previous_checksum_with_its_failure() {
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services::default(),
            None,
        );
        app.inspection = Inspection::Checksum("a".repeat(64));
        app.open_executable(
            &lifecycle::TestWindow,
            PathBuf::from("different-executable"),
            true,
        );
        assert!(matches!(app.inspection, Inspection::Failed(_)));
        assert!(app.can_inspect());
    }
}

#[cfg(test)]
mod projection_tests {
    use super::*;

    #[test]
    fn only_changed_sample_or_visible_layout_marks_projection_dirty() {
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services::default(),
            None,
        );
        let snapshot = Arc::new(view::synthetic(3));
        assert!(app.project_snapshot(Arc::clone(&snapshot)));
        assert!(!app.project_snapshot(Arc::clone(&snapshot)));
        assert!(!app.poll_sample());

        app.sort = Sort::Name;
        app.descending = true;
        assert!(app.project_snapshot(Arc::clone(&snapshot)));
        assert_eq!(app.rows, [2, 1, 0]);
        assert!(!app.project_snapshot(Arc::clone(&snapshot)));

        let original_rows = app.display_rows.len();
        assert!(Rc::ptr_eq(&app.display_rows, &app.unfolded_display_rows));
        app.collapsed_groups.fill(true);
        assert!(app.project_snapshot(Arc::clone(&snapshot)));
        assert!(app.display_rows.len() < original_rows);
        assert!(!Rc::ptr_eq(&app.display_rows, &app.unfolded_display_rows));
        assert!(!app.project_snapshot(Arc::clone(&snapshot)));
        app.collapsed_groups.fill(false);
        assert!(app.project_snapshot(snapshot));
        assert_eq!(app.display_rows.len(), original_rows);
        assert!(Rc::ptr_eq(&app.display_rows, &app.unfolded_display_rows));
    }

    #[test]
    fn worker_results_keep_rows_and_snapshot_together() {
        let (runtime, client) = projection::Runtime::start(Arc::new(|| {})).unwrap();
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services {
                projection: Some(client),
                ..Services::default()
            },
            None,
        );
        let mut first = view::synthetic(100);
        first.sequence = 10;
        app.set_snapshot(first);
        let accepted_before = app
            .performance_state
            .model
            .history("cpu/utilization")
            .map_or(0, VecDeque::len);
        let mut second = view::synthetic(3);
        second.sequence = 11;
        app.set_snapshot(second);
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.projecting {
            app.pump_projection();
            assert!(Instant::now() < deadline, "projection did not complete");
            std::thread::yield_now();
        }
        assert_eq!(app.snapshot.sequence, 11);
        assert_eq!(app.rows.len(), 3);
        assert!(
            app.rows
                .iter()
                .all(|index| *index < app.snapshot.processes.len())
        );
        assert_eq!(
            app.performance_state
                .model
                .history("cpu/utilization")
                .map_or(0, VecDeque::len),
            accepted_before + 1
        );
        drop(app);
        drop(runtime);
    }

    #[test]
    fn pause_keeps_frozen_snapshot_when_filter_changes() {
        let monitor =
            Arc::new(Monitor::start(Duration::from_millis(250), Arc::new(|| {})).unwrap());
        let deadline = Instant::now() + Duration::from_secs(5);
        while monitor.latest().is_none() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services {
                monitor: Some(Arc::clone(&monitor)),
                ..Services::default()
            },
            None,
        );
        let mut frozen = view::synthetic(3);
        frozen.sequence = 1234;
        app.set_snapshot(frozen);
        app.toggle_pause();
        app.search = "2".into();
        app.reindex();
        app.poll();
        assert_eq!(app.snapshot.sequence, 1234);
        assert_eq!(app.rows, [1]);
        drop(app);
        drop(monitor);
    }
}

#[cfg(test)]
mod control_tests {
    use super::*;

    fn wait_for(app: &mut Workbench, after: u64) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.snapshot.sequence <= after {
            app.poll();
            assert!(Instant::now() < deadline, "manual refresh did not publish");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn manual_refresh_advances_exactly_one_snapshot_while_paused() {
        let monitor = Arc::new(Monitor::start(Duration::from_secs(60), Arc::new(|| {})).unwrap());
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services {
                monitor: Some(Arc::clone(&monitor)),
                ..Services::default()
            },
            None,
        );
        wait_for(&mut app, 0);
        app.toggle_pause();
        let before = app.snapshot.sequence;
        app.request_manual_refresh();
        wait_for(&mut app, before);
        assert!(app.paused);
        assert!(app.refresh_after.is_none());
        let refreshed = app.snapshot.sequence;
        assert!(monitor.request_refresh());
        let deadline = Instant::now() + Duration::from_secs(10);
        while monitor
            .latest()
            .is_none_or(|snapshot| snapshot.sequence <= refreshed)
        {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        app.poll();
        assert_eq!(app.snapshot.sequence, refreshed);
        drop(app);
        drop(monitor);
    }

    #[test]
    fn disconnected_general_worker_does_not_leave_controls_permanently_busy() {
        let (sender, _requests) = std::sync::mpsc::sync_channel(2);
        let (replies, receiver) = std::sync::mpsc::sync_channel(2);
        drop(replies);
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services {
                jobs: Some(Client {
                    sender,
                    replies: receiver,
                }),
                ..Default::default()
            },
            None,
        );
        app.busy = true;
        app.poll();
        assert!(!app.busy);
        assert!(app.jobs.is_none());
    }

    #[test]
    fn disconnected_settings_worker_releases_close_wait() {
        let (sender, _requests) = std::sync::mpsc::sync_channel(2);
        let (replies, receiver) = std::sync::mpsc::sync_channel(2);
        drop(replies);
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services {
                settings_jobs: Some(Client {
                    sender,
                    replies: receiver,
                }),
                ..Services::default()
            },
            None,
        );
        app.workspace_saves = 1;
        app.close_after_workspace = true;
        app.pending_workspace = Some(Workspace::Resources);
        app.poll();
        assert_eq!(app.workspace_saves, 0);
        assert!(app.pending_workspace.is_none());
        assert!(app.settings_jobs.is_none());
        assert!(app.close_after_workspace);
    }
}
