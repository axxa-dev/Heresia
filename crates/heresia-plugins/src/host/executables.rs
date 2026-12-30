use super::{
    hash_cache::{Digests, Identity},
    services::{Control, Outcome, REFUSED},
};
use heresia_api::api::ProcessRef;
use serde_json::{Value, json};
use std::{
    fs::{File, Metadata},
    path::{Path, PathBuf},
};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

const MAX_HASH_BYTES: u64 = 512 * 1024 * 1024;
pub(super) const MAX_UPLOAD_BYTES: u64 = 650 * 1024 * 1024;

pub(super) struct Executable {
    pub(super) process: ProcessRef,
    pub(super) path: PathBuf,
}

impl Executable {
    /// Open the running image, not an arbitrary guest path or whatever later appeared at its name.
    pub(super) fn open(&self, limit: u64, control: &Control) -> Outcome<(File, u64)> {
        self.open_with_metadata(limit, control)
            .map(|(file, metadata)| (file, metadata.len()))
    }

    /// Like [`Self::open`], also returning the opened file's metadata, which is its identity.
    pub(super) fn open_with_metadata(
        &self,
        limit: u64,
        control: &Control,
    ) -> Outcome<(File, Metadata)> {
        control.check()?;
        if !self.path.is_absolute() || self.process.pid == 0 {
            return Err(REFUSED);
        }
        let file = self.open_current()?;
        let metadata = file.metadata().map_err(|_| REFUSED)?;
        if !metadata.is_file() || metadata.len() > limit {
            return Err(REFUSED);
        }
        control.check()?;
        Ok((file, metadata))
    }

    fn verify_process(&self) -> Outcome<()> {
        let pid = Pid::from_u32(self.process.pid);
        let mut system = System::new().map_err(|_| REFUSED)?;
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            true,
            ProcessRefreshKind::nothing()
                .without_tasks()
                .with_exe(UpdateKind::Always),
        );
        let process = system.process(pid).ok_or(REFUSED)?;
        (process.start_time() == self.process.start && process.exe() == Some(self.path.as_path()))
            .then_some(())
            .ok_or(REFUSED)
    }

    #[cfg(target_os = "linux")]
    fn open_current(&self) -> Outcome<File> {
        use rustix::fs::{AtFlags, Mode, OFlags, open, openat, statat};
        use std::os::unix::fs::MetadataExt;

        // A directory descriptor stays attached to this proc entry if its PID is later reused.
        let proc = open(
            format!("/proc/{}", self.process.pid).as_str(),
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .map_err(|_| REFUSED)?;
        self.verify_process()?;
        let file = File::from(
            openat(
                &proc,
                "exe",
                OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(|_| REFUSED)?,
        );
        let opened = file.metadata().map_err(|_| REFUSED)?;
        let current = statat(&proc, "exe", AtFlags::empty()).map_err(|_| REFUSED)?;
        if opened.dev() != current.st_dev || opened.ino() != current.st_ino {
            return Err(REFUSED);
        }
        self.verify_process()?;
        Ok(file)
    }

    #[cfg(not(target_os = "linux"))]
    fn open_current(&self) -> Outcome<File> {
        self.verify_process()?;
        if !std::fs::metadata(&self.path).is_ok_and(|m| m.is_file()) {
            return Err(REFUSED);
        }
        let file = File::open(&self.path).map_err(|_| REFUSED)?;
        self.verify_process()?;
        Ok(file)
    }
}

/// The digest of a running image. Images already known (the same file backing another
/// process or asked for by another plugin) are answered without reading anything.
pub(super) fn hash(image: &Executable, digests: &Digests, control: &Control) -> Outcome<Value> {
    let (file, metadata) = image.open_with_metadata(MAX_HASH_BYTES, control)?;
    let digest = digests.digest(Identity::of(&metadata), file, metadata.len(), control)?;
    Ok(json!({"sha256": digest.sha256, "size": digest.size}))
}

pub(super) fn from_inventory(process: ProcessRef, executable: impl AsRef<Path>) -> Executable {
    Executable {
        process,
        path: executable.as_ref().to_owned(),
    }
}
