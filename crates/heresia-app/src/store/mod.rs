//! The extension store and the application's own updates.
//!
//! Bytes come from the repository's API through a separate helper process ([`crate::store_runtime`]); nothing they
//! say is used before it is checked against a compiled-in public key ([`trust`]). Approved extension
//! versions are listed and their packages handed to the same installer as a local package
//! ([`crate::store_branch`]); the application's releases are verified and put in place ([`crate::app_update`],
//! [`crate::update_install`]). [`worker`] runs all of it away from the window, on one thread.
pub(crate) mod cli;
use languages::title;
#[cfg(all(feature = "store-demo", target_os = "linux"))]
pub mod demo;
pub(crate) mod publish;
pub mod trust;
pub mod worker;

use std::{
    fs, io,
    path::{Path, PathBuf},
};
/// The single-reply transport ceiling; independently enforced by the helper.
pub const MAX_DOWNLOAD_BYTES: usize = 128 * 1024 * 1024;

pub(crate) fn digest_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// The store's private state: the verified listing, version floors, the rate-limit hold.
pub(crate) fn state_dir(profile: &Path) -> PathBuf {
    crate::config::profile_dir(profile).join("store")
}

// Updates replace shared executables, so their lock and rollback floor are not profile-local.
// They live in the data directory beside the default profile, as everything else of Heresia's.
pub(crate) fn update_state_dir() -> Option<PathBuf> {
    crate::profile::data_directory().map(|root| root.join("update"))
}

/// Create `path` readable by its owner only, if it is not there yet.
pub(crate) fn private_directory(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// Serialize admission and application of release floors across CLI and desktop processes.
pub(crate) fn try_lock(path: &Path) -> Result<fs::File, trust::Refusal> {
    const UNAVAILABLE: trust::Refusal =
        trust::Refusal(title!("The distribution lock is unavailable"));
    private_directory(path).map_err(|_| UNAVAILABLE)?;
    let lock_path = path.join(".distribution-lock");
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .mode(0o600);
    }
    let lock = options.open(lock_path).map_err(|_| UNAVAILABLE)?;
    if !lock.metadata().is_ok_and(|metadata| metadata.is_file()) {
        return Err(UNAVAILABLE);
    }
    crate::file_lock::acquire(&lock)
        .map_err(|_| trust::Refusal(title!("Another distribution operation is in progress")))?;
    Ok(lock)
}

/// Write `bytes` to `path` whole or not at all: a new private file beside it, then a rename.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    private_directory(parent)?;
    let mut file = tempfile::Builder::new()
        .prefix(".store-")
        .tempfile_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    crate::config::sync_directory(parent)
}
