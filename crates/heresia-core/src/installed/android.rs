//! The packages of a phone. Its package manager tells the application what is installed; what they take up, and everything
//! that is done to one, goes through the helper that runs with the rights of the shell.
#[cfg(target_os = "android")]
use super::Detail;
use super::{Category, Done, InstalledAction, InstalledApp, Sizes, Source, Usage};
use languages::title;
use serde::Deserialize;
#[cfg(target_os = "android")]
use std::sync::OnceLock;
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// One package as the Java side tells it.
#[derive(Deserialize)]
struct Told {
    package: String,
    name: String,
    profile: u32,
    profile_name: Option<String>,
    version: Option<String>,
    /// The store it came from, by its name.
    store: Option<String>,
    system: bool,
    enabled: bool,
    /// A person can open it.
    opens: bool,
    /// Milliseconds since 1970.
    installed: Option<u64>,
    updated: Option<u64>,
    /// Its package files.
    bytes: Option<u64>,
    /// The number Android has for its kind.
    #[serde(default)]
    category: Option<i32>,
}

/// The kinds of `ApplicationInfo.CATEGORY_*`.
fn category(number: i32) -> Option<Category> {
    Some(match number {
        0 => Category::Games,
        1 => Category::Audio,
        2 => Category::Video,
        3 => Category::Images,
        4 => Category::Social,
        5 => Category::News,
        6 => Category::Maps,
        7 => Category::Productivity,
        8 => Category::Accessibility,
        _ => return None,
    })
}

/// What may be done with it, `rights` being those of the shell. Without them Android lets an application only open another
/// and show the system's page about it. Heresia and what gives it its rights are not turned off from here, and of the phone's own parts only what a
/// person can open: without some of the others it would not start again.
fn actions(told: &Told, rights: bool) -> Vec<InstalledAction> {
    let mut actions = Vec::new();
    if told.opens && told.enabled {
        actions.push(InstalledAction::Open);
    }
    actions.push(InstalledAction::Info);
    if !rights {
        return actions;
    }
    // The cache of one application is not among them: the shell may only ask for all caches at once, and Android leaves
    // the question about one without an answer.
    actions.push(InstalledAction::SavePackage);
    if protected(&told.package) {
        return actions;
    }
    if !told.enabled {
        actions.push(InstalledAction::Enable);
    } else if !told.system || told.opens {
        actions.push(InstalledAction::Disable);
    }
    if !told.system {
        actions.push(InstalledAction::Uninstall);
    }
    actions
}

fn protected(package: &str) -> bool {
    package == "ro.athena"
        || package == "moe.shizuku.privileged.api"
        || package == "ro.heresia"
        || package.starts_with("ro.heresia.")
}

/// `beside` is what the shell told of the other profiles: an application is told only what can be opened there, so for
/// each profile the shell spoke of, its word is the whole one.
fn listed(json: &[u8], beside: Option<&str>, rights: bool) -> Vec<InstalledApp> {
    let mut told: Vec<Told> = serde_json::from_slice(json).unwrap_or_default();
    let more: Vec<Told> = beside
        .and_then(|beside| serde_json::from_str(beside).ok())
        .unwrap_or_default();
    let whole: std::collections::BTreeSet<u32> = more.iter().map(|one| one.profile).collect();
    told.retain(|one| one.profile_name.is_none() || !whole.contains(&one.profile));
    told.extend(more);
    told.into_iter()
        .filter(|told| crate::android::package(&told.package) == Some(&told.package))
        .map(|told| InstalledApp {
            id: crate::android::identity(told.profile, &told.package),
            actions: actions(&told, rights),
            name: if told.name.trim().is_empty() {
                told.package.clone()
            } else {
                told.name
            },
            source: match told.store {
                _ if told.system => Source::System,
                Some(store) => Source::Store(store),
                None => Source::Person,
            },
            package: told.package,
            target: None,
            profile: told.profile_name,
            version: told.version.filter(|version| !version.is_empty()),
            category: told.category.and_then(category),
            enabled: told.enabled,
            installed: told.installed.map(|millis| millis / 1000),
            updated: told.updated.map(|millis| millis / 1000),
            sizes: Sizes {
                app: told.bytes,
                ..Sizes::default()
            },
            icon: None,
        })
        .collect()
}

