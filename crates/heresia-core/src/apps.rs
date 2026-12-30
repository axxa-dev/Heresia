//! Window ownership evidence, not executable-name heuristics.
use crate::{ProcessKey, ProcessRow};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
mod window_probe;
#[cfg(windows)]
mod windows_artwork;
#[cfg(windows)]
pub(crate) use windows_artwork::file_icon;

/// Scope of window enumeration. X11 cannot enumerate native Wayland windows.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WindowSource {
    #[default]
    Unavailable,
    X11,
    /// X11 ownership only, with native Wayland windows outside the query's scope.
    XWayland,
    Win32,
    /// Supplemental accessibility window evidence; not a complete desktop inventory.
    Accessibility,
    /// Installed desktop application identities joined to live OS process scopes.
    DesktopApplications,
    /// Regular running applications reported by the macOS workspace, not a window inventory.
    MacWorkspace,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplicationIcon {
    pub uri: String,
    pub bytes: std::sync::Arc<[u8]>,
}

/// Sum of the live, distinct processes belonging to one application.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ApplicationUsage {
    pub cpu_percent: f32,
    /// Sum of available RSS measurements. Compare coverage with `processes`.
    pub memory_bytes: Option<u64>,
    pub memory_measured_processes: usize,
    /// Sum of the I/O measurements that exist. Compare `io_measured_processes` with
    /// `processes`: a process that was not on screen is not measured, never counted as zero.
    pub read_bytes: Option<u64>,
    pub write_bytes: Option<u64>,
    pub io_measured_processes: usize,
    pub thread_count: Option<u64>,
    pub thread_count_measured_processes: usize,
    /// Sum of available per-process GPU readings, not global device utilization.
    pub gpu_percent: Option<f32>,
    pub gpu_memory_bytes: Option<u64>,
    pub gpu_memory_measured_processes: usize,
    pub processes: usize,
    pub gpu_measured_processes: usize,
}

/// Names a desktop entry declares for its launcher. A service whose name equals one of them
/// is probably part of the application.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launcher {
    /// The `TryExec` command or path.
    pub try_exec: Option<String>,
    /// The `Icon` name or path.
    pub icon: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Application {
    pub id: String,
    pub name: String,
    pub root: ProcessKey,
    pub members: Vec<ProcessKey>,
    #[serde(default)]
    pub usage: Option<ApplicationUsage>,
    #[serde(skip)]
    pub icon: Option<ApplicationIcon>,
    /// Whose it is, where one device has several profiles and this is not the person's own: "Work", "Private".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// Reported window owners in this sample. Missing ownership is not proof of no UI.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Applications {
    pub source: WindowSource,
    pub owners: Vec<ProcessKey>,
    /// Owners retained from prior observations because fresh absence is not established.
    #[serde(default)]
    pub retained_owners: usize,
    #[serde(default)]
    pub entries: Vec<Application>,
    // The Linux collector also promotes registered desktop roots into `owners`.
    // Keep actual window evidence separate without changing the exported snapshot.
    #[serde(skip)]
    pub observed_windows: Vec<ProcessKey>,
    /// Processes that joined their application group because a service it is linked to runs
    /// them (see `service_link`). They are members and count in its usage, but they are not
    /// evidence for the link itself.
    #[serde(skip)]
    pub via_service: HashSet<ProcessKey>,
    /// What each application's desktop entry names, by application id, for service suggestions.
    #[serde(skip)]
    pub launchers: std::sync::Arc<HashMap<String, Launcher>>,
    /// Native artwork for visible window owners without a desktop entry, keyed by process identity.
    #[serde(skip)]
    pub window_icons: HashMap<ProcessKey, ApplicationIcon>,
    /// Individual Win32 window captions. Excluded from public snapshots and guest data.
    #[serde(skip)]
    pub window_titles: HashMap<ProcessKey, Vec<String>>,
    /// On Android, who runs each application, by its id: what its package is found by where no process has its name.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub uids: HashMap<String, u32>,
}

impl Applications {
    /// Live processes observed as window owners or as regular applications on macOS.
    pub fn window_owners(&self) -> &[ProcessKey] {
        match self.source {
            WindowSource::DesktopApplications => &self.observed_windows,
            WindowSource::Unavailable if self.retained_owners == 0 => &[],
            _ => &self.owners,
        }
    }

