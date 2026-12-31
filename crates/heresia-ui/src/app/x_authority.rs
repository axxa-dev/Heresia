//! The authority file of this person's own X server, for the notification panel of a window that
//! inherited none.
//!
//! WHY. A window started from a place that carries the display but not `XAUTHORITY` (a command
//! line outside the desktop's own environment, a service, another program) draws itself through
//! Wayland and never notices. Its panel is drawn through the session's Xwayland, which refuses a
//! client that brings no cookie: the panel would end at once, with nothing said anywhere.
//!
//! HOW. The server is asked, not the environment and not the home directory: the display's local
//! socket is connected to, the system names the process that listens on it, and that process (or
//! its Xwayland child, where the compositor listens for it) names the file it was started with
//! (`-auth`). Only this user's own server is looked at, and the file must be this user's own
//! private regular file. Nothing is read out of it and nothing in this process's environment
//! changes: the panel alone is told the path.
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use x11rb::{
    reexports::x11rb_protocol::parse_display::{self, ConnectAddress},
    rust_connection::DefaultStream,
};

/// The largest file taken to be an authority file.
const MAX_AUTHORITY: u64 = 64 * 1024;
/// The highest display number there is a TCP port for (6000 and up). The display library adds
/// the two without looking, so a number beyond it is refused here before it is handed over.
const MAX_DISPLAY: u16 = u16::MAX - 6000;

/// The authority file of this user's own local X server for `display` (the value of `DISPLAY`).
/// `None` for a display that is not local or not this user's, and for a server that names no file
/// that is this user's own private one.
pub(crate) fn authority_file(display: &OsStr) -> Option<PathBuf> {
    let display = parse_display::parse_display(Some(display.to_str()?)).ok()?;
    if display.display > MAX_DISPLAY {
        return None;
    }
    let uid = rustix::process::getuid().as_raw();
    display.connect_instruction().find_map(|address| {
        let path = own_server(&address, uid, display.display)?;
        private(&path, uid).then_some(path)
    })
}

/// The authority file this user's own local server for `display` at `address` was started with.
/// `None` for anything else: not a local socket, nobody there, another user's server.
fn own_server(address: &ConnectAddress<'_>, uid: u32, display: u16) -> Option<PathBuf> {
    if !matches!(address, ConnectAddress::Socket(_)) {
        return None;
    }
    // Connected to and left: nothing is asked of the server itself.
    let (stream, _) = DefaultStream::connect(address).ok()?;
    let peer = rustix::net::sockopt::socket_peercred(&stream).ok()?;
    // Another user's server is never asked for anything.
    if peer.uid.as_raw() != uid {
        return None;
    }
    let listener = u32::try_from(peer.pid.as_raw_nonzero().get()).ok()?;
    authority_path(Path::new("/proc"), listener, uid, display)
}

/// The `-auth` file of the Xwayland that serves `display`: the process `listener` itself, or one
/// of its children where the compositor listens on the socket for it. Every process looked at
/// must be `uid`'s own, and what is read of each is bounded.
fn authority_path(proc: &Path, listener: u32, uid: u32, display: u16) -> Option<PathBuf> {
    fn server(proc: &Path, pid: u32, uid: u32, display: u16) -> Option<PathBuf> {
        let process = proc.join(pid.to_string());
        if fs::metadata(&process).ok()?.uid() != uid {
            return None;
        }
        let mut name = String::new();
        fs::File::open(process.join("comm"))
            .ok()?
            .take(64)
            .read_to_string(&mut name)
            .ok()?;
        if name.trim() != "Xwayland" {
            return None;
        }
        let mut command = Vec::new();
        fs::File::open(process.join("cmdline"))
            .ok()?
            .take(16 * 1024)
            .read_to_end(&mut command)
            .ok()?;
        let arguments: Vec<_> = command.split(|byte| *byte == 0).collect();
        let expected = format!(":{display}");
        if !arguments.contains(&expected.as_bytes()) {
            return None;
        }
        let path = arguments.windows(2).find(|pair| pair[0] == b"-auth")?[1];
        use std::os::unix::ffi::OsStrExt;
        let path = PathBuf::from(OsStr::from_bytes(path));
        path.is_absolute().then_some(path)
    }
    if fs::metadata(proc.join(listener.to_string())).ok()?.uid() != uid {
        return None;
    }
    if let Some(path) = server(proc, listener, uid, display) {
        return Some(path);
    }
    let mut children = String::new();
    fs::File::open(proc.join(format!("{listener}/task/{listener}/children")))
        .ok()?
        .take(4096)
        .read_to_string(&mut children)
        .ok()?;
    children
        .split_whitespace()
        .take(64)
        .filter_map(|pid| pid.parse().ok())
        .find_map(|pid| server(proc, pid, uid, display))
}