/// What only Java can ask of a phone, for a package by its profile and name.
#[cfg(target_os = "android")]
pub struct Phone {
    /// All packages: a JSON list of [`Told`].
    pub list: fn() -> Option<Vec<u8>>,
    /// One of them: the JSON of a [`Detail`].
    pub detail: fn(u32, &str) -> Option<Vec<u8>>,
    /// Opens it, or the system's page about it; whether it did.
    pub open: fn(u32, &str, bool) -> bool,
}
#[cfg(target_os = "android")]
static PHONE: OnceLock<Phone> = OnceLock::new();

/// Who is asked, once in a process.
#[cfg(target_os = "android")]
pub fn ask_phone(with: Phone) {
    let _ = PHONE.set(with);
}

#[cfg(target_os = "android")]
pub(super) fn detail(app: &InstalledApp) -> Option<Detail> {
    let (profile, package) = crate::android::package_of(&app.id)?;
    let mut detail: Detail =
        serde_json::from_slice(&(PHONE.get()?.detail)(profile, package)?).ok()?;
    if let Some(uid) = detail.uid {
        detail.usage = crate::helper::package_usage(profile, package.to_owned(), uid).flatten();
    }
    Some(detail)
}

/// In the helper: how a package was used.
pub(crate) fn usage_here(profile: u32, package: &str, uid: u32) -> Option<Usage> {
    let package = crate::android::package(package)?;
    let said = java(&["usage", &profile.to_string(), package, &uid.to_string()])?
        .stdin(Stdio::null())
        .output()
        .ok()?;
    serde_json::from_slice(&said.stdout).ok()
}

#[cfg(target_os = "android")]
pub(super) fn list() -> Vec<InstalledApp> {
    PHONE
        .get()
        .and_then(|phone| (phone.list)())
        .map(|json| {
            let rights = crate::helper::attached();
            // Its own profile is the one it has no name for.
            let own = serde_json::from_slice::<Vec<Told>>(&json)
                .ok()
                .and_then(|told| {
                    told.iter()
                        .find(|one| one.profile_name.is_none())
                        .map(|one| one.profile)
                });
            let beside = own
                .filter(|_| rights)
                .and_then(crate::helper::installed_beside);
            listed(&json, beside.as_deref(), rights)
        })
        .unwrap_or_default()
}

#[cfg(target_os = "android")]
pub(super) fn icon(app: &InstalledApp) -> Option<crate::ApplicationIcon> {
    let (profile, package) = crate::android::package_of(&app.id)?;
    let told = crate::android::describer()?(crate::android::first_uid(profile)?, package)?;
    Some(crate::ApplicationIcon {
        uri: format!("package:{}", app.id),
        bytes: told.icon?.into(),
    })
}

#[cfg(target_os = "android")]
pub(super) fn sizes(apps: &[InstalledApp]) -> Vec<Sizes> {
    let of: Vec<_> = apps
        .iter()
        .map(|app| {
            crate::android::package_of(&app.id)
                .map_or((0, String::new()), |(profile, name)| (profile, name.into()))
        })
        .collect();
    let read = crate::helper::package_sizes(of).unwrap_or_default();
    apps.iter()
        .enumerate()
        .map(|(index, app)| read.get(index).copied().flatten().unwrap_or(app.sizes))
        .collect()
}

#[cfg(target_os = "android")]
pub(super) fn act(app: &InstalledApp, action: InstalledAction) -> Result<Done, String> {
    let (profile, package) = crate::android::package_of(&app.id)
        .ok_or(title!("This cannot be done with this application here."))?;
    let page = action == InstalledAction::Info;
    if page || action == InstalledAction::Open {
        if PHONE
            .get()
            .is_some_and(|phone| (phone.open)(profile, package, page))
        {
            return Ok(Done::default());
        }
        // The page about one without an icon in another profile only the shell can open.
        if !page {
            return Err(title!("Android did not open it.").into());
        }
    }
    crate::helper::act_on_package(profile, package, app.version.as_deref(), action).unwrap_or_else(
        || Err(title!("Start Athena or Shizuku, and allow Heresia there, to do this.").into()),
    )
}

/// A program of Android with the application's own Java in it, as the shell runs it.
fn java(words: &[&str]) -> Option<Command> {
    // …/lib/arm64/libheresia_sampler.so stands beside …/base.apk.
    let here = std::env::current_exe().ok()?;
    let package = here.ancestors().nth(3)?.join("base.apk");
    let mut command = Command::new("/system/bin/app_process");
    command
        .env("CLASSPATH", package)
        .args(["/system/bin", "ro.heresia.Storage"])
        .args(words)
        .stderr(Stdio::null());
    Some(command)
}

