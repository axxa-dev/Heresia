//! What a process is on Android. The kernel says who runs it (its uid) and what it calls itself (its command line);
//! an application there is a package, and every package a person installs runs under a uid of its own.
use crate::{Application, ApplicationIcon, ApplicationUsage, ProcessKey};
use languages::title;
use std::{
    collections::{BTreeMap, HashMap},
    sync::OnceLock,
};

/// Uids of one person's profile: `uid = profile * PER_PROFILE + application`.
const PER_PROFILE: u32 = 100_000;

/// The profile and the number of the application that runs under `uid`, `None` for the system's own programs.
pub(crate) fn application_uid(uid: u32) -> Option<(u32, u32)> {
    let (profile, number) = (uid / PER_PROFILE, uid % PER_PROFILE);
    // Installed packages, and the isolated processes an application starts (a page of a browser).
    matches!(number, 10_000..=19_999 | 90_000..=99_999).then_some((profile, number))
}

fn isolated(number: u32) -> bool {
    number >= 90_000
}

/// The name a process gave itself: the first word of its command line, `None` while it has none or still waits in the
/// zygote's pool for an application to become.
pub(crate) fn command_name(command: &[u8]) -> Option<String> {
    const LONGEST: usize = 256;
    let first = command.split(|&byte| byte == 0).next()?;
    let name = std::str::from_utf8(first).ok()?.trim();
    // A native program is named by its path.
    let name = if name.starts_with('/') {
        name.rsplit('/').next()?
    } else {
        name
    };
    (!name.is_empty()
        && name.len() <= LONGEST
        && !name.starts_with('<')
        && !name.chars().any(char::is_control))
    .then(|| name.to_owned())
}

/// The package in the name of a process: `com.example.app:service` runs for `com.example.app`.
pub(crate) fn package(name: &str) -> Option<&str> {
    let package = name.split(':').next()?;
    let part = |part: &str| {
        part.starts_with(|first: char| first.is_ascii_alphabetic())
            && part
                .chars()
                .all(|letter| letter.is_ascii_alphanumeric() || letter == '_')
    };
    (package.contains('.') && package.split('.').all(part)).then_some(package)
}

/// One process as the kernel shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Runs {
    pub key: ProcessKey,
    pub uid: u32,
    pub name: String,
}

/// The applications that run, each with all of its processes. A process without the name of a package, such as a
/// program an application started, belongs to the application whose uid it has.
pub(crate) fn applications(processes: &[Runs]) -> Vec<Application> {
    let mut of_uid: BTreeMap<u32, &str> = BTreeMap::new();
    for one in processes {
        if application_uid(one.uid).is_some_and(|(_, number)| !isolated(number))
            && let Some(package) = package(&one.name)
        {
            // Packages may share a uid; the process that carries only the package's name speaks for it.
            if package == one.name {
                of_uid.insert(one.uid, package);
            } else {
                of_uid.entry(one.uid).or_insert(package);
            }
        }
    }
    let mut groups: BTreeMap<(u32, &str), Vec<&Runs>> = BTreeMap::new();
    for one in processes {
        let Some((profile, _)) = application_uid(one.uid) else {
            continue;
        };
        if let Some(package) = package(&one.name).or_else(|| of_uid.get(&one.uid).copied()) {
            groups.entry((profile, package)).or_default().push(one);
        }
    }
    groups
        .into_iter()
        .filter_map(|((profile, package), members)| {
            let main = members.iter().find(|one| one.name == package);
            let root = main.or(members.first())?.key;
            Some(Application {
                id: identity(profile, package),
                name: package.to_owned(),
                root,
                members: members.iter().map(|one| one.key).collect(),
                usage: Some(ApplicationUsage::default()),
                icon: None,
                profile: None,
            })
        })
        .collect()
}

/// The uid of each application: of the process that speaks for it, or of another that is not isolated.
pub(crate) fn uids(applications: &[Application], processes: &[Runs]) -> HashMap<String, u32> {
    let of_key: HashMap<ProcessKey, u32> = processes
        .iter()
        .filter(|one| application_uid(one.uid).is_some_and(|(_, number)| !isolated(number)))
        .map(|one| (one.key, one.uid))
        .collect();
    applications
        .iter()
        .filter_map(|app| {
            let uid = std::iter::once(&app.root)
                .chain(&app.members)
                .find_map(|key| of_key.get(key))?;
            Some((app.id.clone(), *uid))
        })
        .collect()
}

/// What a package calls itself, its picture as a PNG, and whose it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Described {
    /// `None` for a package Android does not tell this application about.
    pub name: Option<String>,
    pub icon: Option<Vec<u8>>,
    /// The name of its profile; `None` for the one this application runs in.
    pub profile: Option<String>,
}

