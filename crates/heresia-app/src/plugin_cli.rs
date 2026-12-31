//! The local extension CLI uses the same validated package and review rules as Settings.
use crate::{
    config::{self, Config, PluginConfig},
    plugin_host::{self, Package, PluginState},
};
use clap::Subcommand;
use heresia_api::api::Capability;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

pub mod pending;

#[derive(Debug, Subcommand, serde::Serialize, serde::Deserialize)]
#[serde(tag = "command", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Command {
    /// List the installed packages, review digests, settings and available permissions.
    Plugins,
    /// List locally installed plugin packages and their approval state.
    PluginList,
    /// Show local packages waiting for the native agreement, not installed extensions.
    PluginPending,
    /// Review or install a development plugin package from a local directory.
    PluginInstall {
        source: PathBuf,
        /// The exact package digest printed during review.
        #[arg(long)]
        accept: Option<String>,
        /// Acknowledge that no catalog or publisher has verified this package.
        #[arg(long, requires = "accept")]
        accept_outside_store_risk: bool,
        /// Leave a WASM package in Settings → Extensions for manual review without accepting or installing it.
        #[arg(long, conflicts_with_all = ["accept", "accept_outside_store_risk"])]
        #[serde(default)]
        review_in_app: bool,
    },
    /// Move a plugin to recovery and remove its private storage.
    PluginRemove {
        plugin: String,
        #[arg(long)]
        yes: bool,
    },
    /// Approve the precise installed revision without granting any new permissions.
    ApprovePlugin {
        plugin: String,
        #[arg(long)]
        program: String,
    },
    /// Replace approved permissions. Without --allow, revoke all permissions.
    Grant {
        plugin: String,
        #[arg(long = "allow", value_parser = parse_capability)]
        allow: Vec<Capability>,
    },
    /// Set a non-secret plugin setting after validating it against its declaration.
    Set {
        plugin: String,
        setting: String,
        value: String,
    },
    /// Allow a reviewed plugin to run.
    EnablePlugin { plugin: String },
    /// Stop a plugin without forgetting its approved revision or grants.
    DisablePlugin { plugin: String },
    /// Restart a plugin in the running profile owner.
    RestartPlugin { plugin: String },
    /// Invoke an action declared by a running plugin.
    Run { plugin: String, action: String },
    /// Choose a running executable for an explicitly declared hash or upload action. Confirmation is still required.
    RunFile {
        plugin: String,
        action: String,
        path: PathBuf,
    },
    /// Cancel a pending, not yet delivered plugin action.
    CancelAction { plugin: String, action: String },
    /// Inspect the current confirmation and runtime state without exposing keys.
    Status,
    /// Answer a pending consent using the exact challenge from status.
    Answer {
        id: u64,
        #[arg(long, conflicts_with = "refuse", required_unless_present = "refuse")]
        accept: bool,
        #[arg(long)]
        refuse: bool,
    },
    /// Read a running plugin page without changing the desktop view.
    Page { plugin: String, page: String },
    /// Run a generic plugin owner command from a JSON object.
    Call { json: String },
    /// Show the generic commands accepted by call.
    Commands,
    /// Open an extension in the native Store for review. A link never grants access or installs it.
    OpenLink { link: String },
}

fn parse_capability(value: &str) -> Result<Capability, String> {
    serde_json::from_value(Value::String(value.to_owned()))
        .map_err(|_| "unknown plugin permission".into())
}