/// In the helper: everything installed in the open profiles beside `own`, as Java tells it, each with the name the phone
/// has for its profile.
pub(crate) fn beside_here(own: u32) -> Option<String> {
    let names = crate::android::profiles_here();
    let mut words = vec!["installed".to_owned()];
    for profile in crate::android::open_profiles_here() {
        if profile != own {
            words.push(profile.to_string());
            words.push(match names.get(&profile) {
                Some(name) => name.clone(),
                None if profile == 0 => "Personal".into(),
                None => format!("Profile {profile}"),
            });
        }
    }
    if words.len() == 1 {
        return None;
    }
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let said = java(&words)?.stdin(Stdio::null()).output().ok()?;
    said.status
        .success()
        .then(|| String::from_utf8_lossy(&said.stdout).into_owned())
}

/// In the helper: what each package of a profile takes up now, in the order asked.
pub(crate) fn sizes_here(of: &[(u32, String)]) -> Vec<Option<Sizes>> {
    let asked: String = of
        .iter()
        .map(|(profile, package)| format!("{profile} {package}\n"))
        .collect();
    let said = java(&["sizes"]).and_then(|mut command| {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        // Its answer is longer than a pipe holds, and so may the question be: each has its own thread.
        let mut input = child.stdin.take()?;
        let writer = std::thread::spawn(move || {
            let _ = input.write_all(asked.as_bytes());
        });
        let said = child.wait_with_output().ok();
        let _ = writer.join();
        said
    });
    let said = said.map(|said| said.stdout).unwrap_or_default();
    measured(&String::from_utf8_lossy(&said), of.len())
}

/// Reads a line for each package asked about: `app data cache` in bytes, or `-` where Android said nothing.
fn measured(said: &str, count: usize) -> Vec<Option<Sizes>> {
    let mut read: Vec<_> = said
        .lines()
        .take(count)
        .map(|line| {
            let mut words = line.split(' ').map(|word| word.parse::<u64>().ok());
            let (app, data, cache) = (words.next()??, words.next()??, words.next()??);
            Some(Sizes {
                app: Some(app),
                // Android counts the cache as a part of the data.
                data: Some(data.saturating_sub(cache)),
                cache: Some(cache),
            })
        })
        .collect();
    read.resize(count, None);
    read
}

/// How long a program of Android may take. The helper answers nothing else meanwhile, and one that waits for an answer
/// that never comes is ended.
const DEADLINE: Duration = Duration::from_secs(40);

/// Whether a program of Android did what it was told. Some of them end well where they did nothing, and say so.
fn does(program: &str, arguments: &[&str], deadline: Duration) -> bool {
    let Ok(mut child) = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let until = Instant::now() + deadline;
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // They say a line or two, which the pipe holds.
    child.wait_with_output().is_ok_and(|said| {
        let words = String::from_utf8_lossy(&said.stdout);
        said.status.success() && !words.contains("Error") && !words.contains("Failure")
    })
}

/// In the helper: Android makes as much room as it can out of the caches of all applications.
pub(crate) fn clear_caches_here() -> Result<(), String> {
    does("/system/bin/pm", &["trim-caches", "999G"], DEADLINE)
        .then_some(())
        .ok_or_else(|| title!("Android refused to clear the caches.").into())
}

#[cfg(target_os = "android")]
pub(super) fn clear_caches() -> Result<(), String> {
    crate::helper::clear_caches().unwrap_or_else(|| {
        Err(title!("Start Athena or Shizuku, and allow Heresia there, to do this.").into())
    })
}

