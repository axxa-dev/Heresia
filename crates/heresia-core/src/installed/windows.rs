//! What is installed on Windows: the programs whose installers wrote themselves in the registry, for everybody or for this
//! person, and the packages of the Microsoft Store and of the system. The list is the one Windows itself shows: an entry
//! that hides itself, or that is an update of another, is not in it.
use super::{InstalledAction, InstalledApp, Sizes, Source};

/// What an installer wrote about its program.
#[derive(Clone, Debug, Default)]
struct Entry {
    /// The key it is under, which is its own only within `hive`.
    key: String,
    hive: &'static str,
    name: Option<String>,
    version: Option<String>,
    icon: Option<String>,
    /// As `YYYYMMDD`, where it was written so.
    date: Option<String>,
    /// In KiB, as the installer reckoned it.
    size: Option<u32>,
    hidden: bool,
    /// The program that it updates or is a part of.
    parent: Option<String>,
    release: Option<String>,
}

impl Entry {
    fn app(self) -> Option<InstalledApp> {
        let name = said(self.name)?;
        let part = said(self.parent).is_some()
            || said(self.release).is_some_and(|kind| {
                ["Hotfix", "Security Update", "Update Rollup"].contains(&kind.as_str())
            });
        if self.hidden || part {
            return None;
        }
        Some(InstalledApp {
            id: format!("windows:{}:{}", self.hive, self.key),
            name,
            package: self.key,
            target: None,
            profile: None,
            version: said(self.version),
            source: Source::Installer,
            category: None,
            enabled: true,
            installed: self.date.as_deref().and_then(day),
            updated: None,
            sizes: Sizes {
                app: self
                    .size
                    .filter(|kib| *kib > 0)
                    .map(|kib| u64::from(kib) * 1024),
                ..Sizes::default()
            },
            actions: vec![InstalledAction::Info],
            icon: said(self.icon),
        })
    }
}

/// The programs and the packages in one list. An installer may register a package beside its program, for what only a
/// package can do; that one is not a second installation.
fn together(mut programs: Vec<InstalledApp>, packages: Vec<InstalledApp>) -> Vec<InstalledApp> {
    let own: Vec<_> = packages
        .into_iter()
        .filter(|package| {
            package.source != Source::Installer
                || programs.iter().all(|program| program.name != package.name)
        })
        .collect();
    programs.extend(own);
    programs
}

