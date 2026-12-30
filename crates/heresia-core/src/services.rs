//! Native service enumeration and explicit, user-confirmed service control.
//! No commands, credentials or environment are collected.
use languages::title;
use serde::{Deserialize, Serialize};

/// Service-manager scope; user managers are supported on systemd desktops.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ServiceScope {
    /// System-wide services.
    #[default]
    System,
    /// Current user's service manager.
    User,
}

impl ServiceScope {
    /// The manager as it is written beside a service name.
    pub fn label(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
        }
    }
}

/// A service within its manager: the identity the service list, the process rows and the
/// saved application links share. It is a unit name and a manager, never a cgroup path.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ServiceId {
    pub scope: ServiceScope,
    pub name: String,
}

impl ServiceId {
    /// `netbird.service (system)`.
    pub fn display(&self) -> String {
        format!("{} ({})", self.name, self.scope.label())
    }
}

/// A service's current manager-reported state.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServiceRow {
    /// Stable service identifier within its manager scope.
    pub name: String,
    /// Manager-provided display description.
    pub description: String,
    /// Current state, not an inferred process state.
    pub state: String,
    /// Main process when reported and accessible.
    pub pid: Option<u32>,
}

/// The end of the state of a service that runs only while another one uses it.
pub(crate) const IN_USE: &str = "in use";

impl ServiceRow {
    /// Whether it runs of its own accord, and so can keep or bring back the application it belongs to.
    /// One that is only used by others ends with them.
    pub fn stands(&self) -> bool {
        self.state.starts_with("activ") && !self.state.ends_with(IN_USE)
    }
}

/// Enumerate services on a background worker.
///
/// # Errors
/// Returns a path-free diagnostic when the native manager is unavailable or denies access.
pub fn services(scope: ServiceScope) -> Result<Vec<ServiceRow>, String> {
    let mut rows = platform_services(scope)?;
    rows.sort_unstable_by(|left, right| left.name.cmp(&right.name));
    Ok(rows)
}

/// The command a service runs: its executable and the redacted command line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceCommand {
    pub executable: std::path::PathBuf,
    /// Executable and arguments. Values that look private are replaced, as in process details.
    pub command_line: String,
}

/// What the service manager reports about one service beyond its list row. It is read on
/// demand, while a service is on screen, and never by background polling.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceDetails {
    pub description: String,
    /// `active`, `inactive`, `failed` … as the manager reports them (Windows: the state name).
    pub active_state: String,
    pub sub_state: String,
    /// Startup state: systemd `UnitFileState` (`enabled`, `disabled`, `static` …) or, on
    /// Windows, `enabled` (automatic), `manual` or `disabled`.
    pub startup: Option<String>,
    /// The unit definition file, where the platform has one.
    pub unit_file: Option<String>,
    pub command: Option<ServiceCommand>,
    pub restart_policy: Option<String>,
    pub restart_count: Option<u32>,
    pub main_pid: Option<u32>,
    /// When the service last became active, in seconds since the Unix epoch.
    pub active_since: Option<u64>,
    /// Unit accounting when the manager keeps it; `None` when it does not.
    pub memory_bytes: Option<u64>,
    pub task_count: Option<u64>,
    pub cpu_nanoseconds: Option<u64>,
}

impl ServiceDetails {
    /// Whether the service starts at boot or login, for the one startup toggle. `None` when
    /// the manager gives the owner nothing to switch (static, masked or generated units).
    pub fn startup_toggle(&self) -> Option<bool> {
        match self.startup.as_deref()? {
            "enabled" | "enabled-runtime" | "alias" => Some(true),
            "disabled" | "manual" => Some(false),
            _ => None,
        }
    }

    /// Whether the service is running, for the Start/Stop/Restart row.
    pub fn running(&self) -> bool {
        matches!(
            self.active_state.as_str(),
            "active" | "activating" | "reloading" | "Running" | "Starting" | "Resuming"
        )
    }
}

/// Read what the manager knows about one service. Blocking: call it from a worker, and only
/// while a service is on screen.
///
/// # Errors
/// Returns a path-free diagnostic when the name is invalid, the manager is unavailable or it
/// does not know the service.
pub fn service_details(scope: ServiceScope, name: &str) -> Result<ServiceDetails, String> {
    if !valid_service_name(name) {
        return Err(title!("Invalid service name.").into());
    }
    platform_details(scope, name)
}

/// The executable each service runs (systemd `ExecStart`, Windows `ImagePath`), by service
/// name. Services that run no executable of their own are left out. Blocking and bounded:
/// call it from a worker, and only while a service or its application is on screen.
///
/// # Errors
/// Returns a path-free diagnostic when the manager is unavailable or denies access.
pub fn service_executables(
    scope: ServiceScope,
) -> Result<Vec<(String, std::path::PathBuf)>, String> {
    platform_executables(scope)
}

/// Explicit service-manager operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    /// Start automatically at boot / login.
    Enable,
    /// Do not start automatically.
    Disable,
}

