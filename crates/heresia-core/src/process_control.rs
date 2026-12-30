//! Process lifecycle and priority control. Signals are bound to the exact sampled
//! process (Linux pidfd, Windows process handle) so a reused PID is never signalled.
//! The init process, Heresia itself and its ancestors are refused (ending a parent can
//! end the session). Priority changes have no handle-bound API; they are re-verified
//! immediately before the call and are non-destructive and reversible.
use crate::ProcessKey;
use languages::title;
use serde::{Deserialize, Serialize};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProcessAction {
    /// Polite request to exit (SIGTERM; on Windows, termination is always forced).
    EndTask,
    /// Immediate termination (SIGKILL / TerminateProcess).
    ForceEnd,
    /// Pause execution (SIGSTOP). Unsupported on Windows.
    Suspend,
    /// Continue a suspended process (SIGCONT). Unsupported on Windows.
    Resume,
    /// Hang-up request (SIGHUP). Unsupported on Windows.
    Hangup,
    /// Interrupt request (SIGINT). Unsupported on Windows.
    Interrupt,
    /// Application-defined signal 1 (SIGUSR1). Unsupported on Windows.
    User1,
    /// Application-defined signal 2 (SIGUSR2). Unsupported on Windows.
    User2,
    /// The system's own page about the application. Android only.
    AppInfo,
    /// Takes the application and its data away from its profile. Android only.
    Uninstall,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProcessPriority {
    Low,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
}

impl ProcessPriority {
    pub const ALL: [Self; 5] = [
        Self::Low,
        Self::BelowNormal,
        Self::Normal,
        Self::AboveNormal,
        Self::High,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => title!("Low"),
            Self::BelowNormal => title!("Below normal"),
            Self::Normal => title!("Normal"),
            Self::AboveNormal => title!("Above normal"),
            Self::High => title!("High"),
        }
    }
}

/// Outcome of a (possibly tree-wide) action.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ControlReport {
    pub affected: usize,
    pub failed: usize,
    pub first_error: Option<String>,
}

fn protected(system: &System) -> Vec<u32> {
    let mut pids = vec![0, 1];
    let mut current = sysinfo::get_current_pid().ok();
    while let Some(pid) = current
        && !pids.contains(&pid.as_u32())
    {
        pids.push(pid.as_u32());
        current = system.process(pid).and_then(|process| process.parent());
    }
    pids
}

fn verified(system: &System, key: ProcessKey) -> Result<&sysinfo::Process, String> {
    system
        .process(Pid::from_u32(key.pid))
        .filter(|process| process.start_time() == key.start_time)
        .ok_or_else(|| {
            title!("The process exited or its PID was reused; nothing was changed.").into()
        })
}

