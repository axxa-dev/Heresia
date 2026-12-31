//! Where the windows of a profile meet the owner that runs with no window, on the systems that cannot name a socket by
//! the profile the way Linux does (`plugin_ipc`): Windows and macOS.
//!
//! The owner listens on the loopback interface, on a port the system picks, and writes the port and a random secret to
//! a file in the person's own data folder, named by the profile. A window reads the file, connects and shows the secret
//! before it is sent anything: a program that connects without it is dropped with no answer, and is never taken for a
//! window. The secret is made when the owner starts and is written nowhere else.
//!
//! The file is in the data folder, not beside the settings, so that what protects it does not depend on where the person
//! put the profile: that folder is the person's own (`%LOCALAPPDATA%` on Windows), and the file is also made readable by
//! its owner alone where the system has such a thing. A profile in a folder that other people read, or that is copied to
//! other machines, never carries the secret.
//!
//! A file left by an owner that ended is not a reason for anything to wait: its port refuses the connection, or is
//! now another program's, which learns a secret no owner uses any more. The next owner replaces the file.
//!
//! On Windows the owner takes the port for itself (`SO_EXCLUSIVEADDRUSE`): without it another program could bind the
//! same port and receive what windows show the owner. The socket is not inherited by the programs the owner starts.
//!
//! Compiled on Linux for its tests only, where the windows use `plugin_ipc` and nothing here but the tests runs.
#![cfg_attr(target_os = "linux", allow(dead_code))]
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream},
    path::{Path, PathBuf},
    time::Duration,
};

const SECRET_BYTES: usize = 32;
/// The secret as written: lowercase hexadecimal.
const SECRET_TEXT: usize = SECRET_BYTES * 2;
/// The most the file can hold: a port, a space, the secret and a line end.
const FILE_BYTES: u64 = 5 + 1 + SECRET_TEXT as u64 + 1;
/// How long a connection has to show the secret; a window shows it with the first bytes it sends.
const SHOW: Duration = Duration::from_millis(500);
/// How long a window waits for the owner's port to answer; it is on this machine.
const CONNECT: Duration = Duration::from_millis(500);

/// Where the files that say where an owner listens are: the person's own data folder.
fn folder() -> io::Result<PathBuf> {
    crate::profile::data_directory()
        .map(|root| root.join("owner"))
        .ok_or_else(|| io::ErrorKind::NotFound.into())
}

/// The file in `folder` that holds where the owner of the profile at `profile` listens: named by the profile, so that
/// every spelling of its path (a link, a relative path) is the same one.
fn file_in(folder: &Path, profile: &Path) -> io::Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let profile = std::path::absolute(profile)?;
    // The folder of the profile exists while an owner holds it, so a window that finds an owner resolves it too.
    let stable = profile
        .parent()
        .and_then(|parent| parent.canonicalize().ok())
        .zip(profile.file_name())
        .map_or_else(|| profile.clone(), |(parent, name)| parent.join(name));
    let key = hex::encode(&Sha256::digest(stable.as_os_str().as_encoded_bytes())[..16]);
    Ok(folder.join(format!("{key}.endpoint")))
}

/// What the owner's file says: the port, and the secret that opens it.
fn parse(text: &str) -> Option<(u16, &str)> {
    let (port, secret) = text.strip_suffix('\n')?.split_once(' ')?;
    let port = port.parse::<u16>().ok().filter(|port| *port != 0)?;
    (secret.len() == SECRET_TEXT
        && secret
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
    .then_some((port, secret))
}

/// `bytes` in a file only this person can read, replacing what was there in one step.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    // Made readable by its owner alone on Unix; on Windows it takes the access of the folder, which is the person's own.
    let mut temporary = tempfile::NamedTempFile::new_in(folder)?;
    temporary.write_all(bytes)?;
    temporary
        .persist(path)
        .map(drop)
        .map_err(|error| error.error)
}

/// The loopback port of an owner, and the file that says where it is. The file goes when this does.
pub(crate) struct Endpoint {
    file: PathBuf,
    listener: TcpListener,
    secret: String,
}