pub(crate) fn execute(path: Option<PathBuf>, command: Command) -> Result<(), String> {
    let path = path.map_or_else(config::default_path, Ok)?;
    let command = match command {
        Command::Call { json } => {
            let decoded =
                serde_json::from_str::<Command>(&json).map_err(|_| "invalid plugin command")?;
            if !decoded.owner_command() {
                return Err("call accepts only plugin owner commands".into());
            }
            decoded
        }
        other => other,
    };
    #[cfg(target_os = "linux")]
    let command = match command {
        Command::RunFile {
            plugin,
            action,
            path,
        } => Command::RunFile {
            plugin,
            action,
            path: std::path::absolute(path).map_err(|_| "cannot resolve executable path")?,
        },
        Command::PluginInstall {
            source,
            accept: Some(accept),
            accept_outside_store_risk: true,
            review_in_app: false,
        } => Command::PluginInstall {
            source: std::path::absolute(source)
                .map_err(|_| "cannot resolve plugin package path")?,
            accept: Some(accept),
            accept_outside_store_risk: true,
            review_in_app: false,
        },
        other => other,
    };
    #[cfg(target_os = "linux")]
    if (command.owner_command()
        || matches!(
            command,
            Command::PluginInstall {
                accept: Some(_),
                accept_outside_store_risk: true,
                ..
            }
        ))
        && let Some(output) = crate::plugin_ipc::request(&path, &command)?
    {
        return crate::print_json(&output);
    }
    // A failed or unavailable route must not let an offline writer race a desktop.
    let _lease = command
        .writes_offline()
        .then(|| crate::plugin_profile::Lease::acquire(&path))
        .transpose()?;
    let output = match &command {
        Command::PluginPending => {
            let mut problems = Vec::new();
            let packages = pending::list(&path, &mut problems);
            json!({"packages": packages, "problems": problems})
        }
        Command::PluginInstall {
            source,
            review_in_app: true,
            accept: None,
            accept_outside_store_risk: false,
        } => {
            let package = pending::stage(&path, source)?;
            // A running Linux owner will rescan asynchronously. The durable copy also survives a restart.
            #[cfg(target_os = "linux")]
            let _ = crate::plugin_ipc::request(&path, &Command::Plugins);
            json!({"id": package.id, "version": package.version, "digest": package.digest,
                   "status": "awaiting-agreement", "installed": false, "grants": [], "verified_store": false})
        }
        Command::PluginInstall {
            source,
            accept,
            accept_outside_store_risk,
            review_in_app: false,
        } => {
            if accept.is_some() && !accept_outside_store_risk {
                return Err(
                    "review the package and use --accept-outside-store-risk before installing"
                        .into(),
                );
            }
            match install_package(&path, source, accept.as_deref())? {
                Installation::Review(review) => review.summary(false),
                Installation::Installed(id) => {
                    json!({"id": id, "status": "needs-approval", "grants": []})
                }
            }
        }
        Command::PluginRemove { plugin, yes } => remove(&path, plugin, *yes)?,
        Command::PluginList | Command::Plugins => listing(&path)?,
        Command::Commands => json!([
            "plugins",
            "approve-plugin",
            "grant",
            "set",
            "enable-plugin",
            "plugin-remove",
            "disable-plugin",
            "restart-plugin",
            "run",
            "run-file",
            "cancel-action",
            "status",
            "answer",
            "page"
        ]),
        _ if command.edit_id().is_some() => {
            let id = command.edit_id().expect("edit command");
            change(&path, id, |package, saved| {
                command.edit_record(package, saved)
            })?
        }
        _ => return Err("this command requires the running desktop profile owner".into()),
    };
    crate::print_json(&output)
}

impl Command {
    fn owner_command(&self) -> bool {
        !matches!(
            self,
            Self::OpenLink { .. }
                | Self::PluginList
                | Self::PluginPending
                | Self::PluginInstall { .. }
                | Self::Commands
                | Self::Call { .. }
        )
    }

    fn writes_offline(&self) -> bool {
        self.edit_id().is_some()
            || matches!(
                self,
                Self::PluginRemove { yes: true, .. }
                    | Self::PluginInstall {
                        accept: Some(_),
                        ..
                    }
            )
    }

    pub fn edit_id(&self) -> Option<&str> {
        match self {
            Self::ApprovePlugin { plugin, .. }
            | Self::Grant { plugin, .. }
            | Self::Set { plugin, .. }
            | Self::EnablePlugin { plugin }
            | Self::DisablePlugin { plugin } => Some(plugin),
            _ => None,
        }
    }

