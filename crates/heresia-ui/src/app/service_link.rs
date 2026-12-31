//! Services, the processes that run them and the applications they belong to, as the window
//! shows them.
//!
//! The join itself is a pure function in `heresia_core::service_link`. This module keeps what
//! the window needs between frames: the join of the current sample, the on-demand reads of the
//! service manager and the owner's decisions. The service manager is asked only while a
//! service, or an application or process that runs one, is on screen: never while hidden.
use super::*;
use crate::config::ProcessMetric;
use crate::locale::t;
use heresia_core::{
    LinkSource, LinkState, LinkedService, ServiceDetails, ServiceId, ServiceMap, ServiceRow,
    ServiceScope, Suggestion, performance::Sample,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// A read of one service stays current this long while the service is shown.
const DETAILS_FRESH: Duration = Duration::from_secs(5);
/// What each service runs changes rarely.
const EXECUTABLES_FRESH: Duration = Duration::from_secs(60);
const HISTORY: usize = 60;

struct Read<T> {
    result: Result<T, String>,
    at: Instant,
}

impl<T> Read<T> {
    fn fresh(&self, within: Duration) -> bool {
        self.at.elapsed() < within
    }
}

/// What is on screen that needs the service manager.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub details: Vec<ServiceId>,
    pub executables: Vec<ServiceScope>,
}

/// The owner's decision about an application and a service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Confirm,
    Dismiss,
    Unlink,
}

/// Total CPU and memory of a service's processes at one sample.
#[derive(Clone, Copy)]
struct Total {
    time_millis: u64,
    cpu: Option<f64>,
    memory: Option<f64>,
}

struct History {
    id: ServiceId,
    sequence: u64,
    samples: VecDeque<Total>,
}

#[derive(Default)]
pub(crate) struct State {
    /// The sample as the sampler delivered it: joins are always planned from this, so that
    /// unlinking takes a process out of its group again.
    raw: Option<Arc<Snapshot>>,
    /// The joined sample for `raw` at `generation`, so repeated projections keep one `Arc`.
    joined: Option<(Arc<Snapshot>, u64, Arc<Snapshot>)>,
    generation: u64,
    map: ServiceMap,
    details: HashMap<ServiceId, Read<ServiceDetails>>,
    executables: HashMap<ServiceScope, Read<Vec<(ServiceId, PathBuf)>>>,
    pending_details: Option<ServiceId>,
    pending_executables: Option<ServiceScope>,
    history: Option<History>,
}

impl State {
    pub(crate) fn details(&self, id: &ServiceId) -> Option<&Result<ServiceDetails, String>> {
        self.details.get(id).map(|read| &read.result)
    }

    /// The manager no longer knows this unit.
    pub(crate) fn unit_gone(&self, id: &ServiceId) -> bool {
        matches!(self.details(id), Some(Err(error)) if error == heresia_core::SERVICE_UNKNOWN)
    }

    pub(crate) fn executable_of(&self, id: &ServiceId) -> Option<&Path> {
        let Some(Read {
            result: Ok(table), ..
        }) = self.executables.get(&id.scope)
        else {
            return None;
        };
        table
            .iter()
            .find(|(known, _)| known == id)
            .map(|(_, path)| path.as_path())
    }

    pub(crate) fn accept_details(&mut self, id: ServiceId, result: Result<ServiceDetails, String>) {
        if self.pending_details.as_ref() == Some(&id) {
            self.pending_details = None;
        }
        self.details.insert(
            id,
            Read {
                result,
                at: Instant::now(),
            },
        );
    }

    pub(crate) fn accept_executables(
        &mut self,
        scope: ServiceScope,
        result: Result<Vec<(String, PathBuf)>, String>,
    ) {
        if self.pending_executables == Some(scope) {
            self.pending_executables = None;
        }
        let result = result.map(|table| {
            table
                .into_iter()
                .map(|(name, path)| (ServiceId { scope, name }, path))
                .collect()
        });
        self.executables.insert(
            scope,
            Read {
                result,
                at: Instant::now(),
            },
        );
    }

