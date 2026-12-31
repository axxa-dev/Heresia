//! The advisory lock of an open file, on every system this runs on. The standard library has none on Android, where its
//! functions only say that they are not supported; the kernel has the same one there as on Linux.
use std::fs::{File, TryLockError};

/// Lock `file` for this holder alone, without waiting.
pub fn try_lock(file: &File) -> Result<(), TryLockError> {
    #[cfg(target_os = "android")]
    return flock(file, libc::LOCK_EX);
    #[cfg(not(target_os = "android"))]
    file.try_lock()
}

/// Lock `file` together with others that lock it so, without waiting.
pub fn try_lock_shared(file: &File) -> Result<(), TryLockError> {
    #[cfg(target_os = "android")]
    return flock(file, libc::LOCK_SH);
    #[cfg(not(target_os = "android"))]
    file.try_lock_shared()
}

#[cfg(target_os = "android")]
fn flock(file: &File, how: libc::c_int) -> Result<(), TryLockError> {
    use std::{io, os::fd::AsRawFd};
    // SAFETY: the descriptor is open for as long as `file` is borrowed, and nothing else is given.
    if unsafe { libc::flock(file.as_raw_fd(), how | libc::LOCK_NB) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    Err(if error.kind() == io::ErrorKind::WouldBlock {
        TryLockError::WouldBlock
    } else {
        TryLockError::Error(error)
    })
}
