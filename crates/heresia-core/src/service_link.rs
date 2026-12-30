//! Links between services, the processes that run them and the applications they belong to.
//!
//! Everything here is a pure join over one sample and the owner's saved choices; nothing reads
//! the operating system. Exact links are facts: a process of the application runs in the
//! service. A suggestion is only a guess from names and paths, so it never reaches a total
//! until the owner confirms it, and a confirmation is a saved choice, not an inference.
use crate::{
    Applications, Launcher, ProcessKey, ProcessRow, ServiceId, ServiceRow, ServiceScope,
    services::valid_service_name,
};
use languages::title;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

/// Saved choices are bounded so a settings document cannot grow without limit.
pub const MAX_LINKS: usize = 256;

/// Which processes run in which service.
///
/// The process rows carry the service they run in where the platform names it in the sample (a
/// systemd cgroup leaf). Where it names services only by process id (Windows: the SCM), the
/// service list adds them, so a process can run several services (a shared `svchost`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServiceMap {
    by_process: HashMap<ProcessKey, Vec<ServiceId>>,
    members: HashMap<ServiceId, Vec<ProcessKey>>,
    /// The main process of each service the service list names with a live PID.
    main: HashMap<ServiceId, ProcessKey>,
}

impl ServiceMap {
    /// Join one sample with the service lists that are currently known, by scope.
    pub fn build(processes: &[ProcessRow], listing: &[(ServiceScope, &[ServiceRow])]) -> Self {
        let mut map = Self::default();
        for process in processes {
            if let Some(id) = &process.service {
                map.add(id.clone(), process.key);
            }
        }
        let live: HashMap<u32, ProcessKey> = processes
            .iter()
            .map(|process| (process.key.pid, process.key))
            .collect();
        for &(scope, rows) in listing {
            for row in rows {
                let Some(pid) = row.pid else { continue };
                if let Some(&key) = live.get(&pid) {
                    let id = ServiceId {
                        scope,
                        name: row.name.clone(),
                    };
                    map.main.entry(id.clone()).or_insert(key);
                    map.add(id, key);
                }
            }
        }
        for services in map.by_process.values_mut() {
            services.sort_unstable();
            services.dedup();
        }
        for members in map.members.values_mut() {
            members.sort_unstable();
            members.dedup();
        }
        map
    }

    fn add(&mut self, id: ServiceId, key: ProcessKey) {
        self.by_process.entry(key).or_default().push(id.clone());
        self.members.entry(id).or_default().push(key);
    }

    /// The services a process runs in, in a stable order; several only where the platform
    /// shares one process between services.
    pub fn services_of(&self, key: ProcessKey) -> &[ServiceId] {
        self.by_process.get(&key).map_or(&[], Vec::as_slice)
    }

    /// The live processes of a service, in a stable order.
    pub fn members(&self, id: &ServiceId) -> &[ProcessKey] {
        self.members.get(id).map_or(&[], Vec::as_slice)
    }

    /// The process that runs the service itself: the main PID the service list reports, or
    /// else its oldest live process. Other processes in its unit may be programs it started.
    pub fn main_of(&self, id: &ServiceId) -> Option<ProcessKey> {
        self.main.get(id).copied().or_else(|| {
            self.members(id)
                .iter()
                .min_by_key(|key| (key.start_time, key.pid))
                .copied()
        })
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }
}

/// The owner's decision about one application and service.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    /// The service's processes belong to the application.
    #[default]
    Confirmed,
    /// The suggestion was declined and is not offered again.
    Dismissed,
}

/// A saved decision, keyed by application identity (its desktop entry id), manager and unit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceLink {
    pub app: String,
    pub manager: ServiceScope,
    pub unit: String,
    #[serde(default)]
    pub state: LinkState,
}

impl ServiceLink {
    /// Whether a document may hold this entry: bounded, printable, a plausible unit name.
    pub fn is_valid(&self) -> bool {
        !self.app.is_empty()
            && self.app.len() <= 256
            && !self.app.chars().any(char::is_control)
            && valid_service_name(&self.unit)
    }

    pub fn service(&self) -> ServiceId {
        ServiceId {
            scope: self.manager,
            name: self.unit.clone(),
        }
    }

    fn is(&self, app: &str, service: &ServiceId) -> bool {
        self.app == app && self.manager == service.scope && self.unit == service.name
    }
}

/// What the owner decided about `app` and `service`, if anything.
pub fn link_state(links: &[ServiceLink], app: &str, service: &ServiceId) -> Option<LinkState> {
    links
        .iter()
        .find(|link| link.is(app, service))
        .map(|link| link.state)
}