/// Whether `path` is `uid`'s own private regular file of a believable size: itself, not a link
/// to one. Looked at through the opened file, so what is judged is what was opened.
fn private(path: &Path, uid: u32) -> bool {
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
        .and_then(|file| file.metadata())
        .is_ok_and(|metadata| {
            metadata.is_file()
                && metadata.uid() == uid
                && metadata.mode() & 0o077 == 0
                && metadata.len() <= MAX_AUTHORITY
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uid() -> u32 {
        rustix::process::getuid().as_raw()
    }

    fn server(proc: &Path, pid: u32, arguments: &[&str]) {
        let root = proc.join(pid.to_string());
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("comm"), "Xwayland\n").unwrap();
        fs::write(root.join("cmdline"), arguments.join("\0") + "\0").unwrap();
    }

    #[test]
    fn only_the_matching_display_server_supplies_its_authority_path() {
        let root = tempfile::tempdir().unwrap();
        let proc = root.path();
        // A compositor that listens for two servers of its own.
        fs::create_dir_all(proc.join("10/task/10")).unwrap();
        fs::write(proc.join("10/comm"), "compositor\n").unwrap();
        fs::write(proc.join("10/task/10/children"), "11 12 13").unwrap();
        server(proc, 11, &["Xwayland", ":7", "-auth", "/session/other"]);
        server(proc, 12, &["Xwayland", ":8", "-auth", "/session/current"]);
        assert_eq!(
            authority_path(proc, 10, uid(), 8).as_deref(),
            Some(Path::new("/session/current"))
        );
        assert_eq!(authority_path(proc, 10, uid(), 9), None, "no such display");
        assert_eq!(
            authority_path(proc, 10, uid().wrapping_add(1), 8),
            None,
            "another user's processes"
        );
        // The server listens for itself.
        assert_eq!(
            authority_path(proc, 12, uid(), 8).as_deref(),
            Some(Path::new("/session/current"))
        );
        // A path that is not whole, a server started with none, a process that is no server.
        server(proc, 12, &["Xwayland", ":8", "-auth", "relative/file"]);
        assert_eq!(authority_path(proc, 10, uid(), 8), None);
        server(proc, 12, &["Xwayland", ":8", "-rootless"]);
        assert_eq!(authority_path(proc, 10, uid(), 8), None);
        server(proc, 12, &["Xwayland", ":8", "-auth", "/session/current"]);
        fs::write(proc.join("12/comm"), "unrelated\n").unwrap();
        assert_eq!(authority_path(proc, 10, uid(), 8), None);
        assert_eq!(authority_path(proc, 99, uid(), 8), None, "nobody there");
    }

    #[test]
    fn an_authority_file_must_be_private_regular_owned_and_not_a_link() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("authority");
        fs::write(&path, b"synthetic").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(private(&path, uid()));
        assert!(!private(&path, uid().wrapping_add(1)), "another user's");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(!private(&path, uid()), "others may read it");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let link = root.path().join("link");
        symlink(&path, &link).unwrap();
        assert!(!private(&link, uid()), "a link to one");
        assert!(!private(root.path(), uid()), "a directory");
        assert!(!private(&root.path().join("absent"), uid()));
        fs::write(&path, vec![0; MAX_AUTHORITY as usize + 1]).unwrap();
        assert!(!private(&path, uid()), "too large to be one");
    }

    #[test]
    fn a_display_that_is_not_a_local_one_of_this_user_has_no_authority_file() {
        // No socket is connected to for any of these.
        for display in [
            "",
            "not a display",
            "elsewhere.example:0",
            "tcp/elsewhere.example:0",
        ] {
            assert_eq!(authority_file(OsStr::new(display)), None, "{display}");
        }
        // A local display nobody serves, and numbers no display can have.
        assert_eq!(authority_file(OsStr::new(":59000")), None);
        for display in [":59536", ":65535", ":65536"] {
            assert_eq!(authority_file(OsStr::new(display)), None, "{display}");
        }
    }
}
