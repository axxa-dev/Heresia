//! The connection between a window and an owner that runs with no window, whatever carries it: a socket named by the
//! profile on Linux (`plugin_ipc`), the loopback port that the profile's endpoint file names on Windows and macOS
//! (`owner_endpoint`). Both ends are the same stream to the rest of the desktop: framed messages, one window at a time.
use std::{io, path::Path};

#[cfg(target_os = "linux")]
pub(super) type Stream = std::os::unix::net::UnixStream;
#[cfg(not(target_os = "linux"))]
pub(super) type Stream = std::net::TcpStream;

/// Takes the connections of the windows that may attach.
pub(super) struct Acceptor(
    #[cfg(target_os = "linux")] std::os::unix::net::UnixListener,
    #[cfg(not(target_os = "linux"))] crate::owner_endpoint::Acceptor,
);

/// What lets windows find the owner, for as long as it is held.
pub(super) struct Listening {
    #[cfg(not(target_os = "linux"))]
    _endpoint: crate::owner_endpoint::Endpoint,
}

/// Listen for the windows of the profile at `profile`. `None` when another process already does.
pub(super) fn serve(profile: &Path) -> io::Result<Option<(Acceptor, Listening)>> {
    #[cfg(target_os = "linux")]
    return match crate::plugin_ipc::serve_desktop(profile) {
        Ok(Some(listener)) => Ok(Some((Acceptor(listener), Listening {}))),
        Ok(None) => Ok(None),
        Err(_) => Err(io::ErrorKind::AddrNotAvailable.into()),
    };
    #[cfg(not(target_os = "linux"))]
    {
        let endpoint = crate::owner_endpoint::Endpoint::bind(profile)?;
        let acceptor = Acceptor(endpoint.acceptor()?);
        Ok(Some((
            acceptor,
            Listening {
                _endpoint: endpoint,
            },
        )))
    }
}

impl Acceptor {
    /// The next window that may attach. An error is a connection that was not one, or that failed: the caller goes on.
    pub(super) fn accept(&self) -> io::Result<Stream> {
        #[cfg(target_os = "linux")]
        {
            let (stream, _) = self.0.accept()?;
            if crate::plugin_ipc::peer_is_this_person(&stream) {
                Ok(stream)
            } else {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        }
        #[cfg(not(target_os = "linux"))]
        self.0.accept()
    }
}

/// A connection to the owner of the profile at `profile` that runs with no window, or `None` when none is there or it is
/// not this person's.
pub(super) fn connect(profile: &Path) -> Option<Stream> {
    #[cfg(target_os = "linux")]
    return crate::plugin_ipc::connect_desktop(profile);
    #[cfg(not(target_os = "linux"))]
    crate::owner_endpoint::connect(profile)
}