    /// Resolve an exact application root before falling back to inherited membership.
    pub fn for_process(&self, key: ProcessKey) -> Option<&Application> {
        self.entries
            .iter()
            .find(|app| app.root == key)
            .or_else(|| self.entries.iter().find(|app| app.members.contains(&key)))
    }

    pub fn update_usage(&mut self, processes: &[ProcessRow]) {
        let live: HashMap<_, _> = processes
            .iter()
            .map(|process| (process.key, process))
            .collect();
        for app in &mut self.entries {
            app.usage = Some(usage_of(app, &live));
        }
    }
}

/// The sum over the live, distinct processes of one application.
pub(crate) fn usage_of(
    app: &Application,
    live: &HashMap<ProcessKey, &ProcessRow>,
) -> ApplicationUsage {
    let mut usage = ApplicationUsage::default();
    let mut seen = HashSet::new();
    for key in std::iter::once(&app.root).chain(&app.members) {
        if !seen.insert(*key) {
            continue;
        }
        let Some(process) = live.get(key) else {
            continue;
        };
        usage.processes += 1;
        usage.cpu_percent += process.cpu_percent;
        if let Some(bytes) = process.memory_bytes {
            usage.memory_measured_processes += 1;
            let total = usage.memory_bytes.get_or_insert(0);
            *total = total.saturating_add(bytes);
        }
        if let (Some(read), Some(written)) = (process.read_bytes, process.write_bytes) {
            usage.io_measured_processes += 1;
            let total = usage.read_bytes.get_or_insert(0);
            *total = total.saturating_add(read);
            let total = usage.write_bytes.get_or_insert(0);
            *total = total.saturating_add(written);
        }
        if let Some(threads) = process.thread_count {
            usage.thread_count_measured_processes += 1;
            let total = usage.thread_count.get_or_insert(0);
            *total = total.saturating_add(u64::from(threads));
        }
        if let Some(bytes) = process.gpu.memory_bytes {
            usage.gpu_memory_measured_processes += 1;
            let total = usage.gpu_memory_bytes.get_or_insert(0);
            *total = total.saturating_add(bytes);
        }
        if let Some(gpu) = process.gpu.percent {
            usage.gpu_measured_processes += 1;
            *usage.gpu_percent.get_or_insert(0.0) += gpu;
        }
    }
    usage
}

#[derive(Default)]
pub(crate) struct Tracker {
    native_owners: Owners,
    #[cfg(windows)]
    window_artwork: windows_artwork::Cache,
    #[cfg(target_os = "linux")]
    wayland_owners: Owners,
    #[cfg(target_os = "linux")]
    windows: window_probe::Cache,
    #[cfg(target_os = "linux")]
    desktop: crate::desktop_apps::Catalog,
}