    /// A control action finished: what the manager reports has changed.
    pub(crate) fn forget(&mut self, scope: ServiceScope) {
        self.details.retain(|id, _| id.scope != scope);
    }

    pub(crate) fn disconnected(&mut self) {
        self.pending_details = None;
        self.pending_executables = None;
    }

    /// Aggregate history of the shown service, oldest first.
    pub(crate) fn history(&self, id: &ServiceId, metric: ProcessMetric) -> Vec<Sample> {
        self.history
            .as_ref()
            .filter(|history| &history.id == id)
            .into_iter()
            .flat_map(|history| &history.samples)
            .map(|total| Sample {
                time_millis: total.time_millis,
                value: match metric {
                    ProcessMetric::Cpu => total.cpu,
                    ProcessMetric::Memory => total.memory,
                    _ => None,
                },
            })
            .collect()
    }

    fn record(&mut self, snapshot: &Snapshot, shown: Option<&ServiceId>) {
        let Some(id) = shown else {
            self.history = None;
            return;
        };
        if self
            .history
            .as_ref()
            .is_some_and(|history| &history.id == id && history.sequence == snapshot.sequence)
        {
            return;
        }
        let members = self.map.members(id);
        let mut cpu = 0.;
        let mut memory = 0.;
        let mut measured = false;
        for process in &snapshot.processes {
            if members.binary_search(&process.key).is_ok() {
                cpu += f64::from(process.cpu_percent);
                if let Some(bytes) = process.memory_bytes {
                    memory += bytes as f64;
                    measured = true;
                }
            }
        }
        let history = self.history.get_or_insert_with(|| History {
            id: id.clone(),
            sequence: snapshot.sequence,
            samples: VecDeque::with_capacity(HISTORY),
        });
        if &history.id != id {
            history.id = id.clone();
            history.samples.clear();
        }
        if history
            .samples
            .back()
            .is_some_and(|last| last.time_millis > snapshot.unix_millis)
        {
            history.samples.clear();
        }
        history.sequence = snapshot.sequence;
        if history.samples.len() == HISTORY {
            history.samples.pop_front();
        }
        let mut time_millis = snapshot.unix_millis;
        if let Some(previous) = history.samples.back() {
            time_millis = time_millis.max(previous.time_millis.saturating_add(1));
        }
        history.samples.push_back(Total {
            time_millis,
            cpu: snapshot.cpu_ready.then_some(cpu),
            memory: measured.then_some(memory),
        });
    }
}

/// Whether a service-list state reads as running.
pub(crate) fn state_is_running(state: &str) -> bool {
    [
        "active",
        "activating",
        "reloading",
        t!("Running"),
        t!("Starting"),
    ]
    .iter()
    .any(|running| state.starts_with(running))
}

impl Workbench {
    /// Open the menu of an application group where the pointer was.
    pub(crate) fn open_app_menu(&mut self, id: String, position: [f32; 2]) {
        self.process_menu = None;
        self.service_state.menu = None;
        self.app_menu = Some((id, position));
    }

    /// Forget a saved choice, confirmed or dismissed, from Settings.
    pub(crate) fn forget_link(&mut self, app: &str, service: &ServiceId) {
        if heresia_core::remove_link(&mut self.config.service_links, app, service) {
            self.status = t!("Forgot the saved choice for {name}.", name = service.name);
            self.service_links.generation += 1;
            self.reindex();
        }
    }

    /// Join a sample with the services it runs and the owner's choices: processes of a service
    /// the application is exactly or confirmed linked to become members of its group, marked
    /// "via service", and count in its totals. A suggestion joins nothing.
    pub(crate) fn join_services(&mut self, raw: Arc<Snapshot>) -> Arc<Snapshot> {
        let state = &mut self.service_links;
        if let Some((input, generation, output)) = &state.joined
            && Arc::ptr_eq(input, &raw)
            && *generation == state.generation
        {
            return Arc::clone(output);
        }
        let listing: Vec<(ServiceScope, &[ServiceRow])> = self
            .service_state
            .result
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .map(|rows| (self.service_state.scope(), rows.as_slice()))
            .into_iter()
            .collect();
        state.map = ServiceMap::build(&raw.processes, &listing);
        let plan =
            heresia_core::join_plan(&raw.applications, &state.map, &self.config.service_links);
        let joined = if plan.is_empty() {
            Arc::clone(&raw)
        } else {
            let mut joined = Snapshot::clone(&raw);
            heresia_core::apply_join(&mut joined.applications, &raw.processes, &plan);
            Arc::new(joined)
        };
        state.raw = Some(Arc::clone(&raw));
        state.joined = Some((raw, state.generation, Arc::clone(&joined)));
        joined
    }

