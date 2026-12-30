//! Process lifecycle actions offered from the context menu and keyboard shortcuts.
//! Destructive or session-wide actions always pass through an explicit confirmation.
use super::*;
use crate::locale::{t, tr};
use heresia_core::{ControlReport, ProcessAction, ProcessContext, ProcessRow};
use languages::title;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingControl {
    pub key: ProcessKey,
    pub name: String,
    pub action: ProcessAction,
    pub tree: bool,
    /// The service that supervises the process, which may start it again once it is ended.
    pub service: Option<heresia_core::ServiceId>,
    /// The title of the window the person pointed at on the screen, when that is how the process was chosen.
    pub window: Option<String>,
}

/// The processes a group action covers. Present only while a `PendingControl` for the same
/// intent is, so a confirmation resolves one action either way.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingGroup {
    /// Children before parents, restricted to the group named in the confirmation.
    pub keys: Vec<ProcessKey>,
    /// The live process count the dialog named, for the status line after the fact.
    pub named: usize,
}

const UNINSTALLED: &str = title!("The application was uninstalled.");

pub(crate) fn action_label(action: ProcessAction, tree: bool) -> &'static str {
    match (action, tree) {
        (ProcessAction::EndTask, false) => t!("End task"),
        (ProcessAction::EndTask, true) => t!("End process tree"),
        (ProcessAction::ForceEnd, false) if cfg!(target_os = "android") => t!("Kill"),
        (ProcessAction::ForceEnd, false) => t!("Force end"),
        (ProcessAction::ForceEnd, true) => t!("Force end process tree"),
        (ProcessAction::Suspend, _) => t!("Suspend"),
        (ProcessAction::Resume, _) => t!("Resume"),
        (ProcessAction::Hangup, _) => t!("Hang up"),
        (ProcessAction::Interrupt, _) => t!("Interrupt"),
        (ProcessAction::User1, _) => t!("User signal 1"),
        (ProcessAction::User2, _) => t!("User signal 2"),
        (ProcessAction::AppInfo, _) => t!("App info"),
        (ProcessAction::Uninstall, _) => t!("Uninstall"),
    }
}

/// The POSIX signal name shown beside an action; Windows has no signals, and Android sends none.
pub(crate) fn signal_hint(action: ProcessAction) -> Option<&'static str> {
    if cfg!(any(windows, target_os = "android")) {
        return None;
    }
    Some(match action {
        ProcessAction::EndTask => "TERM",
        ProcessAction::ForceEnd => "KILL",
        ProcessAction::Suspend => "STOP",
        ProcessAction::Resume => "CONT",
        ProcessAction::Hangup => "HUP",
        ProcessAction::Interrupt => "INT",
        ProcessAction::User1 => "USR1",
        ProcessAction::User2 => "USR2",
        ProcessAction::AppInfo | ProcessAction::Uninstall => return None,
    })
}

pub(crate) fn suspend_or_resume(process: &ProcessRow) -> ProcessAction {
    if process.status.eq_ignore_ascii_case("stopped") {
        ProcessAction::Resume
    } else {
        ProcessAction::Suspend
    }
}

/// Polite single-process actions run directly; forced, tree-wide and system-scope
/// actions need confirmation.
pub(crate) fn needs_confirmation(
    action: ProcessAction,
    tree: bool,
    context: ProcessContext,
) -> bool {
    if action == ProcessAction::AppInfo {
        return false;
    }
    tree || matches!(action, ProcessAction::ForceEnd | ProcessAction::Uninstall)
        || (context == ProcessContext::System && action != ProcessAction::Resume)
}

/// Hand a path or URL to the desktop's default handler without waiting for it.
pub(crate) fn open_external(target: &std::ffi::OsStr) -> std::io::Result<()> {
    let mut command = std::process::Command::new(if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "/usr/bin/open"
    } else {
        "xdg-open"
    });
    command
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    heresia_app::diagnostics::system_copy::as_before(|| command.spawn()).map(drop)
}