    pub fn edit_record(&self, package: &Package, saved: &mut PluginConfig) -> Result<(), String> {
        match self {
            Self::ApprovePlugin { program, .. } => {
                let previous = package.reviewed_grants(saved);
                package.review(program, previous, saved)?;
            }
            Self::Grant { allow, .. } => {
                if !package.reviewed(saved) {
                    return Err("approve this plugin revision before granting permissions".into());
                }
                package.review(&package.digest, allow.iter().copied().collect(), saved)?;
            }
            Self::Set { setting, value, .. } => {
                if package.manifest.is_workspace_option(setting) {
                    return Err(
                        "change workspace visibility in native Settings, not on the command line"
                            .into(),
                    );
                }
                let declared = package
                    .manifest
                    .settings
                    .iter()
                    .find(|item| item.key == *setting)
                    .ok_or("unknown plugin setting")?;
                if declared.is_secret() {
                    return Err("set secret values in Settings, not on a command line".into());
                }
                let parsed =
                    serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.clone()));
                let value = if declared.accepts(&parsed) {
                    parsed
                } else {
                    Value::String(value.clone())
                };
                if !declared.accepts(&value) {
                    return Err("value is invalid for this plugin setting".into());
                }
                let value = toml::Value::try_from(value).map_err(|_| "setting cannot be saved")?;
                saved.settings.insert(setting.clone(), value);
            }
            Self::EnablePlugin { .. } => {
                if !package.reviewed(saved) {
                    return Err("approve this plugin revision before enabling it".into());
                }
                saved.enabled = true;
            }
            Self::DisablePlugin { .. } => saved.enabled = false,
            _ => return Err("not a plugin preference command".into()),
        }
        Ok(())
    }
}

/// Resolve a CLI selection against the owner's current snapshot, not an arbitrary local file.
pub fn file_target(
    host: &heresia_plugins::host::Host,
    snapshot: &heresia_core::Snapshot,
    plugin: &str,
    action: &str,
    path: &Path,
) -> Result<Value, String> {
    use heresia_api::api::{ProcessInfo, ProcessRef};
    if host
        .action(plugin, action)
        .is_none_or(|a| a.executable.is_none() || a.confirm.is_none())
    {
        return Err("choose an extension action declared for a running executable".into());
    }
    let path = path.canonicalize().map_err(|_| "file is not available")?;
    let selected = snapshot
        .processes
        .iter()
        .find(|row| row.executable.as_deref() == Some(path.as_path()))
        .ok_or("choose the executable of a currently listed process")?;
    serde_json::to_value(ProcessInfo {
        process: ProcessRef {
            pid: selected.key.pid,
            start: selected.key.start_time,
        },
        name: selected.name.chars().take(256).collect(),
        executable: Some(
            path.to_str()
                .ok_or("cannot present this executable path")?
                .to_owned(),
        ),
    })
    .map_err(|_| "could not encode selected process".into())
}

fn change(
    path: &Path,
    id: &str,
    apply: impl FnOnce(&Package, &mut PluginConfig) -> Result<(), String>,
) -> Result<Value, String> {
    let (packages, _) = plugin_host::discover(path);
    let package = packages
        .iter()
        .find(|entry| entry.manifest.id == id)
        .ok_or("plugin is not installed or loadable")?;
    Config::edit_plugins(path, |settings| {
        let saved = settings.entry(id.to_owned()).or_default();
        apply(package, saved)?;
        Ok(entry(package, Some(saved), None))
    })
}

fn listing(path: &Path) -> Result<Value, String> {
    let settings = Config::load(path)?;
    let (packages, issues) = plugin_host::discover(path);
    let mut rows: Vec<_> = packages
        .iter()
        .map(|package| entry(package, settings.plugins.get(&package.manifest.id), None))
        .collect();
    rows.extend(issues.into_iter().map(|issue| {
        let (id, _) = issue.split_once(':').unwrap_or((&issue, ""));
        json!({"id": id, "status": "broken"})
    }));
    Ok(Value::Array(rows))
}