impl Endpoint {
    /// Listen for the windows of the profile at `profile` and say where, replacing what an owner that ended left.
    pub(crate) fn bind(profile: &Path) -> io::Result<Self> {
        Self::bind_in(&folder()?, profile)
    }

    fn bind_in(folder: &Path, profile: &Path) -> io::Result<Self> {
        let file = file_in(folder, profile)?;
        std::fs::create_dir_all(folder)?;
        let listener = bind_loopback()?;
        let port = listener.local_addr()?.port();
        let mut secret = [0; SECRET_BYTES];
        SystemRandom::new()
            .fill(&mut secret)
            .map_err(|_| io::Error::other("no random bytes"))?;
        let secret = hex::encode(secret);
        write_private(&file, format!("{port} {secret}\n").as_bytes())?;
        Ok(Self {
            file,
            listener,
            secret,
        })
    }

    /// What takes the windows' connections; it works on a copy of the listener, so it outlives nothing it should not.
    pub(crate) fn acceptor(&self) -> io::Result<Acceptor> {
        Ok(Acceptor {
            listener: self.listener.try_clone()?,
            secret: self.secret.clone(),
        })
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        // Only this owner writes the file, and only while it holds the profile.
        let _ = std::fs::remove_file(&self.file);
    }
}

/// The connections of windows that showed the secret.
pub(crate) struct Acceptor {
    listener: TcpListener,
    secret: String,
}

impl Acceptor {
    /// The next connection, once it has shown the secret. One that does not show it in time, or shows another, is
    /// closed and reported as `PermissionDenied`: the caller goes on to the next.
    pub(crate) fn accept(&self) -> io::Result<TcpStream> {
        let (mut stream, _) = self.listener.accept()?;
        let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
        stream.set_read_timeout(Some(SHOW))?;
        let mut shown = [0; SECRET_TEXT];
        stream.read_exact(&mut shown).map_err(|_| denied())?;
        if !same(&shown, self.secret.as_bytes()) {
            return Err(denied());
        }
        stream.set_read_timeout(None)?;
        stream.set_nodelay(true)?;
        Ok(stream)
    }
}

/// Whether two secrets are the same, taking as long when they differ at the first byte as at the last.
fn same(shown: &[u8], secret: &[u8]) -> bool {
    shown.len() == secret.len()
        && std::hint::black_box(
            shown
                .iter()
                .zip(secret)
                .fold(0_u8, |difference, (shown, secret)| {
                    difference | (shown ^ secret)
                }),
        ) == 0
}

/// A connection to the owner of the profile at `profile`, with the secret shown, or `None` when no owner is there.
pub(crate) fn connect(profile: &Path) -> Option<TcpStream> {
    connect_in(&folder().ok()?, profile)
}

fn connect_in(folder: &Path, profile: &Path) -> Option<TcpStream> {
    let mut text = String::new();
    std::fs::File::open(file_in(folder, profile).ok()?)
        .ok()?
        .take(FILE_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    let (port, secret) = parse(&text)?;
    let mut stream =
        TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), CONNECT).ok()?;
    stream.set_nodelay(true).ok()?;
    stream.write_all(secret.as_bytes()).ok()?;
    Some(stream)
}

#[cfg(not(windows))]
fn bind_loopback() -> io::Result<TcpListener> {
    TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
}