pub(crate) fn reveal(path: &std::path::Path) -> std::io::Result<()> {
    if cfg!(windows) {
        let mut select = std::ffi::OsString::from("/select,");
        select.push(path);
        open_external(&select)
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("/usr/bin/open")
            .arg("-R")
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map(drop)
    } else {
        open_external(path.parent().unwrap_or(path).as_os_str())
    }
}

impl Workbench {
    /// Shows a file in the desktop's file manager.
    pub(crate) fn reveal_file(&mut self, path: &std::path::Path) {
        if !self.demo && reveal(path).is_err() {
            self.status = t!("Could not open the file manager.").into();
        }
    }

    /// Whether ending this process can be asked for at all. Android stops applications only, not its own parts.
    pub(crate) fn can_stop(&self, key: ProcessKey) -> bool {
        !cfg!(target_os = "android")
            || (self.snapshot.applications.entries.iter())
                .any(|app| app.root == key || app.members.contains(&key))
    }

    pub(crate) fn request_control(
        &mut self,
        process: &ProcessRow,
        action: ProcessAction,
        tree: bool,
    ) {
        if (self.demo && !tree) || (!self.demo && !action.supported()) {
            return;
        }
        // A service manager may restart what it supervises: ending such a process asks first
        // and offers to stop the service instead.
        let service = matches!(action, ProcessAction::EndTask | ProcessAction::ForceEnd)
            .then(|| self.services_of(process.key).first().cloned())
            .flatten();
        let pending = PendingControl {
            key: process.key,
            name: process.name.clone(),
            action,
            tree,
            service,
            window: None,
        };
        self.pending_group = None;
        if pending.service.is_some() || needs_confirmation(action, tree, process.context) {
            self.pending_control = Some(pending);
        } else {
            self.send(Request::ControlProcess {
                key: pending.key,
                action,
                tree,
            });
        }
    }

    pub(crate) fn process_controlled(
        &mut self,
        action: ProcessAction,
        result: Result<ControlReport, String>,
    ) {
        let succeeded = result.as_ref().is_ok_and(|report| report.failed == 0);
        let event = crate::diagnostics::trail::Event::ProcessControlFinished(succeeded);
        match &result {
            // Android's own page is in front of this window now: there is nothing to say.
            Ok(_) if succeeded && action == ProcessAction::AppInfo => {
                self.debug_trail.record(event);
                return;
            }
            Ok(_) if succeeded && action == ProcessAction::Uninstall => {
                self.report_control_as(event, tr(UNINSTALLED).into());
            }
            Err(error) => self.report_control_as(event, error.clone()),
            Ok(_) => self.report_control(event),
        }
        self.status = match result {
            Ok(_) if succeeded && action == ProcessAction::Uninstall => tr(UNINSTALLED).into(),
            Ok(report) if report.failed == 0 => t!(
                "{value} · {affected} process(es).",
                value = action_label(action, false),
                affected = report.affected
            ),
            Ok(report) => t!(
                "{value} · {affected} affected, {failed} refused: {first_error}",
                value = action_label(action, false),
                affected = report.affected,
                failed = report.failed,
                first_error = report.first_error.unwrap_or_default()
            ),
            Err(error) => error,
        };
    }

    /// One confirmation for every process of an application: the dialog names the application
    /// and the count, and accepting sends all of the keys in one batch.
    pub(crate) fn request_group_control(
        &mut self,
        application: &heresia_core::Application,
        action: ProcessAction,
        keys: Vec<ProcessKey>,
    ) {
        if keys.is_empty() || (!self.demo && !action.supported()) {
            return;
        }
        self.pending_control = Some(PendingControl {
            key: application.root,
            name: application.name.clone(),
            action,
            tree: false,
            service: None,
            window: None,
        });
        self.pending_group = Some(PendingGroup {
            named: keys.len(),
            keys,
        });
    }