    /// The sample as delivered, before any join. Re-projections start from it.
    pub(crate) fn raw_snapshot(&self) -> Arc<Snapshot> {
        self.service_links
            .raw
            .clone()
            .unwrap_or_else(|| Arc::clone(&self.snapshot))
    }

    /// The service list changed: where it assigns processes to services (Windows), the join
    /// changes with it.
    pub(crate) fn services_listed(&mut self) {
        let Some(raw) = self.service_links.raw.clone() else {
            return;
        };
        let listing: Vec<(ServiceScope, &[ServiceRow])> = self
            .service_state
            .result
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .map(|rows| (self.service_state.scope(), rows.as_slice()))
            .into_iter()
            .collect();
        let map = ServiceMap::build(&raw.processes, &listing);
        if map != self.service_links.map {
            self.service_links.generation += 1;
            self.reindex();
        }
    }

    /// The services a process runs in.
    pub(crate) fn services_of(&self, key: ProcessKey) -> &[ServiceId] {
        self.service_links.map.services_of(key)
    }

    /// The live processes of a service.
    pub(crate) fn service_members(&self, id: &ServiceId) -> &[ProcessKey] {
        self.service_links.map.members(id)
    }

    /// The application entry a process belongs to.
    pub(crate) fn application_entry(&self, key: ProcessKey) -> Option<usize> {
        let entries = &self.snapshot.applications.entries;
        entries
            .iter()
            .position(|app| app.root == key)
            .or_else(|| entries.iter().position(|app| app.members.contains(&key)))
    }

    pub(crate) fn linked_services(&self, entry: usize) -> Vec<LinkedService> {
        heresia_core::linked_services(
            &self.snapshot.applications,
            entry,
            &self.service_links.map,
            &self.config.service_links,
        )
    }

    /// The applications (entry, how) a service belongs to.
    pub(crate) fn linked_applications(&self, id: &ServiceId) -> Vec<(usize, LinkSource)> {
        heresia_core::linked_apps(
            &self.snapshot.applications,
            id,
            &self.service_links.map,
            &self.config.service_links,
        )
    }

    /// Whether a process is part of its group only because a service it runs is linked to it.
    pub(crate) fn is_via_service(&self, key: ProcessKey) -> bool {
        self.snapshot.applications.via_service.contains(&key)
    }

    /// Services that probably belong to an application, from what the manager runs. Computed
    /// where an application is shown, from reads that exist only while it is.
    pub(crate) fn suggestions_for_entry(&self, entry: usize) -> Vec<Suggestion> {
        let Some(facts) =
            heresia_core::app_facts(&self.snapshot.applications, entry, &self.snapshot.processes)
        else {
            return Vec::new();
        };
        let known: Vec<(ServiceId, PathBuf)> = self
            .service_links
            .executables
            .values()
            .filter_map(|read| read.result.as_ref().ok())
            .flatten()
            .cloned()
            .collect();
        let linked = self.linked_services(entry);
        heresia_core::suggestions_for_app(&facts, &known, &self.config.service_links, &linked)
    }

    /// Applications that probably own a service.
    pub(crate) fn suggestions_for_service(&self, id: &ServiceId) -> Vec<Suggestion> {
        let apps = &self.snapshot.applications;
        let facts: Vec<_> = (0..apps.entries.len())
            .filter_map(|entry| heresia_core::app_facts(apps, entry, &self.snapshot.processes))
            .collect();
        let linked = self.linked_applications(id);
        let linked: Vec<&str> = linked
            .iter()
            .filter_map(|(entry, _)| apps.entries.get(*entry).map(|app| app.id.as_str()))
            .collect();
        heresia_core::suggestions_for_service(
            id,
            self.service_links.executable_of(id),
            &facts,
            &self.config.service_links,
            &linked,
        )
    }