/// A listener on a loopback port of the system's choosing that no other program can bind as well, and that the programs
/// this one starts do not inherit.
#[cfg(windows)]
fn bind_loopback() -> io::Result<TcpListener> {
    use std::os::windows::io::{AsRawSocket, FromRawSocket, RawSocket};
    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, IN_ADDR, IN_ADDR_0, INADDR_LOOPBACK, INVALID_SOCKET, IPPROTO_TCP,
        SO_EXCLUSIVEADDRUSE, SOCK_STREAM, SOCKADDR, SOCKADDR_IN, SOL_SOCKET,
        WSA_FLAG_NO_HANDLE_INHERIT, WSA_FLAG_OVERLAPPED, WSASocketW, bind, listen, setsockopt,
    };
    // The standard library starts Winsock with its first socket, and nothing below works before that.
    drop(std::net::UdpSocket::bind(SocketAddrV4::new(
        Ipv4Addr::LOCALHOST,
        0,
    ))?);
    // SAFETY: the arguments are plain values and a null protocol description; the result is checked below.
    let socket = unsafe {
        WSASocketW(
            i32::from(AF_INET),
            SOCK_STREAM,
            IPPROTO_TCP,
            std::ptr::null(),
            0,
            WSA_FLAG_OVERLAPPED | WSA_FLAG_NO_HANDLE_INHERIT,
        )
    };
    if socket == INVALID_SOCKET {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `socket` is a live socket nothing else owns; the listener closes it on every path out of here.
    let listener = unsafe { TcpListener::from_raw_socket(socket as RawSocket) };
    let raw = listener.as_raw_socket() as usize;
    let on = 1_u32;
    // SAFETY: the option value is a 4-byte integer that outlives the call, and its length says so.
    let exclusive = unsafe {
        setsockopt(
            raw,
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            (&raw const on).cast(),
            size_of::<u32>() as i32,
        )
    };
    if exclusive != 0 {
        return Err(io::Error::last_os_error());
    }
    let address = SOCKADDR_IN {
        sin_family: AF_INET,
        sin_port: 0,
        sin_addr: IN_ADDR {
            S_un: IN_ADDR_0 {
                S_addr: INADDR_LOOPBACK.to_be(),
            },
        },
        sin_zero: [0; 8],
    };
    // SAFETY: the address is a complete IPv4 socket address, of the length given, that outlives the call.
    let bound = unsafe {
        bind(
            raw,
            (&raw const address).cast::<SOCKADDR>(),
            size_of::<SOCKADDR_IN>() as i32,
        )
    };
    if bound != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the socket is bound and live.
    if unsafe { listen(raw, 16) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(listener)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    /// A folder for endpoint files, and the settings of a profile in another.
    fn profile() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let data = folder.path().join("data").join("owner");
        let path = folder.path().join("profile").join("settings.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        (folder, data, path)
    }

    /// The next connection of `acceptor` that was let in, with the errors of the ones that were not.
    fn serve(acceptor: Acceptor) -> mpsc::Receiver<io::Result<TcpStream>> {
        let (send, receive) = mpsc::channel();
        thread::spawn(move || while send.send(acceptor.accept()).is_ok() {});
        receive
    }

    #[test]
    fn a_window_reaches_the_owner_through_the_file_and_the_two_talk() {
        let (_folder, data, path) = profile();
        assert!(
            connect_in(&data, &path).is_none(),
            "no owner is not an error"
        );
        let endpoint = Endpoint::bind_in(&data, &path).unwrap();
        let accepted = serve(endpoint.acceptor().unwrap());
        let mut window = connect_in(&data, &path).expect("the owner is listening");
        let mut owner = accepted
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        window.write_all(b"from the window").unwrap();
        let mut bytes = [0; 15];
        owner.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"from the window");
        owner.write_all(b"and back").unwrap();
        let mut bytes = [0; 8];
        window.read_exact(&mut bytes).unwrap();
        assert_eq!(&bytes, b"and back");
        // A second window is let in after the first.
        drop(window);
        let second = connect_in(&data, &path).expect("the owner goes on listening");
        accepted
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        drop(second);
    }

    #[test]
    fn a_connection_that_does_not_show_the_secret_is_never_a_window() {
        let (_folder, data, path) = profile();
        let endpoint = Endpoint::bind_in(&data, &path).unwrap();
        let port = endpoint.listener.local_addr().unwrap().port();
        let accepted = serve(endpoint.acceptor().unwrap());
        // Another secret, of the right length: closed.
        let mut other = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        other.write_all(&[b'0'; SECRET_TEXT]).unwrap();
        assert_eq!(
            accepted
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        let mut byte = [0; 1];
        assert!(matches!(other.read(&mut byte), Ok(0) | Err(_)));
        // One that sends nothing is given up on, and does not keep the next window waiting for good.
        let silent = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let started = Instant::now();
        assert_eq!(
            accepted
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        assert!(started.elapsed() < Duration::from_secs(3));
        drop(silent);
        // A window that shows the secret is let in after them.
        let window = connect_in(&data, &path).unwrap();
        accepted
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        drop(window);
    }

    #[test]
    fn the_file_is_private_and_goes_with_the_owner() {
        let (_folder, data, path) = profile();
        let endpoint = Endpoint::bind_in(&data, &path).unwrap();
        let named = file_in(&data, &path).unwrap();
        let text = std::fs::read_to_string(&named).unwrap();
        let (port, secret) = parse(&text).expect("the file says where the owner is");
        assert_eq!(port, endpoint.listener.local_addr().unwrap().port());
        assert_eq!(secret, endpoint.secret);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&named).unwrap().permissions().mode();
            assert_eq!(
                mode & 0o077,
                0,
                "the secret is readable by others: {mode:o}"
            );
        }
        drop(endpoint);
        assert!(!named.exists());
        assert!(connect_in(&data, &path).is_none());
    }

    #[test]
    fn a_file_an_owner_that_ended_left_says_nobody_is_there_and_the_next_owner_replaces_it() {
        let (_folder, data, path) = profile();
        let old = Endpoint::bind_in(&data, &path).unwrap();
        let named = file_in(&data, &path).unwrap();
        let stale = std::fs::read_to_string(&named).unwrap();
        // An owner that is killed leaves its file behind; its port refuses.
        drop(old);
        std::fs::write(&named, &stale).unwrap();
        assert!(connect_in(&data, &path).is_none());
        let renewed = Endpoint::bind_in(&data, &path).unwrap();
        assert_ne!(std::fs::read_to_string(&named).unwrap(), stale);
        assert!(connect_in(&data, &path).is_some());
        drop(renewed);
    }

    #[test]
    fn a_file_that_is_not_an_endpoint_is_nobody_there() {
        let (_folder, data, path) = profile();
        std::fs::create_dir_all(&data).unwrap();
        let named = file_in(&data, &path).unwrap();
        let secret = "0123456789abcdef".repeat(4);
        for text in [
            String::new(),
            "\n".into(),
            format!("0 {secret}\n"),
            format!("70000 {secret}\n"),
            format!("8080 {}\n", &secret[..63]),
            format!("8080 {}A\n", &secret[..63]),
            format!("8080 {secret}"),
            format!("8080 {secret} extra\n"),
            "not an endpoint".into(),
        ] {
            std::fs::write(&named, &text).unwrap();
            assert!(connect_in(&data, &path).is_none(), "{text:?}");
        }
        assert_eq!(
            parse(&format!("8080 {secret}\n")),
            Some((8080, secret.as_str()))
        );
    }

    #[test]
    fn a_profile_has_one_file_whatever_the_spelling_of_its_path_and_another_has_another() {
        let (_folder, data, path) = profile();
        let folder = path.parent().unwrap();
        let direct = file_in(&data, &path).unwrap();
        assert_eq!(direct.parent(), Some(data.as_path()));
        assert_eq!(
            file_in(&data, &folder.join(".").join("settings.toml")).unwrap(),
            direct
        );
        assert_eq!(
            file_in(
                &data,
                &folder.join("..").join("profile").join("settings.toml")
            )
            .unwrap(),
            direct
        );
        #[cfg(unix)]
        {
            let link = folder.parent().unwrap().join("link");
            std::os::unix::fs::symlink(folder, &link).unwrap();
            assert_eq!(file_in(&data, &link.join("settings.toml")).unwrap(), direct);
        }
        assert_ne!(file_in(&data, &folder.join("other.toml")).unwrap(), direct);
        // The file is never beside the settings.
        assert!(!direct.starts_with(folder));
    }
}