/// Asks Android about the application that runs under a uid and has the name of a process; `None` where nothing is known.
pub type Describe = fn(u32, &str) -> Option<Described>;

static DESCRIBE: OnceLock<Describe> = OnceLock::new();

/// Who knows the packages, given once by the program that is an application itself: nobody else is told.
pub fn describe_packages(with: Describe) {
    let _ = DESCRIBE.set(with);
}

pub(crate) fn describer() -> Option<Describe> {
    DESCRIBE.get().copied()
}

/// What was asked about packages. Each is asked about once for as long as it runs, and once for every profile it runs in.
#[derive(Default)]
pub(crate) struct Names {
    known: HashMap<String, Option<Known>>,
    /// What the phone calls the other profiles, as last asked.
    profiles: BTreeMap<u32, String>,
}

struct Known {
    name: Option<String>,
    icon: Option<ApplicationIcon>,
    profile: Option<String>,
}

/// A picture is drawn for each: the first sample does not wait for those of the whole phone.
const ASKED_AT_ONCE: usize = 24;

impl Names {
    /// Give the applications the names and the pictures of their packages.
    /// `profiles` tells how the phone calls its other profiles, where that can be known; it is asked when one is new.
    pub(crate) fn give(
        &mut self,
        applications: &mut crate::Applications,
        describe: Describe,
        profiles: impl Fn() -> Option<BTreeMap<u32, String>>,
    ) {
        let mut asked = false;
        let mut left = ASKED_AT_ONCE;
        let mut seen = std::collections::HashSet::new();
        for one in &mut applications.entries {
            let Some((profile, package)) = package_of(&one.id) else {
                continue;
            };
            if !self.known.contains_key(&one.id) {
                if left == 0 {
                    continue;
                }
                left -= 1;
                // Only the profile is known of one that has nothing but isolated processes.
                let uid = applications.uids.get(&one.id).copied();
                let uid = uid.unwrap_or(profile * PER_PROFILE);
                let found = describe(uid, package).map(|found| Known {
                    name: found.name,
                    icon: found.icon.map(|bytes| ApplicationIcon {
                        // Another profile may hold another version of it.
                        uri: format!("android-package:{profile}:{package}"),
                        bytes: bytes.into(),
                    }),
                    profile: found.profile,
                });
                let elsewhere = found.as_ref().is_some_and(|known| known.profile.is_some());
                if elsewhere && !self.profiles.contains_key(&profile) && !asked {
                    asked = true;
                    self.profiles = profiles().unwrap_or_default();
                }
                self.known.insert(one.id.clone(), found);
            }
            if let Some(Some(known)) = self.known.get(&one.id) {
                if let Some(name) = &known.name {
                    one.name.clone_from(name);
                }
                one.icon.clone_from(&known.icon);
                // The name the person sees in the phone's own settings, where it has one.
                one.profile = known
                    .profile
                    .as_ref()
                    .map(|kind| self.profiles.get(&profile).unwrap_or(kind).clone());
            }
            seen.insert(one.id.clone());
        }
        // An update may bring another name; what runs no more is forgotten.
        self.known.retain(|id, _| seen.contains(id));
    }
}

