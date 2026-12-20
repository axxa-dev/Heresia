//! Desktop adapter: package discovery, approval and launch. Live dispatch belongs to the plugin host.
mod action;
mod desktop_catalog;
mod inventory;
mod lifecycle;
mod settings;
pub use action::{PendingConfirm, Trigger, answer_action, request_action};
pub use desktop_catalog::{SettingsSection, WindowUpdate};
pub use inventory::Inventory;
pub use lifecycle::{
    InstallPrompt, Lifecycle, PackageChange, PluginState, PluginView, Runtime, Updates,
};
pub use settings::{SettingSource, Settings};

use heresia_api::api::{self, Manifest};
use heresia_plugins::service::{PackageEntry, Service};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Package {
    pub manifest: Manifest,
    pub directory: Option<PathBuf>,
    /// Digest of every captured file, including the installation identity.
    pub digest: String,
    pub launch: Launch,
}

#[derive(Clone, Debug)]
pub enum Launch {
    Process {
        program: PathBuf,
        args: Vec<String>,
    },
    Wasm(PathBuf),
    NativeLibrary(PathBuf),
    #[cfg(any(test, feature = "test-fixtures"))]
    Fixture(PathBuf),
}

fn worker(name: &str) -> std::io::Result<PathBuf> {
    let application = std::env::current_exe()?;
    let worker = application.with_file_name(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    if worker.is_file() {
        Ok(worker)
    } else {
        Err(std::io::ErrorKind::NotFound.into())
    }
}

impl Launch {
    fn spawn(
        &self,
        directory: Option<&Path>,
        grants: &BTreeSet<api::Capability>,
    ) -> std::io::Result<Service> {
        let canvas = || {
            grants
                .contains(&api::Capability::Canvas)
                .then(|| worker("heresia-wasm-canvas-host"))
                .transpose()
        };
        match self {
            Self::Process { program, args } => Service::spawn_isolated_package(
                directory.ok_or_else(|| {
                    std::io::Error::other("executable package directory required")
                })?,
                PackageEntry::Executable { program, args },
                Some(grants),
                canvas()?.as_deref(),
            ),
            Self::Wasm(path) => Service::spawn_with_os_args(
                &worker(if grants.contains(&api::Capability::Canvas) {
                    "heresia-wasm-canvas-host"
                } else {
                    "heresia-wasm-host"
                })?,
                &[path.into()],
                directory,
                Some(grants),
            ),
            Self::NativeLibrary(module) => Service::spawn_isolated_package(
                directory.ok_or_else(|| {
                    std::io::Error::other("native library package directory required")
                })?,
                PackageEntry::NativeLibrary {
                    worker: &worker("heresia-native-host")?,
                    module,
                },
                Some(grants),
                canvas()?.as_deref(),
            ),
            #[cfg(any(test, feature = "test-fixtures"))]
            Self::Fixture(program) => Service::spawn(program, &[], None, Some(grants)),
        }
    }
}

enum Admission<'a> {
    Load,
    Proposed {
        revision: &'a str,
        grants: &'a BTreeSet<api::Capability>,
    },
    Saved(&'a crate::config::PluginConfig),
}

/// Compatibility and digest-bound approval have a single admission path.
fn admit<'a>(
    manifest: &Manifest,
    digest: &str,
    admission: Admission<'a>,
) -> Result<Option<&'a BTreeSet<api::Capability>>, PackageError> {
    manifest.check_compatibility(std::env::consts::OS, env!("CARGO_PKG_VERSION"))?;
    match admission {
        Admission::Load => Ok(None),
        Admission::Proposed { revision, grants } => {
            if revision != digest {
                return Err("package changed while reviewing permissions".into());
            }
            if !grants.iter().all(|capability| manifest.allows(*capability)) {
                return Err("cannot grant a permission the plugin did not request".into());
            }
            Ok(Some(grants))
        }
        Admission::Saved(saved) => saved
            .granted_capabilities
            .as_ref()
            .filter(|_| saved.digest == digest)
            .map(Some)
            .ok_or_else(|| "package or capability grant changed; re-approval required".into()),
    }
}

impl Package {
    pub fn approved(&self, saved: &crate::config::PluginConfig) -> bool {
        saved.enabled && self.reviewed(saved)
    }

    pub fn reviewed(&self, saved: &crate::config::PluginConfig) -> bool {
        self.saved_grants(saved).is_ok()
    }

