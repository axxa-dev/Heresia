//! Local WASM packages explicitly handed to the native installer for a decision later.
//! This directory is never a worker search path or a source of Store approvals.
use super::publish_new;
use crate::{config, plugin_host};
use heresia_api::api::{MANIFEST_FILE, Service, valid_id};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const MAX_PENDING: usize = 16;
const UNAVAILABLE: &str = "Cannot open the local extension review folder";

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Pending {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub digest: String,
}

fn root(profile: &Path) -> PathBuf {
    config::profile_dir(profile).join("extension-reviews")
}

impl Pending {
    /// A UI selection is a package ID, never a path supplied by another application.
    pub fn source(&self, profile: &Path) -> Option<PathBuf> {
        valid_id(&self.id).then(|| root(profile).join(&self.id))
    }
}

fn describe(source: &Path) -> Result<Pending, String> {
    let package = plugin_host::load(source).map_err(|error| error.to_string())?;
    description(source, package)
}

fn description(source: &Path, package: plugin_host::Package) -> Result<Pending, String> {
    let manifest = package.manifest;
    if !matches!(manifest.service, Service::Wasm { .. }) {
        return Err("Only WASM packages can be queued for review".into());
    }
    super::validate_source(source, source, &manifest.id)?;
    super::read_notice(source, "LICENSE")?;
    super::read_notice(source, "NOTICE")?;
    Ok(Pending {
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        description: manifest.description,
        digest: package.digest,
    })
}

fn entries(dir: &Path) -> Result<Vec<PathBuf>, String> {
    match fs::symlink_metadata(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Ok(meta) if meta.is_dir() => {}
        _ => return Err(UNAVAILABLE.into()),
    }
    let mut paths = Vec::new();
    for (index, entry) in fs::read_dir(dir)
        .map_err(|_| UNAVAILABLE)?
        .take(MAX_PENDING + 4)
        .enumerate()
    {
        if index >= MAX_PENDING + 3 {
            return Err("Too many local extension review entries".into());
        }
        let entry = entry.map_err(|_| UNAVAILABLE)?;
        if entry.file_name().to_str().is_some_and(valid_id) {
            paths.push(entry.path());
        }
        if paths.len() > MAX_PENDING {
            return Err("Too many local extension reviews".into());
        }
    }
    Ok(paths)
}

/// The lifecycle worker reads at most a bounded set. Never pass these records to Runtime::start.
pub(crate) fn list(profile: &Path, problems: &mut Vec<String>) -> Vec<Pending> {
    let mut pending = Vec::new();
    let paths = match entries(&root(profile)) {
        Ok(paths) => paths,
        Err(error) => {
            problems.push(error);
            return pending;
        }
    };
    let installed = plugin_host::user_root(profile);
    for path in paths {
        if let Some(id) = path.file_name()
            && !installed.join(id).exists()
        {
            match describe(&path) {
                Ok(item) => pending.push(item),
                Err(_) => problems.push(format!(
                    "{}: local review package is invalid",
                    id.to_string_lossy()
                )),
            }
        }
    }
    pending.sort_by(|a, b| a.id.cmp(&b.id));
    pending
}

pub(super) fn stage(profile: &Path, source: &Path) -> Result<Pending, String> {
    let source = if source.file_name().and_then(|f| f.to_str()) == Some(MANIFEST_FILE) {
        source.parent().ok_or("Missing package folder")?
    } else {
        source
    };
    let name = source
        .file_name()
        .and_then(|f| f.to_str())
        .filter(|id| valid_id(id))
        .ok_or("Invalid package directory name")?;
    let dir = root(profile);
    crate::store::private_directory(&dir).map_err(|_| UNAVAILABLE)?;
    if !fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
        return Err(UNAVAILABLE.into());
    }
    let _lock = crate::store::try_lock(&dir).map_err(|e| e.to_string())?;
    let paths = entries(&dir)?;
    if plugin_host::user_root(profile)
        .join(name)
        .try_exists()
        .map_err(|_| UNAVAILABLE)?
    {
        return Err("An extension with this ID is already installed".into());
    }
    let target = dir.join(name);
    if paths.contains(&target) {
        let current = describe(&target)?;
        if current == describe(source)? {
            return Ok(current);
        }
        return Err("A different package with this ID is already waiting for review".into());
    }
    if paths.len() >= MAX_PENDING {
        return Err("Too many local extension reviews".into());
    }
    let temporary = tempfile::Builder::new()
        .prefix(".review-")
        .tempdir_in(&dir)
        .map_err(|_| UNAVAILABLE)?;
    let image = temporary.path().join(name);
    fs::create_dir(&image).map_err(|_| UNAVAILABLE)?;
    let package = plugin_host::stage_package(source, &image).map_err(|e| e.to_string())?;
    let entry = description(&image, package)?;
    publish_new(&image, &target).map_err(|_| "Cannot save the package for review")?;
    Ok(entry)
}

/// Retire the private copy only after its exact bytes were installed. A concurrently changed
/// package and the original source folder must both survive an install.
pub(super) fn consumed(profile: &Path, id: &str, digest: &str) {
    let dir = root(profile);
    if !fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
        return;
    }
    let Ok(_lock) = crate::store::try_lock(&dir) else {
        return;
    };
    let path = dir.join(id);
    if !path.is_dir() {
        return;
    }
    if let Ok(temporary) = tempfile::Builder::new()
        .prefix(".consumed-")
        .tempdir_in(&dir)
    {
        let copy = temporary.path().join(id);
        if publish_new(&path, &copy).is_ok()
            && !describe(&copy).is_ok_and(|item| item.digest == digest)
        {
            // Never drop bytes we did not recognise, even if restoring their name fails.
            if publish_new(&copy, &path).is_err() {
                let _ = temporary.keep();
            }
        }
    }
}