impl Tracker {
    pub(crate) fn collect(
        &mut self,
        processes: &[ProcessRow],
        #[cfg(target_os = "linux")] contexts: &crate::process_context::Cache,
        #[cfg(target_os = "linux")] executables: &crate::collector::executables::Cache,
    ) -> Applications {
        #[cfg(target_os = "linux")]
        {
            let (windows, fresh) = self.windows.poll(std::time::Instant::now(), || {
                processes
                    .iter()
                    .map(|row| (row.key, row.parent_pid))
                    .collect()
            });
            let entries = self.desktop.collect(
                processes,
                contexts,
                executables,
                &crate::desktop_apps::WindowFacts {
                    owners: windows.native.union(&windows.accessible).copied().collect(),
                    classes: &windows.classes,
                },
            );
            let members: HashSet<_> = entries
                .iter()
                .flat_map(|app| std::iter::once(app.root).chain(app.members.iter().copied()))
                .collect();
            let chrome = |key: ProcessKey| {
                windows.shell == Some(key)
                    || (windows.chrome.contains(&key) && !members.contains(&key))
            };
            let mut evidence = self.native_owners.observe_keys(
                processes
                    .iter()
                    .filter(|row| row.context == crate::ProcessContext::User && !chrome(row.key))
                    .map(|row| row.key),
                WindowSource::DesktopApplications,
                |key| windows.native.contains(key),
                |key| fresh && windows.native_complete && windows.known.contains(key),
            );
            let candidates = processes
                .iter()
                .filter(|process| {
                    process.context != crate::ProcessContext::System && !chrome(process.key)
                })
                .map(|process| process.key);
            let wayland_windows = self.wayland_owners.observe_keys(
                candidates,
                WindowSource::Accessibility,
                |key| windows.accessible.contains(key),
                |key| {
                    fresh
                        && windows.known.contains(key)
                        && (windows.accessible_complete || windows.accessible_checked.contains(key))
                },
            );
            evidence.owners.extend(wayland_windows.owners);
            evidence.owners.sort_unstable();
            evidence.owners.dedup();
            evidence.observed_windows.clone_from(&evidence.owners);
            evidence.owners.retain(|key| !members.contains(key));
            evidence.retained_owners = evidence
                .owners
                .iter()
                .filter(|key| !windows.native.contains(key) && !windows.accessible.contains(key))
                .count();
            evidence.owners.extend(entries.iter().map(|app| app.root));
            evidence.source = WindowSource::DesktopApplications;
            evidence.entries = entries;
            evidence.launchers = self.desktop.launchers();
            evidence
        }
        #[cfg(windows)]
        {
            let windows = windows_artwork::visible_windows();
            let source = if windows.is_some() {
                WindowSource::Win32
            } else {
                WindowSource::Unavailable
            };
            let mut evidence = self.native_owners.observe_keys(
                processes.iter().map(|process| process.key),
                source,
                |key| {
                    windows
                        .as_ref()
                        .is_some_and(|windows| windows.contains_key(&key.pid))
                },
                |_| windows.is_some(),
            );
            if let Some(mut windows) = windows {
                evidence.window_icons = self.window_artwork.collect(&evidence.owners, &windows);
                evidence.window_titles = evidence
                    .owners
                    .iter()
                    .filter_map(|&key| {
                        let views = windows.remove(&key.pid)?;
                        Some((key, views.into_iter().map(|view| view.title).collect()))
                    })
                    .collect();
            }
            evidence
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            #[cfg(target_os = "macos")]
            let (source, pids) = mac_workspace_apps();
            #[cfg(not(target_os = "macos"))]
            let (source, pids) = (WindowSource::Unavailable, HashSet::new());
            self.native_owners.observe(
                processes.iter().map(|process| process.key),
                source,
                &pids,
                &HashSet::new(),
            )
        }
    }
}

#[derive(Default)]
struct Owners {
    owners: HashMap<ProcessKey, u8>,
}

impl Owners {
    #[cfg(any(not(any(target_os = "linux", windows)), test))]
    fn observe(
        &mut self,
        live: impl IntoIterator<Item = ProcessKey>,
        source: WindowSource,
        observed: &HashSet<u32>,
        checked: &HashSet<u32>,
    ) -> Applications {
        let complete = matches!(
            source,
            WindowSource::X11 | WindowSource::Win32 | WindowSource::MacWorkspace
        );
        self.observe_keys(
            live,
            source,
            |key| observed.contains(&key.pid),
            |key| complete || checked.contains(&key.pid),
        )
    }

    fn observe_keys(
        &mut self,
        live: impl IntoIterator<Item = ProcessKey>,
        source: WindowSource,
        observed: impl Fn(&ProcessKey) -> bool,
        checked: impl Fn(&ProcessKey) -> bool,
    ) -> Applications {
        let live: HashSet<_> = live.into_iter().collect();
        self.owners.retain(|key, misses| {
            if !live.contains(key) {
                return false;
            }
            if observed(key) {
                *misses = 0;
                return true;
            }
            if checked(key) {
                *misses = misses.saturating_add(1);
            }
            *misses < 2
        });
        for key in live {
            if observed(&key) {
                self.owners.insert(key, 0);
            }
        }
        let mut owners: Vec<_> = self.owners.keys().copied().collect();
        owners.sort_unstable();
        let retained_owners = owners.iter().filter(|key| !observed(key)).count();
        Applications {
            source,
            owners,
            retained_owners,
            entries: Vec::new(),
            observed_windows: Vec::new(),
            via_service: HashSet::new(),
            window_titles: HashMap::new(),
            uids: HashMap::new(),
            launchers: std::sync::Arc::default(),
            window_icons: HashMap::new(),
        }
    }
}