/// A text that says something.
fn said(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// The start of the day `YYYYMMDD`, in seconds since 1970.
fn day(text: &str) -> Option<u64> {
    if text.len() != 8 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let (year, month, day) = (
        text[..4].parse::<i64>().ok()?,
        text[4..6].parse::<i64>().ok()?,
        text[6..].parse::<i64>().ok()?,
    );
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days from the civil calendar, with the year starting in March.
    let year = if month <= 2 { year - 1 } else { year };
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = year * 365 + year / 4 - year / 100 + year / 400 + of_year - 719_468;
    u64::try_from(days * 86_400).ok()
}

/// The file of an icon and which of its icons it is: `"C:\a\b.exe",-3`.
fn icon_place(text: &str) -> (&str, i32) {
    let (path, index) = match text.rsplit_once(',') {
        Some((path, index)) => match index.trim().parse() {
            Ok(index) => (path, index),
            Err(_) => (text, 0),
        },
        None => (text, 0),
    };
    (path.trim().trim_matches('"'), index)
}

#[cfg(windows)]
pub(super) use system::{act, icon, list};

#[cfg(windows)]
mod system {
    use super::{Entry, icon_place, said, together};
    use crate::{
        ApplicationIcon,
        installed::{Done, InstalledAction, InstalledApp, Sizes, Source},
    };
    use languages::title;
    use std::{path::Path, process::Command};
    use windows::{
        ApplicationModel::{Package, PackageSignatureKind},
        Foundation::Size,
        Management::Deployment::PackageManager,
        Storage::Streams::DataReader,
        core::HSTRING,
    };
    use windows_registry::{CURRENT_USER, Key, LOCAL_MACHINE};

    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
    const PACKAGE: &str = "windows:package:";
    /// How large the picture of a package may be, in bytes.
    const PICTURE: u64 = 1 << 20;
    /// 100 ns steps from 1601, where Windows starts to count, to 1970.
    const TO_1970: i64 = 116_444_736_000_000_000;

    pub(in crate::installed) fn list() -> Vec<InstalledApp> {
        together(programs(), packages().unwrap_or_default())
    }

    fn programs() -> Vec<InstalledApp> {
        let machine = LOCAL_MACHINE.options().read().wow64_64().open(UNINSTALL);
        let machine_32 = LOCAL_MACHINE.options().read().wow64_32().open(UNINSTALL);
        let person = CURRENT_USER.options().read().open(UNINSTALL);
        [
            ("machine", machine),
            ("machine32", machine_32),
            ("person", person),
        ]
        .into_iter()
        .filter_map(|(hive, key)| Some((hive, key.ok()?)))
        .flat_map(|(hive, key)| {
            let names: Vec<String> = key.keys().map(Iterator::collect).unwrap_or_default();
            names
                .into_iter()
                .filter_map(|name| entry(hive, &key, name)?.app())
                .collect::<Vec<_>>()
        })
        .collect()
    }

    fn entry(hive: &'static str, all: &Key, name: String) -> Option<Entry> {
        let key = all.options().read().open(&name).ok()?;
        let text = |value: &str| key.get_string(value).ok();
        Some(Entry {
            hive,
            name: text("DisplayName"),
            version: text("DisplayVersion"),
            icon: text("DisplayIcon"),
            date: text("InstallDate"),
            size: key.get_u32("EstimatedSize").ok(),
            hidden: key
                .get_u32("SystemComponent")
                .is_ok_and(|hidden| hidden == 1),
            parent: text("ParentKeyName"),
            release: text("ReleaseType"),
            key: name,
        })
    }

    /// The packages of this person; asking for everybody's needs an administrator.
    fn packages() -> windows::core::Result<Vec<InstalledApp>> {
        let found = PackageManager::new()?.FindPackagesByUserSecurityId(&HSTRING::new())?;
        Ok(found
            .into_iter()
            .filter_map(|package| described(&package).ok().flatten())
            .collect())
    }

    /// `None` for what is only a part of others: a framework, a language, a piece that has no name of its own.
    fn described(package: &Package) -> windows::core::Result<Option<InstalledApp>> {
        if package.IsFramework()?
            || package.IsResourcePackage()?
            || package.IsOptional().unwrap_or(false)
        {
            return Ok(None);
        }
        let Some(name) = said(Some(package.DisplayName()?.to_string())) else {
            return Ok(None);
        };
        // What the system could not name in this language.
        if name.starts_with("ms-resource:") {
            return Ok(None);
        }
        let id = package.Id()?;
        let version = id.Version()?;
        let source = match package.SignatureKind()? {
            PackageSignatureKind::System => Source::System,
            PackageSignatureKind::Store => Source::Store("Microsoft Store".into()),
            _ => Source::Installer,
        };
        let installed = (package.InstalledDate().ok())
            .and_then(|date| u64::try_from((date.UniversalTime - TO_1970) / 10_000_000).ok())
            .filter(|seconds| *seconds > 0);
        Ok(Some(InstalledApp {
            id: format!("{PACKAGE}{}", id.FamilyName()?),
            name,
            package: id.FamilyName()?.to_string(),
            target: Some(id.FullName()?.to_string()),
            profile: None,
            version: Some(format!(
                "{}.{}.{}.{}",
                version.Major, version.Minor, version.Build, version.Revision
            )),
            source,
            category: None,
            enabled: true,
            installed,
            updated: None,
            sizes: Sizes::default(),
            actions: vec![InstalledAction::Info],
            icon: None,
        }))
    }

    pub(in crate::installed) fn icon(app: &InstalledApp) -> Option<ApplicationIcon> {
        if app.id.starts_with(PACKAGE) {
            return picture(app.target.as_deref()?).ok().flatten();
        }
        let (path, index) = icon_place(app.icon.as_deref()?);
        let path = Path::new(path);
        // Never another computer's file, which would be asked for over the network.
        let local = matches!(
            path.components().next(),
            Some(std::path::Component::Prefix(prefix))
                if matches!(prefix.kind(), std::path::Prefix::Disk(_))
        );
        (local && path.is_absolute())
            .then(|| crate::apps::file_icon(path, index))
            .flatten()
    }

    fn picture(full_name: &str) -> windows::core::Result<Option<ApplicationIcon>> {
        let package = PackageManager::new()?
            .FindPackageByUserSecurityIdPackageFullName(&HSTRING::new(), &full_name.into())?;
        let side = Size {
            Width: 48.,
            Height: 48.,
        };
        let stream = package
            .GetLogoAsRandomAccessStreamReference(side)?
            .OpenReadAsync()?
            .join()?;
        let length = stream.Size()?;
        if length == 0 || length > PICTURE {
            return Ok(None);
        }
        let reader = DataReader::CreateDataReader(&stream)?;
        reader.LoadAsync(length as u32)?.join()?;
        let mut bytes = vec![0; length as usize];
        reader.ReadBytes(&mut bytes)?;
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Ok(None);
        }
        Ok(Some(ApplicationIcon {
            uri: format!("windows-package:{full_name}.png"),
            bytes: bytes.into(),
        }))
    }

    /// Only Windows' own page: it is where a program is changed or taken away, with the rights that it asks for.
    pub(in crate::installed) fn act(
        _: &InstalledApp,
        action: InstalledAction,
    ) -> Result<Done, String> {
        if action != InstalledAction::Info {
            return Err(title!("This cannot be done with this application here.").into());
        }
        Command::new("explorer.exe")
            .arg("ms-settings:appsfeatures")
            .spawn()
            .map(|_| Done::default())
            .map_err(|_| title!("This cannot be done with this application here.").into())
    }

    #[cfg(test)]
    mod tests {
        /// Every Windows has packages of its own; what is read of each is whole.
        #[test]
        fn this_computer_says_what_is_installed_once_each() {
            let apps = super::list();
            assert!(!apps.is_empty());
            let mut ids: Vec<_> = apps.iter().map(|app| &app.id).collect();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), apps.len());
            assert!(apps.iter().all(|app| !app.name.trim().is_empty()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> Entry {
        Entry {
            key: "{1}".into(),
            hive: "machine",
            name: Some(name.into()),
            ..Entry::default()
        }
    }

    #[test]
    fn a_program_is_listed_with_what_its_installer_wrote_and_nothing_made_up() {
        let app = Entry {
            version: Some(" 2.1 ".into()),
            size: Some(2048),
            date: Some("20240229".into()),
            ..entry("Editor")
        }
        .app()
        .unwrap();
        assert_eq!(app.version.as_deref(), Some("2.1"));
        assert_eq!(app.sizes.app, Some(2 * 1024 * 1024));
        assert_eq!(app.installed, Some(1_709_164_800));

        let bare = Entry {
            size: Some(0),
            date: Some("2/29/2024".into()),
            ..entry("Bare")
        }
        .app()
        .unwrap();
        assert_eq!(
            (bare.version, bare.sizes.app, bare.installed),
            (None, None, None)
        );
    }

    #[test]
    fn what_windows_leaves_out_of_its_own_list_is_left_out() {
        assert!(entry("  ").app().is_none());
        assert!(
            Entry {
                hidden: true,
                ..entry("Part")
            }
            .app()
            .is_none()
        );
        assert!(
            Entry {
                parent: Some("Suite".into()),
                ..entry("Patch")
            }
            .app()
            .is_none()
        );
        assert!(
            Entry {
                release: Some("Security Update".into()),
                ..entry("Fix")
            }
            .app()
            .is_none()
        );
    }

    #[test]
    fn the_same_key_for_everybody_and_for_one_person_is_two_installations() {
        let person = Entry {
            hive: "person",
            ..entry("Editor")
        };
        assert_ne!(entry("Editor").app().unwrap().id, person.app().unwrap().id);
    }

    #[test]
    fn a_package_that_an_installer_put_beside_its_program_is_not_a_second_one() {
        let app = |name: &str, source: Source| InstalledApp {
            source,
            ..entry(name).app().unwrap()
        };
        let listed = together(
            vec![app("Browser", Source::Installer)],
            vec![
                app("Browser", Source::Installer),
                app("Browser", Source::Store("Microsoft Store".into())),
                app("Notes", Source::Installer),
            ],
        );
        let names: Vec<_> = listed.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, ["Browser", "Browser", "Notes"]);
        assert_ne!(listed[1].source, Source::Installer);
    }

    #[test]
    fn the_place_of_an_icon_is_read_as_installers_write_it() {
        assert_eq!(
            icon_place(r#""C:\Program Files\A\a.exe",-3"#),
            (r"C:\Program Files\A\a.exe", -3)
        );
        assert_eq!(icon_place(r"C:\A\a.ico"), (r"C:\A\a.ico", 0));
        assert_eq!(icon_place(r"C:\A, B\a.exe"), (r"C:\A, B\a.exe", 0));
    }

    #[test]
    fn a_day_that_is_not_one_is_not_read() {
        assert_eq!(day("19700101"), Some(0));
        assert_eq!(day("20240301"), Some(1_709_251_200));
        for wrong in ["", "20241301", "20240100", "2024-1-1", "19691231"] {
            assert_eq!(day(wrong), None, "{wrong}");
        }
    }
}
