//! Derived operating-system scope; full cgroup paths and account identifiers are not exposed.
use serde::{Deserialize, Serialize};

/// Execution scope reported by the OS, independent of whether a process owns a window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessContext {
    /// System service, machine/container scope, or kernel thread.
    System,
    /// User session scope; this does not imply a visible window.
    User,
    /// The platform did not provide sufficient evidence.
    #[default]
    Unknown,
}

/// The cgroup is re-read after this long, plus a per-process offset up to the same length.
#[cfg(any(target_os = "linux", target_os = "android"))]
const REFRESH: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg(any(target_os = "linux", target_os = "android"))]
#[derive(Default)]
pub(crate) struct Cache {
    entries: std::collections::HashMap<crate::ProcessKey, Cached>,
}

#[cfg(any(target_os = "linux", target_os = "android"))]
struct Cached {
    evidence: Evidence,
    checked: std::time::Instant,
    seen: std::time::Instant,
}

#[cfg(any(target_os = "linux", target_os = "android"))]
impl Cache {
    pub(crate) fn sample(
        &mut self,
        key: crate::ProcessKey,
        now: std::time::Instant,
        collect: impl FnOnce(u32) -> Evidence,
    ) -> ProcessContext {
        let cached = match self.entries.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                return entry
                    .insert(Cached {
                        evidence: collect(key.pid),
                        checked: now,
                        seen: now,
                    })
                    .evidence
                    .context;
            }
        };
        // A cgroup can also move without observable exec evidence. Processes first seen
        // together do not come due together.
        if now.duration_since(cached.checked) >= REFRESH + crate::stagger::offset(key, REFRESH) {
            cached.evidence = collect(key.pid);
            cached.checked = now;
        }
        cached.seen = now;
        cached.evidence.context
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn application_unit(&self, key: crate::ProcessKey) -> Option<&str> {
        self.entries.get(&key)?.evidence.application_unit.as_deref()
    }

    /// The transient unit that only wraps one launched program (`systemd-run`, D-Bus
    /// activation), if the process runs in one: its processes were launched together.
    #[cfg(target_os = "linux")]
    pub(crate) fn launch_unit(&self, key: crate::ProcessKey) -> Option<&str> {
        self.entries.get(&key)?.evidence.launch_unit.as_deref()
    }

    /// The service unit that owns the process, if its cgroup is a system or user service.
    pub(crate) fn service_unit(&self, key: crate::ProcessKey) -> Option<&ServiceUnit> {
        self.entries.get(&key)?.evidence.service.as_ref()
    }

    pub(crate) fn retain(&mut self, now: std::time::Instant) {
        self.entries.retain(|_, value| value.seen == now);
    }

    pub(crate) fn invalidate(&mut self, key: crate::ProcessKey) {
        self.entries.remove(&key);
    }
}

/// Which systemd instance runs a service.
#[cfg(any(target_os = "linux", target_os = "android", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Manager {
    System,
    User,
}

