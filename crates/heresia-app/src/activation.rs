//! Asking the running window to come forward.
//!
//! A second launch of Heresia must not fail on the profile lease: it asks the instance that holds
//! the profile to show itself and exits. On Linux the request uses the same-user socket of the
//! plugin CLI; on Windows it signals a profile-specific event in the interactive session.
//! Windows gives the event the creator's default ACL. It carries no data or privileged command.
//!
use std::path::Path;

#[cfg(target_os = "linux")]
pub fn raise_running(profile: &Path) -> Result<bool, String> {
    crate::plugin_ipc::activate(profile).map(|raised| raised.is_some())
}

#[cfg(windows)]
pub fn raise_running(profile: &Path) -> Result<bool, String> {
    windows::raise(profile)
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn raise_running(_: &Path) -> Result<bool, String> {
    Ok(false)
}

#[cfg(windows)]
pub use windows::Listener;

#[cfg(windows)]
mod windows {
    use sha2::{Digest, Sha256};
    use std::{
        os::windows::{
            ffi::OsStrExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        thread::{self, JoinHandle},
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0},
        System::Threading::{
            CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject,
        },
    };

    fn event_name(profile: &Path) -> Option<Vec<u16>> {
        let profile = std::path::absolute(profile).ok()?;
        // Resolve a directory junction or different spelling of the parent to the same profile.
        // The lease has already created this directory when the owner starts listening.
        let path = profile
            .parent()?
            .canonicalize()
            .ok()?
            .join(profile.file_name()?);
        let mut hash = Sha256::new();
        for unit in path.as_os_str().encode_wide() {
            hash.update(unit.to_le_bytes());
        }
        Some(
            format!(r"Local\Heresia.Activation.{}", hex::encode(hash.finalize()))
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect(),
        )
    }

    /// The profile owner's auto-reset event. The listener sleeps until a launch or shutdown.
    pub struct Listener {
        event: Arc<OwnedHandle>,
        raised: Arc<AtomicBool>,
        stopped: Arc<AtomicBool>,
        thread: Option<JoinHandle<()>>,
    }

    impl Listener {
        pub fn start(profile: &Path, wake: Arc<dyn Fn() + Send + Sync>) -> Option<Self> {
            let name = event_name(profile)?;
            // SAFETY: name is NUL-terminated. Null attributes use the creator's default DACL
            // and make the handle non-inheritable. Zero flags create a quiet auto-reset event.
            let raw = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
            if raw.is_null() {
                return None;
            }
            // SAFETY: read the error for the immediately preceding CreateEventW call.
            let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            // SAFETY: CreateEventW returned a live handle; ownership transfers to OwnedHandle.
            let event = Arc::new(unsafe { OwnedHandle::from_raw_handle(raw) });
            if already_exists {
                return None;
            }
            let stopped = Arc::new(AtomicBool::new(false));
            let raised = Arc::new(AtomicBool::new(false));
            let thread = {
                let (event, stopped, raised) = (event.clone(), stopped.clone(), raised.clone());
                thread::Builder::new()
                    .name("heresia-activation".into())
                    .spawn(move || {
                        loop {
                            // SAFETY: the owned event stays open for this blocking wait.
                            if unsafe { WaitForSingleObject(event.as_raw_handle(), INFINITE) }
                                != WAIT_OBJECT_0
                                || stopped.load(Ordering::Acquire)
                            {
                                break;
                            }
                            raised.store(true, Ordering::Release);
                            wake();
                        }
                    })
                    .ok()?
            };
            Some(Self {
                event,
                raised,
                stopped,
                thread: Some(thread),
            })
        }

        /// Clear any pending raise after the owner dispatches it.
        pub fn take(&self) -> bool {
            self.raised.swap(false, Ordering::AcqRel)
        }
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            self.stopped.store(true, Ordering::Release);
            // SAFETY: the owned event stays open and the worker sees the shutdown flag.
            unsafe { SetEvent(self.event.as_raw_handle()) };
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    pub fn raise(profile: &Path) -> Result<bool, String> {
        let Some(name) = event_name(profile) else {
            return Ok(false);
        };
        // SAFETY: name is NUL-terminated; a second launch only asks for the right to signal.
        let raw = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
        if raw.is_null() {
            return Ok(false);
        }
        // SAFETY: the handle was opened above and is now owned by this scope.
        let event = unsafe { OwnedHandle::from_raw_handle(raw) };
        // SAFETY: the event carries EVENT_MODIFY_STATE and stays live for the call.
        let signaled = unsafe { SetEvent(event.as_raw_handle()) } != 0;
        Ok(signaled)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_second_launch_only_signals_the_matching_live_profile() {
            let scope = tempfile::tempdir().unwrap();
            let profile = scope.path().join("settings.toml");
            let other = scope.path().join("other.toml");
            assert!(!raise(&profile).unwrap());
            let (send, receive) = std::sync::mpsc::channel();
            let listener = Listener::start(&profile, Arc::new(move || send.send(()).unwrap()))
                .expect("create an event for this profile");
            assert!(!raise(&other).unwrap());
            assert!(!listener.take());
            assert!(raise(&profile).unwrap());
            receive
                .recv_timeout(std::time::Duration::from_secs(2))
                .unwrap();
            assert!(listener.take());
            assert!(!listener.take());
            drop(listener);
            assert!(!raise(&profile).unwrap());
        }
    }
}
