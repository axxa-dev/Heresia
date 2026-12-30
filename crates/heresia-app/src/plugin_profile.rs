//! A nonblocking, process-owned lease for the settings profile's plugin state.
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    path::Path,
};

/// Keep this open for the entire desktop session or an entire offline mutation.
/// The OS releases it on exit, including after a crash. Never unlink the lock file.
#[must_use]
pub struct Lease {
    _file: File,
}

impl Lease {
    pub fn acquire(profile: &Path) -> Result<Self, String> {
        let profile = std::path::absolute(profile).map_err(|_| "invalid plugin profile path")?;
        let parent = profile.parent().ok_or("invalid plugin profile path")?;
        let mut name = profile
            .file_name()
            .ok_or("invalid plugin profile path")?
            .to_os_string();
        name.push(".plugin-owner-lock");
        fs::create_dir_all(parent).map_err(|_| "could not create the plugin profile directory")?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(parent.join(name))
            .map_err(|_| "could not open the plugin profile lease")?;
        crate::file_lock::acquire(&file).map_err(|error| match error {
            TryLockError::WouldBlock => {
                "another process owns the plugin profile; use its live owner or close the desktop"
            }
            TryLockError::Error(_) => "could not lock the plugin profile",
        })?;
        Ok(Self { _file: file })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::PathBuf,
        process::Command,
        time::{Duration, Instant},
    };

    #[test]
    fn a_dead_owner_does_not_leave_a_stale_lease() {
        const PROFILE: &str = "HERESIA_PROFILE_LEASE_TEST";
        if let Some(profile) = std::env::var_os(PROFILE).map(PathBuf::from) {
            let _lease = Lease::acquire(&profile).unwrap();
            fs::write(profile.with_extension("ready"), []).unwrap();
            std::thread::sleep(Duration::from_secs(15));
            return;
        }

        let folder = tempfile::tempdir().unwrap();
        let profile = folder.path().join("settings.toml");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "plugin_profile::tests::a_dead_owner_does_not_leave_a_stale_lease",
            ])
            .env(PROFILE, &profile)
            .spawn()
            .unwrap();
        let ready = profile.with_extension("ready");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let owned = ready.exists() && Lease::acquire(&profile).is_err();
        let killed = child.kill();
        let _ = child.wait();
        assert!(owned, "the child must hold the exact profile lease");
        killed.unwrap();
        assert!(Lease::acquire(&profile).is_ok());
    }
}