/// Record a decision, replacing an earlier one for the same application and service. Returns
/// whether it was recorded: the document is bounded.
pub fn set_link(
    links: &mut Vec<ServiceLink>,
    app: &str,
    service: &ServiceId,
    state: LinkState,
) -> bool {
    if let Some(link) = links.iter_mut().find(|link| link.is(app, service)) {
        link.state = state;
        return true;
    }
    let link = ServiceLink {
        app: app.to_owned(),
        manager: service.scope,
        unit: service.name.clone(),
        state,
    };
    if links.len() >= MAX_LINKS || !link.is_valid() {
        return false;
    }
    links.push(link);
    true
}

/// Forget a decision. Returns whether there was one.
pub fn remove_link(links: &mut Vec<ServiceLink>, app: &str, service: &ServiceId) -> bool {
    let before = links.len();
    links.retain(|link| !link.is(app, service));
    links.len() != before
}

/// How an application and a service are known to belong together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkSource {
    /// A process of the application runs in the service.
    Exact,
    /// The owner confirmed a suggestion.
    Confirmed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedService {
    pub id: ServiceId,
    pub source: LinkSource,
}

/// The services application `entry` is linked to: those whose own main process belongs to
/// it, and those the owner confirmed. Processes that joined through a service do not count as
/// the application's own, or a link would justify itself. Running in a unit is not enough: a
/// launcher can leave an early child in its own service before the application's scope exists
/// (GNOME Shell does), and a service can start an application in its own unit (the desktop
/// portal opening a link in the browser). Neither makes the application part of the service.
pub fn linked_services(
    applications: &Applications,
    entry: usize,
    map: &ServiceMap,
    links: &[ServiceLink],
) -> Vec<LinkedService> {
    let Some(app) = applications.entries.get(entry) else {
        return Vec::new();
    };
    let own: HashSet<ProcessKey> = std::iter::once(app.root)
        .chain(app.members.iter().copied())
        .filter(|key| !applications.via_service.contains(key))
        .collect();
    let mut found: Vec<LinkedService> = Vec::new();
    for key in std::iter::once(app.root).chain(app.members.iter().copied()) {
        if !own.contains(&key) {
            continue;
        }
        for id in map
            .services_of(key)
            .iter()
            .filter(|id| map.main_of(id).is_some_and(|main| own.contains(&main)))
        {
            if !found.iter().any(|known| known.id == *id) {
                found.push(LinkedService {
                    id: id.clone(),
                    source: LinkSource::Exact,
                });
            }
        }
    }
    for link in links
        .iter()
        .filter(|link| link.state == LinkState::Confirmed && link.app == app.id)
    {
        let id = link.service();
        if !found.iter().any(|known| known.id == id) {
            found.push(LinkedService {
                id,
                source: LinkSource::Confirmed,
            });
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found
}

/// The applications (by entry index) a service is linked to.
pub fn linked_apps(
    applications: &Applications,
    id: &ServiceId,
    map: &ServiceMap,
    links: &[ServiceLink],
) -> Vec<(usize, LinkSource)> {
    (0..applications.entries.len())
        .filter_map(|entry| {
            linked_services(applications, entry, map, links)
                .into_iter()
                .find(|linked| linked.id == *id)
                .map(|linked| (entry, linked.source))
        })
        .collect()
}

/// Processes that join an application because a service it is linked to runs them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joined {
    pub entry: usize,
    pub keys: Vec<ProcessKey>,
}

/// Which processes would join which application group. Empty when nothing changes, so a
/// caller can keep the sample it has. A process stays in the group it already belongs to,
/// and joins at most one group; running the plan again plans nothing.
pub fn join_plan(
    applications: &Applications,
    map: &ServiceMap,
    links: &[ServiceLink],
) -> Vec<Joined> {
    if map.is_empty() {
        return Vec::new();
    }
    let mut assigned: HashSet<ProcessKey> = applications
        .entries
        .iter()
        .flat_map(|app| std::iter::once(app.root).chain(app.members.iter().copied()))
        .collect();
    let mut plan = Vec::new();
    for entry in 0..applications.entries.len() {
        let mut keys = Vec::new();
        for linked in linked_services(applications, entry, map, links) {
            for &key in map.members(&linked.id) {
                if assigned.insert(key) {
                    keys.push(key);
                }
            }
        }
        if !keys.is_empty() {
            keys.sort_unstable();
            plan.push(Joined { entry, keys });
        }
    }
    plan
}

/// Apply [`join_plan`]: the processes become members of the group, are marked as having
/// joined through a service, and count in the group's usage totals.
pub fn apply_join(applications: &mut Applications, processes: &[ProcessRow], plan: &[Joined]) {
    if plan.is_empty() {
        return;
    }
    let live: HashMap<ProcessKey, &ProcessRow> = processes
        .iter()
        .map(|process| (process.key, process))
        .collect();
    let Applications {
        entries,
        via_service,
        ..
    } = applications;
    for joined in plan {
        let Some(app) = entries.get_mut(joined.entry) else {
            continue;
        };
        app.members.extend(&joined.keys);
        app.members.sort_unstable();
        app.members.dedup();
        via_service.extend(joined.keys.iter().copied());
        app.usage = Some(crate::apps::usage_of(app, &live));
    }
}

/// The two kinds of evidence that make a service probably belong to an application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Evidence {
    /// The service executable and one of the application's executables are in the same
    /// directory and one file name is a prefix of the other at a separator (`netbird`,
    /// `netbird-ui`).
    SamePathAndName {
        service: PathBuf,
        application: PathBuf,
        common: String,
    },
    /// The unit name is the application's desktop entry id, `TryExec` or icon name.
    UnitName { stem: String, field: &'static str },
}

impl Evidence {
    /// How a suggestion is announced.
    pub fn label(&self) -> &'static str {
        match self {
            Self::SamePathAndName { .. } => title!("Probably related (same path and name)"),
            Self::UnitName { .. } => title!("Probably related (same name)"),
        }
    }

    /// The matched evidence, as text.
    pub fn describe(&self) -> String {
        match self {
            Self::SamePathAndName {
                service,
                application,
                common,
            } => format!(
                "The service runs {} and the application runs {}: same directory, shared name \"{}\".",
                service.display(),
                application.display(),
                common
            ),
            Self::UnitName { stem, field } => {
                format!("The unit name \"{stem}\" is the application's {field}.")
            }
        }
    }
}