impl ServiceAction {
    pub const ALL: [Self; 5] = [
        Self::Start,
        Self::Stop,
        Self::Restart,
        Self::Enable,
        Self::Disable,
    ];

    /// Whether the manager of this platform does it at all. Android only stops the service of an application; the rest is
    /// the application's own business.
    pub const fn supported(self) -> bool {
        !cfg!(target_os = "android") || matches!(self, Self::Stop)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Start => title!("Start"),
            Self::Stop => title!("Stop"),
            Self::Restart => title!("Restart"),
            Self::Enable => title!("Enable at startup"),
            Self::Disable => title!("Disable at startup"),
        }
    }
}

pub(crate) fn valid_service_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(ch, '.' | '_' | '-' | '@' | ':' | '\\' | ' ')
                // A component of an application on Android.
                || (cfg!(target_os = "android") && matches!(ch, '/' | '$'))
        })
}

/// Apply `action` to one named service. The system scope may show the platform's
/// own authorization prompt (polkit / UAC); refusal is reported, never retried.
///
/// # Errors
/// Returns a path-free diagnostic when the name is invalid, the manager refuses or the action fails.
pub fn control_service(
    scope: ServiceScope,
    name: &str,
    action: ServiceAction,
) -> Result<(), String> {
    if !valid_service_name(name) {
        return Err(title!("Invalid service name.").into());
    }
    platform_control(scope, name, action)
}

#[cfg(target_os = "linux")]
fn platform_control(scope: ServiceScope, name: &str, action: ServiceAction) -> Result<(), String> {
    zbus::block_on(platform_control_async(scope, name, action))
}

#[cfg(target_os = "linux")]
async fn platform_control_async(
    scope: ServiceScope,
    name: &str,
    action: ServiceAction,
) -> Result<(), String> {
    use std::time::Duration;
    use zbus::{OwnedObjectPath, Proxy, connection::Builder, proxy::MethodFlags};
    if !name.ends_with(".service") {
        return Err(title!("Only .service units can be controlled.").into());
    }
    let refused = |error: zbus::Error| match error {
        zbus::Error::MethodError(name, _, _)
            if name.contains("AccessDenied") || name.contains("Interactive") =>
        {
            title!("Authorization was refused; nothing was changed.").to_owned()
        }
        zbus::Error::MethodError(_, Some(detail), _) => detail,
        _ => title!("Service manager unavailable.").to_owned(),
    };
    let builder = match scope {
        ServiceScope::System => Builder::system(),
        ServiceScope::User => Builder::session(),
    };
    // Interactive authorization can wait for the user to answer a prompt.
    let connection = builder
        .method_timeout(Duration::from_secs(120))
        .build()
        .await
        .map_err(|_| title!("Service manager unavailable.").to_owned())?;
    let manager = Proxy::new(
        &connection,
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )
    .await
    .map_err(|_| title!("Service manager unavailable.").to_owned())?;
    let flags = MethodFlags::ALLOW_INTERACTIVE_AUTH;
    let job = async |method: &str| {
        manager
            .call_with_flags::<_, _, OwnedObjectPath>(method, flags, &(name, "replace"))
            .await
            .map(|_| ())
            .map_err(refused)
    };
    match action {
        ServiceAction::Start => job("StartUnit").await,
        ServiceAction::Stop => job("StopUnit").await,
        ServiceAction::Restart => job("RestartUnit").await,
        ServiceAction::Enable | ServiceAction::Disable => {
            if action == ServiceAction::Enable {
                manager
                    .call_with_flags::<_, _, (bool, Vec<(String, String, String)>)>(
                        "EnableUnitFiles",
                        flags,
                        &(vec![name], false, true),
                    )
                    .await
                    .map_err(refused)?;
            } else {
                manager
                    .call_with_flags::<_, _, Vec<(String, String, String)>>(
                        "DisableUnitFiles",
                        flags,
                        &(vec![name], false),
                    )
                    .await
                    .map_err(refused)?;
            }
            manager
                .call_with_flags::<_, _, ()>("Reload", flags, &())
                .await
                .map_err(refused)
                .map(|_| ())
        }
    }
}

