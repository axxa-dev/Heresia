//! The Linux user installation keeps its launcher and application data while replacing its programs.
use crate::app_update::{Installer, Target, Verified};
use languages::title;
use std::path::{Path, PathBuf};

/// Programs that make up the Linux desktop in the supported user installation.
pub const PROGRAMS: &[&str] = &[
    "heresia-store-fetch",
    "heresia-diag",
    "heresia-wasm-host",
    "heresia-wasm-canvas-host",
    "heresia-native-host",
    "heresia-ui",
    "heresia",
];

pub struct ProgramFolder {
    directory: Result<PathBuf, &'static str>,
}

const MANAGED: &str =
    title!("This installation is not a Heresia user installation; update it with its installer");

impl ProgramFolder {
    pub fn running() -> Self {
        Self {
            directory: running_directory(),
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn fixture(directory: PathBuf) -> Self {
        Self {
            directory: Ok(directory),
        }
    }

    /// Launch the updated desktop through the ordinary entry point, not through PATH.
    pub fn launcher(&self) -> Option<PathBuf> {
        Some(self.directory.as_ref().ok()?.join("heresia"))
    }
}

#[cfg(not(target_os = "linux"))]
fn running_directory() -> Result<PathBuf, &'static str> {
    Err(title!(
        "This platform does not support in-app installation; use its installer"
    ))
}

#[cfg(target_os = "linux")]
fn running_directory() -> Result<PathBuf, &'static str> {
    if std::path::Path::new("/.flatpak-info").exists() || std::env::var_os("FLATPAK_ID").is_some() {
        return Err(title!("This installation is updated by Flatpak"));
    }
    if std::env::var_os("APPIMAGE").is_some() {
        return Err(title!("Replace the AppImage to update this installation"));
    }
    let home = directories::BaseDirs::new().ok_or(MANAGED)?;
    let directory = home
        .home_dir()
        .canonicalize()
        .map_err(|_| MANAGED)?
        .join(".local/lib/heresia");
    let exe = std::env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(|_| MANAGED)?;
    if exe.parent() != Some(directory.as_path())
        || !exe
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| matches!(name, "heresia" | "heresia-ui"))
        || !std::fs::symlink_metadata(&directory).is_ok_and(|metadata| metadata.is_dir())
        || std::fs::symlink_metadata(&directory)
            .is_ok_and(|metadata| metadata.permissions().readonly())
    {
        return Err(MANAGED);
    }
    Ok(directory)
}

impl Installer for ProgramFolder {
    fn target(&self) -> Result<Target, &'static str> {
        self.directory.as_ref().map_err(|message| *message)?;
        Ok(Target {
            platform: std::env::consts::OS,
            architecture: std::env::consts::ARCH,
        })
    }

    fn install(&self, update: Verified) -> Result<(), &'static str> {
        #[cfg(target_os = "linux")]
        return linux::install(
            self.directory.as_deref().map_err(|message| *message)?,
            update,
        );
        #[cfg(not(target_os = "linux"))]
        {
            let _ = update;
            Err(MANAGED)
        }
    }

    fn installed_list(&self) -> Option<crate::app_update::SignedList> {
        use crate::{app_update, store_runtime::read_bounded};
        let directory = self.directory.as_ref().ok()?;
        Some(app_update::SignedList {
            sums: read_bounded(
                &directory.join(app_update::SUMS_FILE),
                app_update::MAX_SUMS_BYTES,
            )
            .ok()?,
            signature: read_bounded(&directory.join(app_update::SIGNATURE_FILE), 64).ok()?,
        })
    }

    fn program_digest(&self, program: &str) -> Option<String> {
        if !PROGRAMS.contains(&program) {
            return None;
        }
        heresia_core::sha256_file(&self.directory.as_ref().ok()?.join(program)).ok()
    }
}