    fn saved_grants<'a>(
        &self,
        saved: &'a crate::config::PluginConfig,
    ) -> Result<&'a BTreeSet<api::Capability>, PackageError> {
        admit(&self.manifest, &self.digest, Admission::Saved(saved))?
            .ok_or_else(|| "package or capability grant changed; re-approval required".into())
    }

    fn active_grants(
        &self,
        saved: &crate::config::PluginConfig,
    ) -> Result<BTreeSet<api::Capability>, PackageError> {
        let grants = self.saved_grants(saved)?;
        if !saved.enabled {
            return Err("plugin is not enabled".into());
        }
        Ok(self.declared_grants(grants))
    }

    /// Restore only permissions the reviewed declaration still requests.
    pub fn reviewed_grants(
        &self,
        saved: &crate::config::PluginConfig,
    ) -> BTreeSet<api::Capability> {
        let Ok(grants) = self.saved_grants(saved) else {
            return BTreeSet::new();
        };
        self.declared_grants(grants)
    }

    fn declared_grants(&self, grants: &BTreeSet<api::Capability>) -> BTreeSet<api::Capability> {
        self.manifest
            .capabilities
            .iter()
            .copied()
            .filter(|capability| grants.contains(capability))
            .collect()
    }

    /// Produce an exact, digest-bound review; callers retire any older generation.
    pub(crate) fn review(
        &self,
        revision: &str,
        grants: BTreeSet<api::Capability>,
        saved: &mut crate::config::PluginConfig,
    ) -> Result<(), String> {
        admit(
            &self.manifest,
            &self.digest,
            Admission::Proposed {
                revision,
                grants: &grants,
            },
        )
        .map_err(|error| error.to_string())?;
        if saved.digest != self.digest {
            saved.workspace_options.clear();
        }
        saved.digest.clone_from(&self.digest);
        saved.granted_capabilities = Some(grants);
        Ok(())
    }

    pub fn matches_running(
        &self,
        saved: &crate::config::PluginConfig,
        running: &heresia_plugins::host::Running,
    ) -> bool {
        let Ok(grants) = self.saved_grants(saved) else {
            return false;
        };
        if !saved.enabled || self.digest != running.revision {
            return false;
        }
        self.manifest
            .capabilities
            .iter()
            .all(|capability| grants.contains(capability) == running.grants().contains(capability))
    }
}

pub(crate) fn user_root(profile: &Path) -> PathBuf {
    crate::config::profile_dir(profile).join("plugins")
}

pub(crate) fn storage_root(profile: &Path) -> PathBuf {
    crate::config::profile_dir(profile).join("extension-data")
}

pub(crate) fn discover(profile: &Path) -> (Vec<Package>, Vec<String>) {
    let (mut packages, mut problems) = scan(&user_root(profile));
    let mut ids = BTreeSet::new();
    packages.retain(|package| {
        if ids.insert(package.manifest.id.clone()) {
            true
        } else {
            problems.push(format!("{}: duplicate plugin ID", package.manifest.id));
            false
        }
    });
    (packages, problems)
}

pub fn scan(root: &Path) -> (Vec<Package>, Vec<String>) {
    let mut packages = Vec::new();
    let mut problems = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return (packages, problems);
    };
    for entry in entries.flatten() {
        let directory = entry.path();
        if !directory.join(api::MANIFEST_FILE).is_file() {
            continue;
        }
        match load(&directory) {
            Ok(package) => packages.push(package),
            Err(error) => {
                problems.push(format!("{}: {error}", entry.file_name().to_string_lossy()))
            }
        }
    }
    packages.sort_by_key(|package| package.manifest.name.to_lowercase());
    (packages, problems)
}

/// Capture an install source into a private stage, validating the bytes to publish.
pub(crate) fn stage_package(source: &Path, stage: &Path) -> Result<Package, PackageError> {
    if !std::fs::symlink_metadata(source)?.is_dir() {
        return Err("package source must be a directory, not a link".into());
    }
    let captured = read_package(source, MAX_PACKAGE_FILES, MAX_PACKAGE_BYTES, Some(stage))?;
    load_captured(stage.canonicalize()?, captured)
}