    /// Record the owner's decision. A confirmation is saved with the other preferences and
    /// joins the service's processes to the application at once.
    pub(crate) fn decide_link(&mut self, app: &str, service: &ServiceId, decision: Decision) {
        let links = &mut self.config.service_links;
        let state = match decision {
            Decision::Confirm => LinkState::Confirmed,
            Decision::Dismiss => LinkState::Dismissed,
            Decision::Unlink => {
                if !heresia_core::remove_link(links, app, service) {
                    return;
                }
                self.finish_decision(app, service, decision);
                return;
            }
        };
        if !heresia_core::set_link(links, app, service, state) {
            self.status = t!("Too many saved service links; remove some in Settings.").into();
            return;
        }
        self.finish_decision(app, service, decision);
    }

    fn finish_decision(&mut self, app: &str, service: &ServiceId, decision: Decision) {
        let name = self
            .snapshot
            .applications
            .entries
            .iter()
            .find(|entry| entry.id == app)
            .map_or_else(|| app.to_owned(), |entry| entry.name.clone());
        self.status = match decision {
            Decision::Confirm => t!(
                "{name} now includes {name2}.",
                name = name,
                name2 = service.name
            ),
            Decision::Dismiss => t!(
                "{name} will not be suggested for {name}.",
                name = service.name
            ),
            Decision::Unlink => t!("{name} is no longer part of {name}.", name = service.name),
        };
        self.service_links.generation += 1;
        self.reindex();
    }

    /// Whether a service is running: from its details when they were read, else from the
    /// service list.
    pub(crate) fn service_running(&self, id: &ServiceId) -> Option<bool> {
        if let Some(Ok(details)) = self.service_links.details(id) {
            return Some(details.running());
        }
        if self.service_state.scope() != id.scope {
            return None;
        }
        self.service_state
            .result
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .find(|row| row.name == id.name)
            .map(|row| state_is_running(&row.state))
    }

    /// What the window shows that needs the service manager right now.
    pub(crate) fn service_demand(&self) -> Wanted {
        let mut wanted = Wanted::default();
        if self.window_hidden {
            return wanted;
        }
        let mut want = |id: &ServiceId| {
            if !wanted.details.contains(id) {
                wanted.details.push(id.clone());
            }
        };
        let mut executables = Vec::new();
        match self.subject() {
            Some(details::Subject::Service { id, .. }) => {
                want(&id);
                executables.push(id.scope);
            }
            Some(details::Subject::Process { key, .. }) => {
                self.services_of(key).iter().for_each(&mut want);
                if let Some(entry) = self.application_entry(key) {
                    self.linked_services(entry)
                        .iter()
                        .for_each(|linked| want(&linked.id));
                    executables.extend(self.known_scopes());
                }
            }
            Some(details::Subject::Container { .. }) | None => {}
        }
        if let Some((key, _)) = self.process_menu {
            self.services_of(key).iter().for_each(&mut want);
        }
        if let Some((id, _)) = &self.service_state.menu {
            want(id);
        }
        if let Some((id, _)) = &self.app_menu
            && let Some(entry) = self
                .snapshot
                .applications
                .entries
                .iter()
                .position(|application| application.id == *id)
        {
            self.linked_services(entry)
                .iter()
                .for_each(|linked| want(&linked.id));
        }
        executables.sort_unstable();
        executables.dedup();
        wanted.executables = executables;
        wanted
    }

    fn known_scopes(&self) -> impl Iterator<Item = ServiceScope> {
        [ServiceScope::System, ServiceScope::User]
            .into_iter()
            .filter(|scope| *scope == ServiceScope::System || cfg!(target_os = "linux"))
    }