/// In the helper: does it to one package.
pub(crate) fn act_here(
    profile: u32,
    package: &str,
    version: Option<&str>,
    action: InstalledAction,
) -> Result<Done, String> {
    if crate::android::package(package) != Some(package) {
        return Err(title!("This cannot be done with this application here.").into());
    }
    if protected(package)
        && matches!(
            action,
            InstalledAction::Disable | InstalledAction::Enable | InstalledAction::Uninstall
        )
    {
        return Err(title!("Refused: this is Heresia itself, or what gives it its rights.").into());
    }
    let user = profile.to_string();
    let page = format!("package:{package}");
    let (program, arguments, refused): (_, &[&str], _) = match action {
        // The window opens it itself.
        InstalledAction::Open => return Err(title!("Android did not open it.").into()),
        InstalledAction::Info => (
            "/system/bin/am",
            &[
                "start",
                "--user",
                &user,
                "-a",
                "android.settings.APPLICATION_DETAILS_SETTINGS",
                "-d",
                &page,
            ],
            title!("Android did not open its page about this application."),
        ),
        InstalledAction::Disable => (
            "/system/bin/pm",
            &["disable-user", "--user", &user, package],
            title!("Android refused to disable this application."),
        ),
        InstalledAction::Enable => (
            "/system/bin/pm",
            &["enable", "--user", &user, package],
            title!("Android refused to enable this application."),
        ),
        InstalledAction::Uninstall => {
            #[cfg(target_os = "android")]
            if !crate::process_control::installed_by_a_person(&user, package) {
                return Err(title!(
                    "This application is a part of the phone. App info can turn it off."
                )
                .into());
            }
            (
                "/system/bin/pm",
                &["uninstall", "--user", &user, package],
                title!("Android refused to uninstall this application."),
            )
        }
        InstalledAction::ClearCache => {
            return Err(title!("This cannot be done with this application here.").into());
        }
        InstalledAction::SavePackage => {
            return save(&user, package, version, Path::new(DOWNLOADS)).ok_or_else(|| {
                title!("The package could not be saved. Is there room in Downloads?").into()
            });
        }
    };
    if does(program, arguments, DEADLINE) {
        Ok(Done::default())
    } else {
        Err(refused.into())
    }
}

/// Where a person looks for what was saved. The shell has only the storage of the main profile.
const DOWNLOADS: &str = "/storage/emulated/0/Download/Heresia";

/// `name-version`, with nothing in it that a path or a file system reads as something else.
fn file_name(package: &str, version: Option<&str>) -> String {
    let version: String = version
        .unwrap_or_default()
        .chars()
        .map(|one| match one {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' | '_' => one,
            _ => '_',
        })
        .take(48)
        .collect();
    if version.is_empty() {
        package.into()
    } else {
        format!("{package}-{version}")
    }
}

/// Copies the package: one file as it is, and one in pieces as an `.apks`, a ZIP of them all, which is what installers of
/// such packages read. It gets its name only when it is whole.
fn save(user: &str, package: &str, version: Option<&str>, into: &Path) -> Option<Done> {
    let said = Command::new("/system/bin/pm")
        .args(["path", "--user", user, package])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let said = String::from_utf8_lossy(&said.stdout);
    let files = pieces(&said);
    let first = files.first()?;
    std::fs::create_dir_all(into).ok()?;
    let name = file_name(package, version);
    let part = into.join(format!("{name}.part"));
    let (extension, whole) = if files.len() == 1 {
        ("apk", std::fs::copy(first, &part).is_ok())
    } else {
        let mut words = vec!["pack", part.to_str()?];
        words.extend(&files);
        let packed = java(&words)?
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status();
        ("apks", packed.is_ok_and(|status| status.success()))
    };
    let saved: PathBuf = into.join(format!("{name}.{extension}"));
    if whole && std::fs::rename(&part, &saved).is_ok() {
        Some(Done { saved: Some(saved) })
    } else {
        let _ = std::fs::remove_file(&part);
        None
    }
}