/// Hash and stage exactly the programs expected by the Linux installer. Used by the publisher and
/// by the application; neither admits links, duplicate members, nested paths or partial archives.
pub fn stage_archive(
    bytes: &[u8],
    into: &Path,
) -> Result<std::collections::BTreeMap<String, String>, &'static str> {
    use sha2::{Digest, Sha256};
    use std::{
        collections::BTreeMap,
        fs::OpenOptions,
        io::{Read, Write},
    };
    const LIMIT: u64 = 512 * 1024 * 1024;
    const SHAPE: &str = title!("The update does not contain exactly the expected desktop programs");
    const IO: &str = title!("The update archive could not be staged");
    let decoded = flate2::read::GzDecoder::new(bytes).take(LIMIT);
    let mut archive = tar::Archive::new(decoded);
    let mut digests = BTreeMap::new();
    let mut buffer = [0; 64 * 1024];
    for entry in archive.entries().map_err(|_| IO)?.raw(true) {
        let mut entry = entry.map_err(|_| IO)?;
        let path = entry.path_bytes();
        let name = std::str::from_utf8(&path).map_err(|_| SHAPE)?;
        if entry.header().entry_type() != tar::EntryType::Regular
            || !PROGRAMS.contains(&name)
            || digests.contains_key(name)
            || entry.size() == 0
        {
            return Err(SHAPE);
        }
        let name = name.to_owned();
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o755);
        let mut output = options.open(into.join(&name)).map_err(|_| IO)?;
        let mut hash = Sha256::new();
        let size = entry.size();
        let mut copied = 0;
        loop {
            let count = entry.read(&mut buffer).map_err(|_| IO)?;
            if count == 0 {
                break;
            }
            output.write_all(&buffer[..count]).map_err(|_| IO)?;
            hash.update(&buffer[..count]);
            copied += count as u64;
        }
        if copied != size {
            return Err(IO);
        }
        output.sync_all().map_err(|_| IO)?;
        digests.insert(name, hex::encode(hash.finalize()));
    }
    if digests.len() != PROGRAMS.len() {
        return Err(SHAPE);
    }
    // Read to the end of gzip, including its integrity trailer, without passing the expansion cap.
    let mut decoded = archive.into_inner();
    std::io::copy(&mut decoded, &mut std::io::sink()).map_err(|_| IO)?;
    if decoded.limit() == 0 {
        return Err(IO);
    }
    Ok(digests)
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{PROGRAMS, Verified, stage_archive};
    use crate::app_update::{SIGNATURE_FILE, SUMS_FILE};
    use std::{fs, io, os::unix::fs::OpenOptionsExt, path::Path};

    const IO: &str = languages::title!("The update could not be written beside the application");
    const BUSY: &str = languages::title!("Another application installation is in progress");

    pub(super) fn install(directory: &Path, update: Verified) -> Result<(), &'static str> {
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .mode(0o600)
            .open(directory.join(".update-lock"))
            .map_err(|_| IO)?;
        if !lock.metadata().is_ok_and(|metadata| metadata.is_file()) {
            return Err(IO);
        }
        crate::file_lock::acquire(&lock).map_err(|_| BUSY)?;
        let work = tempfile::Builder::new()
            .prefix(".update-")
            .tempdir_in(directory)
            .map_err(|_| IO)?;
        let stage = work.path().join("programs");
        let previous = work.path().join("previous");
        for path in [&stage, &previous] {
            fs::create_dir(path).map_err(|_| IO)?;
        }
        if stage_archive(&update.bytes, &stage)? != update.programs {
            return Err(languages::title!(
                "The update programs do not match their signed digests"
            ));
        }
        crate::store::write_atomic(&stage.join(SUMS_FILE), &update.list.sums).map_err(|_| IO)?;
        crate::store::write_atomic(&stage.join(SIGNATURE_FILE), &update.list.signature)
            .map_err(|_| IO)?;
        // Finish all validation and backups before changing any program. Keep old inodes alive
        // for both running processes and rollback if a rename fails.
        let names = PROGRAMS.iter().copied().chain([SUMS_FILE, SIGNATURE_FILE]);
        for name in names.clone() {
            let current = directory.join(name);
            match fs::symlink_metadata(&current) {
                Ok(info) if info.is_file() => {
                    fs::hard_link(current, previous.join(name)).map_err(|_| IO)?
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                _ => return Err(IO),
            }
        }
        let mut applied = Vec::new();
        for name in names {
            if fs::rename(stage.join(name), directory.join(name)).is_err() {
                let mut restored = true;
                for name in applied.into_iter().rev() {
                    let backup = previous.join(name);
                    let result = if backup.is_file() {
                        fs::rename(backup, directory.join(name))
                    } else {
                        fs::remove_file(directory.join(name))
                    };
                    restored &= result.is_ok();
                }
                if !restored {
                    let _ = work.keep();
                    return Err(languages::title!(
                        "An update was interrupted; recovery files remain beside the application"
                    ));
                }
                return Err(IO);
            }
            applied.push(name);
        }
        fs::File::open(directory)
            .and_then(|folder| folder.sync_all())
            .map_err(|_| {
                languages::title!("The update files were replaced, but could not be synchronized")
            })?;
        Ok(())
    }
}