/// The service a process runs in: the unit name and its manager, never the cgroup path.
#[cfg(any(target_os = "linux", target_os = "android", test))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ServiceUnit {
    pub(crate) name: String,
    pub(crate) manager: Manager,
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
#[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
impl ServiceUnit {
    /// The identity the service list, the process rows and saved links share.
    pub(crate) fn id(&self) -> crate::ServiceId {
        crate::ServiceId {
            scope: match self.manager {
                Manager::System => crate::ServiceScope::System,
                Manager::User => crate::ServiceScope::User,
            },
            name: self.name.clone(),
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[cfg_attr(target_os = "android", allow(dead_code))]
#[derive(Default)]
pub(crate) struct Evidence {
    context: ProcessContext,
    application_unit: Option<String>,
    launch_unit: Option<String>,
    service: Option<ServiceUnit>,
}

#[cfg(target_os = "android")]
impl Evidence {
    /// Whose uid runs a process says there what a cgroup says on a desktop.
    pub(crate) fn from_uid(uid: Option<u32>, kernel_thread: bool) -> Self {
        let context = match uid {
            _ if kernel_thread => ProcessContext::System,
            Some(uid) if crate::android::application_uid(uid).is_some() => ProcessContext::User,
            Some(_) => ProcessContext::System,
            None => ProcessContext::Unknown,
        };
        Self {
            context,
            ..Self::default()
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[cfg_attr(target_os = "android", allow(dead_code))]
impl Evidence {
    fn from_cgroup(text: &str) -> Self {
        let context = cgroup_context(text);
        // Share the app unit with the catalog without retaining the cgroup path.
        let application_unit = (context == ProcessContext::User)
            .then(|| {
                text.lines()
                    .filter_map(|line| line.splitn(3, ':').nth(2))
                    .flat_map(|path| path.split('/'))
                    .rev()
                    .find(|part| {
                        part.starts_with("app-")
                            && (part.ends_with(".scope") || part.ends_with(".service"))
                    })
                    .map(str::to_owned)
            })
            .flatten();
        let launched = (context == ProcessContext::User)
            .then(|| {
                text.lines()
                    .filter_map(|line| line.splitn(3, ':').nth(2))
                    .flat_map(|path| path.split('/'))
                    .rev()
                    .find(|part| part.strip_suffix(".service").is_some_and(launch_unit))
                    .map(str::to_owned)
            })
            .flatten();
        Self {
            context,
            application_unit,
            launch_unit: launched,
            service: service_unit(text),
        }
    }
}

/// The nearest service above the process in the systemd hierarchy.
///
/// Scopes are not services. Neither is the user manager itself (`user@UID.service`, whose
/// subtree holds the user's units), an application unit (`app-*.service`), nor a transient unit
/// made only to start one program: `systemd-run` (`run-u7`, `run-p123-i4`, `run-r…`) and D-Bus
/// activation (`dbus-:1.3-org.example.App@1`). On Linux almost everything runs in some unit; only
/// a real service is one. A user service must sit below its user manager. Lines that disagree,
/// or a path with no unit, yield nothing.
#[cfg(any(target_os = "linux", target_os = "android", test))]
fn service_unit(text: &str) -> Option<ServiceUnit> {
    let mut found: Option<ServiceUnit> = None;
    for line in text.lines() {
        let mut fields = line.splitn(3, ':');
        let (Some(hierarchy), Some(controllers), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        // Only the unified hierarchy or systemd's own named hierarchy describes units.
        if hierarchy != "0" && controllers != "name=systemd" {
            continue;
        }
        let Some(service) = path_service(path) else {
            continue;
        };
        match &found {
            Some(previous) if *previous != service => return None,
            _ => found = Some(service),
        }
    }
    found
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn path_service(path: &str) -> Option<ServiceUnit> {
    let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let manager = match *parts.first()? {
        "system.slice" => Manager::System,
        "user.slice" if parts.iter().any(|part| manager_unit(part)) => Manager::User,
        _ => return None,
    };
    // A user service lies below the user manager, not merely below the user's slice.
    let below = if manager == Manager::User {
        parts.iter().position(|part| manager_unit(part))? + 1
    } else {
        1
    };
    parts[below..]
        .iter()
        .rev()
        .find(|part| service_name(part))
        .map(|name| ServiceUnit {
            name: (*name).to_owned(),
            manager,
        })
}

/// `user@<uid>.service`, the per-user systemd instance.
#[cfg(any(target_os = "linux", target_os = "android", test))]
fn manager_unit(part: &str) -> bool {
    part.strip_prefix("user@")
        .and_then(|rest| rest.strip_suffix(".service"))
        .is_some_and(|uid| !uid.is_empty() && uid.bytes().all(|byte| byte.is_ascii_digit()))
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn service_name(part: &str) -> bool {
    part.strip_suffix(".service")
        .is_some_and(|stem| !stem.is_empty() && !launch_unit(stem))
        && part.len() <= 256
        && !part.chars().any(char::is_control)
        && !part.starts_with("app-")
        && !manager_unit(part)
}

/// A transient unit that only wraps one launched program: `systemd-run`'s `run-u<n>`,
/// `run-p<pid>-i<n>` and `run-r<hex id>`, and D-Bus activation's `dbus-:<connection>-<name>`.
/// Whole-name shapes only, so real services such as `run-redis` or `run-p2p` stay services.
#[cfg(any(target_os = "linux", target_os = "android", test))]
fn launch_unit(stem: &str) -> bool {
    if stem.starts_with("dbus-:") {
        return true;
    }
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let Some(rest) = stem.strip_prefix("run-") else {
        return false;
    };
    if let Some(counter) = rest.strip_prefix('u') {
        return digits(counter);
    }
    if let Some((pid, invocation)) = rest
        .strip_prefix('p')
        .and_then(|rest| rest.split_once("-i"))
    {
        return digits(pid) && digits(invocation);
    }
    rest.strip_prefix('r')
        .is_some_and(|id| id.len() >= 8 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[cfg_attr(target_os = "android", allow(dead_code))]
pub(crate) fn collect(base: &std::path::Path, kernel_thread: bool) -> Evidence {
    let mut bytes = [0; 16_385];
    let mut evidence = std::fs::File::open(base.join("cgroup"))
        .ok()
        .and_then(|file| crate::bounded::read_proc_record(&file, &mut bytes))
        .map(Evidence::from_cgroup)
        .unwrap_or_default();
    if evidence.context == ProcessContext::Unknown && kernel_thread {
        evidence.context = ProcessContext::System;
    }
    evidence
}

#[cfg(any(target_os = "linux", target_os = "android", test))]
fn cgroup_context(text: &str) -> ProcessContext {
    let mut context = ProcessContext::Unknown;
    for line in text.lines() {
        let Some(path) = line.splitn(3, ':').nth(2) else {
            continue;
        };
        let first = path.trim_start_matches('/').split('/').next().unwrap_or("");
        let evidence = match first {
            "system.slice" | "init.scope" | "machine.slice" => ProcessContext::System,
            "user.slice" => ProcessContext::User,
            unit if unit.starts_with("lxc.payload.") || unit.starts_with("lxc.monitor.") => {
                ProcessContext::System
            }
            _ => continue,
        };
        if context != ProcessContext::Unknown && context != evidence {
            return ProcessContext::Unknown;
        }
        context = evidence;
    }
    context
}

#[cfg(windows)]
pub(crate) fn collect(pid: u32) -> ProcessContext {
    let mut session = 0;
    // SAFETY: the API writes one DWORD into a valid local pointer.
    if unsafe { windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(pid, &mut session) }
        == 0
    {
        ProcessContext::Unknown
    } else if session == 0 {
        ProcessContext::System
    } else {
        ProcessContext::User
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
pub(crate) fn collect(_: u32) -> ProcessContext {
    ProcessContext::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn cache_refreshes_moved_processes_and_never_reuses_a_retired_identity() {
        use std::time::{Duration, Instant};
        let mut cache = Cache::default();
        let now = Instant::now();
        let key = crate::ProcessKey {
            pid: 42,
            start_time: 100,
        };
        let reused = crate::ProcessKey {
            start_time: 101,
            ..key
        };
        let original = "app-first.scope";
        assert_eq!(
            cache.sample(key, now, |_| Evidence::from_cgroup(
                "0::/user.slice/user-test.slice/app-first.scope",
            )),
            ProcessContext::User
        );
        assert_eq!(cache.application_unit(key), Some(original));
        let next = now + Duration::from_secs(29);
        assert_eq!(
            cache.sample(key, next, |_| panic!("fresh cgroup")),
            ProcessContext::User
        );
        assert_eq!(cache.application_unit(key), Some(original));
        assert_eq!(
            cache.sample(reused, next, |_| Evidence::from_cgroup("0::/system.slice")),
            ProcessContext::System
        );
        assert_eq!(cache.application_unit(reused), None);
        // Due between 30 s and twice that, depending on the process.
        let refresh = now + 2 * REFRESH;
        assert_eq!(
            cache.sample(key, refresh, |_| Evidence::from_cgroup(
                "0::/user.slice/user-test.slice/app-second.service",
            )),
            ProcessContext::User
        );
        assert_eq!(cache.application_unit(key), Some("app-second.service"));
        cache.retain(refresh);
        assert_eq!(
            cache.sample(reused, refresh, |_| Evidence::default()),
            ProcessContext::Unknown
        );
    }

    #[test]
    fn scopes_use_os_hierarchy_not_executable_or_service_names() {
        assert_eq!(
            cgroup_context("0::/system.slice/example.service\n"),
            ProcessContext::System
        );
        assert_eq!(cgroup_context("0::/init.scope\n"), ProcessContext::System);
        assert_eq!(
            cgroup_context(
                "0::/user.slice/user-1000.slice/user@1000.service/app.slice/system.slice\n"
            ),
            ProcessContext::User
        );
        assert_eq!(
            cgroup_context("0::/machine.slice/system.slice/example\n"),
            ProcessContext::System
        );
        assert_eq!(cgroup_context("0::/\n"), ProcessContext::Unknown);
        assert_eq!(
            cgroup_context("0::/lxc.payload.example\n"),
            ProcessContext::System
        );
        assert_eq!(
            cgroup_context("0::/user.slice/lxc.payload.example\n"),
            ProcessContext::User
        );
        assert_eq!(cgroup_context("invalid"), ProcessContext::Unknown);
        assert_eq!(
            cgroup_context("1:name=systemd:/system.slice/a\n0::/user.slice/b\n"),
            ProcessContext::Unknown
        );
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn leaf_service_evidence_names_the_unit_and_its_manager_only() {
        let evidence = Evidence::from_cgroup(
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/pipewire.service\n",
        );
        let unit = evidence.service.unwrap();
        assert_eq!(unit.name, "pipewire.service");
        assert_eq!(unit.manager, Manager::User);
        assert_eq!(evidence.context, ProcessContext::User);
        // The application unit and the service are independent readings of one cgroup.
        let app = Evidence::from_cgroup(
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-firefox.service\n",
        );
        assert_eq!(app.application_unit.as_deref(), Some("app-firefox.service"));
        assert!(app.service.is_none());

        let mut cache = Cache::default();
        let now = std::time::Instant::now();
        let key = crate::ProcessKey {
            pid: 9,
            start_time: 5,
        };
        cache.sample(key, now, |_| {
            Evidence::from_cgroup("0::/system.slice/sshd.service\n")
        });
        assert_eq!(
            cache.service_unit(key),
            Some(&ServiceUnit {
                name: "sshd.service".into(),
                manager: Manager::System
            })
        );
        cache.invalidate(key);
        assert_eq!(cache.service_unit(key), None);
    }

    #[test]
    fn the_leaf_service_is_the_nearest_unit_below_the_right_manager() {
        let unit = |text: &str| service_unit(text).map(|unit| (unit.name, unit.manager));
        let system = |name: &str| Some((name.to_owned(), Manager::System));
        let user = |name: &str| Some((name.to_owned(), Manager::User));
        assert_eq!(
            unit("0::/system.slice/sshd.service\n"),
            system("sshd.service")
        );
        // Nested slices and sub-cgroups of a service belong to the nearest service.
        assert_eq!(
            unit("0::/system.slice/system-getty.slice/getty@tty1.service\n"),
            system("getty@tty1.service")
        );
        assert_eq!(
            unit("0::/system.slice/docker.service/payload/worker\n"),
            system("docker.service")
        );
        assert_eq!(
            unit("0::/user.slice/user-1000.slice/user@1000.service/app.slice/pipewire.service\n"),
            user("pipewire.service")
        );
        assert_eq!(
            unit(
                "0::/user.slice/user-1000.slice/user@1000.service/session.slice/org.gnome.Shell@wayland.service\n"
            ),
            user("org.gnome.Shell@wayland.service")
        );
        // Applications, scopes, the user manager and stray units are not services.
        for text in [
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-firefox.service\n",
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome-calc.scope\n",
            "0::/user.slice/user-1000.slice/user@1000.service\n",
            "0::/user.slice/user-1000.slice/session-3.scope\n",
            "0::/user.slice/user-1000.slice/stray.service\n",
            "0::/init.scope\n",
            "0::/machine.slice/machine-vm.scope\n",
            "0::/machine.slice/example.service\n",
            "0::/example.service\n",
            "0::/system.slice/user@1000.service\n",
            "0::/system.slice/app-thing.service\n",
            // Transient units that only wrap one launched program.
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/run-p1898769-i39626176.service\n",
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/run-u7.service\n",
            "0::/system.slice/run-r4c1e0a9b2d.service\n",
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/dbus-:1.3-org.gnome.Nautilus@1.service\n",
        ] {
            assert_eq!(unit(text), None, "{text}");
        }
        // Real services that merely start like a transient name stay services.
        for name in [
            "run-redis.service",
            "run-rack.service",
            "run-p2p.service",
            "run-update.service",
        ] {
            assert_eq!(
                unit(&format!("0::/system.slice/{name}\n")),
                system(name),
                "{name}"
            );
        }
        // A scope below a service does not hide the service it runs under.
        assert_eq!(
            unit("0::/system.slice/containerd.service/task.scope\n"),
            system("containerd.service")
        );
        // Hybrid hierarchies: only the systemd hierarchies count, and they must agree.
        assert_eq!(
            unit("12:cpu:/other.service\n1:name=systemd:/system.slice/a.service\n"),
            system("a.service")
        );
        assert_eq!(
            unit("1:name=systemd:/system.slice/a.service\n0::/system.slice/a.service\n"),
            system("a.service")
        );
        assert_eq!(
            unit("1:name=systemd:/system.slice/a.service\n0::/system.slice/b.service\n"),
            None
        );
        // Malformed or empty input never produces a unit.
        for text in [
            "",
            "invalid",
            "0::",
            "0::/",
            "0::/system.slice/.service\n",
            "0::/system.slice//\n",
            ":::\n",
            "0::/system.slice/bad\u{7}name.service\n",
            "0::/user.slice/user-1000.slice/user@.service/x.service\n",
            "0::/user.slice/user-1000.slice/user@abc.service/x.service\n",
        ] {
            assert_eq!(unit(text), None, "{text:?}");
        }
        assert_eq!(
            unit(&format!("0::/system.slice/{}.service\n", "x".repeat(300))),
            None
        );
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn processes_first_seen_together_do_not_refresh_together() {
        use std::time::{Duration, Instant};
        let mut cache = Cache::default();
        let start = Instant::now();
        let keys: Vec<_> = (1..=300)
            .map(|pid| crate::ProcessKey {
                pid,
                start_time: 1_700_000_000,
            })
            .collect();
        for key in &keys {
            cache.sample(*key, start, |_| Evidence::default());
        }
        let mut per_second = Vec::new();
        let mut refreshed = 0;
        for second in 1..=2 * REFRESH.as_secs() {
            let now = start + Duration::from_secs(second);
            let mut count = 0;
            for key in &keys {
                cache.sample(*key, now, |_| {
                    count += 1;
                    Evidence::default()
                });
            }
            refreshed += count;
            per_second.push(count);
        }
        // Everyone is refreshed once within twice the interval, never in one burst.
        assert_eq!(refreshed, keys.len());
        assert!(
            per_second.iter().all(|count| *count <= 30),
            "{per_second:?}"
        );
    }
}
