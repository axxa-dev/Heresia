//! AppImages are ordinary files. Inspect only their ELF header, never run
//! them to get an icon, a version, or an embedded desktop file.
use super::{
    InstalledAction, InstalledApp, Launcher, Roots, Sizes, Source, files, launchers, modified, run,
};
use languages::title;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
};

type Images = HashMap<PathBuf, InstalledApp>;

fn inspect(path: &Path) -> Option<fs::Metadata> {
    // Downloads also holds private key material. Do not even read a header
    // from files identified as keys or certificate containers.
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str())
        && ["pem", "key", "p12", "pfx"]
            .iter()
            .any(|suffix| ext.eq_ignore_ascii_case(suffix))
    {
        return None;
    }
    let mut file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() {
        return None;
    }
    let mut magic = [0; 11];
    file.read_exact(&mut magic).ok()?;
    (&magic[..4] == b"\x7fELF" && &magic[8..10] == b"AI" && matches!(magic[10], 1 | 2))
        .then_some(metadata)
}

fn identity(metadata: &fs::Metadata) -> String {
    format!(
        "{}:{}:{}:{}",
        metadata.dev(),
        metadata.ino(),
        metadata.ctime(),
        metadata.ctime_nsec()
    )
}

fn personal(roots: &Roots, path: &Path, metadata: &fs::Metadata) -> bool {
    let Some(home) = roots.home.as_deref() else {
        return false;
    };
    let Ok(owner) = home.metadata() else {
        return false;
    };
    // The system can mount home through an alias. Trust that prefix, but
    // not any links substituted by a launcher below it.
    let expected = match path.strip_prefix(home) {
        Ok(relative) => home.canonicalize().map(|base| base.join(relative)),
        Err(_) => Ok(path.to_owned()),
    };
    metadata.is_file()
        && metadata.uid() == owner.uid()
        && expected.is_ok_and(|expected| path.canonicalize().is_ok_and(|p| p == expected))
        && path
            .parent()
            .and_then(|parent| parent.metadata().ok())
            .is_some_and(|m| m.uid() == owner.uid() && m.mode() & 0o300 == 0o300)
}

fn image(roots: &Roots, path: &Path) -> Option<InstalledApp> {
    let metadata = inspect(path)?;
    let package = path.to_str()?.to_owned();
    let filename = path.file_name()?.to_str()?;
    if filename.chars().any(char::is_control) {
        return None;
    }
    let name = match path.extension().and_then(|e| e.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("AppImage") => path.file_stem()?.to_str()?,
        _ => filename,
    };
    let mut actions = Vec::new();
    if roots.data.is_some() && personal(roots, path, &metadata) && roots.program("gio").is_some() {
        actions.push(InstalledAction::Uninstall);
    }
    Some(InstalledApp {
        id: format!("appimage:{package}"),
        name: name.into(),
        package,
        target: Some(identity(&metadata)),
        profile: None,
        version: None,
        source: Source::AppImage,
        category: None,
        enabled: true,
        installed: None,
        updated: modified(&metadata),
        sizes: Sizes {
            app: Some(metadata.len()),
            ..Sizes::default()
        },
        actions,
        icon: None,
    })
}

pub(super) fn scan(roots: &Roots) -> Images {
    let mut images = HashMap::new();
    let Some(home) = roots.home.as_ref() else {
        return images;
    };
    for folder in ["Applications", ".local/bin", "AppImages", "Downloads"] {
        let mut pending = vec![(home.join(folder), 0)];
        let mut remaining = 4096;
        while let Some((dir, depth)) = pending.pop() {
            if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                continue;
            }
            for file in files(&dir, remaining) {
                remaining -= 1;
                if file.file_name().as_encoded_bytes().starts_with(b".") {
                    continue;
                }
                let Ok(kind) = file.file_type() else { continue };
                if kind.is_dir() && depth < 3 {
                    pending.push((file.path(), depth + 1));
                } else if kind.is_file()
                    && let Some(app) = image(roots, &file.path())
                {
                    images.insert(file.path(), app);
                }
            }
        }
    }
    images
}

pub(super) fn associate(roots: &Roots, launcher: &Launcher, images: &mut Images) -> bool {
    let Some(path) = launcher
        .direct
        .as_ref()
        .or(launcher.entry.executable.as_ref())
    else {
        return false;
    };
    if launcher.personal
        && !images.contains_key(path)
        && path.is_file()
        && let Some(app) = image(roots, path)
    {
        images.insert(path.clone(), app);
    }
    let Some(app) = images.get_mut(path) else {
        return false;
    };
    if app.id.starts_with("appimage:") {
        app.id.clone_from(&launcher.entry.id);
        app.name.clone_from(&launcher.entry.name);
        app.icon.clone_from(&launcher.entry.icon);
    }
    true
}

pub(super) fn trash(roots: &Roots, app: &InstalledApp) -> Result<(), String> {
    let failed = title!("Could not move the AppImage to the trash.");
    let path = Path::new(&app.package);
    let desktop = launchers(roots).into_iter().find_map(|item| {
        if !item.personal || item.entry.id != app.id || item.direct.as_deref() != Some(path) {
            return None;
        }
        let metadata = item.path.symlink_metadata().ok()?;
        personal(roots, &item.path, &metadata).then(|| (item.path, identity(&metadata)))
    });
    // GIO's local backend implements the freedesktop trash specification,
    // including .trashinfo, collisions and the right trash for each volume.
    let gio = roots.program("gio").ok_or(failed)?;
    let home = roots.home.as_ref().ok_or(failed)?;
    let data = roots.data.as_ref().ok_or(failed)?;
    let move_file = |path: &Path| {
        let mut command = Command::new(&gio);
        command
            .env("GIO_USE_VFS", "local")
            .env("HOME", home)
            .env("XDG_DATA_HOME", data)
            .args(["trash", "--"])
            .arg(path);
        matches!(run(&mut command, false), Some((true, _)))
            && path
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    };
    let metadata = inspect(path).ok_or(failed)?;
    if !personal(roots, path, &metadata) || app.target != Some(identity(&metadata)) {
        return Err(failed.into());
    }
    if !move_file(path) {
        return Err(failed.into());
    }
    if let Some((launcher, stamp)) = desktop
        && launcher
            .symlink_metadata()
            .is_ok_and(|m| identity(&m) == stamp && personal(roots, &launcher, &m))
        && !move_file(&launcher)
    {
        return Err(
            title!("The AppImage is in the trash, but its launcher could not be moved.").into(),
        );
    }
    Ok(())
}