    /// Read what the service manager says about what is shown, once, and again when it has
    /// gone stale. Costs nothing when no service, application or process menu is on screen.
    pub(crate) fn service_link_tick(&mut self, ui: &impl UiEffects) {
        let wanted = self.service_demand();
        if wanted == Wanted::default() {
            return;
        }
        if self.demo {
            for id in wanted.details {
                if self.service_links.details(&id).is_none()
                    && let Some(row) = self.service_state.row(&id)
                {
                    self.service_links
                        .accept_details(id, Ok(demo::service_detail(row)));
                    ui.request_repaint();
                }
            }
            return;
        }
        let Some(client) = &self.detail_jobs else {
            return;
        };
        let state = &mut self.service_links;
        let mut next = None;
        if state.pending_details.is_none() {
            next = wanted
                .details
                .iter()
                .find(|id| {
                    state
                        .details
                        .get(*id)
                        .is_none_or(|read| !read.fresh(DETAILS_FRESH))
                })
                .cloned();
        }
        if let Some(id) = next {
            match client.sender.try_send(Request::ServiceDetails(id.clone())) {
                Ok(()) => state.pending_details = Some(id),
                Err(std::sync::mpsc::TrySendError::Full(_)) => {
                    ui.request_repaint_after(Duration::from_millis(50));
                }
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {}
            }
        }
        if state.pending_executables.is_none()
            && let Some(&scope) = wanted.executables.iter().find(|scope| {
                state
                    .executables
                    .get(*scope)
                    .is_none_or(|read| !read.fresh(EXECUTABLES_FRESH))
            })
        {
            match client.sender.try_send(Request::ServiceExecutables(scope)) {
                Ok(()) => state.pending_executables = Some(scope),
                Err(std::sync::mpsc::TrySendError::Full(_)) => {
                    ui.request_repaint_after(Duration::from_millis(50));
                }
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {}
            }
        }
        ui.request_repaint_after(DETAILS_FRESH);
    }