pub(crate) fn load(directory: &Path) -> Result<Package, PackageError> {
    if !std::fs::symlink_metadata(directory)?.is_dir() {
        return Err("package folder must be a directory, not a link".into());
    }
    let directory = directory
        .canonicalize()
        .map_err(|_| "folder not accessible")?;
    let path = directory.join(api::MANIFEST_FILE);
    let metadata = std::fs::symlink_metadata(&path).map_err(|_| "manifest not accessible")?;
    if !metadata.is_file() || metadata.len() > api::MAX_MANIFEST_BYTES as u64 {
        return Err("manifest missing, linked or too large".into());
    }
    let contents = read_package(&directory, MAX_PACKAGE_FILES, MAX_PACKAGE_BYTES, None)?;
    load_captured(directory, contents)
}

fn load_captured(directory: PathBuf, contents: PackageContents) -> Result<Package, PackageError> {
    let text = std::str::from_utf8(&contents.manifest).map_err(|_| "manifest is not UTF-8")?;
    let manifest = Manifest::parse(text)?;
    admit(&manifest, &contents.digest, Admission::Load)?;
    let launch = match &manifest.service {
        api::Service::Process { command } => {
            let (first, rest) = command.split_first().ok_or("empty command")?;
            let program = if let Some(relative) = first.strip_prefix("./") {
                package_file(&directory, relative)?
            } else if first.contains(['/', '\\']) {
                return Err("command must be ./relative or a runner name on PATH".into());
            } else {
                PathBuf::from(first)
            };
            Launch::Process {
                program,
                args: rest.to_vec(),
            }
        }
        api::Service::Wasm { file, .. } => Launch::Wasm(package_file(&directory, file)?),
        api::Service::NativeLibrary { file, .. } => {
            Launch::NativeLibrary(package_file(&directory, file)?)
        }
    };
    Ok(Package {
        digest: contents.digest,
        launch,
        manifest,
        directory: Some(directory),
    })
}

fn package_file(directory: &Path, relative: &str) -> Result<PathBuf, PackageError> {
    let path = directory
        .join(relative)
        .canonicalize()
        .map_err(|_| "service file missing")?;
    if !path.starts_with(directory) || !path.is_file() {
        return Err("service file must be a regular file inside the package".into());
    }
    Ok(path)
}

pub(crate) const MAX_PACKAGE_FILES: usize = 4096;
pub(crate) const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum PackageError {
    #[error("{0}")]
    Invalid(String),
    #[error("package exceeds the {0} file/entry limit")]
    FileLimit(usize),
    #[error("package exceeds the {0} byte limit")]
    ByteLimit(u64),
    #[error("package contains a symbolic link, special file or non-UTF-8 path")]
    UnsupportedEntry,
    #[error("package I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Validation(#[from] api::PluginError),
}

impl From<&str> for PackageError {
    fn from(value: &str) -> Self {
        Self::Invalid(value.into())
    }
}

impl From<String> for PackageError {
    fn from(value: String) -> Self {
        Self::Invalid(value)
    }
}

struct PackageContents {
    digest: String,
    manifest: Vec<u8>,
}

#[cfg(test)]
fn package_digest(
    directory: &Path,
    max_files: usize,
    max_bytes: u64,
) -> Result<String, PackageError> {
    read_package(directory, max_files, max_bytes, None).map(|contents| contents.digest)
}