pub fn entry(
    package: &Package,
    saved: Option<&PluginConfig>,
    worker: Option<PluginState>,
) -> Value {
    let manifest = &package.manifest;
    let reviewed = saved.is_some_and(|record| package.reviewed(record));
    let enabled = reviewed && saved.is_some_and(|record| record.enabled);
    let status = if enabled {
        "enabled"
    } else if reviewed {
        "disabled"
    } else if saved
        .is_some_and(|record| !record.digest.is_empty() && record.digest != package.digest)
    {
        "changed"
    } else {
        "needs-approval"
    };
    let mut row = json!({"id": manifest.id, "name": manifest.name, "version": manifest.version,
        "status": status, "approved": reviewed, "enabled": enabled,
        "running": matches!(worker, Some(PluginState::Running { .. })),
        "responded": matches!(worker, Some(PluginState::Running { responded: true })),
        "digest": package.digest,
        "imports": manifest.imports, "exports": manifest.exports,
        "network": manifest.network,
        "permissions": manifest.capabilities.iter().map(|capability| {
             let (name, description) = capability.prompt();
             json!({"id": capability, "label": name, "description": description, "reason": manifest.reasons.get(capability)})
        }).collect::<Vec<_>>(),
        "grants": saved.map(|record| package.reviewed_grants(record)).unwrap_or_default(),
        "settings": manifest.settings.iter().map(|setting| json!({"key": setting.key, "label": setting.label, "help": setting.help, "kind": setting.kind, "secret": setting.is_secret()})).collect::<Vec<_>>(),
        "actions": manifest.actions});
    if let Some(worker) = worker {
        row["worker_state"] = Value::String(
            match worker {
                PluginState::Stopped => "stopped",
                PluginState::Starting => "starting",
                PluginState::Running { .. } => "running",
                PluginState::Stopping => "stopping",
            }
            .into(),
        );
    }
    row
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct InstallReview {
    pub manifest: heresia_api::api::Manifest,
    pub digest: String,
    pub licence: String,
    pub notice: String,
}
impl InstallReview {
    pub(crate) fn summary(&self, verified_store: bool) -> Value {
        let manifest = &self.manifest;
        let mut result = json!({
            "id": manifest.id, "name": manifest.name, "version": manifest.version,
            "description": manifest.description, "verified_store": verified_store,
            "accept": self.digest, "licence": self.licence, "notice": self.notice,
            "permissions": manifest.capabilities, "network": manifest.network,
            "imports": manifest.imports, "actions": manifest.actions,
            "message": "Review the license and notice before accepting. Installing grants no permissions."
        });
        if !verified_store {
            result["warning"] = json!(
                "Outside the Store: no publisher has verified this package. Review it before installing."
            );
        }
        result
    }
}

pub enum Installation {
    Review(Box<InstallReview>),
    Installed(String),
}

/// A validated snapshot is reviewed in scratch space and revalidated before publication.
pub(crate) fn install_package(
    profile: &Path,
    source: &Path,
    accepted: Option<&str>,
) -> Result<Installation, String> {
    let installation = install_package_from(
        &plugin_host::user_root(profile),
        source,
        accepted,
        None,
        None,
    )?;
    if let (Installation::Installed(id), Some(digest)) = (&installation, accepted) {
        pending::consumed(profile, id, digest);
    }
    Ok(installation)
}

pub(crate) fn review_package(source: &Path) -> Result<Installation, String> {
    install_package_from(Path::new(""), source, None, None, None)
}

pub(crate) fn install_store_package(
    profile: &Path,
    download: &crate::store_branch::Download,
    accepted: Option<&str>,
    replacing: Option<&str>,
) -> Result<Installation, String> {
    install_store_package_at(
        &plugin_host::user_root(profile),
        &plugin_host::storage_root(profile),
        download,
        accepted,
        replacing,
    )
}

fn install_store_package_at(
    root: &Path,
    storage: &Path,
    download: &crate::store_branch::Download,
    accepted: Option<&str>,
    replacing: Option<&str>,
) -> Result<Installation, String> {
    let _approval = accepted
        .map(|_| download.lock_current_approval())
        .transpose()
        .map_err(|error| error.to_string())?;
    install_package_from(
        root,
        &download.package,
        accepted,
        Some(&download.listing),
        replacing.map(|revision| (storage, revision)),
    )
}

fn validate_source(source: &Path, image: &Path, id: &str) -> Result<(), String> {
    if source.file_name().and_then(|name| name.to_str()) != Some(id) {
        return Err("the package directory must be named for its manifest ID".into());
    }
    for name in [".installation", crate::store_branch::STORE_MARKER] {
        match fs::symlink_metadata(image.join(name)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => return Err("the package uses a reserved host filename".into()),
        }
    }
    Ok(())
}

fn install_package_from(
    root: &Path,
    source: &Path,
    accepted: Option<&str>,
    listing: Option<&crate::store_branch::Listing>,
    replacing: Option<(&Path, &str)>,
) -> Result<Installation, String> {
    let source = std::path::absolute(source).map_err(|_| "cannot resolve plugin package path")?;
    let source = if source.file_name().and_then(|name| name.to_str())
        == Some(heresia_api::api::MANIFEST_FILE)
        && fs::symlink_metadata(&source).is_ok_and(|metadata| metadata.is_file())
    {
        source.parent().ok_or("manifest has no package folder")?
    } else {
        &source
    };
    let preview = accepted.is_none();
    let stage = if preview {
        tempfile::Builder::new().prefix("plugin-review-").tempdir()
    } else {
        fs::create_dir_all(root).map_err(|_| "cannot create the plugin folder")?;
        tempfile::Builder::new()
            .prefix(".incoming-")
            .tempdir_in(root)
    }
    .map_err(|_| "cannot stage plugin package")?;
    let image = stage.path().join("package");
    fs::create_dir(&image).map_err(|_| "cannot stage plugin package")?;
    let package = plugin_host::stage_package(source, &image).map_err(|error| error.to_string())?;
    let id = &package.manifest.id;
    validate_source(source, &image, id)?;
    if let Some(listing) = listing {
        crate::store_branch::binds(listing, &package.manifest)
            .map_err(|error| error.to_string())?;
        if !matches!(package.launch, plugin_host::Launch::Wasm(_)) {
            return Err("the store only installs WebAssembly packages".into());
        }
    }
    let licence = read_notice(&image, "LICENSE")?;
    let notice = read_notice(&image, "NOTICE")?;
    if preview {
        return Ok(Installation::Review(Box::new(InstallReview {
            manifest: package.manifest,
            digest: package.digest,
            licence,
            notice,
        })));
    }
    if accepted != Some(&package.digest) {
        return Err("the package changed since review; nothing was installed".into());
    }
    // Each installation has a unique identity, so a removed package cannot inherit old grants even if reinstalled byte-for-byte.
    fs::write(
        image.join(".installation"),
        stage
            .path()
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("invalid staging directory")?,
    )
    .map_err(|_| "cannot record plugin installation")?;
    if let Some(listing) = listing {
        fs::write(
            image.join(crate::store_branch::STORE_MARKER),
            &listing.approval,
        )
        .map_err(|_| "cannot record store provenance")?;
    }
    let destination = root.join(id);
    if let Some((storage, revision)) = replacing {
        if listing.is_none() {
            return Err("only the store can replace installed extensions".into());
        }
        let current = plugin_host::load(&destination).map_err(|_| "installed extension changed")?;
        let version = crate::store_branch::version_key;
        if current.digest != revision
            || version(&current.manifest.version)
                .zip(version(&package.manifest.version))
                .is_none_or(|(old, new)| old >= new)
        {
            return Err("installed extension changed or the store version is not newer".into());
        }
        let successor = plugin_host::load(&image)
            .map_err(|_| "could not verify the staged extension replacement")?;
        heresia_plugins::host::prepare_plugin_storage_update(
            storage,
            id,
            &current.digest,
            &successor.digest,
        )?;
        replace_extension(&image, &destination, stage)
            .map_err(|_| "the extension update could not be put in place")?;
        return Ok(Installation::Installed(id.clone()));
    }
    publish_new(&image, &destination).map_err(|err| {
        if err.kind() == io::ErrorKind::AlreadyExists {
            "plugin already installed; remove the old package before updating"
        } else {
            "could not publish plugin package"
        }
    })?;
    Ok(Installation::Installed(id.clone()))
}

fn read_notice(stage: &Path, name: &str) -> Result<String, String> {
    const LIMIT: usize = 48 * 1024;
    let path = stage.join(name);
    if !fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
        return Err(format!("the local package must contain a {name} file"));
    }
    let mut value = String::new();
    fs::File::open(path)
        .and_then(|file| file.take(LIMIT as u64 + 1).read_to_string(&mut value))
        .map_err(|_| format!("invalid package {name}"))?;
    if value.len() > LIMIT
        || value.trim().is_empty()
        || value
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
    {
        return Err(format!("invalid package {name}"));
    }
    Ok(value)
}