    /// The result of a group action: one status line, one trail event.
    pub(crate) fn processes_controlled(
        &mut self,
        action: ProcessAction,
        named: usize,
        result: Result<ControlReport, String>,
    ) {
        let succeeded = result.as_ref().is_ok_and(|report| report.failed == 0);
        self.report_control(crate::diagnostics::trail::Event::ProcessControlFinished(
            succeeded,
        ));
        let label = if action == ProcessAction::ForceEnd {
            t!("Force end all processes")
        } else {
            t!("End all processes")
        };
        self.status = match result {
            Ok(report) if report.failed == 0 => {
                t!(
                    "{label} · {affected} of {named} process(es).",
                    label = label,
                    affected = report.affected,
                    named = named
                )
            }
            Ok(report) => t!(
                "{label} · {affected} of {named} affected, {failed} refused: {first_error}",
                label = label,
                affected = report.affected,
                named = named,
                failed = report.failed,
                first_error = report.first_error.unwrap_or_default()
            ),
            Err(error) => error,
        };
    }

    /// Lifecycle, priority, copy and navigation entries for one process.
    pub(crate) fn resolve_process_confirmation(&mut self, confirmed: bool) {
        let pending = self.pending_control.take();
        let group = self.pending_group.take();
        if let Some(pending) = pending
            && confirmed
        {
            if self.demo {
                self.status = t!("Demo preview: no processes were changed.").into();
                return;
            }
            if let Some(group) = group {
                self.send(Request::ControlProcesses {
                    keys: group.keys,
                    action: pending.action,
                });
            } else {
                self.send(Request::ControlProcess {
                    key: pending.key,
                    action: pending.action,
                    tree: pending.tree,
                });
            }
        }
    }

    /// What the End-task warning offers for a service's process: stop the service itself.
    pub(crate) fn stop_service_instead(&mut self) {
        self.pending_group = None;
        if self.demo {
            self.resolve_process_confirmation(true);
            return;
        }
        if let Some(pending) = self.pending_control.take()
            && let Some(id) = pending.service
        {
            self.send(Request::ControlService {
                scope: id.scope,
                name: id.name,
                action: heresia_core::ServiceAction::Stop,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_polite_user_actions_skip_confirmation() {
        assert!(!needs_confirmation(
            ProcessAction::EndTask,
            false,
            ProcessContext::User
        ));
        assert!(!needs_confirmation(
            ProcessAction::Suspend,
            false,
            ProcessContext::User
        ));
        assert!(needs_confirmation(
            ProcessAction::ForceEnd,
            false,
            ProcessContext::User
        ));
        assert!(needs_confirmation(
            ProcessAction::EndTask,
            true,
            ProcessContext::User
        ));
        assert!(needs_confirmation(
            ProcessAction::EndTask,
            false,
            ProcessContext::System
        ));
        assert!(!needs_confirmation(
            ProcessAction::Resume,
            false,
            ProcessContext::System
        ));
    }

    #[test]
    fn every_action_has_one_label_and_extra_signals_follow_end_task_confirmation() {
        let all = [
            ProcessAction::EndTask,
            ProcessAction::ForceEnd,
            ProcessAction::Suspend,
            ProcessAction::Resume,
            ProcessAction::Hangup,
            ProcessAction::Interrupt,
            ProcessAction::User1,
            ProcessAction::User2,
        ];
        let labels: std::collections::HashSet<_> = all
            .iter()
            .map(|&action| action_label(action, false))
            .collect();
        assert_eq!(labels.len(), all.len(), "labels must be unique");
        for action in [
            ProcessAction::Hangup,
            ProcessAction::Interrupt,
            ProcessAction::User1,
            ProcessAction::User2,
        ] {
            for context in [ProcessContext::User, ProcessContext::System] {
                assert_eq!(
                    needs_confirmation(action, false, context),
                    needs_confirmation(ProcessAction::EndTask, false, context),
                    "{action:?} {context:?}"
                );
                assert!(needs_confirmation(action, true, context));
            }
        }
        assert_eq!(
            signal_hint(ProcessAction::Suspend).is_some(),
            !cfg!(windows)
        );
    }
}