fn read_package(
    directory: &Path,
    max_files: usize,
    max_bytes: u64,
    snapshot: Option<&Path>,
) -> Result<PackageContents, PackageError> {
    use std::io::{Read, Write};
    // Compare containment using the same spelling as the canonical file path on
    // these backends (e.g. a Windows verbatim path or macOS's /var alias).
    #[cfg(not(target_os = "linux"))]
    let canonical_root = directory.canonicalize()?;
    #[cfg(not(target_os = "linux"))]
    let directory = canonical_root.as_path();
    let mut pending = vec![directory.to_path_buf()];
    let mut files = Vec::new();
    let mut entries = 0;
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            entries += 1;
            if entries > max_files {
                return Err(PackageError::FileLimit(max_files));
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                if let Some(root) = snapshot {
                    let path = entry.path();
                    let relative = path
                        .strip_prefix(directory)
                        .expect("entry is inside directory");
                    std::fs::create_dir_all(root.join(relative))?;
                }
                pending.push(entry.path());
            } else if kind.is_file() {
                let path = entry.path();
                let relative = path
                    .strip_prefix(directory)
                    .expect("walk stays inside package");
                let name = relative
                    .components()
                    .map(|part| part.as_os_str().to_str())
                    .collect::<Option<Vec<_>>>()
                    .ok_or(PackageError::UnsupportedEntry)?
                    .join("/");
                files.push((name, path));
            } else {
                return Err(PackageError::UnsupportedEntry);
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = Sha256::new();
    hasher.update(b"heresia-package-v2\0");
    let mut total = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    let mut manifest = Vec::new();
    #[cfg(target_os = "linux")]
    let directory_fd = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(directory)?
    };
    for (name, path) in files {
        #[cfg(target_os = "linux")]
        let mut file = open_package_file(directory, &directory_fd, &path)?;
        #[cfg(not(target_os = "linux"))]
        let mut file = open_package_file(directory, &path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(PackageError::UnsupportedEntry);
        }
        let length = metadata.len();
        if length > max_bytes.saturating_sub(total) {
            return Err(PackageError::ByteLimit(max_bytes));
        }
        hasher.update((name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
        hasher.update(length.to_le_bytes());
        let mut destination = snapshot
            .map(|root| {
                let file = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(root.join(&name))?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = if metadata.permissions().mode() & 0o111 != 0 {
                        0o700
                    } else {
                        0o600
                    };
                    file.set_permissions(std::fs::Permissions::from_mode(mode))?;
                }
                Ok::<_, std::io::Error>(file)
            })
            .transpose()?;
        let mut read = 0;
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            read += n as u64;
            total += n as u64;
            if total > max_bytes {
                return Err(PackageError::ByteLimit(max_bytes));
            }
            hasher.update(&buffer[..n]);
            if name == api::MANIFEST_FILE {
                if manifest.len() + n > api::MAX_MANIFEST_BYTES {
                    return Err("manifest too large".into());
                }
                manifest.extend_from_slice(&buffer[..n]);
            }
            if let Some(destination) = &mut destination {
                destination.write_all(&buffer[..n])?;
            }
        }
        if read != length {
            return Err("package changed while hashing".into());
        }
    }
    Ok(PackageContents {
        digest: hex::encode(hasher.finalize()),
        manifest,
    })
}