fn refuse(protected: &[u32], key: ProcessKey) -> Result<(), String> {
    if protected.contains(&key.pid) {
        return Err(title!(
            "Refused: this is the init process, Heresia itself or one of its parents."
        )
        .into());
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android", windows))]
const GONE: &str = title!("The process exited or its PID was reused; nothing was changed.");

/// The POSIX signal an action delivers on Linux.
#[cfg(target_os = "linux")]
fn linux_signal(action: ProcessAction) -> i32 {
    match action {
        ProcessAction::EndTask => libc::SIGTERM,
        ProcessAction::ForceEnd => libc::SIGKILL,
        ProcessAction::Suspend => libc::SIGSTOP,
        ProcessAction::Resume => libc::SIGCONT,
        ProcessAction::Hangup => libc::SIGHUP,
        ProcessAction::Interrupt => libc::SIGINT,
        ProcessAction::User1 => libc::SIGUSR1,
        ProcessAction::User2 => libc::SIGUSR2,
        // Nothing is delivered for what is not a signal; `supported` has refused both before.
        ProcessAction::AppInfo | ProcessAction::Uninstall => 0,
    }
}

impl ProcessAction {
    /// Whether this platform can deliver the action through an identity-bound handle.
    pub const fn supported(self) -> bool {
        if cfg!(windows) {
            matches!(self, Self::EndTask | Self::ForceEnd)
        } else if cfg!(target_os = "android") {
            // Android ends an application as a whole; nobody may signal a process that is not his.
            matches!(self, Self::ForceEnd | Self::AppInfo | Self::Uninstall)
        } else {
            cfg!(target_os = "linux") && !matches!(self, Self::AppInfo | Self::Uninstall)
        }
    }
}

/// Signal through a handle bound to the exact process: the handle is opened first,
/// then the identity is checked, so a PID reused at any point is never signalled.
#[cfg(target_os = "linux")]
fn signal_bound(key: ProcessKey, action: ProcessAction) -> Result<(), String> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: pidfd_open takes only scalar arguments and returns a new descriptor or -1.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, key.pid as libc::pid_t, 0) };
    if raw < 0 {
        return Err(GONE.into());
    }
    // SAFETY: `raw` is a descriptor just returned by the kernel and owned only here.
    let pidfd = unsafe { OwnedFd::from_raw_fd(raw as i32) };
    // The descriptor pins the process that held the PID when it was opened.
    if ProcessKey::current(key.pid).ok() != Some(key) {
        return Err(GONE.into());
    }
    let signal = linux_signal(action);
    // SAFETY: valid pidfd, null siginfo (kernel fills defaults) and zero flags.
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_raw_fd(),
            signal,
            std::ptr::null::<libc::siginfo_t>(),
            0_u32,
        )
    };
    if result == 0 {
        if action == ProcessAction::EndTask {
            // A stopped process keeps SIGTERM pending forever; continue it so it can exit.
            // SAFETY: same valid pidfd and arguments as above.
            unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    pidfd.as_raw_fd(),
                    libc::SIGCONT,
                    std::ptr::null::<libc::siginfo_t>(),
                    0_u32,
                )
            };
        }
        return Ok(());
    }
    Err(match std::io::Error::last_os_error().raw_os_error() {
        Some(libc::ESRCH) => GONE.into(),
        Some(libc::EPERM) => {
            title!("The operating system refused the request (insufficient permissions).").into()
        }
        _ => title!("The signal could not be delivered.").into(),
    })
}

#[cfg(windows)]
fn signal_bound(key: ProcessKey, action: ProcessAction) -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, FILETIME, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{
            GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
            PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
        },
    };
    if !action.supported() {
        return Err(title!("This signal is not supported on Windows.").into());
    }
    // SAFETY: OpenProcess has no pointer arguments; a null handle is checked below.
    let handle = unsafe {
        OpenProcess(
            PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            key.pid,
        )
    };
    if handle.is_null() {
        if std::io::Error::last_os_error().raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            return Err(GONE.into());
        }
        return Err(title!("The process exited, or access was denied.").into());
    }
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the handle is valid and all four out-parameters are writable.
    let timed =
        unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) } != 0;
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    // The open handle keeps this process object alive, so the check cannot race reuse.
    let same = timed && (ticks / 10_000_000).checked_sub(11_644_473_600) == Some(key.start_time);
    // SAFETY: the live handle has SYNCHRONIZE rights; zero never blocks the caller.
    let wait = || unsafe { WaitForSingleObject(handle, 0) };
    let outcome = match (same, wait()) {
        (false, _) | (true, WAIT_OBJECT_0) => Err(GONE.to_owned()),
        (true, WAIT_TIMEOUT) if action == ProcessAction::EndTask => {
            // Graceful: ask the process's top-level windows to close, as Task Manager does.
            close_windows(key.pid)
        }
        (true, WAIT_TIMEOUT) => {
            // SAFETY: the handle is valid and identifies the verified process.
            (unsafe { TerminateProcess(handle, 1) } != 0)
                .then_some(())
                .ok_or_else(|| {
                    title!("The operating system refused the request (insufficient permissions).")
                        .to_owned()
                })
        }
        _ => Err(title!("Could not verify that the process is still running.").into()),
    };
    let outcome = if outcome.is_err() && wait() == WAIT_OBJECT_0 {
        Err(GONE.to_owned())
    } else {
        outcome
    };
    // SAFETY: closes the handle opened above exactly once; it was held across the action.
    unsafe { CloseHandle(handle) };
    outcome
}