/// The files of `pm path`, a line `package:/data/app/…/base.apk` for each.
fn pieces(said: &str) -> Vec<&str> {
    said.lines()
        .filter_map(|line| line.trim().strip_prefix("package:"))
        .filter(|path| path.starts_with('/') && path.ends_with(".apk"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLD: &str = r#"[
        {"package":"org.example.maps","name":"Maps","profile":0,"version":"4.2","store":"F-Droid",
         "system":false,"enabled":true,"opens":true,"category":6,"installed":1700000000000,"updated":1700000100000,"bytes":5000},
        {"package":"com.android.phone","name":"Phone","profile":0,"category":-1,"system":true,"enabled":true,"opens":false},
        {"package":"org.example.music","name":" ","profile":10,"profile_name":"Work","system":false,"enabled":false,
         "opens":true},
        {"package":"ro.athena","name":"Athena","profile":0,"system":false,"enabled":true,"opens":true},
        {"package":"--user","name":"Not a package","profile":0,"system":false,"enabled":true,"opens":true}
    ]"#;

    #[test]
    fn a_package_says_where_it_is_from_and_only_what_can_be_done_with_it() {
        use InstalledAction::*;
        let apps = listed(TOLD.as_bytes(), None, true);
        let ids: Vec<_> = apps.iter().map(|app| app.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "android:0:org.example.maps",
                "android:0:com.android.phone",
                "android:10:org.example.music",
                "android:0:ro.athena"
            ]
        );
        assert_eq!(apps[0].source, Source::Store("F-Droid".into()));
        assert_eq!(apps[0].installed, Some(1_700_000_000));
        assert_eq!(
            apps[0].actions,
            [Open, Info, SavePackage, Disable, Uninstall]
        );
        assert_eq!(apps[0].category, Some(Category::Maps));
        assert_eq!(apps[1].source, Source::System);
        assert_eq!(apps[1].sizes, Sizes::default(), "not read is not zero");
        assert_eq!(apps[1].actions, [Info, SavePackage]);
        assert_eq!(apps[1].category, None, "Android has none for it");
        assert_eq!(apps[2].name, "org.example.music");
        assert_eq!(apps[2].source, Source::Person);
        assert!(apps[2].actions.contains(&Enable) && !apps[2].actions.contains(&Disable));
        assert!(!apps[2].actions.contains(&Open), "it is disabled");
        assert_eq!(apps[3].actions, [Open, Info, SavePackage]);
        assert!(
            (listed(TOLD.as_bytes(), None, false).iter())
                .all(|app| (app.actions.iter()).all(|action| matches!(action, Open | Info))),
            "nothing is done to one without rights"
        );
        assert!(listed(b"no list", None, true).is_empty());
    }

    #[test]
    fn sizes_are_told_apart_and_a_silent_package_has_none() {
        let read = measured("100 70 20\n-\n5 6", 4);
        assert_eq!(
            read[0],
            Some(Sizes {
                app: Some(100),
                data: Some(50),
                cache: Some(20)
            })
        );
        assert_eq!(read[1..], [None, None, None]);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_never_answers_is_ended() {
        let start = Instant::now();
        assert!(!does(
            "/bin/sh",
            &["-c", "sleep 30"],
            Duration::from_millis(100)
        ));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(does("/bin/sh", &["-c", "echo Success"], DEADLINE));
        assert!(!does("/bin/sh", &["-c", "echo Failure"], DEADLINE));
    }

    #[test]
    fn a_saved_package_has_a_plain_name() {
        assert_eq!(
            file_name("org.example", Some("1.2 (3)/..")),
            "org.example-1.2__3__.."
        );
        assert_eq!(file_name("org.example", None), "org.example");
        assert_eq!(
            pieces("package:/data/app/a/base.apk\npackage:/data/app/a/split_x.apk\nError\n"),
            ["/data/app/a/base.apk", "/data/app/a/split_x.apk"]
        );
    }

    #[test]
    fn what_gives_the_rights_is_not_taken_away_with_them() {
        for package in ["ro.heresia", "ro.heresia.trial", "ro.athena"] {
            for action in [InstalledAction::Uninstall, InstalledAction::Disable] {
                assert!(act_here(0, package, None, action).is_err());
            }
        }
        assert!(act_here(0, "a; reboot", None, InstalledAction::Info).is_err());
    }

    #[test]
    fn the_shell_has_the_last_word_on_the_profiles_it_told_of() {
        let one = |package: &str, profile: u32, name: &str| {
            format!(
                r#"{{"package":"{package}","name":"{package}","profile":{profile},"profile_name":{name},"system":false,"enabled":true,"opens":false}}"#
            )
        };
        let own = format!(
            "[{},{},{}]",
            one("org.a", 0, "null"),
            one("org.a", 13, r#""Work""#),
            one("org.b", 10, r#""Private""#)
        );
        let beside = format!(
            "[{},{}]",
            one("org.a", 13, r#""Office""#),
            one("org.hidden", 13, r#""Office""#)
        );
        let ids = |beside: Option<&str>| -> Vec<(String, Option<String>)> {
            listed(own.as_bytes(), beside, true)
                .into_iter()
                .map(|app| (app.id, app.profile))
                .collect()
        };
        assert_eq!(ids(None).len(), 3);
        assert_eq!(ids(Some("nonsense")).len(), 3);
        let office = || Some("Office".to_owned());
        assert_eq!(
            ids(Some(&beside)),
            [
                ("android:0:org.a".into(), None),
                ("android:10:org.b".into(), Some("Private".into())),
                ("android:13:org.a".into(), office()),
                ("android:13:org.hidden".into(), office()),
            ]
        );
    }
}