/// X11 window owners by process id, each with the `WM_CLASS` names of its windows (instance and
/// class). The class is what a desktop entry's `StartupWMClass` names; titles are never read.
#[cfg(target_os = "linux")]
fn platform_windows() -> (WindowSource, HashMap<u32, Vec<String>>) {
    use x11rb::{
        connection::Connection,
        protocol::{
            res::{ClientIdMask, ClientIdSpec, ConnectionExt as _},
            xproto::{AtomEnum, ConnectionExt},
        },
    };
    fn window_class(connection: &bounded_x11::Connection, window: u32) -> Vec<String> {
        let Some(reply) = connection
            .get_property(false, window, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 64)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            return Vec::new();
        };
        reply
            .value
            .split(|&byte| byte == 0)
            .filter(|name| !name.is_empty())
            .take(2)
            .filter_map(|name| std::str::from_utf8(name).ok())
            .filter(|name| !name.chars().any(char::is_control))
            .map(str::to_owned)
            .collect()
    }
    fn record(owners: &mut HashMap<u32, Vec<String>>, pid: u32, classes: &[String]) {
        let known = owners.entry(pid).or_default();
        for class in classes {
            if known.len() < 8 && !known.contains(class) {
                known.push(class.clone());
            }
        }
    }
    fn query() -> Option<HashMap<u32, Vec<String>>> {
        let (connection, screen) = bounded_x11::connect().ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let clients = connection
            .intern_atom(true, b"_NET_CLIENT_LIST")
            .ok()?
            .reply()
            .ok()?
            .atom;
        let pid_atom = connection
            .intern_atom(true, b"_NET_WM_PID")
            .ok()?
            .reply()
            .ok()?
            .atom;
        if clients == 0 {
            return None;
        }
        let list = connection
            .get_property(false, root, clients, AtomEnum::WINDOW, 0, 16384)
            .ok()?
            .reply()
            .ok()?;
        if list.bytes_after != 0 {
            return None;
        }
        let server_pid = connection
            .res_query_version(1, 2)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| (reply.server_major, reply.server_minor) >= (1, 2));
        if !server_pid && pid_atom == 0 {
            return None;
        }
        let mut pids = HashMap::new();
        for window in list.value32()? {
            if connection.expired() {
                return None;
            }
            let Ok(attributes) = connection.get_window_attributes(window) else {
                continue;
            };
            let Ok(attributes) = attributes.reply() else {
                continue;
            };
            // Managed clients still own UI windows when iconified or on another workspace.
            if attributes.override_redirect {
                continue;
            }
            let classes = window_class(&connection, window);
            // A client-reported _NET_WM_PID may be in a Flatpak PID namespace.
            // On servers with XRes 1.2 use the PID of the local connection instead.
            if server_pid {
                let spec = ClientIdSpec {
                    client: window,
                    mask: ClientIdMask::LOCAL_CLIENT_PID,
                };
                if let Ok(cookie) = connection.res_query_client_ids(&[spec])
                    && let Ok(reply) = cookie.reply()
                {
                    for id in reply.ids {
                        if let [pid] = id.value.as_slice()
                            && *pid != 0
                            && id.spec.mask == ClientIdMask::LOCAL_CLIENT_PID
                        {
                            record(&mut pids, *pid, &classes);
                        }
                    }
                }
                continue;
            }
            let Ok(pid) =
                connection.get_property(false, window, pid_atom, AtomEnum::CARDINAL, 0, 1)
            else {
                continue;
            };
            let Ok(pid) = pid.reply() else {
                continue;
            };
            if let Some(pid) = pid
                .value32()
                .and_then(|mut values| values.next())
                .filter(|pid| *pid != 0)
            {
                record(&mut pids, pid, &classes);
            }
        }
        if connection.expired() {
            return None;
        }
        Some(pids)
    }
    query().map_or_else(
        || (WindowSource::Unavailable, HashMap::new()),
        |pids| {
            let wayland = is_wayland_session();
            (
                if wayland {
                    WindowSource::XWayland
                } else {
                    WindowSource::X11
                },
                pids,
            )
        },
    )
}

#[cfg(target_os = "linux")]
pub(crate) fn is_wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var_os("XDG_SESSION_TYPE").is_some_and(|value| value == "wayland")
}