#[cfg(windows)]
fn close_windows(pid: u32) -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
        },
    };
    struct Search {
        pid: u32,
        posted: usize,
    }
    unsafe extern "system" fn visit(window: HWND, data: LPARAM) -> i32 {
        // SAFETY: `data` is the address of the live `Search` passed to EnumWindows below.
        let search = unsafe { &mut *(data as *mut Search) };
        let mut owner = 0;
        // SAFETY: valid window handle from EnumWindows and a writable out-parameter.
        unsafe { GetWindowThreadProcessId(window, &mut owner) };
        // SAFETY: valid window handle from EnumWindows.
        if owner == search.pid && unsafe { IsWindowVisible(window) } != 0 {
            // SAFETY: posting WM_CLOSE has no pointer arguments.
            if unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } != 0 {
                search.posted += 1;
            }
        }
        1
    }
    let mut search = Search { pid, posted: 0 };
    // SAFETY: the callback only dereferences `search`, which outlives this synchronous call.
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    if search.posted == 0 {
        return Err(
            title!("This process has no window to close gracefully; use Force end.").into(),
        );
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
fn signal_bound(_: ProcessKey, _: ProcessAction) -> Result<(), String> {
    Err(title!("Process control is not supported on this platform.").into())
}

/// Apply `action` to one process, or to the process and all descendants
/// (children first, so a parent cannot respawn them).
pub fn control_process(
    key: ProcessKey,
    action: ProcessAction,
    tree: bool,
) -> Result<ControlReport, String> {
    #[cfg(target_os = "android")]
    return crate::helper::control(key, action, tree).unwrap_or_else(|| {
        Err(title!("Heresia needs Athena or Shizuku to stop an application.").into())
    });
    #[cfg(not(target_os = "android"))]
    control_here(key, action, tree)
}

/// Stops the application that runs `key`, shows Android's page about it or takes it away, by the system's own commands. Each works on the package and on this
/// profile alone, so it cannot reach another application whatever became of the process meanwhile.
#[cfg(target_os = "android")]
pub(crate) fn control_here(
    key: ProcessKey,
    action: ProcessAction,
    _: bool,
) -> Result<ControlReport, String> {
    use std::os::unix::fs::MetadataExt;
    if !action.supported() {
        return Err(title!("This process action is not supported on this platform.").into());
    }
    let folder = std::path::PathBuf::from(format!("/proc/{}", key.pid));
    let uid = std::fs::metadata(&folder).map_err(|_| GONE)?.uid();
    let command = std::fs::read(folder.join("cmdline")).map_err(|_| GONE)?;
    let mut system = crate::collector::system()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[Pid::from_u32(key.pid)]),
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    verified(&system, key)?;
    let name = crate::android::command_name(&command).unwrap_or_default();
    let (Some((profile, _)), Some(package)) = (
        crate::android::application_uid(uid),
        crate::android::package(&name),
    ) else {
        return Err(
            title!("This is a part of Android, not an application that can be stopped.").into(),
        );
    };
    if action != ProcessAction::AppInfo
        && (package.starts_with("ro.heresia") || package == "ro.athena")
    {
        return Err(title!("Refused: this is Heresia itself, or what gives it its rights.").into());
    }
    let profile = profile.to_string();
    let page = format!("package:{package}");
    let (program, arguments, refused): (_, &[&str], _) = match action {
        ProcessAction::AppInfo => (
            "/system/bin/am",
            &[
                "start",
                "--user",
                &profile,
                "-a",
                "android.settings.APPLICATION_DETAILS_SETTINGS",
                "-d",
                &page,
            ],
            title!("Android did not open its page about this application."),
        ),
        ProcessAction::Uninstall => {
            if !installed_by_a_person(&profile, package) {
                return Err(title!(
                    "This application is a part of the phone. App info can turn it off."
                )
                .into());
            }
            (
                "/system/bin/pm",
                &["uninstall", "--user", &profile, package],
                title!("Android refused to uninstall this application."),
            )
        }
        _ => (
            "/system/bin/am",
            &["force-stop", "--user", &profile, package],
            title!("Android refused to stop this application."),
        ),
    };
    let said = std::process::Command::new(program)
        .args(arguments)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    // `am start` ends well also where it started nothing, and says so.
    let done = said.is_ok_and(|said| {
        said.status.success() && !String::from_utf8_lossy(&said.stdout).contains("Error")
    });
    if done {
        Ok(ControlReport {
            affected: 1,
            ..ControlReport::default()
        })
    } else {
        Err(refused.into())
    }
}

