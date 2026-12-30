use super::{
    InstalledAction, InstalledApp, Launcher, Roots, Sizes, Source, bounded, deploy, files,
    modified, run, tree,
};
use crate::desktop_apps;
use languages::title;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) struct Installation {
    root: PathBuf,
    profile: String,
    option: String,
}

fn component(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.starts_with(['.', '-'])
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}

fn valid_id(id: &str) -> bool {
    component(id) && id.split('.').count() >= 3 && id.split('.').all(|part| !part.is_empty())
}

pub(super) fn app_id(app: &InstalledApp) -> Option<&str> {
    (matches!(app.source, Source::Flatpak(_)) && valid_id(&app.package)).then_some(&app.package)
}

pub(super) fn installations(
    user: Option<PathBuf>,
    mut system: PathBuf,
    config: &Path,
) -> Vec<Installation> {
    let mut result = Vec::new();
    if let Some(root) = user {
        result.push(Installation {
            root,
            profile: title!("User").into(),
            option: "--user".into(),
        });
    }
    let mut extra = Vec::new();
    for file in files(&config.join("installations.d"), 128) {
        let path = file.path();
        if path.extension().is_none_or(|ext| ext != "conf") || !path.is_file() {
            continue;
        }
        let Some(text) = bounded::read_text(path, 65_536) else {
            continue;
        };
        let mut name = None;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                name = line
                    .strip_prefix("[Installation \"")
                    .and_then(|s| s.strip_suffix("\"]"))
                    .filter(|s| component(s));
            } else if let Some((key, value)) = line.split_once('=')
                && key.trim() == "Path"
                && let Some(id) = name.take()
                && Path::new(value.trim()).is_absolute()
            {
                let root = PathBuf::from(value.trim());
                if id == "default" {
                    system = root;
                } else {
                    extra.push(Installation {
                        root,
                        profile: id.to_owned(),
                        option: format!("--installation={id}"),
                    });
                }
            }
        }
    }
    result.push(Installation {
        root: system,
        profile: title!("System").into(),
        option: "--system".into(),
    });
    for item in extra {
        if !result
            .iter()
            .any(|other| other.profile == item.profile || other.root == item.root)
        {
            result.push(item);
        }
    }
    result
}

fn directories(path: &Path, limit: usize) -> impl Iterator<Item = String> {
    files(path, limit).filter_map(|file| {
        let name = file.file_name().into_string().ok()?;
        (component(&name) && file.file_type().ok()?.is_dir()).then_some(name)
    })
}

pub(super) fn exported(launcher: &Launcher, apps: &[InstalledApp]) -> bool {
    launcher
        .entry
        .flatpak
        .as_deref()
        .is_some_and(|id| apps.iter().any(|app| app_id(app) == Some(id)))
}

// Older deployments may not have an installed size. Only visit their
// application files on demand, never while building the list.
pub(super) fn file_size(roots: &Roots, app: &InstalledApp) -> Option<u64> {
    let installation = roots
        .installations
        .iter()
        .find(|i| Some(&i.profile) == app.profile.as_ref())?;
    let mut parts = app.target.as_deref()?.split('/');
    let (kind, id, arch, branch) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if kind != "app"
        || Some(id) != app_id(app)
        || !component(arch)
        || !component(branch)
        || parts.next().is_some()
    {
        return None;
    }
    tree::installed(&installation.root, [kind, id, arch, branch])
}