    /// Keep the shown service's aggregate history.
    pub(crate) fn record_service_history(&mut self, snapshot: &Snapshot) {
        let shown = match self.subject() {
            Some(details::Subject::Service { id, .. }) => Some(id),
            _ => None,
        };
        self.service_links.record(snapshot, shown.as_ref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use heresia_core::{Application, ProcessKey};

    fn service() -> ServiceId {
        ServiceId {
            scope: ServiceScope::System,
            name: "tool.service".into(),
        }
    }

    fn workbench() -> Workbench {
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services::default(),
            None,
        );
        let mut snapshot = view::synthetic(3);
        snapshot.processes[0].executable = Some("/usr/bin/tool-ui".into());
        snapshot.processes[1].service = Some(service());
        snapshot.processes[1].executable = Some("/usr/bin/tool".into());
        snapshot.processes[1].cpu_percent = 3.;
        snapshot.cpu_ready = true;
        snapshot.applications.entries = vec![Application {
            id: "tool".into(),
            name: "Tool".into(),
            root: snapshot.processes[0].key,
            members: Vec::new(),
            usage: None,
            profile: None,
            icon: None,
        }];
        snapshot.applications.update_usage(&snapshot.processes);
        app.set_snapshot(snapshot);
        app
    }

    fn members(app: &Workbench) -> Vec<ProcessKey> {
        app.snapshot.applications.entries[0].members.clone()
    }

    #[test]
    fn a_suggestion_is_shown_but_joins_nothing_until_it_is_confirmed_and_unlinking_undoes_it() {
        let mut app = workbench();
        let daemon = app.snapshot.processes[1].key;
        app.service_links.accept_executables(
            ServiceScope::System,
            Ok(vec![("tool.service".into(), "/usr/bin/tool".into())]),
        );
        let suggestions = app.suggestions_for_entry(0);
        assert_eq!(suggestions.len(), 1);
        assert_eq!(suggestions[0].service, service());
        assert_eq!(
            suggestions[0].evidence.label(),
            "Probably related (same path and name)"
        );
        assert!(
            !members(&app).contains(&daemon),
            "a suggestion adds nothing"
        );
        assert_eq!(
            app.snapshot.applications.entries[0]
                .usage
                .as_ref()
                .unwrap()
                .processes,
            1,
            "totals exclude an unconfirmed suggestion"
        );
        assert!(app.linked_services(0).is_empty());

        app.decide_link("tool", &service(), Decision::Confirm);
        assert!(members(&app).contains(&daemon));
        assert!(app.is_via_service(daemon));
        assert_eq!(
            app.snapshot.applications.entries[0]
                .usage
                .as_ref()
                .unwrap()
                .processes,
            2
        );
        assert_eq!(app.linked_services(0)[0].source, LinkSource::Confirmed);
        assert!(app.suggestions_for_entry(0).is_empty());
        assert_eq!(app.config.service_links.len(), 1);

        app.decide_link("tool", &service(), Decision::Unlink);
        assert!(!members(&app).contains(&daemon));
        assert!(!app.is_via_service(daemon));
        assert!(app.config.service_links.is_empty());
        assert_eq!(app.suggestions_for_entry(0).len(), 1);
    }

    #[test]
    fn a_dismissed_suggestion_stays_dismissed_and_never_joins() {
        let mut app = workbench();
        let daemon = app.snapshot.processes[1].key;
        app.service_links.accept_executables(
            ServiceScope::System,
            Ok(vec![("tool.service".into(), "/usr/bin/tool".into())]),
        );
        app.decide_link("tool", &service(), Decision::Dismiss);
        assert!(app.suggestions_for_entry(0).is_empty());
        assert!(app.suggestions_for_service(&service()).is_empty());
        assert!(!members(&app).contains(&daemon));
        assert!(app.status.contains("will not be suggested"));
    }

    #[test]
    fn repeated_projection_of_one_sample_keeps_one_joined_snapshot() {
        let mut app = workbench();
        app.decide_link("tool", &service(), Decision::Confirm);
        let before = Arc::clone(&app.snapshot);
        app.reindex();
        assert!(
            Arc::ptr_eq(&before, &app.snapshot),
            "a reindex must not rebuild the join"
        );
    }

    #[test]
    fn the_service_manager_is_asked_only_while_something_that_needs_it_is_shown() {
        let mut app = workbench();
        app.config.last_workspace = Workspace::Processes;
        assert_eq!(app.service_demand(), Wanted::default());
        app.service_state.set_scope(ServiceScope::System);
        app.service_state.selected = Some("tool.service".into());
        app.service_state.open = true;
        app.config.last_workspace = Workspace::Services;
        let wanted = app.service_demand();
        assert_eq!(wanted.details, [service()]);
        assert_eq!(wanted.executables, [ServiceScope::System]);
        app.window_hidden = true;
        assert_eq!(app.service_demand(), Wanted::default());
    }

    #[test]
    fn details_are_read_once_then_again_only_after_they_go_stale() {
        let (sender, requests) = std::sync::mpsc::sync_channel(4);
        let (_replies, receiver) = std::sync::mpsc::channel();
        let mut app = workbench();
        app.detail_jobs = Some(crate::jobs::Client {
            sender,
            replies: receiver,
        });
        app.config.last_workspace = Workspace::Services;
        app.service_state.set_scope(ServiceScope::System);
        app.service_state.selected = Some("tool.service".into());
        app.service_state.open = true;
        app.service_link_tick(&lifecycle::TestWindow);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::ServiceDetails(id)) if id == service()
        ));
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::ServiceExecutables(ServiceScope::System))
        ));
        // Nothing more is sent while the reads are in flight.
        app.service_link_tick(&lifecycle::TestWindow);
        assert!(requests.try_recv().is_err());
        app.service_links
            .accept_details(service(), Ok(ServiceDetails::default()));
        app.service_links
            .accept_executables(ServiceScope::System, Ok(Vec::new()));
        app.service_link_tick(&lifecycle::TestWindow);
        assert!(requests.try_recv().is_err(), "fresh reads are not repeated");
        app.service_links.details.get_mut(&service()).unwrap().at =
            Instant::now() - DETAILS_FRESH - Duration::from_millis(1);
        app.service_link_tick(&lifecycle::TestWindow);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::ServiceDetails(id)) if id == service()
        ));
    }
}
