//! Bounded single-owner control, separate from all guest transports.
use crate::plugin_cli::Command;
use serde_json::Value;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::linux::net::SocketAddrExt,
    os::unix::net::{SocketAddr, UnixListener, UnixStream},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

const FRAME: u64 = 512 * 1024;
const READ_TIMEOUT: Duration = Duration::from_millis(400);
type Reply = Result<Value, String>;
pub type Request = (Command, mpsc::SyncSender<Reply>);
/// A launch asking the running window to come forward; the window answers through the sender.
pub type Activation = mpsc::SyncSender<Reply>;

/// The frames that are not plugin commands. A launch sends `{"control":"activate"}`.
#[derive(Clone, Copy, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
enum Control {
    Activate,
}

#[derive(serde::Deserialize)]
struct ControlFrame {
    control: Control,
}

fn address(profile: &Path) -> io::Result<SocketAddr> {
    named_address("heresia-plugin", profile)
}

fn named_address(name: &str, profile: &Path) -> io::Result<SocketAddr> {
    use sha2::{Digest, Sha256};
    use std::os::unix::ffi::OsStrExt;
    let profile = std::path::absolute(profile)?;
    let anchor = profile.parent().and_then(|parent| {
        parent.ancestors().find_map(|ancestor| {
            let resolved = ancestor.canonicalize().ok()?;
            Some(resolved.join(profile.strip_prefix(ancestor).ok()?))
        })
    });
    let stable = anchor.unwrap_or(profile);
    let key = hex::encode(Sha256::digest(stable.as_os_str().as_bytes()));
    SocketAddr::from_abstract_name(format!("{name}-{}-{key}", user()).as_bytes())
}

/// Listen where the windows of this profile attach to the owner that runs with no window. `Ok(None)` when another
/// process already listens there.
pub(crate) fn serve_desktop(profile: &Path) -> Result<Option<UnixListener>, String> {
    let address = named_address("heresia-owner", profile).map_err(|_| "invalid profile address")?;
    match UnixListener::bind_addr(&address) {
        Ok(listener) => Ok(Some(listener)),
        Err(error) if error.kind() == io::ErrorKind::AddrInUse => Ok(None),
        Err(_) => Err("the owner could not listen for windows".into()),
    }
}

/// A connection to the owner that runs with no window, or `None` when nobody listens or it is not this person's.
pub(crate) fn connect_desktop(profile: &Path) -> Option<UnixStream> {
    let address = named_address("heresia-owner", profile).ok()?;
    let stream = UnixStream::connect_addr(&address).ok()?;
    same_user(&stream).then_some(stream)
}

/// Whether the peer of `stream` is this person's own process.
pub(crate) fn peer_is_this_person(stream: &UnixStream) -> bool {
    same_user(stream)
}

fn user() -> libc::uid_t {
    // SAFETY: getuid takes no arguments and has no memory preconditions.
    unsafe { libc::getuid() }
}

fn same_user(stream: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let mut credentials = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut length = std::mem::size_of_val(&credentials) as libc::socklen_t;
    // SAFETY: the stream is live and both output pointers refer to buffers of the declared size.
    let result = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut credentials).cast(),
            &raw mut length,
        )
    };
    result == 0
        && length as usize == std::mem::size_of_val(&credentials)
        && credentials.uid == user()
}

fn read<T: serde::de::DeserializeOwned>(stream: &UnixStream) -> io::Result<T> {
    let mut bytes = Vec::new();
    BufReader::new(stream.take(FRAME)).read_until(b'\n', &mut bytes)?;
    if bytes.last() != Some(&b'\n') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

fn write(stream: &mut UnixStream, value: &impl serde::Serialize) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() as u64 >= FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    stream.write_all(&bytes)?;
    stream.write_all(b"\n")
}

/// `None` means there is no owner. Never retry a request that may already have been applied.
pub(crate) fn request(profile: &Path, command: &Command) -> Result<Option<Value>, String> {
    let Some(mut stream) = connect(profile)? else {
        return Ok(None);
    };
    write(&mut stream, command)
        .map_err(|_| "could not send command; inspect owner state before retrying")?;
    let reply: Reply =
        read(&stream).map_err(|_| "owner reply did not arrive; inspect state before retrying")?;
    reply.map(Some)
}

/// Ask the running window to come forward and wake up. `Ok(None)` means no instance is running;
/// `Ok(Some(()))` means the running window accepted the request.
pub(crate) fn activate(profile: &Path) -> Result<Option<()>, String> {
    let Some(mut stream) = connect(profile)? else {
        return Ok(None);
    };
    write(
        &mut stream,
        &serde_json::json!({"control": Control::Activate}),
    )
    .map_err(|_| "could not ask the running window to show itself")?;
    let reply: Reply =
        read(&stream).map_err(|_| "the running window did not answer; close it and start again")?;
    reply.map(|_| Some(()))
}