pub(super) fn list(roots: &Roots, launchers: &[Launcher]) -> Vec<InstalledApp> {
    let available = roots.program("flatpak").is_some();
    let mut apps = Vec::new();
    // A personal launcher can mask an export with the same desktop ID.
    // The running process then belongs to that launcher, not to the Flatpak.
    let mut seen: HashSet<_> = launchers
        .iter()
        .filter(|item| item.entry.flatpak.is_none())
        .map(|item| item.entry.id.clone())
        .collect();
    for installation in &roots.installations {
        let base = installation.root.join("app");
        for id in directories(&base, 4096).filter(|id| valid_id(id)) {
            let app = base.join(&id);
            let current = fs::read_link(app.join("current")).ok();
            let mut branches = Vec::new();
            for arch in directories(&app, 32) {
                for branch in directories(&app.join(&arch), 128) {
                    let relative = format!("{arch}/{branch}");
                    if app.join(&relative).join("active").is_dir() {
                        branches.push(relative);
                    }
                }
            }
            branches.sort();
            branches.sort_by_key(|name| current.as_deref() != Some(Path::new(name)));
            for branch in branches {
                let active = app.join(&branch).join("active");
                let info = deploy::read(&active, &id);
                let desktop = launchers
                    .iter()
                    .find(|l| l.entry.flatpak.as_deref() == Some(id.as_str()));
                let filename = format!("{id}.desktop");
                let exported = [
                    active.join("export/share/applications"),
                    installation.root.join("exports/share/applications"),
                ]
                .iter()
                .find_map(|dir| {
                    let path = dir.join(&filename);
                    if !path.is_file() {
                        return None;
                    }
                    let text = bounded::read_text(path, 65_536)?;
                    desktop_apps::parse_entry(id.clone(), &text)
                });
                let entry = exported.as_ref().or_else(|| desktop.map(|l| &l.entry));
                let mut key = desktop.map_or_else(|| id.clone(), |l| l.entry.id.clone());
                if !seen.insert(key.clone()) {
                    key = format!("{key}:{}:{branch}", installation.profile);
                }
                let mut actions = Vec::new();
                if available {
                    if roots
                        .home
                        .as_deref()
                        .is_some_and(|home| tree::has_cache(home, &id))
                    {
                        actions.push(InstalledAction::ClearCache);
                    }
                    actions.push(InstalledAction::Uninstall);
                }
                apps.push(InstalledApp {
                    id: key,
                    name: info
                        .name
                        .or_else(|| entry.map(|e| e.name.clone()))
                        .unwrap_or_else(|| match id.strip_suffix(".BaseApp") {
                            Some(base) => format!(
                                "{} {}",
                                base.rsplit('.').next().unwrap_or(base),
                                title!("application base")
                            ),
                            None => id.rsplit('.').next().unwrap_or(&id).to_owned(),
                        }),
                    package: id.clone(),
                    target: Some(format!("app/{id}/{branch}")),
                    profile: Some(installation.profile.clone()),
                    version: info.version,
                    source: Source::Flatpak(info.remote),
                    category: (entry.and_then(|e| e.categories.as_deref()))
                        .and_then(super::category),
                    enabled: true,
                    installed: None,
                    updated: active.symlink_metadata().ok().as_ref().and_then(modified),
                    sizes: Sizes {
                        app: info.size,
                        ..Sizes::default()
                    },
                    actions,
                    icon: entry.and_then(|e| e.icon.clone()),
                });
                if apps.len() >= 4096 {
                    return apps;
                }
            }
        }
    }
    apps
}

pub(super) fn act(
    roots: &Roots,
    app: &InstalledApp,
    action: InstalledAction,
) -> Result<(), String> {
    let missing = title!("The Flatpak installation is no longer available.");
    let program = roots.program("flatpak").ok_or(missing)?;
    if action == InstalledAction::ClearCache {
        let id = app_id(app).ok_or(missing)?;
        let home = roots.home.as_deref().ok_or(missing)?;
        let Some((true, running)) = run(
            Command::new(program).args(["ps", "--columns=application"]),
            true,
        ) else {
            return Err(title!("Could not check whether the application is running.").into());
        };
        if running.lines().any(|line| line.trim() == id) {
            return Err(title!("Close the application before clearing its cache.").into());
        }
        return tree::clear(home, id)
            .map_err(|_| title!("Could not clear the application cache.").into());
    }
    let installation = roots
        .installations
        .iter()
        .find(|i| Some(&i.profile) == app.profile.as_ref())
        .ok_or(missing)?;
    let reference = app.target.as_deref().ok_or(missing)?;
    let mut command = Command::new(program);
    match installation.option.as_str() {
        "--user" => command.env("FLATPAK_USER_DIR", &installation.root),
        "--system" => command.env("FLATPAK_SYSTEM_DIR", &installation.root),
        _ => command.env("FLATPAK_CONFIG_DIR", &roots.config),
    };
    command.args([
        "uninstall",
        &installation.option,
        "--noninteractive",
        reference,
    ]);
    match run(&mut command, false) {
        Some((true, _)) => Ok(()),
        Some((false, error))
            if {
                let error = error.to_ascii_lowercase();
                [
                    "permission",
                    "denied",
                    "not authorized",
                    "not allowed",
                    "authentication",
                    "not permitted",
                    "not authorised",
                    "accessdenied",
                ]
                .iter()
                .any(|reason| error.contains(reason))
            } =>
        {
            Err(title!("You do not have permission to uninstall this Flatpak.").into())
        }
        _ => Err(title!("Flatpak could not uninstall this application.").into()),
    }
}