fn remove(profile: &Path, id: &str, yes: bool) -> Result<Value, String> {
    if !yes {
        return Err("use --yes to archive this plugin and remove its private storage".into());
    }
    let recovery = remove_package(profile, id)?;
    Ok(json!({"id": id, "status": "removed", "recovery_directory": recovery}))
}

pub(crate) fn remove_package(profile: &Path, id: &str) -> Result<String, String> {
    if !heresia_api::api::valid_id(id)
        || id.eq_ignore_ascii_case(heresia_api::service_bus::HOST_PROVIDER)
    {
        return Err("invalid installed plugin ID".into());
    }
    let root = plugin_host::user_root(profile);
    archive_package(
        &root,
        &root.join(id),
        &plugin_host::storage_root(profile),
        id,
    )
}

pub(crate) fn remove_reviewed(profile: &Path, package: &Package) -> Result<String, String> {
    let root = plugin_host::user_root(profile)
        .canonicalize()
        .map_err(|_| "plugin folder is not available")?;
    let source = package
        .directory
        .as_deref()
        .filter(|source| source.parent() == Some(root.as_path()))
        .ok_or("only local plugin packages can be uninstalled")?;
    let current = plugin_host::load(source)
        .map_err(|_| "package changed or is no longer available; rescan the plugin folder")?;
    if current.digest != package.digest {
        return Err(
            "package changed since confirmation was opened; rescan the plugin folder".into(),
        );
    }
    archive_package(
        &root,
        source,
        &plugin_host::storage_root(profile),
        &package.manifest.id,
    )
}