#[cfg(target_os = "linux")]
pub(crate) mod bounded_x11 {
    use std::{
        io,
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd},
            unix::net::UnixStream,
        },
        time::{Duration, Instant},
    };
    use x11rb::{
        reexports::x11rb_protocol::{
            parse_display::{ConnectAddress, parse_display},
            xauth::get_auth,
        },
        rust_connection::{DefaultStream, PollMode, RustConnection, Stream},
        utils::RawFdContainer,
    };

    const QUERY_BUDGET: Duration = Duration::from_millis(200);

    pub(crate) struct DeadlineStream {
        stream: DefaultStream,
        deadline: Instant,
    }

    fn remaining(deadline: Instant) -> io::Result<Duration> {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "window query deadline"))
    }

    fn wait(fd: i32, events: i16, deadline: Instant) -> io::Result<()> {
        loop {
            let duration = remaining(deadline)?;
            let milliseconds = duration.as_millis().saturating_add(1).min(i32::MAX as u128) as i32;
            let mut descriptor = libc::pollfd {
                fd,
                events,
                revents: 0,
            };
            // SAFETY: one initialized pollfd is writable; the caller owns fd throughout this call.
            let result = unsafe { libc::poll(&mut descriptor, 1, milliseconds) };
            remaining(deadline)?;
            if result > 0 {
                return Ok(());
            }
            if result == 0 {
                continue;
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }

    impl Stream for DeadlineStream {
        fn poll(&self, mode: PollMode) -> io::Result<()> {
            let mut events = 0;
            if mode.readable() {
                events |= libc::POLLIN;
            }
            if mode.writable() {
                events |= libc::POLLOUT;
            }
            wait(self.stream.as_raw_fd(), events, self.deadline)
        }
        fn read(&self, bytes: &mut [u8], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
            remaining(self.deadline)?;
            self.stream.read(bytes, fds)
        }
        fn write(&self, bytes: &[u8], fds: &mut Vec<RawFdContainer>) -> io::Result<usize> {
            remaining(self.deadline)?;
            self.stream.write(bytes, fds)
        }
    }

    // No DNS or blocking connect: local Unix X11 sockets only. Remote displays are
    // explicitly unavailable rather than introducing an unbounded resolver call.
    fn socket(path: &[u8], abstract_socket: bool, deadline: Instant) -> io::Result<UnixStream> {
        remaining(deadline)?;
        // SAFETY: sockaddr_un contains only integer fields; all-zero is a valid initial value.
        let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        address.sun_family = libc::AF_UNIX as libc::sa_family_t;
        let offset = usize::from(abstract_socket);
        if path.is_empty() || path.len() + 1 > address.sun_path.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid X11 socket path",
            ));
        }
        for (destination, byte) in address.sun_path[offset..].iter_mut().zip(path) {
            *destination = *byte as libc::c_char;
        }
        // SAFETY: socket takes integer arguments and returns a new descriptor or an error.
        let raw = unsafe {
            libc::socket(
                libc::AF_UNIX,
                libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                0,
            )
        };
        if raw < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: raw is a successful, uniquely owned socket; ownership transfers exactly once.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        let length =
            (std::mem::offset_of!(libc::sockaddr_un, sun_path) + path.len() + 1) as libc::socklen_t;
        // SAFETY: address is initialized and length is bounded by sun_path above; fd is live.
        let result = unsafe {
            libc::connect(
                fd.as_raw_fd(),
                (&address as *const libc::sockaddr_un).cast(),
                length,
            )
        };
        if result != 0 {
            let error = io::Error::last_os_error();
            // On Linux, EAGAIN on a Unix socket means a full listen backlog; it
            // does not establish a pending connection and must not be treated as one.
            if error.raw_os_error() != Some(libc::EINPROGRESS) {
                return Err(error);
            }
            wait(fd.as_raw_fd(), libc::POLLOUT, deadline)?;
            let mut error_code: libc::c_int = 0;
            let mut size = std::mem::size_of_val(&error_code) as libc::socklen_t;
            // SAFETY: the live fd and writable integer buffer/length remain valid for this call.
            let result = unsafe {
                libc::getsockopt(
                    fd.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_ERROR,
                    (&mut error_code as *mut libc::c_int).cast(),
                    &mut size,
                )
            };
            if result != 0 {
                return Err(io::Error::last_os_error());
            }
            if error_code != 0 {
                return Err(io::Error::from_raw_os_error(error_code));
            }
        }
        remaining(deadline)?;
        Ok(UnixStream::from(fd))
    }

    pub(crate) struct Connection {
        connection: RustConnection<DeadlineStream>,
        deadline: Instant,
    }

    impl std::ops::Deref for Connection {
        type Target = RustConnection<DeadlineStream>;
        fn deref(&self) -> &Self::Target {
            &self.connection
        }
    }

    impl Connection {
        pub(crate) fn expired(&self) -> bool {
            remaining(self.deadline).is_err()
        }
    }

    pub(super) fn connect() -> Result<(Connection, usize), Box<dyn std::error::Error>> {
        connect_within(QUERY_BUDGET)
    }

    /// A connection whose every read and write ends `budget` from now, however long the server stays silent.
    pub(crate) fn connect_within(
        budget: Duration,
    ) -> Result<(Connection, usize), Box<dyn std::error::Error>> {
        let deadline = Instant::now() + budget;
        let display = parse_display(None)?;
        let screen = display.screen.into();
        for address in display.connect_instruction() {
            let ConnectAddress::Socket(path) = address else {
                continue;
            };
            let stream = socket(path.as_bytes(), true, deadline)
                .or_else(|_| socket(path.as_bytes(), false, deadline));
            let Ok(stream) = stream else {
                continue;
            };
            let (stream, (family, address)) = DefaultStream::from_unix_stream(stream)?;
            // Preserve x11rb's standard runtime authentication selection. Never log it.
            let (name, data) = get_auth(family, &address, display.display)
                .unwrap_or(None)
                .unwrap_or_default();
            remaining(deadline)?;
            let connection = RustConnection::connect_to_stream_with_auth_info(
                DeadlineStream { stream, deadline },
                screen,
                name,
                data,
            )?;
            remaining(deadline)?;
            return Ok((
                Connection {
                    connection,
                    deadline,
                },
                screen,
            ));
        }
        Err(io::Error::new(io::ErrorKind::NotConnected, "no local X11 connection").into())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn silent_server_handshake_obeys_total_deadline_without_workers() {
            let (client, _silent_server) = UnixStream::pair().unwrap();
            let (stream, _) = DefaultStream::from_unix_stream(client).unwrap();
            let start = Instant::now();
            let result = RustConnection::connect_to_stream(
                DeadlineStream {
                    stream,
                    deadline: start + Duration::from_millis(20),
                },
                0,
            );
            assert!(result.is_err());
            assert!(start.elapsed() < Duration::from_secs(1));
        }

        #[test]
        fn readable_socket_cannot_extend_expired_deadline() {
            use std::io::Write;
            let (client, mut server) = UnixStream::pair().unwrap();
            server.write_all(b"x").unwrap();
            let (stream, _) = DefaultStream::from_unix_stream(client).unwrap();
            let stream = DeadlineStream {
                stream,
                deadline: Instant::now(),
            };
            let error = stream.read(&mut [0], &mut Vec::new()).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        }
    }
}