/// Whether the package came neither with the phone nor as a newer version of what did.
#[cfg(target_os = "android")]
pub(crate) fn installed_by_a_person(profile: &str, package: &str) -> bool {
    std::process::Command::new("/system/bin/pm")
        .args(["list", "packages", "-3", "--user", profile, package])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|said| {
            String::from_utf8_lossy(&said.stdout)
                .lines()
                .any(|line| line.strip_prefix("package:") == Some(package))
        })
}

#[cfg(not(target_os = "android"))]
pub(crate) fn control_here(
    key: ProcessKey,
    action: ProcessAction,
    tree: bool,
) -> Result<ControlReport, String> {
    if !action.supported() {
        return Err(title!("This process action is not supported on this platform.").into());
    }
    let mut system = crate::collector::system()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    let protected = protected(&system);
    refuse(&protected, key)?;
    let root = verified(&system, key)?;
    let mut targets = vec![root];
    if tree {
        // Parent links can form cycles in inconsistent samples; visit each PID once.
        let mut seen = std::collections::HashSet::from([root.pid()]);
        let mut index = 0;
        while index < targets.len() {
            let parent = targets[index].pid();
            targets.extend(system.processes().values().filter(|process| {
                process.parent() == Some(parent)
                    && process.thread_kind().is_none()
                    && seen.insert(process.pid())
            }));
            index += 1;
        }
    }
    let mut report = ControlReport::default();
    for process in targets.iter().rev() {
        let key = ProcessKey {
            pid: process.pid().as_u32(),
            start_time: process.start_time(),
        };
        let outcome = refuse(&protected, key).and_then(|()| signal_bound(key, action));
        match outcome {
            Ok(()) => report.affected += 1,
            Err(error) => {
                report.failed += 1;
                report.first_error.get_or_insert(error);
            }
        }
    }
    if report.affected == 0 {
        return Err(report
            .first_error
            .unwrap_or_else(|| title!("Nothing was changed.").into()));
    }
    Ok(report)
}

/// Read the named priority for an observed process, if this platform supports it.
pub fn current_priority(key: ProcessKey) -> Option<ProcessPriority> {
    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::File::open(format!("/proc/{}/stat", key.pid)).ok()?;
        let mut buffer = [0; 1024];
        let record = crate::bounded::read_proc_record(&stat, &mut buffer)?;
        let (_, fields) = record.rsplit_once(')')?;
        let nice: i32 = fields.split_ascii_whitespace().nth(16)?.parse().ok()?;
        (ProcessKey::current(key.pid).ok() == Some(key)).then_some(priority_of_nice(nice))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = key;
        None
    }
}

#[cfg(target_os = "linux")]
fn priority_of_nice(nice: i32) -> ProcessPriority {
    match nice {
        15.. => ProcessPriority::Low,
        5..=14 => ProcessPriority::BelowNormal,
        -2..=4 => ProcessPriority::Normal,
        -7..=-3 => ProcessPriority::AboveNormal,
        _ => ProcessPriority::High,
    }
}

/// Change scheduling priority. Raising priority usually requires elevated rights.
pub fn set_priority(key: ProcessKey, priority: ProcessPriority) -> Result<(), String> {
    let mut system = crate::collector::system()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().without_tasks(),
    );
    refuse(&protected(&system), key)?;
    verified(&system, key)?;
    platform_priority(key.pid, priority)
}

#[cfg(unix)]
fn platform_priority(pid: u32, priority: ProcessPriority) -> Result<(), String> {
    let nice = match priority {
        ProcessPriority::Low => 19,
        ProcessPriority::BelowNormal => 10,
        ProcessPriority::Normal => 0,
        ProcessPriority::AboveNormal => -5,
        ProcessPriority::High => -10,
    };
    // SAFETY: setpriority only reads its scalar arguments; an invalid PID yields an error code.
    let result = unsafe { libc::setpriority(libc::PRIO_PROCESS, pid as libc::id_t, nice) };
    if result == 0 {
        Ok(())
    } else {
        Err(title!("The operating system refused the priority change (raising priority needs elevated rights).").into())
    }
}

