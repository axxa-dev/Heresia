//! Supplemental window evidence from real AT-SPI applications on Wayland.
//! Only roles, visibility state and D-Bus peer PIDs are read, never titles or accessible content.

use async_io::Timer;
use futures_util::{
    StreamExt,
    future::{Either, select},
    stream,
};
use std::{
    collections::HashSet,
    future::Future,
    pin::pin,
    time::{Duration, Instant},
};
use zbus::{Address, Connection, OwnedObjectPath, address::Transport, connection::Builder};

const AT_SPI: &str = "org.a11y.atspi.Accessible";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const SHELL: &str = "org.gnome.Shell";
const DBUS: &str = "org.freedesktop.DBus";
const LIST_LIMIT: usize = 256;
const WINDOW_LIMIT: usize = 64;
const METHOD_TIMEOUT: Duration = Duration::from_millis(25);
const SCAN_TIMEOUT: Duration = Duration::from_millis(120);
const RETRY: Duration = Duration::from_secs(5);

// Numeric values are the protocol ABI in AT-SPI's atspi-constants.h.
const WINDOW_ROLES: [u32; 5] = [2, 16, 19, 23, 69]; // Alert, Dialog, FileChooser, Frame, Window
const DEFUNCT: u32 = 1 << 6;
const ICONIFIED: u32 = 1 << 15;
const SHOWING: u32 = 1 << 25;

#[derive(Default)]
pub(super) struct Sample {
    pub observed: HashSet<u32>,
    /// Processes whose accessible windows were all read in this scan and none was showing.
    /// Their absence is confirmed even when another application made the scan incomplete.
    pub checked: HashSet<u32>,
    pub complete: bool,
    pub shell_pid: Option<u32>,
}

#[derive(Default)]
pub(super) struct Scanner {
    connection: Option<Connection>,
    shell_pid: Option<u32>,
    retry_at: Option<Instant>,
}

type Object = (String, OwnedObjectPath);

impl Scanner {
    pub(super) fn sample(&mut self) -> Sample {
        let mut sample = Sample::default();
        if self.retry_at.is_some_and(|retry| Instant::now() < retry) {
            return sample;
        }
        let outcome = zbus::block_on(within(
            self.scan(&mut sample.observed, &mut sample.checked),
            SCAN_TIMEOUT,
        ));
        sample.complete = matches!(outcome, Some(Ok(true)));
        sample.shell_pid = self.shell_pid;
        if matches!(outcome, Some(Err(_))) || self.connection.is_none() {
            self.connection = None;
            self.shell_pid = None;
            self.retry_at = Some(Instant::now() + RETRY);
        }
        sample
    }

    async fn scan(
        &mut self,
        observed: &mut HashSet<u32>,
        checked: &mut HashSet<u32>,
    ) -> zbus::Result<bool> {
        if self.connection.is_none() {
            let (connection, shell_pid) = connect().await?;
            self.connection = Some(connection);
            self.shell_pid = shell_pid;
        }
        let bus = self.connection.as_ref().unwrap();
        let applications = children(bus, "org.a11y.atspi.Registry", ROOT).await?;
        let mut complete = applications.len() <= LIST_LIMIT;
        let mut applications = stream::iter(applications.into_iter().take(LIST_LIMIT))
            .map(|application| owner_with_window(bus, application))
            .buffer_unordered(8);
        while let Some(result) = applications.next().await {
            match result {
                Ok(Some((pid, true))) => {
                    if Some(pid) != self.shell_pid {
                        observed.insert(pid);
                    }
                }
                Ok(Some((pid, false))) => {
                    checked.insert(pid);
                }
                Ok(None) => {}
                Err(_) => complete = false,
            }
        }
        Ok(complete)
    }
}

async fn within<T>(work: impl Future<Output = T>, budget: Duration) -> Option<T> {
    match select(pin!(work), pin!(Timer::after(budget))).await {
        Either::Left((value, _)) => Some(value),
        Either::Right(_) => None,
    }
}

async fn connect() -> zbus::Result<(Connection, Option<u32>)> {
    let session = match Address::session() {
        Ok(address) => open_local(address).await,
        Err(error) => Err(error),
    };
    // The Shell exports its own accessibility windows for desktop chrome. Its
    // authenticated session-bus process is not an application window owner.
    let shell_pid = match &session {
        Ok(bus) => peer_pid(bus, SHELL).await.ok(),
        Err(_) => None,
    };
    let address = match std::env::var("AT_SPI_BUS_ADDRESS") {
        Ok(address) => address.parse()?,
        Err(_) => {
            let address: String = session?
                .call_method(
                    Some("org.a11y.Bus"),
                    "/org/a11y/bus",
                    Some("org.a11y.Bus"),
                    "GetAddress",
                    &(),
                )
                .await?
                .body()
                .deserialize()?;
            address.parse()?
        }
    };
    Ok((open_local(address).await?, shell_pid))
}

async fn peer_pid(bus: &Connection, name: &str) -> zbus::Result<u32> {
    bus.call_method(
        Some(DBUS),
        "/org/freedesktop/DBus",
        Some(DBUS),
        "GetConnectionUnixProcessID",
        &(name,),
    )
    .await?
    .body()
    .deserialize()
}

async fn open_local(address: Address) -> zbus::Result<Connection> {
    if !matches!(address.transport(), Transport::Unix(_)) {
        return Err(zbus::Error::Unsupported);
    }
    Builder::address(address)
        .method_timeout(METHOD_TIMEOUT)
        .build()
        .await
}

async fn children(bus: &Connection, name: &str, path: &str) -> zbus::Result<Vec<Object>> {
    bus.call_method(Some(name), path, Some(AT_SPI), "GetChildren", &())
        .await?
        .body()
        .deserialize()
}

/// The application's kernel-authenticated peer PID and whether it shows a window, or `None`
/// for a peer without a PID.
async fn owner_with_window(
    bus: &Connection,
    (name, path): Object,
) -> zbus::Result<Option<(u32, bool)>> {
    // The registry reports unique connection names. Resolve the kernel-authenticated peer PID,
    // never a name, title, claimed PID, or an application reached through another peer.
    let name = zbus::names::UniqueName::try_from(name.as_str())?;
    let windows = children(bus, name.as_str(), path.as_str()).await?;
    let limited = windows.len() > WINDOW_LIMIT;
    for (owner, object) in windows.into_iter().take(WINDOW_LIMIT) {
        if owner != name.as_str() {
            continue;
        }
        let role: u32 = bus
            .call_method(Some(&name), object.as_str(), Some(AT_SPI), "GetRole", &())
            .await?
            .body()
            .deserialize()?;
        if !WINDOW_ROLES.contains(&role) {
            continue;
        }
        let state: Vec<u32> = bus
            .call_method(Some(&name), object.as_str(), Some(AT_SPI), "GetState", &())
            .await?
            .body()
            .deserialize()?;
        if state
            .first()
            .is_some_and(|set| set & DEFUNCT == 0 && set & (SHOWING | ICONIFIED) != 0)
        {
            let pid = peer_pid(bus, name.as_str()).await?;
            return Ok((pid != 0).then_some((pid, true)));
        }
    }
    if limited {
        return Err(zbus::Error::Unsupported);
    }
    let pid = peer_pid(bus, name.as_str()).await?;
    Ok((pid != 0).then_some((pid, false)))
}