/// A same-user connection with the client deadlines, or `None` when nobody listens.
fn connect(profile: &Path) -> Result<Option<UnixStream>, String> {
    let stream =
        match UnixStream::connect_addr(&address(profile).map_err(|_| "invalid profile address")?) {
            Ok(stream) => stream,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound
                ) =>
            {
                return Ok(None);
            }
            Err(_) => return Err("cannot connect to the profile owner".into()),
        };
    if !same_user(&stream) {
        return Err("profile owner credentials do not match".into());
    }
    stream
        .set_write_timeout(Some(READ_TIMEOUT))
        .map_err(|_| "cannot set owner request deadline")?;
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .map_err(|_| "cannot set owner reply deadline")?;
    Ok(Some(stream))
}

fn reserve(profile: &Path) -> Result<UnixListener, String> {
    UnixListener::bind_addr(&address(profile).map_err(|_| "invalid profile address")?).map_err(
        |_| "another process owns the plugin profile; retry with that owner running".into(),
    )
}

pub struct Owner {
    address: SocketAddr,
    stopped: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Owner {
    pub fn start(
        profile: &Path,
        wake: heresia_plugins::service::Wake,
    ) -> Result<(Self, mpsc::Receiver<Request>, mpsc::Receiver<Activation>), String> {
        let listener = reserve(profile)?;
        let address = listener
            .local_addr()
            .map_err(|_| "cannot locate plugin owner")?;
        let (send, receive) = mpsc::sync_channel(8);
        let (activate, activations) = mpsc::sync_channel(8);
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        let thread = std::thread::Builder::new()
            .name("heresia-plugin-control".into())
            .spawn(move || {
                for incoming in listener.incoming() {
                    if stop.load(Ordering::Acquire) {
                        break;
                    }
                    let Ok(mut stream) = incoming else {
                        break;
                    };
                    if !same_user(&stream)
                        || stream.set_read_timeout(Some(READ_TIMEOUT)).is_err()
                        || stream.set_write_timeout(Some(READ_TIMEOUT)).is_err()
                    {
                        continue;
                    }
                    let Ok(frame) = read::<Value>(&stream) else {
                        continue;
                    };
                    if frame.get("control").is_some() {
                        let Ok(ControlFrame { control }) = serde_json::from_value(frame) else {
                            continue;
                        };
                        let Control::Activate = control;
                        let (reply, response) = mpsc::sync_channel(1);
                        if activate.try_send(reply).is_err() {
                            let _ = write(&mut stream, &Reply::Err("the window is busy".into()));
                            continue;
                        }
                        wake();
                        if let Ok(result) = response.recv_timeout(Duration::from_secs(3)) {
                            let _ = write(&mut stream, &result);
                        }
                        continue;
                    }
                    let Ok(command) = serde_json::from_value::<Command>(frame) else {
                        continue;
                    };
                    let (reply, response) = mpsc::sync_channel(1);
                    if send.try_send((command, reply)).is_err() {
                        let _ = write(&mut stream, &Reply::Err("owner is busy".into()));
                        continue;
                    }
                    wake();
                    if let Ok(result) = response.recv_timeout(Duration::from_secs(3)) {
                        let _ = write(&mut stream, &result);
                    }
                }
            })
            .map_err(|_| "cannot start plugin owner transport")?;
        Ok((
            Self {
                address,
                stopped,
                thread: Some(thread),
            },
            receive,
            activations,
        ))
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        let _ = UnixStream::connect_addr(&self.address);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    fn profile() -> (tempfile::TempDir, std::path::PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        (folder, path)
    }

    fn wake() -> heresia_plugins::service::Wake {
        Arc::new(|| {})
    }

    #[test]
    fn with_no_owner_a_launch_is_not_an_activation() {
        let (_folder, path) = profile();
        assert_eq!(activate(&path).unwrap(), None);
    }

    #[test]
    fn a_second_launch_asks_the_running_window_to_show_itself() {
        let (_folder, path) = profile();
        let (_owner, _requests, activations) = Owner::start(&path, wake()).unwrap();
        let answered = std::thread::spawn(move || {
            let reply = activations
                .recv_timeout(Duration::from_secs(2))
                .expect("the running window receives the activation");
            reply
                .send(Ok(json!({"status": "raised"})))
                .expect("the window answers");
        });
        assert_eq!(activate(&path).unwrap(), Some(()));
        answered.join().unwrap();
    }

    #[test]
    fn plugin_commands_keep_their_wire_shape_beside_the_activation_frame() {
        let (_folder, path) = profile();
        let (_owner, requests, _activations) = Owner::start(&path, wake()).unwrap();
        let answered = std::thread::spawn(move || {
            let (command, reply) = requests
                .recv_timeout(Duration::from_secs(2))
                .expect("the owner receives the plugin command");
            assert!(matches!(command, Command::Status));
            reply.send(Ok(json!({"workers": []}))).unwrap();
        });
        let value = request(&path, &Command::Status)
            .unwrap()
            .expect("the running owner answered");
        assert_eq!(value, json!({"workers": []}));
        answered.join().unwrap();
    }
}