// Do not follow symlinks even if an entry changed after the directory walk.
#[cfg(target_os = "linux")]
fn open_package_file(
    directory: &Path,
    root: &std::fs::File,
    path: &Path,
) -> Result<std::fs::File, PackageError> {
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    let relative = path
        .strip_prefix(directory)
        .map_err(|_| PackageError::UnsupportedEntry)?;
    let relative = std::ffi::CString::new(relative.as_os_str().as_bytes())
        .map_err(|_| PackageError::UnsupportedEntry)?;
    #[repr(C)]
    struct OpenHow {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let how = OpenHow {
        flags: (libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NONBLOCK) as u64,
        mode: 0,
        resolve: 0x08 | 0x04, // RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS
    };
    // SAFETY: root is live; both pointers refer to initialized syscall arguments.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            root.as_raw_fd(),
            relative.as_ptr(),
            &how,
            std::mem::size_of::<OpenHow>(),
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // SAFETY: a successful openat2 grants exclusive ownership of this descriptor.
    Ok(unsafe { std::fs::File::from_raw_fd(fd as std::os::fd::RawFd) })
}

#[cfg(not(target_os = "linux"))]
fn open_package_file(directory: &Path, path: &Path) -> Result<std::fs::File, PackageError> {
    let canonical = path.canonicalize()?;
    if !canonical.starts_with(directory) || !std::fs::symlink_metadata(path)?.is_file() {
        return Err(PackageError::UnsupportedEntry);
    }
    Ok(std::fs::File::open(canonical)?)
}

/// Read and spawn an approved package on the lifecycle worker, without publishing it.
fn prepare(
    package: Package,
    approval: &crate::config::PluginConfig,
    cancelled: impl Fn() -> bool,
) -> Result<(Package, BTreeSet<api::Capability>, Service), String> {
    if cancelled() {
        return Err("plugin start cancelled".into());
    }
    let grants = package
        .active_grants(approval)
        .map_err(|error| error.to_string())?;
    let (package, snapshot) = if let Some(directory) = &package.directory {
        let snapshot = tempfile::Builder::new()
            .prefix("heresia-extension-")
            .tempdir()
            .map_err(|_| "could not stage the plugin package")?;
        let captured = read_package(
            directory,
            MAX_PACKAGE_FILES,
            MAX_PACKAGE_BYTES,
            Some(snapshot.path()),
        )
        .map_err(|error| error.to_string())?;
        if captured.digest != package.digest {
            return Err("package changed; rescan and re-approve before starting".into());
        }
        let directory = snapshot
            .path()
            .canonicalize()
            .map_err(|_| "staged plugin package is not accessible")?;
        let staged = load_captured(directory, captured).map_err(|error| error.to_string())?;
        (staged, Some(snapshot))
    } else {
        (package, None)
    };
    if cancelled() {
        return Err("plugin start cancelled".into());
    }
    let worker = package.launch.spawn(package.directory.as_deref(), &grants);
    let mut service = worker.map_err(|error| {
        if error.kind() == std::io::ErrorKind::Unsupported {
            "this platform has no native plugin sandbox"
        } else if error.kind() == std::io::ErrorKind::NotFound {
            "the required plugin worker or sandbox is missing"
        } else {
            "could not start the plugin service"
        }
        .to_owned()
    })?;
    if let Some(snapshot) = snapshot {
        service.retain_package(snapshot);
    }
    if cancelled() {
        return Err("plugin start cancelled".into());
    }
    Ok((package, grants, service))
}

/// `plugin:<id>/<item>` reference used for views and panels.
pub fn reference(plugin: &str, item: &str) -> String {
    format!("plugin:{plugin}/{item}")
}

pub fn parse_reference(value: &str) -> Option<(&str, &str)> {
    value.strip_prefix("plugin:")?.split_once('/')
}

#[cfg(test)]
mod tests {
    use super::*;
    use heresia_api::api::Capability;
    use std::collections::BTreeMap;

    fn fixture_package() -> Package {
        let manifest = Manifest::parse(
            "api_version = 2\nid = 'fixture'\nname = 'Fixture'\nversion = '1.0.0'\n[service]\nkind = 'wasm'\nabi = 1\nfile = 'fixture.wasm'\n",
        )
        .unwrap();
        Package {
            manifest,
            directory: None,
            digest: "fixture-revision".into(),
            launch: Launch::Wasm("fixture.wasm".into()),
        }
    }

    #[test]
    fn permission_review_rejects_stale_revisions_and_undeclared_grants() {
        let mut package = fixture_package();
        package.manifest.capabilities = vec![Capability::Workspace, Capability::ProcessData];
        let id = package.manifest.id.clone();
        let revision = package.digest.clone();
        let mut runtime = Runtime::default();
        runtime.set_fixture_packages(vec![package]);
        let mut saved = BTreeMap::new();
        for (digest, grants) in [
            ("obsolete".into(), [Capability::Workspace].into()),
            (revision.clone(), [Capability::AppControl].into()),
        ] {
            assert!(
                runtime
                    .apply_permission_review(&id, digest, grants, &mut saved)
                    .is_err()
            );
            assert!(saved.is_empty());
        }
        runtime
            .apply_permission_review(&id, revision, [Capability::Workspace].into(), &mut saved)
            .unwrap();
        let approved = runtime.package(&id).unwrap();
        assert!(approved.reviewed(&saved[&id]));
        assert!(!approved.approved(&saved[&id]));
        assert_eq!(
            approved.reviewed_grants(&saved[&id]),
            [Capability::Workspace].into()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires Linux bubblewrap with nested user-namespace restrictions"]
    fn approved_executable_can_read_its_package_but_not_the_host() {
        use heresia_api::api::Event;
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, Instant};

        let root = tempfile::tempdir().unwrap();
        let package_dir = root.path().join("extension");
        std::fs::create_dir(&package_dir).unwrap();
        let outside = root.path().join("outside");
        std::fs::write(&outside, b"fixture").unwrap();
        std::fs::write(package_dir.join("inside"), b"fixture").unwrap();
        let program = package_dir.join("run");
        std::fs::write(
            &program,
            b"#!/bin/sh\n\
              read -r start || exit 1\n\
              read -r action || exit 1\n\
              if test \"$(/usr/bin/cat ./inside)\" = fixture && test ! -e \"$1\" && test ! -w .; then\n\
                message=isolated\n\
              else\n\
                message=ambient\n\
              fi\n\
              printf '{\"op\":\"notify\",\"message\":\"%s\",\"severity\":\"info\"}\\n' \"$message\"\n\
              while read -r line; do :; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(
            package_dir.join(api::MANIFEST_FILE),
            format!(
                "api_version = 2\nid = 'isolation-fixture'\nname = 'Fixture'\nversion = '1.0.0'\ncapabilities = ['notifications']\n[service]\ncommand = ['./run', '{}']\n",
                outside.display()
            ),
        )
        .unwrap();
        let package = load(&package_dir).unwrap();
        let id = package.manifest.id.clone();
        let approval = crate::config::PluginConfig {
            enabled: true,
            digest: package.digest.clone(),
            granted_capabilities: Some([Capability::Notifications].into()),
            ..Default::default()
        };
        let profile = root.path().join("settings.toml");
        let (_lifecycle, mut runtime) =
            Lifecycle::start(&profile, std::sync::Arc::new(|| {})).unwrap();
        runtime.set_fixture_packages(vec![package]);
        runtime.start(&id, &approval, false).unwrap();
        let approvals = BTreeMap::from([(id.clone(), approval)]);
        let started = Instant::now() + Duration::from_secs(4);
        while runtime.host.generation(&id).is_none() {
            runtime.poll(&approvals, |_, _| BTreeMap::new());
            assert!(Instant::now() < started, "approved fixture did not start");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::fs::write(package_dir.join("inside"), b"unapproved change").unwrap();
        runtime
            .host
            .send_to(
                &id,
                &Event::View {
                    view: "apps".into(),
                },
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            runtime.host.poll();
            if let Some(notice) = runtime.host.notices.pop_front() {
                assert_eq!(notice.message, "isolated");
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("approved plugin did not report its sandbox result");
    }

    #[test]
    fn user_packages_stay_inside_their_folder_and_are_digest_bound() {
        let root = tempfile::tempdir().unwrap();
        let write = |name: &str, command: &str| {
            let directory = root.path().join(name);
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(directory.join("run"), b"#!/bin/sh\n").unwrap();
            std::fs::write(
                directory.join(api::MANIFEST_FILE),
                format!("api_version = 2\nid = \"{name}\"\nname = \"{name}\"\nversion = \"1.0.0\"\n[service]\ncommand = [{command}]\n"),
            )
            .unwrap();
        };
        write("good", "\"./run\"");
        write("runner", "\"python3\", \"main.py\"");
        write("escape", "\"./../good/run\"");
        write("absolute", "\"/bin/sh\"");
        let (packages, problems) = scan(root.path());
        let ids: Vec<_> = packages.iter().map(|p| p.manifest.id.as_str()).collect();
        assert_eq!(ids, ["good", "runner"]);
        assert_eq!(problems.len(), 2);
        let before = packages[0].digest.clone();
        std::fs::write(root.path().join("good/run"), b"#!/bin/sh\necho changed\n").unwrap();
        assert_ne!(
            scan(root.path()).0[0].digest,
            before,
            "changing the executable needs new approval"
        );
    }

    #[test]
    fn runner_payload_changes_invalidate_approval() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join(api::MANIFEST_FILE),
            "api_version = 2\nid = 'runner'\nname = 'Runner'\nversion = '1.0.0'\n[service]\ncommand = ['python3', 'main.py']\n").unwrap();
        std::fs::write(root.path().join("main.py"), "print('before')").unwrap();
        let approved = load(root.path()).unwrap().digest;
        assert_eq!(load(root.path()).unwrap().digest, approved);
        std::fs::write(root.path().join("main.py"), "print('after')").unwrap();
        assert_ne!(load(root.path()).unwrap().digest, approved);
    }

    #[test]
    fn package_digest_is_order_independent_and_bounded() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        for (root, names) in [(first.path(), ["a", "b"]), (second.path(), ["b", "a"])] {
            for name in names {
                std::fs::write(root.join(name), name).unwrap();
            }
        }
        assert_eq!(
            package_digest(first.path(), 2, 2).unwrap(),
            package_digest(second.path(), 2, 2).unwrap()
        );
        assert!(matches!(
            package_digest(first.path(), 1, 2),
            Err(PackageError::FileLimit(1))
        ));
        assert!(matches!(
            package_digest(first.path(), 2, 1),
            Err(PackageError::ByteLimit(1))
        ));
        std::fs::rename(first.path().join("a"), first.path().join("c")).unwrap();
        assert_ne!(
            package_digest(first.path(), 2, 2).unwrap(),
            package_digest(second.path(), 2, 2).unwrap()
        );
    }

    #[test]
    fn host_grants_are_explicit_digest_bound_subsets_and_revocable() {
        let mut package = fixture_package();
        package.manifest.capabilities = vec![Capability::Workspace];
        let mut saved = crate::config::PluginConfig {
            enabled: true,
            digest: package.digest.clone(),
            ..Default::default()
        };
        assert!(!package.reviewed(&saved));
        assert!(!package.approved(&saved));
        assert!(package.reviewed_grants(&saved).is_empty());
        let revision = package.digest.clone();
        package
            .review(&revision, [Capability::Workspace].into(), &mut saved)
            .unwrap();
        assert!(package.approved(&saved));
        saved
            .granted_capabilities
            .as_mut()
            .unwrap()
            .insert(Capability::Notifications);
        assert!(
            !package
                .reviewed_grants(&saved)
                .contains(&Capability::Notifications)
        );
        saved
            .granted_capabilities
            .as_mut()
            .unwrap()
            .remove(&Capability::Workspace);
        assert!(
            package.approved(&saved),
            "review and authorization are separate"
        );
        assert!(package.reviewed_grants(&saved).is_empty());
        saved.granted_capabilities = None;
        saved.digest = "old or changed digest".into();
        assert!(package.reviewed_grants(&saved).is_empty());
        assert!(saved.granted_capabilities.is_none());
        assert!(!package.approved(&saved));
        let mut runtime = Runtime::default();
        runtime.set_fixture_packages(vec![package.clone()]);
        assert!(runtime.start(&package.manifest.id, &saved, false).is_err());
    }

    #[test]
    fn incompatible_packages_are_rejected_by_loader_and_launch_gate() {
        let root = tempfile::tempdir().unwrap();
        let text = "api_version = 2\nid = 'incompatible'\nname = 'Incompatible'\nversion = '1.0.0'\n[service]\ncommand = ['python3', 'main.py']\n";
        std::fs::write(
            root.path().join(api::MANIFEST_FILE),
            format!("platforms = ['unsupported_os']\n{text}"),
        )
        .unwrap();
        assert!(matches!(
            load(root.path()),
            Err(PackageError::Validation(
                api::PluginError::UnsupportedPlatform(_)
            ))
        ));
        std::fs::write(
            root.path().join(api::MANIFEST_FILE),
            format!("min_heresia_version = '999.0.0'\n{text}"),
        )
        .unwrap();
        assert!(matches!(
            load(root.path()),
            Err(PackageError::Validation(
                api::PluginError::HostVersion { .. }
            ))
        ));
        let mut package = fixture_package();
        package.manifest.min_heresia_version = Some("999.0.0".parse().unwrap());
        let mut reviewed = crate::config::PluginConfig::default();
        assert!(
            package
                .review(&package.digest, BTreeSet::new(), &mut reviewed)
                .is_err(),
            "an incompatible revision cannot be reviewed"
        );
        assert!(reviewed.granted_capabilities.is_none());
        let saved = crate::config::PluginConfig {
            enabled: true,
            digest: package.digest.clone(),
            granted_capabilities: Some(package.manifest.capabilities.iter().copied().collect()),
            ..Default::default()
        };
        assert!(!package.approved(&saved));
        let id = package.manifest.id.clone();
        let mut runtime = Runtime::default();
        runtime.set_fixture_packages(vec![package]);
        assert!(
            runtime
                .start(&id, &saved, false)
                .unwrap_err()
                .contains("999.0.0")
        );
        assert!(runtime.host.running.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn package_digest_rejects_links_and_covers_nested_resources() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("resources")).unwrap();
        let resource = root.path().join("resources/data");
        std::fs::write(&resource, "original").unwrap();
        let before = package_digest(root.path(), 3, 64).unwrap();
        std::fs::write(&resource, "modified").unwrap();
        assert_ne!(package_digest(root.path(), 3, 64).unwrap(), before);
        std::os::unix::fs::symlink(&resource, root.path().join("link")).unwrap();
        assert!(matches!(
            package_digest(root.path(), 3, 64),
            Err(PackageError::UnsupportedEntry)
        ));
    }

    #[test]
    fn references_round_trip() {
        assert_eq!(
            parse_reference(&reference("containers", "containers")),
            Some(("containers", "containers"))
        );
        assert_eq!(parse_reference("core/devices"), None);
    }
}
