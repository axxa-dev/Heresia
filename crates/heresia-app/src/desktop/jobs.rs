//! User-requested system and profile operations. Production workers live in the desktop owner.
use super::containers;
use crate::config::Config;
use crate::diagnostics::crash_watch;
use heresia_core::ExecutableReport;
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    thread,
};

#[derive(Serialize, Deserialize)]
pub enum Request {
    PerformanceLoad(
        #[serde(with = "native_path")] PathBuf,
        Option<heresia_core::performance::Preferences>,
    ),
    PerformanceApply {
        generation: u64,
        commands: Vec<heresia_core::performance::Command>,
        #[serde(skip)]
        catalog: Option<Arc<heresia_core::performance::Catalog>>,
        #[serde(with = "native_path")]
        path: PathBuf,
    },
    ProcessDetails(heresia_core::ProcessKey, heresia_core::DetailKind),
    LaunchProcess(#[serde(with = "native_path")] PathBuf, Vec<String>),
    Publisher(heresia_core::ProcessKey),
    Services(heresia_core::ServiceScope),
    ServiceDetails(heresia_core::ServiceId),
    ServiceExecutables(heresia_core::ServiceScope),
    ControlProcess {
        key: heresia_core::ProcessKey,
        action: heresia_core::ProcessAction,
        tree: bool,
    },
    /// One action over a set of processes an application group asked to end: each identity is
    /// re-verified, gone ones are skipped, and one report comes back for the whole set.
    ControlProcesses {
        keys: Vec<heresia_core::ProcessKey>,
        action: heresia_core::ProcessAction,
    },
    SetPriority(heresia_core::ProcessKey, heresia_core::ProcessPriority),
    ProcessPriority(heresia_core::ProcessKey, u64),
    ControlService {
        scope: heresia_core::ServiceScope,
        name: String,
        action: heresia_core::ServiceAction,
    },
    Inspect(#[serde(with = "native_path")] PathBuf),
    Hash(#[serde(with = "native_path")] PathBuf),
    Save(Box<Config>, #[serde(with = "native_path")] PathBuf),
    #[serde(skip)]
    SaveWindow(Box<Config>, PathBuf),
    ReadDiagnosticReports(#[serde(with = "native_path")] PathBuf),
    DeleteDiagnosticReports(#[serde(with = "native_path")] PathBuf),
    Containers(containers::Task),
    SaveNavigation(
        crate::config::Workspace,
        Vec<crate::config::Workspace>,
        crate::config::ContributionSlots,
        #[serde(with = "native_path")] PathBuf,
    ),
}
#[derive(Serialize, Deserialize)]
pub enum Reply {
    Publisher(
        heresia_core::ProcessKey,
        Result<heresia_core::ProcessPublisher, String>,
    ),
    PerformanceLoaded(Result<heresia_core::performance::Preferences, String>),
    PerformanceApplied(u64, Result<heresia_core::performance::Preferences, String>),
    Services(
        heresia_core::ServiceScope,
        Result<Vec<heresia_core::ServiceRow>, String>,
    ),
    ServiceDetails(
        heresia_core::ServiceId,
        Result<heresia_core::ServiceDetails, String>,
    ),
    ServiceExecutables(
        heresia_core::ServiceScope,
        Result<Vec<(String, PathBuf)>, String>,
    ),
    ProcessControlled(
        heresia_core::ProcessAction,
        Result<heresia_core::ControlReport, String>,
    ),
    /// A group action's report, with the live count the confirmation named.
    ProcessesControlled(
        heresia_core::ProcessAction,
        usize,
        Result<heresia_core::ControlReport, String>,
    ),
    ProcessLaunched(Result<(u32, Option<heresia_core::ProcessKey>), String>),
    PrioritySet(Result<(), String>),
    ProcessPriority(
        heresia_core::ProcessKey,
        u64,
        Option<heresia_core::ProcessPriority>,
    ),
    ServiceControlled(
        heresia_core::ServiceScope,
        heresia_core::ServiceAction,
        Result<(), String>,
    ),
    ProcessDetails(
        heresia_core::ProcessKey,
        heresia_core::DetailKind,
        Result<heresia_core::ProcessDetails, String>,
    ),
    Inspected(Result<ExecutableReport, String>),
    Hashed(Result<String, String>),
    Saved(Result<(), String>),
    NavigationSaved(Result<(), String>),
    DiagnosticReports(Result<Vec<crash_watch::Report>, String>),
    Containers(containers::ResultData),
}

mod native_path {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::{ffi::OsString, path::PathBuf};

    pub fn serialize<S: Serializer>(
        path: &std::path::Path,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        path.as_os_str().serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PathBuf, D::Error> {
        OsString::deserialize(deserializer).map(PathBuf::from)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[repr(usize)]
pub(super) enum Lane {
    General,
    Detail,
    Settings,
    Containers,
}

impl Lane {
    pub(super) const ALL: [Self; 4] = [
        Self::General,
        Self::Detail,
        Self::Settings,
        Self::Containers,
    ];
}

impl Request {
    pub(super) fn lane(&self) -> Lane {
        match self {
            Self::Publisher(_)
            | Self::ProcessDetails(..)
            | Self::ProcessPriority(..)
            | Self::ServiceDetails(..)
            | Self::ServiceExecutables(..) => Lane::Detail,
            Self::Save(..)
            | Self::SaveWindow(..)
            | Self::PerformanceLoad(..)
            | Self::PerformanceApply { .. }
            | Self::ReadDiagnosticReports(..)
            | Self::DeleteDiagnosticReports(..)
            | Self::SaveNavigation(..) => Lane::Settings,
            Self::Containers(_) => Lane::Containers,
            _ => Lane::General,
        }
    }

    pub(super) fn matches_profile(&self, profile: &std::path::Path) -> bool {
        match self {
            Self::Save(_, path)
            | Self::PerformanceLoad(path, _)
            | Self::PerformanceApply { path, .. }
            | Self::ReadDiagnosticReports(path)
            | Self::DeleteDiagnosticReports(path)
            | Self::SaveNavigation(_, _, _, path) => path == profile,
            _ => true,
        }
    }
}
pub struct Client {
    pub sender: mpsc::SyncSender<Request>,
    pub replies: mpsc::Receiver<Reply>,
}
pub struct Runtime {
    worker: Option<thread::JoinHandle<()>>,
}
impl Runtime {
    pub fn start(wake: Arc<dyn Fn() + Send + Sync>) -> std::io::Result<(Self, Client)> {
        let (sender, requests) = mpsc::sync_channel(2);
        let (done, replies) = mpsc::sync_channel(2);
        let worker = thread::Builder::new()
            .name("heresia-inspection".into())
            .spawn(move || {
                let mut container_client = heresia_core::containers::Client::default();
                let mut children = Vec::<std::process::Child>::new();
                loop {
                    children.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
                    let request = if children.is_empty() {
                        match requests.recv() {
                            Ok(request) => request,
                            Err(_) => break,
                        }
                    } else {
                        match requests.recv_timeout(std::time::Duration::from_secs(1)) {
                            Ok(request) => request,
                            Err(mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    };
                    let result = match request {
                        Request::PerformanceLoad(path, _) => {
                            let result = Config::load(&path).map(|config| config.performance);
                            Reply::PerformanceLoaded(result)
                        }
                        Request::PerformanceApply {
                            generation,
                            commands,
                            catalog,
                            path,
                        } => Reply::PerformanceApplied(
                            generation,
                            catalog
                                .ok_or_else(|| "Performance measurements are unavailable.".into())
                                .and_then(|catalog| {
                                    Config::apply_performance(&path, &catalog, &commands, None)
                                }),
                        ),
                        Request::ProcessDetails(key, kind) => Reply::ProcessDetails(
                            key,
                            kind,
                            heresia_core::process_details(key, kind),
                        ),
                        Request::LaunchProcess(program, args) => {
                            use std::process::{Command, Stdio};
                            let result = Command::new(program)
                                .args(args)
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .spawn()
                                .map(|child| {
                                    let pid = child.id();
                                    let identity = heresia_core::ProcessKey::current(pid).ok();
                                    children.push(child);
                                    (pid, identity)
                                })
                                .map_err(|error| {
                                    match error.kind() {
                                        std::io::ErrorKind::NotFound => "Executable not found.",
                                        std::io::ErrorKind::PermissionDenied => {
                                            "Permission denied when starting the executable."
                                        }
                                        _ => "Could not start the executable.",
                                    }
                                    .to_owned()
                                });
                            Reply::ProcessLaunched(result)
                        }
                        Request::Publisher(key) => {
                            Reply::Publisher(key, heresia_core::process_publisher(key))
                        }
                        Request::Services(scope) => {
                            Reply::Services(scope, heresia_core::services(scope))
                        }
                        Request::ServiceDetails(id) => {
                            let details = heresia_core::service_details(id.scope, &id.name);
                            Reply::ServiceDetails(id, details)
                        }
                        Request::ServiceExecutables(scope) => Reply::ServiceExecutables(
                            scope,
                            heresia_core::service_executables(scope),
                        ),
                        Request::ControlProcess { key, action, tree } => Reply::ProcessControlled(
                            action,
                            heresia_core::control_process(key, action, tree),
                        ),
                        Request::ControlProcesses { keys, action } => {
                            let named = keys.len();
                            let mut report = heresia_core::ControlReport::default();
                            for key in keys {
                                // A process that exited between the dialog and this moment is
                                // skipped, not reported as refused.
                                if heresia_core::ProcessKey::current(key.pid).ok() != Some(key) {
                                    continue;
                                }
                                match heresia_core::control_process(key, action, false) {
                                    Ok(done) => {
                                        report.affected += done.affected;
                                        report.failed += done.failed;
                                        if report.first_error.is_none() {
                                            report.first_error = done.first_error;
                                        }
                                    }
                                    Err(error) => {
                                        report.failed += 1;
                                        report.first_error.get_or_insert(error);
                                    }
                                }
                            }
                            let result = if report.affected == 0 {
                                Err(report
                                    .first_error
                                    .clone()
                                    .unwrap_or_else(|| "Nothing was changed.".into()))
                            } else {
                                Ok(report)
                            };
                            Reply::ProcessesControlled(action, named, result)
                        }
                        Request::SetPriority(key, priority) => {
                            Reply::PrioritySet(heresia_core::set_priority(key, priority))
                        }
                        Request::ProcessPriority(key, request) => Reply::ProcessPriority(
                            key,
                            request,
                            heresia_core::current_priority(key),
                        ),
                        Request::ControlService {
                            scope,
                            name,
                            action,
                        } => Reply::ServiceControlled(
                            scope,
                            action,
                            heresia_core::control_service(scope, &name, action),
                        ),
                        Request::Inspect(path) => Reply::Inspected(
                            heresia_core::inspect_executable(&path).map_err(file_error),
                        ),
                        Request::Hash(path) => {
                            Reply::Hashed(heresia_core::sha256_file(&path).map_err(file_error))
                        }
                        Request::Save(config, path) => Reply::Saved(config.save_preferences(&path)),
                        Request::SaveWindow(config, path) => {
                            Reply::Saved(config.save_window_preferences(&path))
                        }
                        Request::ReadDiagnosticReports(path) => Reply::DiagnosticReports(
                            crash_watch::reports(&crash_watch::folder(&path))
                                .map_err(|_| "Could not read diagnostic reports.".to_owned()),
                        ),
                        Request::DeleteDiagnosticReports(path) => {
                            let folder = crash_watch::folder(&path);
                            Reply::DiagnosticReports(
                                crash_watch::delete_reports(&folder)
                                    .map_err(|_| {
                                        "Could not delete all diagnostic reports.".to_owned()
                                    })
                                    .and_then(|_| {
                                        crash_watch::reports(&folder).map_err(|_| {
                                            "Could not read diagnostic reports.".to_owned()
                                        })
                                    }),
                            )
                        }
                        Request::Containers(task) => {
                            Reply::Containers(task.run(&mut container_client))
                        }
                        Request::SaveNavigation(workspace, order, slots, path) => {
                            Reply::NavigationSaved(Config::save_navigation(
                                &path, workspace, order, slots,
                            ))
                        }
                    };
                    if done.send(result).is_err() {
                        break;
                    }
                    wake();
                }
            })?;
        Ok((
            Self {
                worker: Some(worker),
            },
            Client { sender, replies },
        ))
    }
}

fn file_error(error: heresia_core::CoreError) -> String {
    use heresia_core::CoreError;
    use std::io::ErrorKind;
    match error {
        CoreError::Io(error) => match error.kind() {
            ErrorKind::NotFound => "File not found. Check the executable path.",
            ErrorKind::PermissionDenied => "Access denied. The file must be readable.",
            ErrorKind::InvalidInput | ErrorKind::IsADirectory => "Choose a regular file.",
            _ => "The file could not be read.",
        },
        CoreError::TooLarge { .. } => {
            "The file exceeds the 64 MiB inspection limit. Use Compute SHA-256 instead."
        }
        CoreError::Allocation => {
            "Not enough memory for static inspection. Use Compute SHA-256 instead."
        }
        CoreError::ImportLimit => {
            "Static imports exceed the report limit. Use Compute SHA-256 instead."
        }
        CoreError::FileChanged => "The file changed while reading. Retry after it stops changing.",
    }
    .into()
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // The UI (and therefore Client channels) is dropped before this runtime.
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Workspace;
    use std::time::Duration;

    #[test]
    fn section_autosave_restores_last_choice_without_overwriting_saved_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        let config = Config {
            interval_ms: 750,
            show_details: true,
            ..Config::default()
        };
        config.save(&path).unwrap();
        let (runtime, client) = Runtime::start(Arc::new(|| {})).unwrap();
        let order = vec![
            Workspace::Services,
            Workspace::Resources,
            Workspace::Processes,
            Workspace::Inspect,
            Workspace::Plugins,
            Workspace::PluginView,
            Workspace::Containers,
        ];
        for section in [
            Workspace::Resources,
            Workspace::Services,
            Workspace::Containers,
            Workspace::Processes,
        ] {
            client
                .sender
                .send(Request::SaveNavigation(
                    section,
                    order.clone(),
                    [("plugin:fixture/page".into(), 1)].into(),
                    path.clone(),
                ))
                .unwrap();
            assert!(matches!(
                client.replies.recv_timeout(Duration::from_secs(3)).unwrap(),
                Reply::NavigationSaved(Ok(()))
            ));
            let restored = Config::load(&path).unwrap();
            assert_eq!(restored.last_workspace, section);
            assert_eq!(restored.tab_order, order);
            assert_eq!(restored.plugin_tab_slots["plugin:fixture/page"], 1);
            assert_eq!(restored.interval_ms, 750);
            assert!(restored.show_details);
        }
        drop(client);
        drop(runtime);
    }
}
