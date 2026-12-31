//! Installed applications come from launchers and deployments, not the distribution's package list.
use super::{Category, Done, InstalledAction, InstalledApp, Sizes, Source};
use crate::{bounded, desktop_apps};
use languages::title;
use std::{
    collections::HashSet,
    env, fs,
    io::{self, Read},
    os::{
        fd::OwnedFd,
        unix::{fs::PermissionsExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant, UNIX_EPOCH},
};

mod appimage;
mod deploy;
mod flatpak;
mod tree;

#[cfg(test)]
mod tests;

struct Roots {
    home: Option<PathBuf>,
    data: Option<PathBuf>,
    dirs: Vec<PathBuf>,
    desktops: Vec<String>,
    path: Vec<PathBuf>,
    config: PathBuf,
    installations: Vec<flatpak::Installation>,
}

fn directory(key: &str) -> Option<PathBuf> {
    env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

impl Roots {
    fn current() -> Self {
        let home = directory("HOME");
        let data =
            directory("XDG_DATA_HOME").or_else(|| home.as_ref().map(|p| p.join(".local/share")));
        let config = directory("FLATPAK_CONFIG_DIR").unwrap_or_else(|| "/etc/flatpak".into());
        let installations = flatpak::installations(
            directory("FLATPAK_USER_DIR").or_else(|| data.as_ref().map(|p| p.join("flatpak"))),
            directory("FLATPAK_SYSTEM_DIR").unwrap_or_else(|| "/var/lib/flatpak".into()),
            &config,
        );
        Self {
            home,
            data,
            config,
            dirs: desktop_apps::data_dirs(),
            desktops: env::var("XDG_CURRENT_DESKTOP")
                .unwrap_or_default()
                .split(':')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
            path: env::split_paths(&env::var_os("PATH").unwrap_or_default())
                .filter(|p| p.is_absolute())
                .collect(),
            installations,
        }
    }

    fn program(&self, name: &str) -> Option<PathBuf> {
        let executable = |path: &PathBuf| {
            path.metadata()
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        };
        if Path::new(name).is_absolute() {
            return Some(PathBuf::from(name)).filter(executable);
        }
        if name.contains('/') {
            return None;
        }
        self.path.iter().map(|dir| dir.join(name)).find(executable)
    }
}

fn files(path: &Path, limit: usize) -> impl Iterator<Item = fs::DirEntry> {
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .take(limit)
        .flatten()
}

fn modified(metadata: &fs::Metadata) -> Option<u64> {
    Some(
        metadata
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_secs(),
    )
}

fn field<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut active = false;
    let mut value = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            active = line == section;
        } else if active
            && let Some((k, v)) = line.split_once('=')
            && k == key
        {
            value = Some(v);
        }
    }
    value
}

/// The first of the categories of a desktop entry that Heresia has a word for, from the narrow to the broad.
fn category(all: &str) -> Option<Category> {
    const KNOWN: [(&str, Category); 12] = [
        ("Game", Category::Games),
        ("Accessibility", Category::Accessibility),
        ("Development", Category::Development),
        ("InstantMessaging", Category::Social),
        ("Chat", Category::Social),
        ("Maps", Category::Maps),
        ("Graphics", Category::Images),
        ("Audio", Category::Audio),
        ("Video", Category::Video),
        ("Office", Category::Productivity),
        ("System", Category::Tools),
        ("Utility", Category::Tools),
    ];
    (KNOWN.iter())
        .find(|(name, _)| all.split(';').any(|one| one.trim() == *name))
        .map(|(_, category)| *category)
}

struct Launcher {
    entry: desktop_apps::Entry,
    path: PathBuf,
    personal: bool,
    direct: Option<PathBuf>,
    command: Option<String>,
}

fn launcher(roots: &Roots, path: PathBuf, id: String, personal: bool) -> Option<Launcher> {
    if !path.is_file() {
        return None;
    }
    let text = bounded::read_text(&path, 65_536)?;
    let mut entry = desktop_apps::parse_entry(id, &text)?;
    let key = |k| field(&text, "[Desktop Entry]", k);
    let matches = |list: &str| {
        list.split(';')
            .any(|name| roots.desktops.iter().any(|d| d == name))
    };
    if key("OnlyShowIn").is_some_and(|list| !matches(list))
        || key("NotShowIn").is_some_and(matches)
        || entry
            .try_exec
            .as_deref()
            .is_some_and(|cmd| roots.program(cmd).is_none())
    {
        return None;
    }
    let mut direct = None;
    let exec = key("Exec").filter(|s| !s.is_empty());
    if let Some(words) = exec.and_then(desktop_apps::command_words)
        && let Some(program) = words.first()
    {
        let command = Path::new(program);
        if command.file_name().is_some_and(|n| n == "flatpak")
            && words.get(1).is_some_and(|arg| arg == "run")
        {
            if entry.flatpak.is_none() {
                entry.flatpak = words
                    .iter()
                    .skip(2)
                    .find(|arg| !arg.starts_with('-'))
                    .cloned();
            }
        } else if command.is_absolute() && !program.contains('%') {
            direct = Some(command.to_owned());
        }
    }
    Some(Launcher {
        entry,
        path,
        personal,
        direct,
        command: exec
            .filter(|_| key("DBusActivatable") != Some("true"))
            .map(str::to_owned),
    })
}