#[cfg(target_os = "macos")]
fn mac_workspace_apps() -> (WindowSource, HashSet<u32>) {
    use objc2::rc::autoreleasepool;
    use objc2_app_kit::{NSApplicationActivationPolicy, NSWorkspace};

    autoreleasepool(|_| {
        let apps = NSWorkspace::sharedWorkspace().runningApplications();
        if apps.is_empty() {
            return (WindowSource::Unavailable, HashSet::new());
        }
        let mut pids = HashSet::new();
        for index in 0..apps.len() {
            let app = apps.objectAtIndex(index);
            if app.activationPolicy() == NSApplicationActivationPolicy::Regular
                && !app.isTerminated()
                && let Ok(pid @ 1..) = u32::try_from(app.processIdentifier())
            {
                pids.insert(pid);
            }
        }
        (WindowSource::MacWorkspace, pids)
    })
}

#[cfg(test)]
mod tracker_tests {
    use super::*;

    fn key(pid: u32, start_time: u64) -> ProcessKey {
        ProcessKey { pid, start_time }
    }

    #[test]
    fn window_captions_are_local_not_part_of_the_snapshot_wire_format() {
        let mut apps = Applications::default();
        apps.window_titles
            .insert(key(1, 1), vec!["Sensitive title fixture".into()]);
        let roundtrip: Applications =
            serde_json::from_value(serde_json::to_value(apps).unwrap()).unwrap();
        assert!(roundtrip.window_titles.is_empty());
    }