#[cfg(windows)]
fn platform_priority(pid: u32, priority: ProcessPriority) -> Result<(), String> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, HIGH_PRIORITY_CLASS,
            IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, OpenProcess, PROCESS_SET_INFORMATION,
            SetPriorityClass,
        },
    };
    let class = match priority {
        ProcessPriority::Low => IDLE_PRIORITY_CLASS,
        ProcessPriority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
        ProcessPriority::Normal => NORMAL_PRIORITY_CLASS,
        ProcessPriority::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
        ProcessPriority::High => HIGH_PRIORITY_CLASS,
    };
    // SAFETY: OpenProcess has no pointer arguments; a null handle is checked before use.
    let handle = unsafe { OpenProcess(PROCESS_SET_INFORMATION, 0, pid) };
    if handle.is_null() {
        return Err(title!("Cannot open the process to change its priority.").into());
    }
    // SAFETY: `handle` is a valid process handle owned here and closed exactly once.
    let changed = unsafe { SetPriorityClass(handle, class) } != 0;
    // SAFETY: closes the handle opened above.
    unsafe { CloseHandle(handle) };
    if changed {
        Ok(())
    } else {
        Err(title!("The operating system refused the priority change.").into())
    }
}

#[cfg(not(any(unix, windows)))]
fn platform_priority(_: u32, _: ProcessPriority) -> Result<(), String> {
    Err(title!("Priority changes are not supported on this platform.").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn nice_values_map_to_the_nearest_named_priority() {
        for (nice, expected) in [
            (19, ProcessPriority::Low),
            (15, ProcessPriority::Low),
            (10, ProcessPriority::BelowNormal),
            (0, ProcessPriority::Normal),
            (-2, ProcessPriority::Normal),
            (-5, ProcessPriority::AboveNormal),
            (-10, ProcessPriority::High),
            (-20, ProcessPriority::High),
        ] {
            assert_eq!(priority_of_nice(nice), expected, "nice {nice}");
        }
    }

    fn spawn() -> (std::process::Child, ProcessKey) {
        let child = std::process::Command::new(if cfg!(windows) { "ping" } else { "sleep" })
            .args(if cfg!(windows) {
                &["-n", "60", "127.0.0.1"][..]
            } else {
                &["60"][..]
            })
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let key = ProcessKey::current(child.id()).unwrap();
        (child, key)
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn refuses_self_init_and_reused_identity() {
        let me = ProcessKey::current(std::process::id()).unwrap();
        assert!(
            control_process(me, ProcessAction::EndTask, false)
                .unwrap_err()
                .contains("Refused")
        );
        let (mut child, key) = spawn();
        let stale = ProcessKey {
            start_time: key.start_time + 1,
            ..key
        };
        assert!(
            control_process(stale, ProcessAction::ForceEnd, false)
                .unwrap_err()
                .contains("reused")
        );
        assert!(
            child.try_wait().unwrap().is_none(),
            "a stale identity must not be signalled"
        );
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn exit_between_sampling_and_action_signals_nothing() {
        let (mut child, key) = spawn();
        child.kill().unwrap();
        child.wait().unwrap();
        // The sampled identity now names a reaped process; the handle-bound path must refuse.
        assert_eq!(
            signal_bound(key, ProcessAction::ForceEnd).unwrap_err(),
            GONE
        );
        assert!(control_process(key, ProcessAction::ForceEnd, false).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn handle_bound_signal_rejects_a_different_start_time() {
        let (mut child, key) = spawn();
        let reused = ProcessKey {
            start_time: key.start_time.saturating_sub(5),
            ..key
        };
        assert_eq!(
            signal_bound(reused, ProcessAction::ForceEnd).unwrap_err(),
            GONE
        );
        assert!(child.try_wait().unwrap().is_none());
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn end_task_finishes_a_suspended_process() {
        use std::os::unix::process::ExitStatusExt;
        let (mut child, key) = spawn();
        control_process(key, ProcessAction::Suspend, false).unwrap();
        control_process(key, ProcessAction::EndTask, false).unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGTERM));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn every_action_maps_to_its_posix_signal() {
        for (action, signal) in [
            (ProcessAction::EndTask, libc::SIGTERM),
            (ProcessAction::ForceEnd, libc::SIGKILL),
            (ProcessAction::Suspend, libc::SIGSTOP),
            (ProcessAction::Resume, libc::SIGCONT),
            (ProcessAction::Hangup, libc::SIGHUP),
            (ProcessAction::Interrupt, libc::SIGINT),
            (ProcessAction::User1, libc::SIGUSR1),
            (ProcessAction::User2, libc::SIGUSR2),
        ] {
            assert_eq!(linux_signal(action), signal, "{action:?}");
            assert!(action.supported());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn each_extra_signal_reaches_an_owned_child() {
        use std::os::unix::process::{CommandExt, ExitStatusExt};
        for (action, signal) in [
            (ProcessAction::Hangup, libc::SIGHUP),
            (ProcessAction::Interrupt, libc::SIGINT),
            (ProcessAction::User1, libc::SIGUSR1),
            (ProcessAction::User2, libc::SIGUSR2),
        ] {
            let mut command = std::process::Command::new("sleep");
            command.arg("60").stdout(std::process::Stdio::null());
            // SAFETY: only async-signal-safe `signal` calls run between fork and exec.
            unsafe {
                command.pre_exec(|| {
                    // A harness started under nohup or a background job ignores these.
                    for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGUSR1, libc::SIGUSR2] {
                        libc::signal(signal, libc::SIG_DFL);
                    }
                    Ok(())
                });
            }
            let mut child = command.spawn().unwrap();
            let key = ProcessKey::current(child.id()).unwrap();
            assert_eq!(control_process(key, action, false).unwrap().affected, 1);
            assert_eq!(child.wait().unwrap().signal(), Some(signal), "{action:?}");
        }
    }

    #[test]
    fn only_offered_actions_have_a_platform_implementation() {
        for action in [
            ProcessAction::Suspend,
            ProcessAction::Resume,
            ProcessAction::Hangup,
            ProcessAction::Interrupt,
            ProcessAction::User1,
            ProcessAction::User2,
        ] {
            assert_eq!(action.supported(), cfg!(target_os = "linux"));
        }
        for action in [ProcessAction::EndTask, ProcessAction::ForceEnd] {
            assert_eq!(action.supported(), cfg!(any(target_os = "linux", windows)));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn unsupported_signals_leave_an_owned_child_running() {
        let (mut child, key) = spawn();
        let result = control_process(key, ProcessAction::ForceEnd, false);
        let running = child.try_wait().unwrap().is_none();
        if running {
            child.kill().unwrap();
            child.wait().unwrap();
        }
        assert!(running);
        assert_eq!(
            result.unwrap_err(),
            "This process action is not supported on this platform."
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn suspend_resume_and_force_end_an_owned_child() {
        use std::os::unix::process::ExitStatusExt;
        let (mut child, key) = spawn();
        assert_eq!(
            control_process(key, ProcessAction::Suspend, false)
                .unwrap()
                .affected,
            1
        );
        assert_eq!(
            control_process(key, ProcessAction::Resume, false)
                .unwrap()
                .affected,
            1
        );
        set_priority(key, ProcessPriority::Low).unwrap();
        control_process(key, ProcessAction::ForceEnd, false).unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tree_ends_descendants_before_the_root() {
        use std::os::unix::process::ExitStatusExt;
        // The root never waits for its child (the shell replaces itself with a sleep), so it can only end by the
        // signal: `sleep & wait` could exit on its own once the child died, before the root's SIGTERM arrived.
        let mut shell = std::process::Command::new("sh")
            .args(["-c", "sleep 60 & exec sleep 61"])
            .spawn()
            .unwrap();
        let key = ProcessKey::current(shell.id()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let mut system = System::new().unwrap();
        let child = loop {
            system.refresh_processes(ProcessesToUpdate::All, true);
            if let Some(child) = system
                .processes()
                .values()
                .find(|p| p.parent() == Some(Pid::from_u32(shell.id())))
            {
                break child.pid();
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let report = control_process(key, ProcessAction::EndTask, true).unwrap();
        assert_eq!((report.affected, report.failed), (2, 0));
        assert_eq!(shell.wait().unwrap().signal(), Some(libc::SIGTERM));
        system.refresh_processes(ProcessesToUpdate::All, true);
        assert!(
            system
                .process(child)
                .is_none_or(|p| p.status() == sysinfo::ProcessStatus::Zombie)
        );
    }
}