/// The profiles beside the main one, by number, as the phone calls them. Only the shell is told.
pub(crate) fn profiles_here() -> BTreeMap<u32, String> {
    std::process::Command::new("/system/bin/cmd")
        .args(["user", "list", "-v"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|said| profile_names(&String::from_utf8_lossy(&said.stdout)))
        .unwrap_or_default()
}

/// The numbers of the profiles that are open now. One that is locked is not looked into.
pub(crate) fn open_profiles_here() -> Vec<u32> {
    std::process::Command::new("/system/bin/cmd")
        .args(["user", "list", "-v"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map(|said| open_profiles(&String::from_utf8_lossy(&said.stdout)))
        .unwrap_or_default()
}

fn open_profiles(said: &str) -> Vec<u32> {
    said.lines()
        .filter(|line| line.contains("(running)"))
        .filter_map(|line| {
            let (_, rest) = line.split_once(": id=")?;
            rest.split_once(',')?.0.parse().ok()
        })
        .collect()
}

/// Reads lines such as `2: id=13, name=Work, type=profile.MANAGED, flags=… (running)`.
fn profile_names(said: &str) -> BTreeMap<u32, String> {
    said.lines()
        .filter_map(|line| {
            let (_, rest) = line.split_once(": id=")?;
            let (number, rest) = rest.split_once(", name=")?;
            // A person may write a comma, and anything else, into the name. Before Android 12 no type is said.
            let (rest, flags) = rest.rsplit_once(", flags=")?;
            let name = rest.rsplit_once(", type=").map_or(rest, |(name, _)| name);
            let flags = flags.split(' ').next()?;
            // The main one is called by the name of the person.
            let name: String = name
                .chars()
                .filter(|one| !one.is_control())
                .take(64)
                .collect();
            (flags.split('|').any(|flag| flag == "PROFILE")
                && !name.trim().is_empty()
                && name != "null")
                .then_some((number.parse().ok()?, name))
        })
        .collect()
}

/// What a person would call the storage mounted at `point`; `None` for the dozens of read-only pieces the system is made of.
pub(crate) fn storage(point: &std::path::Path) -> Option<String> {
    if point == std::path::Path::new("/data") {
        return Some(title!("Internal storage").into());
    }
    let card = point
        .strip_prefix("/mnt/media_rw")
        .or_else(|_| point.strip_prefix("/storage"))
        .ok()?
        .to_str()?;
    // Cards and sticks are named by the number of their file system; the rest there are views of the internal storage.
    let numbered = |name: &str| {
        name.len() >= 8
            && name
                .chars()
                .all(|one| one.is_ascii_hexdigit() || one == '-')
    };
    numbered(card).then(|| format!("Card {card}"))
}

/// A uid that stands for a profile where no application of it is meant.
pub(crate) fn first_uid(profile: u32) -> Option<u32> {
    profile.checked_mul(PER_PROFILE)
}

pub(crate) fn identity(profile: u32, package: &str) -> String {
    format!("android:{profile}:{package}")
}

/// The profile and the package an application's id names.
pub fn package_of(id: &str) -> Option<(u32, &str)> {
    let (profile, name) = id.strip_prefix("android:")?.split_once(':')?;
    Some((
        profile.parse().ok()?,
        package(name).filter(|found| *found == name)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(pid: u32, uid: u32, name: &str) -> Runs {
        Runs {
            key: ProcessKey { pid, start_time: 1 },
            uid,
            name: name.into(),
        }
    }

    #[test]
    fn a_process_is_named_by_its_command_line_once_it_is_somebody() {
        let named = |bytes: &[u8]| command_name(bytes);
        assert_eq!(
            named(b"com.example.app:push\0\0\0").as_deref(),
            Some("com.example.app:push")
        );
        assert_eq!(
            named(b"/system/bin/surfaceflinger\0").as_deref(),
            Some("surfaceflinger")
        );
        for nobody in [&b""[..], b"\0\0", b"<pre-initialized>\0", b"\xff\xfe\0"] {
            assert_eq!(named(nobody), None, "{nobody:?}");
        }
    }

    fn running(processes: &[Runs]) -> crate::Applications {
        let entries = applications(processes);
        crate::Applications {
            uids: uids(&entries, processes),
            entries,
            ..crate::Applications::default()
        }
    }

    #[test]
    fn only_the_profiles_that_are_open_are_looked_into() {
        let said = "3 users:\n\
             0: id=0, name=Me, type=full.SYSTEM, flags=ADMIN|FULL|MAIN|PRIMARY|SYSTEM (running)\n\
             1: id=10, name=Private space, type=profile.PRIVATE, flags=PROFILE|QUIET_MODE\n\
             2: id=13, name=Work, in two words, type=profile.MANAGED, flags=PROFILE (running)\n";
        assert_eq!(open_profiles(said), [0, 13]);
    }

    #[test]
    fn a_profile_is_called_what_the_phone_calls_it() {
        let names = profile_names(
            "0: id=0, name=Ada, type=full.SYSTEM, flags=ADMIN|FULL (running) (current)\n\
             1: id=10, name=Private space, type=profile.PRIVATE, flags=PROFILE|QUIET_MODE (parentId=0)\n\
             2: id=13, name=Work, in two words, type=profile.MANAGED, flags=PROFILE (running)\n\
             3: id=14, name=null, type=profile.CLONE, flags=PROFILE\n\
             1: id=15, name=Trial, flags=INITIALIZED|MANAGED_PROFILE|PROFILE (running)\n\
             nothing of the kind\n",
        );
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            [
                (10, "Private space".to_owned()),
                (13, "Work, in two words".to_owned()),
                (15, "Trial".to_owned())
            ]
        );
    }

    #[test]
    fn a_package_is_asked_about_once_while_it_runs_and_a_few_at_a_time() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        fn describe(_: u32, package: &str) -> Option<Described> {
            ASKED.fetch_add(1, Ordering::Relaxed);
            (package != "com.example.app1").then(|| Described {
                name: Some(format!("App {package}")),
                icon: Some(vec![1]),
                profile: None,
            })
        }
        let processes: Vec<_> = (0..30)
            .map(|one| runs(100 + one, 10_100 + one, &format!("com.example.app{one}")))
            .collect();
        let mut names = Names::default();
        let mut apps = running(&processes);
        names.give(&mut apps, describe, || None);
        assert_eq!(ASKED.load(Ordering::Relaxed), ASKED_AT_ONCE);
        for _ in 0..2 {
            apps = running(&processes);
            names.give(&mut apps, describe, || None);
        }
        assert_eq!(ASKED.load(Ordering::Relaxed), 30);
        for app in &apps.entries {
            let package = package_of(&app.id).expect("a package").1;
            if package == "com.example.app1" {
                assert_eq!((app.name.as_str(), &app.icon), (package, &None));
            } else {
                assert_eq!(app.name, format!("App {package}"));
                assert!(app.icon.is_some());
            }
        }
        // It ended and started again: it may be another version.
        names.give(&mut crate::Applications::default(), describe, || None);
        names.give(&mut running(&processes[..1]), describe, || None);
        assert_eq!(ASKED.load(Ordering::Relaxed), 31);
    }

    #[test]
    fn a_package_that_runs_in_two_profiles_is_asked_about_in_each_and_says_whose_it_is() {
        fn describe(uid: u32, package: &str) -> Option<Described> {
            Some(match (uid, package) {
                (10_100, _) => Described {
                    name: Some("Web".into()),
                    ..Described::default()
                },
                (1_110_100, _) => Described {
                    name: Some("Web".into()),
                    icon: Some(vec![1]),
                    profile: Some("Work".into()),
                },
                // A process with a name of its own: its package is found by who runs it.
                (1_110_300, "com.example.process.shared") => Described {
                    name: Some("Shared".into()),
                    profile: Some("Work".into()),
                    ..Described::default()
                },
                // Android says nothing of it, but the profile is known.
                _ => Described {
                    profile: Some("Work".into()),
                    ..Described::default()
                },
            })
        }
        let mut apps = running(&[
            runs(1, 10_100, "com.example.web"),
            runs(2, 1_110_100, "com.example.web"),
            runs(3, 1_110_200, "com.example.hidden"),
            runs(4, 1_110_300, "com.example.process.shared"),
        ]);
        Names::default().give(&mut apps, describe, || None);
        let mut shown: Vec<_> = apps
            .entries
            .iter()
            .map(|app| (app.root.pid, app.name.as_str(), app.profile.as_deref()))
            .collect();
        shown.sort_unstable();
        assert_eq!(
            shown,
            [
                (1, "Web", None),
                (2, "Web", Some("Work")),
                (3, "com.example.hidden", Some("Work")),
                (4, "Shared", Some("Work")),
            ]
        );
    }

    #[test]
    fn only_the_storage_a_person_fills_is_shown() {
        let named = |point: &str| storage(std::path::Path::new(point));
        assert_eq!(named("/data").as_deref(), Some("Internal storage"));
        for card in ["/storage/12AB-34CD", "/mnt/media_rw/12AB-34CD"] {
            assert_eq!(named(card).as_deref(), Some("Card 12AB-34CD"));
        }
        for piece in [
            "/",
            "/vendor",
            "/apex/com.android.art",
            "/data/user/0",
            "/storage/emulated",
            "/storage/self",
            "/metadata",
        ] {
            assert_eq!(named(piece), None, "{piece}");
        }
    }

    #[test]
    fn processes_belong_to_the_package_that_runs_them() {
        let apps = applications(&[
            runs(10, 1000, "system_server"),
            runs(20, 10_100, "com.example.web:push"),
            runs(21, 10_100, "com.example.web"),
            // A page of the browser has a uid nobody else has, and the browser's name.
            runs(
                22,
                99_001,
                "com.example.web:sandboxed_process0:org.example.Page:0",
            ),
            // A program that the application started has only its uid.
            runs(23, 10_100, "sh"),
            // The same package in another profile is another application.
            runs(30, 1_110_100, "com.example.web"),
            runs(40, 10_200, "nobody"),
        ]);
        let shown: Vec<_> = apps
            .iter()
            .map(|app| {
                let members: Vec<_> = app.members.iter().map(|key| key.pid).collect();
                (app.id.as_str(), app.root.pid, members)
            })
            .collect();
        assert_eq!(
            shown,
            [
                ("android:0:com.example.web", 21, vec![20, 21, 22, 23]),
                ("android:11:com.example.web", 30, vec![30]),
            ]
        );
    }

    #[test]
    fn only_an_application_s_id_names_a_package() {
        assert_eq!(
            package_of("android:11:com.example.web"),
            Some((11, "com.example.web"))
        );
        for other in [
            "firefox.desktop",
            "android:x:com.example",
            "android:0:sh",
            "android:0:com.example;reboot",
            "android:0:com.example:push",
            "android:0:-n.example",
        ] {
            assert_eq!(package_of(other), None, "{other}");
        }
    }
}