/// What a suggestion compares of one application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppFacts<'a> {
    /// The application's identity: its desktop entry id.
    pub id: &'a str,
    /// The distinct executables of the application's own processes.
    pub executables: Vec<&'a Path>,
    pub launcher: Option<&'a Launcher>,
}

/// The facts of application `entry`, from its own processes (those that joined through a
/// service say nothing about the application).
pub fn app_facts<'a>(
    applications: &'a Applications,
    entry: usize,
    processes: &'a [ProcessRow],
) -> Option<AppFacts<'a>> {
    let app = applications.entries.get(entry)?;
    let own: HashSet<ProcessKey> = std::iter::once(app.root)
        .chain(app.members.iter().copied())
        .filter(|key| !applications.via_service.contains(key))
        .collect();
    let mut executables: Vec<&Path> = Vec::new();
    for process in processes
        .iter()
        .filter(|process| own.contains(&process.key))
    {
        if let Some(path) = process.executable.as_deref()
            && !executables.contains(&path)
        {
            executables.push(path);
        }
    }
    Some(AppFacts {
        id: &app.id,
        executables,
        launcher: applications.launchers.get(&app.id),
    })
}

/// Shortest name worth comparing: shorter ones match everything.
const MIN_STEM: usize = 3;

fn same_path_and_name(service: &Path, application: &Path) -> Option<String> {
    let directory = service.parent()?;
    if directory.as_os_str().is_empty() || directory != application.parent()? {
        return None;
    }
    let service = service.file_stem()?.to_str()?.to_lowercase();
    let application = application.file_stem()?.to_str()?.to_lowercase();
    let (short, long) = if service.len() <= application.len() {
        (&service, &application)
    } else {
        (&application, &service)
    };
    if short.chars().count() < MIN_STEM || !long.starts_with(short.as_str()) {
        return None;
    }
    // The shorter name must end where a separator begins, or `net` would match `netbird`.
    let rest = &long[short.len()..];
    (rest.is_empty() || rest.starts_with(['-', '_', '.', ' '])).then(|| short.clone())
}

/// `netbird` for `netbird.service` and `netbird@eth0.service`.
fn unit_stem(unit: &str) -> Option<&str> {
    let stem = unit.strip_suffix(".service")?.split('@').next()?;
    (stem.chars().count() >= MIN_STEM).then_some(stem)
}

/// `app-gnome-netbird@autostart.service` is the application's own unit, started for it by the
/// desktop session: it is the application, not a service that belongs to it.
fn is_application_unit(unit: &str) -> bool {
    unit.starts_with("app-")
}