#[cfg(windows)]
fn platform_control(scope: ServiceScope, name: &str, action: ServiceAction) -> Result<(), String> {
    use windows_sys::Win32::System::Services::*;
    if scope == ServiceScope::User {
        return Err(title!("Windows exposes services through the system service manager.").into());
    }
    struct Handle(SC_HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: this handle was opened successfully and is closed exactly once.
            unsafe {
                CloseServiceHandle(self.0);
            }
        }
    }
    let refused =
        title!("The service manager refused the request (administrator rights may be required).");
    // SAFETY: null names select the local manager.
    let manager =
        Handle(unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) });
    if manager.0.is_null() {
        return Err(refused.into());
    }
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a live NUL-terminated UTF-16 string for the duration of the call.
    let service = Handle(unsafe {
        OpenServiceW(
            manager.0,
            wide.as_ptr(),
            SERVICE_START | SERVICE_STOP | SERVICE_CHANGE_CONFIG | SERVICE_QUERY_STATUS,
        )
    });
    if service.0.is_null() {
        return Err(refused.into());
    }
    let start = || {
        // SAFETY: valid service handle; no arguments are passed.
        (unsafe { StartServiceW(service.0, 0, std::ptr::null()) } != 0)
            .then_some(())
            .ok_or(refused)
    };
    let stop = || {
        // SAFETY: zeroed SERVICE_STATUS is a valid out-parameter.
        let mut status: SERVICE_STATUS = unsafe { std::mem::zeroed() };
        // SAFETY: valid handle and writable status buffer.
        if unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } == 0 {
            return Err(refused);
        }
        for _ in 0..100 {
            // SAFETY: valid handle and writable status buffer.
            if unsafe { QueryServiceStatus(service.0, &mut status) } == 0
                || status.dwCurrentState == SERVICE_STOPPED
            {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        Err(title!("The service did not stop within 10 seconds."))
    };
    let configure = |start_type| {
        // SAFETY: valid handle; null pointers leave the other settings unchanged.
        let changed = unsafe {
            ChangeServiceConfigW(
                service.0,
                SERVICE_NO_CHANGE,
                start_type,
                SERVICE_NO_CHANGE,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        (changed != 0).then_some(()).ok_or(refused)
    };
    match action {
        ServiceAction::Start => start(),
        ServiceAction::Stop => stop(),
        ServiceAction::Restart => stop().and_then(|()| start()),
        ServiceAction::Enable => configure(SERVICE_AUTO_START),
        ServiceAction::Disable => configure(SERVICE_DISABLED),
    }
    .map_err(str::to_owned)
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
fn platform_control(_: ServiceScope, _: &str, _: ServiceAction) -> Result<(), String> {
    Err(title!("Service control is unavailable on this platform.").into())
}

/// Android says which services run only to a program with the rights of the shell.
#[cfg(target_os = "android")]
const NO_HELPER: &str = title!(
    "Android shows the services of applications only through Athena or Shizuku. Allow Heresia there."
);

#[cfg(target_os = "android")]
fn platform_services(_: ServiceScope) -> Result<Vec<ServiceRow>, String> {
    crate::helper::services().unwrap_or_else(|| Err(NO_HELPER.into()))
}

#[cfg(target_os = "android")]
fn platform_details(_: ServiceScope, name: &str) -> Result<ServiceDetails, String> {
    crate::helper::service_details(name).unwrap_or_else(|| Err(NO_HELPER.into()))
}

#[cfg(target_os = "android")]
fn platform_control(_: ServiceScope, name: &str, action: ServiceAction) -> Result<(), String> {
    crate::helper::control_service(name, action).unwrap_or_else(|| Err(NO_HELPER.into()))
}

/// The service of an application has no program of its own: it runs in a process of the application.
#[cfg(target_os = "android")]
fn platform_executables(_: ServiceScope) -> Result<Vec<(String, std::path::PathBuf)>, String> {
    Ok(Vec::new())
}

#[cfg(target_os = "linux")]
fn platform_services(scope: ServiceScope) -> Result<Vec<ServiceRow>, String> {
    zbus::block_on(platform_services_async(scope))
}

/// How long the service manager may take to answer: on a computer under full load it is slow, not gone.
#[cfg(target_os = "linux")]
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(6);

/// Why the list could not be had, without what the bus said about it.
#[cfg(target_os = "linux")]
fn refusal(error: &zbus::Error) -> String {
    match error {
        zbus::Error::InputOutput(error) if error.kind() == std::io::ErrorKind::TimedOut => {
            title!("The service manager did not answer in time: the computer may be busy. Heresia keeps trying.")
        }
        zbus::Error::MethodError(name, ..)
            if name.as_str() == "org.freedesktop.DBus.Error.AccessDenied" =>
        {
            title!("The service manager denied access.")
        }
        _ => title!("Service manager unavailable. Heresia keeps trying."),
    }
    .to_owned()
}

#[cfg(target_os = "linux")]
async fn platform_services_async(scope: ServiceScope) -> Result<Vec<ServiceRow>, String> {
    use std::time::{Duration, Instant};
    use zbus::{OwnedObjectPath, Proxy, connection::Builder};
    type Unit = (
        String,
        String,
        String,
        String,
        String,
        String,
        OwnedObjectPath,
        u32,
        String,
        OwnedObjectPath,
    );
    let builder = match scope {
        ServiceScope::System => Builder::system(),
        ServiceScope::User => Builder::session(),
    };
    let connection = builder
        .method_timeout(PATIENCE)
        .build()
        .await
        .map_err(|error| refusal(&error))?;
    let manager = Proxy::new(
        &connection,
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )
    .await
    .map_err(|error| refusal(&error))?;
    let units: Vec<Unit> = manager
        .call(
            "ListUnitsByPatterns",
            &(Vec::<String>::new(), vec!["*.service"]),
        )
        .await
        .map_err(|error| refusal(&error))?;
    if units.len() > 16_384 {
        return Err(title!("Service inventory exceeded the safety limit.").into());
    }
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut services = Vec::with_capacity(units.len());
    for (name, description, _, active, sub, _, path, _, _, _) in units {
        let pid = if active == "active" && Instant::now() < deadline {
            match Proxy::new(
                &connection,
                "org.freedesktop.systemd1",
                path.as_str(),
                "org.freedesktop.systemd1.Service",
            )
            .await
            {
                Ok(service) => service
                    .get_property::<u32>("MainPID")
                    .await
                    .ok()
                    .filter(|pid| *pid != 0),
                Err(_) => None,
            }
        } else {
            None
        };
        services.push(ServiceRow {
            name,
            description,
            state: format!("{active} · {sub}"),
            pid,
        });
    }
    Ok(services)
}

#[cfg(windows)]
fn platform_services(scope: ServiceScope) -> Result<Vec<ServiceRow>, String> {
    use windows_sys::Win32::{
        Foundation::{ERROR_MORE_DATA, GetLastError},
        System::Services::*,
    };
    if scope == ServiceScope::User {
        return Err(title!("Windows exposes services through the system service manager.").into());
    }
    struct Handle(SC_HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: this handle was opened successfully and is closed exactly once.
            unsafe {
                CloseServiceHandle(self.0);
            }
        }
    }
    // SAFETY: null names select the local manager; only enumeration access is requested.
    let manager = Handle(unsafe {
        OpenSCManagerW(
            std::ptr::null(),
            std::ptr::null(),
            SC_MANAGER_ENUMERATE_SERVICE,
        )
    });
    if manager.0.is_null() {
        return Err(title!("Service manager unavailable or access denied.").into());
    }
    let mut rows = Vec::new();
    let mut resume = 0_u32;
    // Native entries contain pointers, so the backing storage must be pointer-aligned.
    let mut buffer = vec![0_usize; 256 * 1024 / std::mem::size_of::<usize>()];
    for _ in 0..16 {
        let mut needed = 0;
        let mut returned = 0;
        // SAFETY: the buffer is writable, pointer-aligned and exactly the stated byte size.
        let success = unsafe {
            EnumServicesStatusExW(
                manager.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                buffer.as_mut_ptr().cast(),
                256 * 1024,
                &mut needed,
                &mut returned,
                &mut resume,
                std::ptr::null(),
            )
        };
        let error = if success == 0 {
            // SAFETY: reads the calling thread's error immediately after the failed API call.
            unsafe { GetLastError() }
        } else {
            0
        };
        if success == 0 && error != ERROR_MORE_DATA {
            return Err(title!("Cannot enumerate services with current permissions.").into());
        }
        if returned as usize > 256 * 1024 / std::mem::size_of::<ENUM_SERVICE_STATUS_PROCESSW>() {
            return Err(title!("Invalid service-manager response.").into());
        }
        // SAFETY: the API initialized `returned` entries and the count was bounded above.
        let entries = unsafe {
            std::slice::from_raw_parts(
                buffer.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                returned as usize,
            )
        };
        let start = buffer.as_ptr() as usize;
        let end = start + 256 * 1024;
        for entry in entries {
            let state = match entry.ServiceStatusProcess.dwCurrentState {
                SERVICE_RUNNING => "Running",
                SERVICE_STOPPED => "Stopped",
                SERVICE_PAUSED => "Paused",
                SERVICE_START_PENDING => "Starting",
                SERVICE_STOP_PENDING => "Stopping",
                SERVICE_CONTINUE_PENDING => "Resuming",
                SERVICE_PAUSE_PENDING => "Pausing",
                _ => "Unknown",
            };
            rows.push(ServiceRow {
                name: bounded_wide(entry.lpServiceName, start, end)?,
                description: bounded_wide(entry.lpDisplayName, start, end)?,
                state: state.into(),
                pid: (entry.ServiceStatusProcess.dwProcessId != 0)
                    .then_some(entry.ServiceStatusProcess.dwProcessId),
            });
        }
        if success != 0 {
            return Ok(rows);
        }
    }
    Err(title!("Service inventory exceeded the safety limit.").into())
}

#[cfg(windows)]
fn bounded_wide(pointer: *const u16, start: usize, end: usize) -> Result<String, String> {
    let address = pointer as usize;
    if address < start || address >= end || !address.is_multiple_of(2) {
        return Err(title!("Invalid service-manager text.").into());
    }
    // SAFETY: the native pointer was checked to lie inside the still-live aligned buffer.
    let text = unsafe { std::slice::from_raw_parts(pointer, (end - address) / 2) };
    let length = text
        .iter()
        .position(|unit| *unit == 0)
        .ok_or(title!("Unterminated service-manager text."))?;
    Ok(String::from_utf16_lossy(&text[..length]))
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
fn platform_services(_: ServiceScope) -> Result<Vec<ServiceRow>, String> {
    Err(title!("Native service enumeration is unavailable on this platform.").into())
}

/// Reported by [`service_details`] when the manager has no such service. Callers compare it
/// to tell a service that is gone from a manager that could not be asked.
pub const SERVICE_UNKNOWN: &str = title!("The service manager does not know this service.");

/// Whether a flag or key name announces a secret value.
#[cfg(any(target_os = "linux", windows, test))]
fn sensitive_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['-', '_'], "");
    [
        "password",
        "passwd",
        "pass",
        "key",
        "token",
        "secret",
        "auth",
        "cookie",
        "credential",
    ]
    .iter()
    .any(|word| name.contains(word))
}

/// The bounded command line of an `ExecStart` or `ImagePath` entry. Unit files are readable
/// by every user, so the command stays readable; only values that announce themselves as
/// secrets (`--token x`, `key=x`, `scheme://user:pass@host`) are replaced.
#[cfg(any(target_os = "linux", windows, test))]
fn redacted_command(argv: &[String]) -> String {
    let mut hide_next = false;
    let mut text = argv
        .iter()
        .take(128)
        .enumerate()
        .map(|(index, argument)| {
            let word = if hide_next {
                hide_next = false;
                "[redacted]".to_owned()
            } else if let Some((key, _)) = argument
                .split_once('=')
                .filter(|(key, _)| sensitive_name(key))
            {
                format!("{key}=[redacted]")
            } else if argument.starts_with('-') && sensitive_name(argument) {
                hide_next = true;
                argument.clone()
            } else if index > 0
                && argument.split_once("://").is_some_and(|(_, rest)| {
                    rest.split('/')
                        .next()
                        .is_some_and(|authority| authority.contains('@'))
                })
            {
                "[redacted]".to_owned()
            } else {
                argument.clone()
            };
            let word: String = word
                .chars()
                .flat_map(|ch| {
                    if ch.is_control() {
                        ch.escape_default().collect::<Vec<_>>()
                    } else {
                        vec![ch]
                    }
                })
                .collect();
            if word.chars().any(char::is_whitespace) {
                format!("\"{}\"", word.replace('"', "\\\""))
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if let Some((end, _)) = text.char_indices().nth(1024) {
        text.truncate(end);
        text.push('…');
    }
    text
}

/// Split a Windows `ImagePath` into its executable and arguments. The path is quoted, or it
/// ends at the first `.exe`, or it is the first word.
#[cfg(any(windows, test))]
fn split_image_path(image: &str) -> Option<(std::path::PathBuf, Vec<String>)> {
    let image = image.trim();
    let (executable, rest) = if let Some(quoted) = image.strip_prefix('"') {
        let (executable, rest) = quoted.split_once('"')?;
        (executable, rest)
    } else {
        let lower = image.to_ascii_lowercase();
        let end = lower
            .find(".exe")
            .map(|at| at + ".exe".len())
            .or_else(|| image.find(char::is_whitespace))
            .unwrap_or(image.len());
        image.split_at(end)
    };
    let executable = executable.trim();
    if executable.is_empty() {
        return None;
    }
    let mut argv = vec![executable.to_owned()];
    argv.extend(rest.split_whitespace().map(str::to_owned));
    Some((std::path::PathBuf::from(executable), argv))
}

#[cfg(target_os = "linux")]
const SYSTEMD: &str = "org.freedesktop.systemd1";

#[cfg(target_os = "linux")]
fn platform_details(scope: ServiceScope, name: &str) -> Result<ServiceDetails, String> {
    zbus::block_on(platform_details_async(scope, name))
}

#[cfg(target_os = "linux")]
async fn platform_details_async(scope: ServiceScope, name: &str) -> Result<ServiceDetails, String> {
    use std::time::Duration;
    use zbus::{OwnedObjectPath, Proxy, connection::Builder};
    type Exec = (String, Vec<String>, bool, u64, u64, u64, u64, u32, i32, i32);
    if !name.ends_with(".service") {
        return Err(title!("Only .service units have details.").into());
    }
    let unavailable = || title!("Service manager unavailable or access denied.").to_owned();
    let builder = match scope {
        ServiceScope::System => Builder::system(),
        ServiceScope::User => Builder::session(),
    };
    let connection = builder
        .method_timeout(Duration::from_secs(2))
        .build()
        .await
        .map_err(|_| unavailable())?;
    let manager = Proxy::new(
        &connection,
        SYSTEMD,
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )
    .await
    .map_err(|_| unavailable())?;
    let path: OwnedObjectPath = match manager.call("GetUnit", &(name,)).await {
        Ok(path) => path,
        // An inactive unit nothing references is not loaded; loading it only reads its file.
        Err(_) => manager
            .call("LoadUnit", &(name,))
            .await
            .map_err(|_| SERVICE_UNKNOWN.to_owned())?,
    };
    let unit = Proxy::new(
        &connection,
        SYSTEMD,
        path.as_str(),
        "org.freedesktop.systemd1.Unit",
    )
    .await
    .map_err(|_| unavailable())?;
    if unit
        .get_property::<String>("LoadState")
        .await
        .is_ok_and(|state| state == "not-found")
    {
        return Err(SERVICE_UNKNOWN.to_owned());
    }
    let service = Proxy::new(
        &connection,
        SYSTEMD,
        path.as_str(),
        "org.freedesktop.systemd1.Service",
    )
    .await
    .map_err(|_| unavailable())?;
    let text = |value: Option<String>| value.filter(|value| !value.is_empty());
    let counter = |value: Option<u64>| value.filter(|&value| value != u64::MAX);
    let active_state = unit
        .get_property::<String>("ActiveState")
        .await
        .unwrap_or_default();
    let entered = unit.get_property::<u64>("ActiveEnterTimestamp").await.ok();
    let command = service
        .get_property::<Vec<Exec>>("ExecStart")
        .await
        .ok()
        .and_then(|commands| commands.into_iter().next())
        .map(|(executable, argv, ..)| ServiceCommand {
            executable: executable.into(),
            command_line: redacted_command(&argv),
        });
    let running = matches!(active_state.as_str(), "active" | "reloading");
    Ok(ServiceDetails {
        description: unit
            .get_property::<String>("Description")
            .await
            .unwrap_or_default(),
        sub_state: unit
            .get_property::<String>("SubState")
            .await
            .unwrap_or_default(),
        startup: text(unit.get_property::<String>("UnitFileState").await.ok()),
        unit_file: text(unit.get_property::<String>("FragmentPath").await.ok()),
        command,
        restart_policy: text(service.get_property::<String>("Restart").await.ok()),
        restart_count: service.get_property::<u32>("NRestarts").await.ok(),
        main_pid: service
            .get_property::<u32>("MainPID")
            .await
            .ok()
            .filter(|&pid| pid != 0),
        active_since: entered
            .filter(|&micros| running && micros != 0)
            .map(|micros| micros / 1_000_000),
        memory_bytes: counter(service.get_property::<u64>("MemoryCurrent").await.ok()),
        task_count: counter(service.get_property::<u64>("TasksCurrent").await.ok()),
        cpu_nanoseconds: counter(service.get_property::<u64>("CPUUsageNSec").await.ok()),
        active_state,
    })
}

#[cfg(target_os = "linux")]
fn platform_executables(scope: ServiceScope) -> Result<Vec<(String, std::path::PathBuf)>, String> {
    zbus::block_on(platform_executables_async(scope))
}

#[cfg(target_os = "linux")]
async fn platform_executables_async(
    scope: ServiceScope,
) -> Result<Vec<(String, std::path::PathBuf)>, String> {
    use std::time::{Duration, Instant};
    use zbus::{
        OwnedObjectPath, Proxy,
        connection::Builder,
        proxy::{Builder as ProxyBuilder, CacheProperties},
    };
    type Unit = (
        String,
        String,
        String,
        String,
        String,
        String,
        OwnedObjectPath,
        u32,
        String,
        OwnedObjectPath,
    );
    type Exec = (String, Vec<String>, bool, u64, u64, u64, u64, u32, i32, i32);
    let error = || title!("Service manager unavailable or access denied.").to_owned();
    let builder = match scope {
        ServiceScope::System => Builder::system(),
        ServiceScope::User => Builder::session(),
    };
    let connection = builder
        .method_timeout(Duration::from_millis(500))
        .build()
        .await
        .map_err(|_| error())?;
    let manager = Proxy::new(
        &connection,
        SYSTEMD,
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )
    .await
    .map_err(|_| error())?;
    let units: Vec<Unit> = manager
        .call(
            "ListUnitsByPatterns",
            &(Vec::<String>::new(), vec!["*.service"]),
        )
        .await
        .map_err(|_| error())?;
    if units.len() > 16_384 {
        return Err(title!("Service inventory exceeded the safety limit.").into());
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut found = Vec::new();
    for (name, _, load, _, _, _, path, ..) in units {
        if load != "loaded" {
            continue;
        }
        if Instant::now() >= deadline {
            break;
        }
        // One property, read once: no cache and no change subscription per unit.
        let Ok(service) = ProxyBuilder::<Proxy<'_>>::new(&connection)
            .destination(SYSTEMD)
            .path(path.as_str())
            .interface("org.freedesktop.systemd1.Service")
            .cache_properties(CacheProperties::No)
            .build()
            .await
        else {
            continue;
        };
        if let Ok(commands) = service.get_property::<Vec<Exec>>("ExecStart").await
            && let Some((executable, ..)) = commands.into_iter().next()
        {
            let executable = std::path::PathBuf::from(executable);
            if executable.is_absolute() {
                found.push((name, executable));
            }
        }
    }
    Ok(found)
}

#[cfg(windows)]
struct ScHandle(windows_sys::Win32::System::Services::SC_HANDLE);

#[cfg(windows)]
impl Drop for ScHandle {
    fn drop(&mut self) {
        // SAFETY: this handle was opened successfully and is closed exactly once.
        unsafe {
            windows_sys::Win32::System::Services::CloseServiceHandle(self.0);
        }
    }
}

/// The start type and `ImagePath` of an opened service.
#[cfg(windows)]
fn windows_config(service: &ScHandle) -> Option<(u32, String)> {
    use windows_sys::Win32::System::Services::{QUERY_SERVICE_CONFIGW, QueryServiceConfigW};
    // The configuration is a header followed by the strings it points to, so the backing
    // storage must be pointer-aligned. 8 KiB is the documented maximum.
    let mut buffer = vec![0_usize; 8 * 1024 / std::mem::size_of::<usize>()];
    let bytes = buffer.len() * std::mem::size_of::<usize>();
    let mut needed = 0;
    // SAFETY: the buffer is writable, pointer-aligned and exactly the stated byte size.
    let success = unsafe {
        QueryServiceConfigW(
            service.0,
            buffer.as_mut_ptr().cast(),
            bytes as u32,
            &mut needed,
        )
    };
    if success == 0 {
        return None;
    }
    // SAFETY: success initialized a QUERY_SERVICE_CONFIGW at the start of the aligned buffer.
    let config = unsafe { &*buffer.as_ptr().cast::<QUERY_SERVICE_CONFIGW>() };
    let start = buffer.as_ptr() as usize;
    let path = bounded_wide(config.lpBinaryPathName, start, start + bytes).ok()?;
    Some((config.dwStartType, path))
}

#[cfg(windows)]
fn platform_details(scope: ServiceScope, name: &str) -> Result<ServiceDetails, String> {
    use windows_sys::Win32::{Foundation::GetLastError, System::Services::*};
    const DOES_NOT_EXIST: u32 = 1060;
    if scope == ServiceScope::User {
        return Err(title!("Windows exposes services through the system service manager.").into());
    }
    let refused =
        title!("The service manager refused the request (administrator rights may be required).");
    // SAFETY: null names select the local manager; connecting is enough to open a service.
    let manager =
        ScHandle(unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) });
    if manager.0.is_null() {
        return Err(refused.into());
    }
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a live NUL-terminated UTF-16 string for the duration of the call.
    let service = ScHandle(unsafe {
        OpenServiceW(
            manager.0,
            wide.as_ptr(),
            SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS,
        )
    });
    if service.0.is_null() {
        // SAFETY: reads the calling thread's error immediately after the failed call.
        return Err(if unsafe { GetLastError() } == DOES_NOT_EXIST {
            SERVICE_UNKNOWN.into()
        } else {
            refused.into()
        });
    }
    let mut status = SERVICE_STATUS_PROCESS::default();
    let mut needed = 0;
    // SAFETY: the buffer is the writable SERVICE_STATUS_PROCESS the information level names.
    let queried = unsafe {
        QueryServiceStatusEx(
            service.0,
            SC_STATUS_PROCESS_INFO,
            (&mut status as *mut SERVICE_STATUS_PROCESS).cast(),
            std::mem::size_of::<SERVICE_STATUS_PROCESS>() as u32,
            &mut needed,
        )
    } != 0;
    let state = match status.dwCurrentState {
        SERVICE_RUNNING => "Running",
        SERVICE_STOPPED => "Stopped",
        SERVICE_PAUSED => "Paused",
        SERVICE_START_PENDING => "Starting",
        SERVICE_STOP_PENDING => "Stopping",
        SERVICE_CONTINUE_PENDING => "Resuming",
        SERVICE_PAUSE_PENDING => "Pausing",
        _ => "Unknown",
    };
    let (startup, command) = match windows_config(&service) {
        Some((start, image)) => (
            Some(
                match start {
                    SERVICE_AUTO_START => "enabled",
                    SERVICE_DEMAND_START => "manual",
                    SERVICE_DISABLED => "disabled",
                    _ => "static",
                }
                .to_owned(),
            ),
            split_image_path(&image).map(|(executable, argv)| ServiceCommand {
                executable,
                command_line: redacted_command(&argv),
            }),
        ),
        None => (None, None),
    };
    Ok(ServiceDetails {
        active_state: if queried {
            state.to_owned()
        } else {
            String::new()
        },
        startup,
        command,
        main_pid: (queried && status.dwProcessId != 0).then_some(status.dwProcessId),
        ..ServiceDetails::default()
    })
}

#[cfg(windows)]
fn platform_executables(scope: ServiceScope) -> Result<Vec<(String, std::path::PathBuf)>, String> {
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::Services::*;
    let names = platform_services(scope)?;
    // SAFETY: null names select the local manager; connecting is enough to open a service.
    let manager =
        ScHandle(unsafe { OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT) });
    if manager.0.is_null() {
        return Err(title!("Service manager unavailable or access denied.").into());
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut found = Vec::new();
    for row in names {
        if Instant::now() >= deadline {
            break;
        }
        let wide: Vec<u16> = row.name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is a live NUL-terminated UTF-16 string for the duration of the call.
        let service =
            ScHandle(unsafe { OpenServiceW(manager.0, wide.as_ptr(), SERVICE_QUERY_CONFIG) });
        if service.0.is_null() {
            continue;
        }
        if let Some((_, image)) = windows_config(&service)
            && let Some((executable, _)) = split_image_path(&image)
            && executable.is_absolute()
        {
            found.push((row.name, executable));
        }
    }
    Ok(found)
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
fn platform_details(_: ServiceScope, _: &str) -> Result<ServiceDetails, String> {
    Err(title!("Service details are unavailable on this platform.").into())
}

#[cfg(not(any(target_os = "linux", target_os = "android", windows)))]
fn platform_executables(_: ServiceScope) -> Result<Vec<(String, std::path::PathBuf)>, String> {
    Err(title!("Service executables are unavailable on this platform.").into())
}

#[cfg(test)]
mod detail_tests {
    use super::*;

    #[test]
    fn startup_toggle_only_offers_a_switch_the_manager_can_flip() {
        let startup = |text: &str| {
            ServiceDetails {
                startup: Some(text.into()),
                ..ServiceDetails::default()
            }
            .startup_toggle()
        };
        assert_eq!(startup("enabled"), Some(true));
        assert_eq!(startup("enabled-runtime"), Some(true));
        assert_eq!(startup("disabled"), Some(false));
        assert_eq!(startup("manual"), Some(false));
        for fixed in ["static", "masked", "generated", "transient", "indirect", ""] {
            assert_eq!(startup(fixed), None, "{fixed}");
        }
        assert_eq!(ServiceDetails::default().startup_toggle(), None);
    }

    #[test]
    fn running_follows_the_manager_state_names_of_both_platforms() {
        let state = |text: &str| {
            ServiceDetails {
                active_state: text.into(),
                ..ServiceDetails::default()
            }
            .running()
        };
        for running in ["active", "activating", "reloading", "Running", "Starting"] {
            assert!(state(running), "{running}");
        }
        for stopped in [
            "inactive",
            "failed",
            "deactivating",
            "Stopped",
            "Stopping",
            "",
        ] {
            assert!(!state(stopped), "{stopped}");
        }
    }

    #[test]
    fn image_paths_split_quoted_unquoted_and_bare_forms() {
        let split = |text: &str| split_image_path(text).map(|(path, argv)| (path, argv.len()));
        assert_eq!(
            split(r#""C:\Program Files\Agent\agent.exe" -k net"#),
            Some((r"C:\Program Files\Agent\agent.exe".into(), 3))
        );
        assert_eq!(
            split(r"C:\Windows\system32\svchost.exe -k netsvcs -p"),
            Some((r"C:\Windows\system32\svchost.exe".into(), 4))
        );
        assert_eq!(
            split(r"C:\Program Files\Agent\Agent.EXE"),
            Some((r"C:\Program Files\Agent\Agent.EXE".into(), 1))
        );
        assert_eq!(split("agent --run"), Some(("agent".into(), 2)));
        for broken in ["", "   ", "\"unterminated", "\"\" x"] {
            assert_eq!(split(broken), None, "{broken:?}");
        }
    }

    #[test]
    fn exec_command_lines_hide_private_values_and_stay_bounded() {
        let argv: Vec<String> = [
            "/usr/bin/agent",
            "service",
            "run",
            "--setup-key",
            "abcd-1234",
            "--log-level=debug",
            "--token=hunter2",
        ]
        .map(String::from)
        .into();
        let line = redacted_command(&argv);
        assert!(
            !line.contains("abcd-1234") && !line.contains("hunter2"),
            "{line}"
        );
        assert!(line.starts_with("/usr/bin/agent"), "{line}");
        assert!(line.contains("--log-level=debug"), "{line}");
        let long = vec!["/usr/bin/agent".to_owned(), "-".repeat(5000)];
        assert!(redacted_command(&long).chars().count() <= 1025);
    }

    #[test]
    fn invalid_names_never_reach_the_manager_for_details() {
        for name in ["", "a;b", "unit\nname", &"a".repeat(300)] {
            assert_eq!(
                service_details(ServiceScope::System, name).unwrap_err(),
                "Invalid service name."
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_service_units_have_details() {
        assert!(
            service_details(ServiceScope::User, "default.target")
                .unwrap_err()
                .contains(".service")
        );
    }
}

#[cfg(test)]
mod control_tests {
    use super::*;

    #[test]
    fn invalid_names_are_rejected_before_reaching_the_manager() {
        for name in ["", "a;b", "x/../y", "unit\nname", &"a".repeat(300)] {
            assert_eq!(
                control_service(ServiceScope::User, name, ServiceAction::Start).unwrap_err(),
                "Invalid service name."
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_controls_only_service_units() {
        assert!(
            control_service(ServiceScope::User, "default.target", ServiceAction::Stop)
                .unwrap_err()
                .contains(".service")
        );
    }
}