fn launchers(roots: &Roots) -> Vec<Launcher> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for dir in roots.dirs.iter().filter(|dir| dir.is_absolute()).take(128) {
        let personal = roots.data.as_ref() == Some(dir);
        let mut pending = vec![(dir.join("applications"), String::new(), 0)];
        let mut remaining = 4096;
        while let Some((folder, prefix, depth)) = pending.pop() {
            for file in files(&folder, remaining) {
                remaining -= 1;
                let Ok(name) = file.file_name().into_string() else {
                    continue;
                };
                if depth < 6 && file.file_type().is_ok_and(|t| t.is_dir()) {
                    pending.push((file.path(), format!("{prefix}{name}-"), depth + 1));
                } else if let Some(stem) = name.strip_suffix(".desktop") {
                    let id = format!("{prefix}{stem}");
                    // A hidden override also masks the entry from a lower-priority directory.
                    if seen.insert(id.clone())
                        && let Some(item) = launcher(roots, file.path(), id, personal)
                    {
                        result.push(item);
                    }
                }
            }
        }
    }
    result.sort_by(|a, b| a.entry.id.cmp(&b.entry.id));
    result
}

pub(super) fn list() -> Vec<InstalledApp> {
    list_in(&Roots::current())
}

fn list_in(roots: &Roots) -> Vec<InstalledApp> {
    let launchers = launchers(roots);
    let mut apps = flatpak::list(roots, &launchers);
    let mut images = appimage::scan(roots);
    let mut commands = HashSet::new();
    for launcher in launchers {
        if flatpak::exported(&launcher, &apps) || appimage::associate(roots, &launcher, &mut images)
        {
            continue;
        }
        let entry = launcher.entry;
        // Two launchers can have different IDs but start exactly the same
        // application. A shared name or executable alone is not sufficient.
        if let Some(command) = launcher.command
            && !commands.insert((launcher.personal, entry.name.clone(), command))
        {
            continue;
        }
        apps.push(InstalledApp {
            package: entry.id.clone(),
            target: None,
            id: entry.id,
            name: entry.name,
            icon: entry.icon,
            category: entry.categories.as_deref().and_then(category),
            source: if launcher.personal {
                Source::Person
            } else {
                Source::System
            },
            profile: None,
            version: None,
            enabled: true,
            installed: None,
            updated: None,
            sizes: Sizes::default(),
            actions: Vec::new(),
        });
    }
    apps.extend(images.into_values());
    apps.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    apps
}

pub(super) fn sizes(app: &InstalledApp) -> Sizes {
    sizes_in(&Roots::current(), app)
}

fn sizes_in(roots: &Roots, app: &InstalledApp) -> Sizes {
    let mut sizes = Sizes {
        app: app.sizes.app,
        ..Sizes::default()
    };
    if let Some(id) = flatpak::app_id(app) {
        if sizes.app.is_none() {
            sizes.app = flatpak::file_size(roots, app);
        }
        if let Some(home) = roots.home.as_deref() {
            tree::measure(home, id, &mut sizes);
        }
    }
    sizes
}

pub(super) fn act(app: &InstalledApp, action: InstalledAction) -> Result<Done, String> {
    act_in(&Roots::current(), app, action)
}

fn act_in(roots: &Roots, app: &InstalledApp, action: InstalledAction) -> Result<Done, String> {
    let unsupported = title!("This cannot be done with this application here.");
    if !app.actions.contains(&action) {
        return Err(unsupported.into());
    }
    // Never use a path or a command supplied by the caller. Data and cache sizes
    // may have been filled in since the list was read.
    let current = list_in(roots)
        .into_iter()
        .find(|row| {
            row.id == app.id
                && row.source == app.source
                && row.package == app.package
                && row.target == app.target
                && row.profile == app.profile
                && row.name == app.name
                && row.version == app.version
                && row.updated == app.updated
                && (row.sizes.app.is_none() || row.sizes.app == app.sizes.app)
                && row.installed == app.installed
        })
        .ok_or_else(|| {
            title!("This application has changed. Refresh the list and try again.").to_owned()
        })?;
    if !current.actions.contains(&action) {
        return Err(unsupported.into());
    }
    match (&current.source, action) {
        (Source::Flatpak(_), InstalledAction::Uninstall | InstalledAction::ClearCache) => {
            flatpak::act(roots, &current, action)?
        }
        (Source::AppImage, InstalledAction::Uninstall) => appimage::trash(roots, &current)?,
        _ => return Err(unsupported.into()),
    }
    Ok(Done::default())
}

// Only explicit actions run helpers. No terminal, translated tool output or
// unbounded wait, even when a helper needs privileges it does not have.
fn run(command: &mut Command, capture_output: bool) -> Option<(bool, String)> {
    // Drain while waiting. A full pipe must not stall the operation, nor may
    // an inherited writer keep us waiting after the program has exited.
    let (mut reader, writer) = UnixStream::pair().ok()?;
    reader.set_nonblocking(true).ok()?;
    let output = Stdio::from(OwnedFd::from(writer));
    command.env("LC_ALL", "C").stdin(Stdio::null());
    if capture_output {
        command.stdout(output).stderr(Stdio::null());
    } else {
        command.stdout(Stdio::null()).stderr(output);
    }
    let mut child = command.spawn().ok()?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut bytes = Vec::new();
    loop {
        let status = child.try_wait();
        let remaining = 65_537 - bytes.len();
        let read = reader
            .by_ref()
            .take(remaining as u64)
            .read_to_end(&mut bytes);
        if bytes.len() > 65_536
            || read.is_err_and(|e| e.kind() != io::ErrorKind::WouldBlock)
            || status.is_err()
            || Instant::now() >= deadline
        {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        if let Ok(Some(status)) = status {
            return Some((status.success(), String::from_utf8(bytes).ok()?));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