    #[test]
    fn partial_or_unavailable_inventory_preserves_only_observed_live_owners() {
        let mut tracker = Owners::default();
        let live = [key(10, 1), key(20, 1)];
        let first = tracker.observe(
            live,
            WindowSource::Accessibility,
            &HashSet::from([10]),
            &HashSet::from([10]),
        );
        assert_eq!(first.owners, [live[0]]);
        assert_eq!(first.retained_owners, 0);
        for source in [
            WindowSource::Accessibility,
            WindowSource::Unavailable,
            WindowSource::XWayland,
        ] {
            let partial = tracker.observe(live, source, &HashSet::new(), &HashSet::from([20]));
            assert_eq!(partial.owners, [live[0]]);
            assert_eq!(partial.retained_owners, 1);
        }
        let fresh = tracker.observe(
            live,
            WindowSource::Accessibility,
            &HashSet::from([10, 20]),
            &HashSet::new(),
        );
        assert_eq!(fresh.owners, live);
        assert_eq!(fresh.retained_owners, 0);
    }

    #[test]
    fn two_confirmed_absences_retire_an_owner_but_positive_evidence_resets_misses() {
        let mut tracker = Owners::default();
        let live = [key(10, 1)];
        let observed = HashSet::from([10]);
        tracker.observe(live, WindowSource::Accessibility, &observed, &observed);
        assert_eq!(
            tracker
                .observe(
                    live,
                    WindowSource::Accessibility,
                    &HashSet::new(),
                    &observed
                )
                .owners,
            live
        );
        tracker.observe(live, WindowSource::Accessibility, &observed, &observed);
        assert_eq!(
            tracker
                .observe(
                    live,
                    WindowSource::Accessibility,
                    &HashSet::new(),
                    &observed
                )
                .owners,
            live
        );
        assert!(
            tracker
                .observe(
                    live,
                    WindowSource::Accessibility,
                    &HashSet::new(),
                    &observed
                )
                .owners
                .is_empty()
        );
    }

    #[test]
    fn exited_processes_and_reused_pids_never_inherit_cached_window_evidence() {
        let mut tracker = Owners::default();
        let old = key(10, 1);
        tracker.observe(
            [old],
            WindowSource::Accessibility,
            &HashSet::from([10]),
            &HashSet::new(),
        );
        let reused = key(10, 2);
        assert!(
            tracker
                .observe(
                    [reused],
                    WindowSource::Unavailable,
                    &HashSet::new(),
                    &HashSet::new()
                )
                .owners
                .is_empty()
        );
        tracker.observe(
            [reused],
            WindowSource::Accessibility,
            &HashSet::from([10]),
            &HashSet::new(),
        );
        assert!(
            tracker
                .observe(
                    [],
                    WindowSource::Unavailable,
                    &HashSet::new(),
                    &HashSet::new()
                )
                .owners
                .is_empty()
        );
        assert!(tracker.owners.is_empty());
    }

    #[test]
    fn complete_platform_enumeration_can_confirm_window_closure() {
        for source in [WindowSource::X11, WindowSource::Win32] {
            let mut tracker = Owners::default();
            let live = [key(10, 1)];
            tracker.observe(live, source, &HashSet::from([10]), &HashSet::new());
            assert_eq!(
                tracker
                    .observe(live, source, &HashSet::new(), &HashSet::new())
                    .retained_owners,
                1
            );
            assert!(
                tracker
                    .observe(live, source, &HashSet::new(), &HashSet::new())
                    .owners
                    .is_empty()
            );
        }
    }

    #[test]
    fn old_window_snapshots_default_to_fresh_observations() {
        let applications: Applications =
            serde_json::from_str(r#"{"source":"x11","owners":[{"pid":10,"start_time":1}]}"#)
                .unwrap();
        assert_eq!(applications.retained_owners, 0);
        assert_eq!(applications.owners, [key(10, 1)]);
    }
}