/// Whether the service probably belongs to the application, and why.
pub fn suggest(
    service: &ServiceId,
    executable: Option<&Path>,
    app: &AppFacts<'_>,
) -> Option<Evidence> {
    if is_application_unit(&service.name) {
        return None;
    }
    if let Some(executable) = executable {
        for &own in &app.executables {
            if let Some(common) = same_path_and_name(executable, own) {
                return Some(Evidence::SamePathAndName {
                    service: executable.to_owned(),
                    application: own.to_owned(),
                    common,
                });
            }
        }
    }
    let stem = unit_stem(&service.name)?;
    fn stem_of(text: Option<&str>) -> Option<&str> {
        Path::new(text?).file_stem()?.to_str()
    }
    let launcher = app.launcher;
    let candidates: [(&'static str, Option<&str>); 3] = [
        ("desktop entry id", Some(app.id)),
        (
            "TryExec",
            stem_of(launcher.and_then(|launcher| launcher.try_exec.as_deref())),
        ),
        (
            "Icon",
            stem_of(launcher.and_then(|launcher| launcher.icon.as_deref())),
        ),
    ];
    candidates
        .into_iter()
        .find(|(_, name)| name.is_some_and(|name| name.eq_ignore_ascii_case(stem)))
        .map(|(field, _)| Evidence::UnitName {
            stem: stem.to_owned(),
            field,
        })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    /// The application's identity.
    pub app: String,
    pub service: ServiceId,
    pub evidence: Evidence,
}

/// Services probably belonging to `app`, leaving out those it is already linked to and any the
/// owner decided about.
pub fn suggestions_for_app(
    app: &AppFacts<'_>,
    services: &[(ServiceId, PathBuf)],
    links: &[ServiceLink],
    linked: &[LinkedService],
) -> Vec<Suggestion> {
    let mut found: Vec<Suggestion> = services
        .iter()
        .filter(|(id, _)| {
            link_state(links, app.id, id).is_none() && !linked.iter().any(|known| known.id == *id)
        })
        .filter_map(|(id, executable)| {
            suggest(id, Some(executable), app).map(|evidence| Suggestion {
                app: app.id.to_owned(),
                service: id.clone(),
                evidence,
            })
        })
        .collect();
    found.sort_by(|a, b| a.service.cmp(&b.service));
    found
}

/// Applications `service` probably belongs to, leaving out those linked to it already and any
/// the owner decided about.
pub fn suggestions_for_service(
    service: &ServiceId,
    executable: Option<&Path>,
    apps: &[AppFacts<'_>],
    links: &[ServiceLink],
    linked: &[&str],
) -> Vec<Suggestion> {
    apps.iter()
        .filter(|app| link_state(links, app.id, service).is_none() && !linked.contains(&app.id))
        .filter_map(|app| {
            suggest(service, executable, app).map(|evidence| Suggestion {
                app: app.id.to_owned(),
                service: service.clone(),
                evidence,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Application, ProcessContext, ProcessGpu};

    fn key(pid: u32) -> ProcessKey {
        ProcessKey {
            pid,
            start_time: u64::from(pid),
        }
    }

    fn id(name: &str) -> ServiceId {
        ServiceId {
            scope: ServiceScope::System,
            name: name.into(),
        }
    }

    fn row(pid: u32, service: Option<&str>, executable: Option<&str>) -> ProcessRow {
        ProcessRow {
            key: key(pid),
            parent_pid: None,
            name: format!("p{pid}"),
            cpu_percent: 1.5,
            memory_bytes: Some(1000),
            thread_count: None,
            read_bytes: None,
            write_bytes: None,
            status: "Running".into(),
            executable: executable.map(PathBuf::from),
            context: ProcessContext::System,
            gpu: ProcessGpu::default(),
            service: service.map(id),
        }
    }

    fn service_row(name: &str, pid: Option<u32>) -> ServiceRow {
        ServiceRow {
            name: name.into(),
            description: String::new(),
            state: "Running".into(),
            pid,
        }
    }

    #[test]
    fn a_child_left_in_the_launchers_service_does_not_link_the_application_to_it() {
        // GNOME Shell started the application; its first child ran before the scope existed.
        let mut child = row(11, Some("org.gnome.Shell@user.service"), None);
        child.parent_pid = Some(10);
        let mut root = row(10, None, None);
        root.parent_pid = Some(1);
        let processes = [
            row(1, Some("org.gnome.Shell@user.service"), None),
            row(2, Some("org.gnome.Shell@user.service"), None),
            root,
            child,
        ];
        let apps = applications(vec![application("heresia", 10, &[10, 11])], &processes);
        let map = ServiceMap::build(&processes, &[]);
        assert!(linked_services(&apps, 0, &map, &[]).is_empty());
        assert!(join_plan(&apps, &map, &[]).is_empty());
        // A service that started the application's own root still links exactly.
        let mut started = row(10, Some("tool.service"), None);
        started.parent_pid = Some(1);
        let processes = [
            row(1, None, None),
            started,
            row(20, Some("tool.service"), None),
        ];
        let apps = applications(vec![application("tool", 10, &[10])], &processes);
        let map = ServiceMap::build(&processes, &[]);
        assert_eq!(linked_services(&apps, 0, &map, &[]).len(), 1);
    }

    #[test]
    fn an_application_a_service_started_in_its_own_unit_is_not_part_of_that_service() {
        // The desktop portal opened a link: the browser runs in the portal's unit.
        let mut browser = row(10, Some("xdg-desktop-portal.service"), None);
        browser.parent_pid = Some(1);
        let mut content = row(11, Some("xdg-desktop-portal.service"), None);
        content.parent_pid = Some(10);
        let processes = [
            row(5, Some("xdg-desktop-portal.service"), None),
            browser,
            content,
        ];
        let apps = applications(vec![application("browser", 10, &[10, 11])], &processes);
        for listing in [
            vec![],
            vec![service_row("xdg-desktop-portal.service", Some(5))],
        ] {
            let rows: &[ServiceRow] = &listing;
            let map = ServiceMap::build(&processes, &[(ServiceScope::System, rows)]);
            assert!(linked_services(&apps, 0, &map, &[]).is_empty());
            assert!(
                join_plan(&apps, &map, &[]).is_empty(),
                "the portal stays out of the group"
            );
        }
        // The listed main process decides even when it is not the oldest one.
        let listing = vec![service_row("xdg-desktop-portal.service", Some(10))];
        let rows: &[ServiceRow] = &listing;
        let map = ServiceMap::build(&processes, &[(ServiceScope::System, rows)]);
        assert_eq!(linked_services(&apps, 0, &map, &[]).len(), 1);
    }

    fn application(id: &str, root: u32, members: &[u32]) -> Application {
        Application {
            id: id.into(),
            name: id.into(),
            root: key(root),
            members: members.iter().map(|&pid| key(pid)).collect(),
            usage: None,
            profile: None,
            icon: None,
        }
    }

    fn applications(entries: Vec<Application>, processes: &[ProcessRow]) -> Applications {
        let mut applications = Applications {
            entries,
            ..Applications::default()
        };
        applications.update_usage(processes);
        applications
    }

    #[test]
    fn rows_that_carry_a_service_join_it_without_the_service_list() {
        let processes = [
            row(1, Some("a.service"), None),
            row(2, Some("a.service"), None),
            row(3, None, None),
        ];
        let map = ServiceMap::build(&processes, &[]);
        assert_eq!(map.members(&id("a.service")), [key(1), key(2)]);
        assert_eq!(map.services_of(key(1)), [id("a.service")]);
        assert!(map.services_of(key(3)).is_empty());
        assert!(map.members(&id("b.service")).is_empty());
    }

    #[test]
    fn one_shared_process_runs_every_service_the_service_list_assigns_to_its_pid() {
        // Windows: one svchost PID hosts several services, and the sample names none of them.
        let processes = [row(100, None, None), row(200, None, None)];
        let listing = vec![
            service_row("Dnscache", Some(100)),
            service_row("Dhcp", Some(100)),
            service_row("Spooler", Some(200)),
            service_row("Stopped", None),
            service_row("Gone", Some(999)),
        ];
        let rows: &[ServiceRow] = &listing;
        let map = ServiceMap::build(&processes, &[(ServiceScope::System, rows)]);
        assert_eq!(map.services_of(key(100)), [id("Dhcp"), id("Dnscache")]);
        assert_eq!(map.members(&id("Dhcp")), [key(100)]);
        assert_eq!(map.members(&id("Dnscache")), [key(100)]);
        assert_eq!(map.members(&id("Spooler")), [key(200)]);
        assert!(map.members(&id("Stopped")).is_empty());
        assert!(
            map.members(&id("Gone")).is_empty(),
            "a PID that is not live joins nothing"
        );
    }

    #[test]
    fn the_main_pid_is_one_member_not_a_replacement_for_the_cgroup_members() {
        let processes = [
            row(1, Some("a.service"), None),
            row(2, Some("a.service"), None),
        ];
        let listing = vec![service_row("a.service", Some(1))];
        let rows: &[ServiceRow] = &listing;
        let map = ServiceMap::build(&processes, &[(ServiceScope::System, rows)]);
        assert_eq!(map.members(&id("a.service")), [key(1), key(2)]);
        // The listing's scope decides which manager a main PID belongs to.
        let user = ServiceMap::build(&processes, &[(ServiceScope::User, rows)]);
        let user_id = ServiceId {
            scope: ServiceScope::User,
            name: "a.service".into(),
        };
        assert_eq!(user.members(&user_id), [key(1)]);
        assert_eq!(user.members(&id("a.service")), [key(1), key(2)]);
    }

    #[test]
    fn an_application_is_linked_exactly_to_the_services_its_own_processes_run_in() {
        let processes = [
            row(10, None, None),
            row(11, Some("helper.service"), None),
            row(20, Some("helper.service"), None),
        ];
        let apps = applications(vec![application("app", 10, &[10, 11])], &processes);
        let map = ServiceMap::build(&processes, &[]);
        let linked = linked_services(&apps, 0, &map, &[]);
        assert_eq!(
            linked,
            [LinkedService {
                id: id("helper.service"),
                source: LinkSource::Exact
            }]
        );
        assert_eq!(
            linked_apps(&apps, &id("helper.service"), &map, &[]),
            [(0, LinkSource::Exact)]
        );
        assert!(linked_apps(&apps, &id("other.service"), &map, &[]).is_empty());
    }

    #[test]
    fn exact_links_bring_the_rest_of_the_service_into_the_group_and_its_totals() {
        let processes = [
            row(10, None, None),
            row(11, Some("helper.service"), None),
            row(20, Some("helper.service"), None),
        ];
        let mut apps = applications(vec![application("app", 10, &[10, 11])], &processes);
        assert_eq!(apps.entries[0].usage.as_ref().unwrap().processes, 2);
        let map = ServiceMap::build(&processes, &[]);
        let plan = join_plan(&apps, &map, &[]);
        assert_eq!(
            plan,
            [Joined {
                entry: 0,
                keys: vec![key(20)]
            }]
        );
        apply_join(&mut apps, &processes, &plan);
        assert_eq!(apps.entries[0].members, [key(10), key(11), key(20)]);
        assert!(apps.via_service.contains(&key(20)));
        assert!(!apps.via_service.contains(&key(11)));
        let usage = apps.entries[0].usage.as_ref().unwrap();
        assert_eq!(usage.processes, 3);
        assert_eq!(usage.cpu_percent, 4.5);
        // Joining twice changes nothing, and a join never justifies a link by itself.
        assert!(join_plan(&apps, &map, &[]).is_empty());
        assert_eq!(linked_services(&apps, 0, &map, &[]).len(), 1);
    }

    #[test]
    fn a_suggestion_adds_nothing_to_totals_until_it_is_confirmed() {
        let processes = [
            row(10, None, Some("/usr/bin/tool-ui")),
            row(30, Some("tool.service"), None),
        ];
        let map = ServiceMap::build(&processes, &[]);
        let mut apps = applications(vec![application("tool", 10, &[10])], &processes);
        let before = apps.entries[0].usage.as_ref().unwrap().processes;
        let facts = app_facts(&apps, 0, &processes).unwrap();
        let known = [(id("tool.service"), PathBuf::from("/usr/bin/tool"))];
        let suggested = suggestions_for_app(&facts, &known, &[], &[]);
        assert_eq!(suggested.len(), 1);
        assert_eq!(
            suggested[0].evidence.label(),
            "Probably related (same path and name)"
        );
        // Showing the suggestion does not join anything.
        assert!(join_plan(&apps, &map, &[]).is_empty());
        let mut links = Vec::new();
        assert!(set_link(
            &mut links,
            "tool",
            &id("tool.service"),
            LinkState::Confirmed
        ));
        let plan = join_plan(&apps, &map, &links);
        assert_eq!(plan.len(), 1);
        apply_join(&mut apps, &processes, &plan);
        let usage = apps.entries[0].usage.as_ref().unwrap();
        assert_eq!(before, 1);
        assert_eq!(usage.processes, 2);
        assert!(apps.via_service.contains(&key(30)));
        // Confirmed means linked, and no longer suggested.
        let linked = linked_services(&apps, 0, &map, &links);
        assert_eq!(linked[0].source, LinkSource::Confirmed);
        let facts = app_facts(&apps, 0, &processes).unwrap();
        assert!(suggestions_for_app(&facts, &known, &links, &linked).is_empty());
        // Unlinking returns the group to what it was.
        assert!(remove_link(&mut links, "tool", &id("tool.service")));
        assert!(
            join_plan(
                &applications(vec![application("tool", 10, &[10])], &processes),
                &map,
                &links
            )
            .is_empty()
        );
    }

    #[test]
    fn a_process_stays_in_the_group_it_already_belongs_to() {
        let processes = [
            row(10, Some("shared.service"), None),
            row(20, None, None),
            row(30, Some("shared.service"), None),
        ];
        let apps = applications(
            vec![
                application("first", 10, &[10]),
                application("second", 20, &[20, 30]),
            ],
            &processes,
        );
        let map = ServiceMap::build(&processes, &[]);
        // `first` runs in shared.service; its other member already belongs to `second`.
        assert!(join_plan(&apps, &map, &[]).is_empty());
    }

    fn netbird() -> (ServiceId, PathBuf) {
        (id("netbird.service"), PathBuf::from("/usr/bin/netbird"))
    }

    fn facts<'a>(app: &'a str, executables: &[&'a str]) -> AppFacts<'a> {
        AppFacts {
            id: app,
            executables: executables.iter().map(|path| Path::new(*path)).collect(),
            launcher: None,
        }
    }

    #[test]
    fn the_daemon_and_its_ui_in_one_directory_are_probably_related() {
        let (service, executable) = netbird();
        let app = facts(
            "io.netbird.Client",
            &["/usr/bin/netbird-ui", "/usr/bin/WebKitNetworkProcess"],
        );
        let evidence = suggest(&service, Some(&executable), &app).unwrap();
        assert_eq!(
            evidence,
            Evidence::SamePathAndName {
                service: "/usr/bin/netbird".into(),
                application: "/usr/bin/netbird-ui".into(),
                common: "netbird".into()
            }
        );
        assert_eq!(evidence.label(), "Probably related (same path and name)");
        assert!(evidence.describe().contains("netbird-ui"));
    }

    #[test]
    fn an_application_unit_is_the_application_itself_not_a_service_of_it() {
        let app = facts("org.wails.netbird", &["/usr/bin/netbird-ui"]);
        let unit = ServiceId {
            scope: ServiceScope::User,
            name: "app-netbird@autostart.service".into(),
        };
        assert!(suggest(&unit, Some(Path::new("/usr/bin/netbird-ui")), &app).is_none());
        let known = [(unit, PathBuf::from("/usr/bin/netbird-ui")), netbird()];
        let found = suggestions_for_app(&app, &known, &[], &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].service.name, "netbird.service");
    }

    #[test]
    fn the_shorter_name_must_end_at_a_separator() {
        let service = id("net.service");
        let executable = Path::new("/usr/bin/net");
        assert!(
            suggest(
                &service,
                Some(executable),
                &facts("a", &["/usr/bin/netbird"])
            )
            .is_none()
        );
        assert!(
            suggest(
                &service,
                Some(executable),
                &facts("a", &["/usr/bin/net-tool"])
            )
            .is_some()
        );
        assert!(
            suggest(
                &service,
                Some(executable),
                &facts("a", &["/usr/bin/net_tool"])
            )
            .is_some()
        );
        assert!(
            suggest(
                &service,
                Some(executable),
                &facts("a", &["/usr/bin/net.real"])
            )
            .is_some()
        );
        // Two letters match everything; the same file is the same program.
        let tiny = id("ab.service");
        assert!(
            suggest(
                &tiny,
                Some(Path::new("/usr/bin/ab")),
                &facts("x", &["/usr/bin/ab-ui"])
            )
            .is_none()
        );
        assert!(suggest(&service, Some(executable), &facts("a", &["/usr/bin/net"])).is_some());
    }

    #[test]
    fn different_directories_never_match_by_path() {
        let (service, executable) = netbird();
        for other in [
            "/opt/netbird/netbird-ui",
            "/usr/local/bin/netbird-ui",
            "netbird-ui",
        ] {
            assert!(
                suggest(&service, Some(&executable), &facts("zzz", &[other])).is_none(),
                "{other}"
            );
        }
        assert!(suggest(&service, None, &facts("zzz", &["/usr/bin/netbird-ui"])).is_none());
    }

    #[test]
    fn the_unit_name_can_match_the_desktop_entry_try_exec_or_icon() {
        let service = id("netbird.service");
        let launcher = Launcher {
            try_exec: Some("/opt/vpn/bin/NetBird".into()),
            icon: Some("netbird-icon".into()),
        };
        let mut app = facts("something-else", &[]);
        assert!(suggest(&service, None, &app).is_none());
        app.id = "netbird";
        assert_eq!(
            suggest(&service, None, &app),
            Some(Evidence::UnitName {
                stem: "netbird".into(),
                field: "desktop entry id"
            })
        );
        app.id = "io.example.Other";
        app.launcher = Some(&launcher);
        assert_eq!(
            suggest(&service, None, &app),
            Some(Evidence::UnitName {
                stem: "netbird".into(),
                field: "TryExec"
            })
        );
        let icon = Launcher {
            try_exec: None,
            icon: Some("netbird".into()),
        };
        app.launcher = Some(&icon);
        assert!(matches!(
            suggest(&service, None, &app),
            Some(Evidence::UnitName { field: "Icon", .. })
        ));
        // Instances of a template unit use the template's name; only .service units count.
        assert!(suggest(&id("netbird@eth0.service"), None, &app).is_some());
        assert!(suggest(&id("netbird.socket"), None, &app).is_none());
    }

    #[test]
    fn decided_and_already_linked_services_are_not_suggested_again() {
        let app = facts("tool", &["/usr/bin/tool-ui"]);
        let known = [
            (id("tool.service"), PathBuf::from("/usr/bin/tool")),
            (
                id("tool-ui-helper.service"),
                PathBuf::from("/usr/bin/tool-ui-helper"),
            ),
        ];
        assert_eq!(suggestions_for_app(&app, &known, &[], &[]).len(), 2);
        let mut links = Vec::new();
        set_link(
            &mut links,
            "tool",
            &id("tool.service"),
            LinkState::Dismissed,
        );
        let remaining = suggestions_for_app(&app, &known, &links, &[]);
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].service, id("tool-ui-helper.service"));
        let linked = [LinkedService {
            id: id("tool-ui-helper.service"),
            source: LinkSource::Exact,
        }];
        assert!(suggestions_for_app(&app, &known, &links, &linked).is_empty());
        let apps = [
            facts("tool", &["/usr/bin/tool-ui"]),
            facts("other", &["/usr/bin/tool-two"]),
        ];
        let by_service = suggestions_for_service(
            &id("tool.service"),
            Some(Path::new("/usr/bin/tool")),
            &apps,
            &[],
            &[],
        );
        assert_eq!(by_service.len(), 2);
        let by_service = suggestions_for_service(
            &id("tool.service"),
            Some(Path::new("/usr/bin/tool")),
            &apps,
            &links,
            &["other"],
        );
        assert!(
            by_service.is_empty(),
            "dismissed for one, linked to the other"
        );
    }

    #[test]
    fn saved_choices_round_trip_replace_remove_and_stay_bounded() {
        let service = id("netbird.service");
        let mut links = Vec::new();
        assert_eq!(link_state(&links, "app", &service), None);
        assert!(set_link(&mut links, "app", &service, LinkState::Dismissed));
        assert_eq!(
            link_state(&links, "app", &service),
            Some(LinkState::Dismissed)
        );
        assert!(set_link(&mut links, "app", &service, LinkState::Confirmed));
        assert_eq!(links.len(), 1, "a decision replaces the earlier one");
        // The key is application, manager and unit.
        let user = ServiceId {
            scope: ServiceScope::User,
            name: service.name.clone(),
        };
        assert_eq!(link_state(&links, "app", &user), None);
        assert_eq!(link_state(&links, "other", &service), None);
        let text = serde_json::to_string(&links).unwrap();
        assert!(
            text.contains("netbird.service") && text.contains("confirmed"),
            "{text}"
        );
        let decoded: Vec<ServiceLink> = serde_json::from_str(&text).unwrap();
        assert_eq!(decoded, links);
        assert!(remove_link(&mut links, "app", &service));
        assert!(!remove_link(&mut links, "app", &service));
        for index in 0..MAX_LINKS {
            assert!(set_link(
                &mut links,
                &format!("app{index}"),
                &service,
                LinkState::Confirmed
            ));
        }
        assert!(!set_link(
            &mut links,
            "one-too-many",
            &service,
            LinkState::Confirmed
        ));
        assert!(
            set_link(&mut links, "app0", &service, LinkState::Dismissed),
            "replacing needs no room"
        );
        assert!(
            !ServiceLink {
                app: String::new(),
                manager: ServiceScope::System,
                unit: "a.service".into(),
                state: LinkState::Confirmed
            }
            .is_valid()
        );
        assert!(
            !ServiceLink {
                app: "a".into(),
                manager: ServiceScope::System,
                unit: "a;b.service".into(),
                state: LinkState::Confirmed
            }
            .is_valid()
        );
    }
}