fn archive_package(
    root: &Path,
    source: &Path,
    storage: &Path,
    plugin: &str,
) -> Result<String, String> {
    let name = source.file_name().ok_or("invalid plugin directory")?;
    if !fs::symlink_metadata(source).is_ok_and(|metadata| metadata.is_dir()) {
        return Err("locally installed package directory not found".into());
    }
    let archive = tempfile::Builder::new()
        .prefix(".removed-")
        .tempdir_in(root)
        .map_err(|_| "cannot stage plugin removal")?;
    let archived = archive.path().join(name);
    fs::rename(source, &archived).map_err(|_| "could not move the plugin package")?;
    if let Err(reason) = heresia_plugins::host::remove_plugin_storage(storage, plugin) {
        if publish_new(&archived, source).is_err() {
            let _ = archive.keep();
            return Err(
                "private storage could not be removed; the package remains in recovery".into(),
            );
        }
        return Err(reason.into());
    }
    let recovery = archive
        .keep()
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_owned();
    Ok(recovery)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn publish_new(source: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    let flags = libc::RENAME_NOREPLACE;
    #[cfg(target_os = "macos")]
    let flags = libc::RENAME_EXCL;
    rename_package(source, destination, flags)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_package(source: &Path, destination: &Path, flags: libc::c_uint) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(source.as_os_str().as_bytes())?;
    let to = CString::new(destination.as_os_str().as_bytes())?;
    // SAFETY: both terminated C strings remain live for the native rename call.
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            flags,
        )
    };
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), flags) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn publish_new(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    let (Some(parent), Some(name)) = (destination.parent(), destination.file_name()) else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    if name.encode_wide().any(|unit| unit == 0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // Canonical paths support long Windows names; the destination itself must not exist.
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let from = wide(&source.canonicalize()?);
    let to = wide(&parent.canonicalize()?.join(name));
    // SAFETY: both pointers refer to live NUL-terminated strings. Zero flags
    // disallow replacement, including when the destination is an empty directory.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub(crate) fn publish_new(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn replace_extension(
    source: &Path,
    destination: &Path,
    _stage: tempfile::TempDir,
) -> io::Result<()> {
    // The old package moves into our scratch directory; the new one is always visible whole.
    #[cfg(target_os = "linux")]
    let flags = libc::RENAME_EXCHANGE;
    #[cfg(target_os = "macos")]
    let flags = libc::RENAME_SWAP;
    rename_package(source, destination, flags)
}

#[cfg(windows)]
fn replace_extension(
    source: &Path,
    destination: &Path,
    stage: tempfile::TempDir,
) -> io::Result<()> {
    let old = stage.path().join("previous");
    fs::rename(destination, &old)?;
    match publish_new(source, destination) {
        Ok(()) => Ok(()),
        Err(error) => {
            if publish_new(&old, destination).is_err() {
                let _ = stage.keep();
            }
            Err(error)
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn replace_extension(_: &Path, _: &Path, _: tempfile::TempDir) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos", windows)))]
mod publication_tests {
    use super::*;

    #[test]
    fn publishing_never_overwrites_an_existing_install_location() {
        let root = tempfile::tempdir().unwrap();
        let incoming = root.path().join("incoming");
        let installed = root.path().join("installed");
        fs::create_dir(&incoming).unwrap();
        fs::write(incoming.join("new"), []).unwrap();
        fs::create_dir(&installed).unwrap();

        assert!(publish_new(&incoming, &installed).is_err());
        assert!(incoming.join("new").is_file());
        assert!(fs::read_dir(&installed).unwrap().next().is_none());

        let fresh = root.path().join("fresh");
        publish_new(&incoming, &fresh).unwrap();
        assert!(!incoming.exists());
        assert!(fresh.join("new").is_file());
    }

    #[test]
    fn replacement_uses_the_new_complete_package() {
        let root = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir_in(root.path()).unwrap();
        let incoming = stage.path().join("incoming");
        let installed = root.path().join("installed");
        fs::create_dir(&incoming).unwrap();
        fs::write(incoming.join("new"), b"new package").unwrap();
        fs::create_dir(&installed).unwrap();
        fs::write(installed.join("old"), b"old package").unwrap();

        replace_extension(&incoming, &installed, stage).unwrap();
        assert_eq!(fs::read(installed.join("new")).unwrap(), b"new package");
        assert!(!installed.join("old").exists());
    }
}

#[cfg(all(test, target_os = "linux"))]
mod store_tests {
    use super::*;
    use crate::{store::trust::Key, store_branch, store_runtime::fake::MapFetcher};

    #[test]
    fn signed_store_package_requires_exact_review_and_cannot_replace_from_a_stale_approval() {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join("state");
        let root = tmp.path().join("plugins");
        let storage = tmp.path().join("extension-data");
        let files = MapFetcher::default();
        let blob = "a".repeat(40);
        let public = store_branch::fixtures::publish(&files, 7, "monitor", "1.0.0", &blob);
        let key = Key::store(Some(public)).unwrap();
        files.put(
            "store-tree",
            store_branch::fixtures::tree(&[("monitor", &blob)]),
        );
        let next = || {
            let (index, _) = store_branch::discover(&files, None).unwrap();
            let listing = store_branch::verify(&key, &index, &state)
                .unwrap()
                .listings
                .remove(0);
            store_branch::download(&files, &listing, &state).unwrap()
        };
        let first = next();
        let review =
            |source| match install_store_package_at(&root, &storage, source, None, None).unwrap() {
                Installation::Review(review) => review,
                Installation::Installed(_) => panic!("review installed a package"),
            };
        let preview = review(&first);
        assert_eq!(preview.licence, "Example licence\n");
        assert_eq!(preview.notice, "Example notice\n");
        assert!(!root.join("monitor").exists());
        assert!(
            install_store_package_at(&root, &storage, &first, Some("wrong digest"), None).is_err()
        );
        assert!(!root.join("monitor").exists());
        assert!(matches!(
            install_store_package_at(&root, &storage, &first, Some(&preview.digest), None).unwrap(),
            Installation::Installed(id) if id == "monitor"
        ));
        let installed = plugin_host::load(&root.join("monitor")).unwrap();
        assert_eq!(installed.manifest.version, "1.0.0");
        let namespace = storage.join("monitor/storage");
        fs::create_dir_all(&namespace).unwrap();
        heresia_plugins::host::bind_migrated_plugin_storage(
            &storage,
            "monitor",
            Some(&installed.digest),
        )
        .unwrap();
        let blob = "b".repeat(40);
        store_branch::fixtures::publish(&files, 7, "monitor", "2.0.0", &blob);
        files.put(
            "store-tree",
            store_branch::fixtures::tree(&[("monitor", &blob)]),
        );
        let second = next();
        let replacement = review(&second);
        assert!(first.lock_current_approval().is_err());
        assert!(
            install_store_package_at(
                &root,
                &storage,
                &second,
                Some(&replacement.digest),
                Some("wrong old digest")
            )
            .is_err()
        );
        assert_eq!(
            plugin_host::load(&root.join("monitor"))
                .unwrap()
                .manifest
                .version,
            "1.0.0"
        );
        install_store_package_at(
            &root,
            &storage,
            &second,
            Some(&replacement.digest),
            Some(&installed.digest),
        )
        .unwrap();
        let updated = plugin_host::load(&root.join("monitor")).unwrap();
        assert_eq!(updated.manifest.version, "2.0.0");
        assert_ne!(updated.digest, installed.digest);
        let binding: Value =
            serde_json::from_slice(&fs::read(namespace.join(".program")).unwrap()).unwrap();
        assert_eq!(
            binding,
            json!({"program": installed.digest, "next": updated.digest})
        );
        let old_decision = PluginConfig {
            digest: installed.digest.clone(),
            granted_capabilities: Some(Default::default()),
            enabled: true,
            ..Default::default()
        };
        assert!(installed.approved(&old_decision));
        assert!(!updated.reviewed(&old_decision));
    }
}
