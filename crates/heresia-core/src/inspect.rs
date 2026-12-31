use crate::{ExecutableReport, Finding, Import};
use languages::title;
use object::{Object, ObjectSection, SectionFlags};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, Metadata, OpenOptions},
    io::{self, Read},
    path::Path,
};

/// Maximum file size accepted by the static parser (64 MiB).
pub const MAX_EXECUTABLE_BYTES: u64 = 64 * 1024 * 1024;

/// Errors from local, read-only hashing or static inspection.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    /// Opening, reading or querying metadata failed, or input was not regular.
    #[error("cannot read executable: {0}")]
    Io(#[from] io::Error),
    /// The parser's bounded input budget was exceeded.
    #[error("file exceeds static inspection limit of {limit} bytes (size at least {size})")]
    TooLarge {
        /// Observed input size.
        size: u64,
        /// Maximum accepted parser input size.
        limit: u64,
    },
    /// Allocating the bounded parsing buffer failed.
    #[error("cannot allocate bounded executable parsing buffer")]
    Allocation,
    /// The static import count or string budget was exceeded.
    #[error("executable imports exceed the bounded report budget")]
    ImportLimit,
    /// Metadata or bytes read changed during the operation; discard its hash.
    #[error("file changed while hashing")]
    FileChanged,
}

fn require_regular(metadata: &Metadata) -> Result<(), CoreError> {
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "inspection requires a regular file",
        )
        .into());
    }
    Ok(())
}

fn open_regular(path: &Path) -> Result<(File, Metadata), CoreError> {
    // Windows has no O_NONBLOCK equivalent for arbitrary paths. Reject pipes,
    // devices and directories before opening, then validate the actual handle.
    #[cfg(not(unix))]
    require_regular(&std::fs::metadata(path)?)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // In particular, a FIFO without a writer must not block before fstat.
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    require_regular(&metadata)?;
    Ok((file, metadata))
}

fn verify_unchanged(before: &Metadata, after: &Metadata, bytes_read: u64) -> Result<(), CoreError> {
    let unchanged = before.is_file()
        && after.is_file()
        && before.len() == after.len()
        && bytes_read == before.len()
        && before.modified()? == after.modified()?;
    #[cfg(unix)]
    let unchanged = {
        use std::os::unix::fs::MetadataExt;
        unchanged
            && before.dev() == after.dev()
            && before.ino() == after.ino()
            && before.ctime() == after.ctime()
            && before.ctime_nsec() == after.ctime_nsec()
    };
    #[cfg(windows)]
    let unchanged = {
        use std::os::windows::fs::MetadataExt;
        unchanged
            && before.creation_time() == after.creation_time()
            && before.file_attributes() == after.file_attributes()
    };
    if unchanged {
        Ok(())
    } else {
        Err(CoreError::FileChanged)
    }
}

/// Return lowercase SHA-256 of any-size regular file using 64 KiB of input memory.
///
/// This explicit, synchronous operation never schedules periodic rehashing and
/// does not impose the static parser's size limit. Both metadata snapshots come
/// from the same open handle (whose file identity cannot switch after a rename).
/// Unix additionally compares device/inode and change time. Detected size,
/// modification-time or identity changes discard the digest.
///
/// This hashes the on-disk file, not a process's loaded image or live memory.
/// Metadata checks are not an atomic filesystem snapshot: changes hidden by
/// timestamp granularity or a writer restoring metadata can escape detection,
/// and replacement of the pathname does not change the already-open file.
///
/// # Errors
/// Returns [`CoreError::Io`] for nonregular/unreadable input or metadata errors,
/// and [`CoreError::FileChanged`] when a mutation is detected during hashing.
pub fn sha256_file(path: &Path) -> Result<String, CoreError> {
    let (mut file, before) = open_regular(path)?;
    let mut hash = Sha256::new();
    let mut chunk = [0_u8; 64 * 1024];
    let mut bytes_read = 0_u64;
    loop {
        let count = match file.read(&mut chunk) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if count == 0 {
            break;
        }
        bytes_read = bytes_read
            .checked_add(count as u64)
            .ok_or(CoreError::FileChanged)?;
        hash.update(&chunk[..count]);
    }
    verify_unchanged(&before, &file.metadata()?, bytes_read)?;
    Ok(hex::encode(hash.finalize()))
}

/// Hash and inspect a local regular file without loading or executing its code.
///
/// Hashing is streamed in fixed chunks. Parsing retains at most 64 MiB of input;
/// oversized files (including files growing while read) are explicitly rejected.
/// Unknown/malformed formats still receive a hash and any exact marker evidence.
/// Unreadable import tables produce a parser-evidence finding, preserving the
/// report. Import count/string budget violations instead return `ImportLimit`.
/// Imports are static declarations, **not** observed calls or a malware verdict.
/// The hash describes on-disk bytes, not live process memory. As with
/// [`sha256_file`], metadata checks detect mutations but are not an atomic snapshot.
///
/// # Errors
/// Returns I/O, mutation, allocation, parser-size or import-budget errors.
pub fn inspect_executable(path: &Path) -> Result<ExecutableReport, CoreError> {
    let (mut file, metadata) = open_regular(path)?;
    check_size(metadata.len())?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(metadata.len() as usize)
        .map_err(|_| CoreError::Allocation)?;
    let mut hash = Sha256::new();
    let mut chunk = [0_u8; 64 * 1024];
    loop {
        let count = match file.read(&mut chunk) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if count == 0 {
            break;
        }
        check_size(bytes.len() as u64 + count as u64)?;
        bytes
            .try_reserve_exact(count)
            .map_err(|_| CoreError::Allocation)?;
        hash.update(&chunk[..count]);
        bytes.extend_from_slice(&chunk[..count]);
    }
    verify_unchanged(&metadata, &file.metadata()?, bytes.len() as u64)?;
    let mut report = ExecutableReport {
        format: "Unknown".into(),
        architecture: "Unknown".into(),
        sha256: hex::encode(hash.finalize()),
        size_bytes: bytes.len() as u64,
        imports: Vec::new(),
        findings: Vec::new(),
    };
    // Assemble the standardized marker so source files are not themselves fixtures.
    let marker = [
        b"X5O!P%@AP[4".as_slice(),
        b"\\PZX54(P^)7CC)7}$",
        b"EICAR-STANDARD-ANTIVIRUS-TEST-FILE!$H+H*",
    ]
    .concat();
    if bytes.windows(marker.len()).any(|window| window == marker) {
        report.findings.push(Finding {
            rule: "eicar-test-marker".into(),
            description: title!("Contains the exact standardized EICAR antivirus test marker; this is test-string evidence, not a malware classification.").into(),
        });
    }
    let Ok(binary) = object::File::parse(bytes.as_slice()) else {
        return Ok(report);
    };
    report.format = format!("{:?}", binary.format());
    report.architecture = format!("{:?}", binary.architecture());
    let mut import_error = None;
    let imports = match binary.imports() {
        Ok(imports) => Some(imports),
        Err(error) => {
            import_error = Some(error);
            None
        }
    };
    let mut import_bytes = 0_usize;
    for import in imports.into_iter().flatten() {
        let import = match import {
            Ok(import) => import,
            Err(error) => {
                import_error = Some(error);
                break;
            }
        };
        let Some(name) = import.name().into_name() else {
            // The previous reader reported named imports only.
            continue;
        };
        if report.imports.len() >= 65_536 {
            return Err(CoreError::ImportLimit);
        }
        // UTF-8 replacement can expand each invalid byte to three bytes.
        let additional = import
            .library()
            .len()
            .saturating_add(name.len())
            .saturating_mul(3);
        import_bytes = import_bytes.saturating_add(additional);
        if import_bytes > 8 * 1024 * 1024 {
            return Err(CoreError::ImportLimit);
        }
        report.imports.push(Import {
            library: String::from_utf8_lossy(import.library()).into_owned(),
            name: String::from_utf8_lossy(name).into_owned(),
        });
    }
    if let Some(error) = import_error {
        report.imports.clear();
        report.findings.push(Finding {
            rule: "import-table-unreadable".into(),
            description: format!("Static import-table parsing failed: {error}. This is parser evidence, not a malware classification; hash and section evidence remain available."),
        });
    }
    report
        .imports
        .sort_unstable_by(|a, b| (&a.library, &a.name).cmp(&(&b.library, &b.name)));
    report
        .imports
        .dedup_by(|a, b| a.library == b.library && a.name == b.name);
    for section in binary.sections() {
        let writable_executable = match section.flags() {
            SectionFlags::Elf { sh_flags, .. } => {
                sh_flags.contains(object::elf::SHF_WRITE | object::elf::SHF_EXECINSTR)
            }
            SectionFlags::Coff { characteristics } => characteristics
                .contains(object::pe::IMAGE_SCN_MEM_WRITE | object::pe::IMAGE_SCN_MEM_EXECUTE),
            _ => false,
        };
        if writable_executable {
            report.findings.push(Finding {
                rule: "writable-executable-section".into(),
                description: format!("Section {:?} (index {}) declares both writable and executable flags; permissions are static file evidence, not observed runtime behavior.", section.name().unwrap_or("<invalid name>"), section.index().0),
            });
        }
    }
    Ok(report)
}

fn check_size(size: u64) -> Result<(), CoreError> {
    if size > MAX_EXECUTABLE_BYTES {
        Err(CoreError::TooLarge {
            size,
            limit: MAX_EXECUTABLE_BYTES,
        })
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::FileTimes,
        io::Write,
        time::{Duration, SystemTime},
    };

    #[test]
    fn unchanged_metadata_accepts_only_complete_read() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(b"abc").unwrap();
        let metadata = file.as_file().metadata().unwrap();
        assert!(verify_unchanged(&metadata, &metadata, 3).is_ok());
        assert!(matches!(
            verify_unchanged(&metadata, &metadata, 2),
            Err(CoreError::FileChanged)
        ));
    }

    #[test]
    fn changed_size_is_detected_on_same_open_handle() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let before = file.as_file().metadata().unwrap();
        file.as_file().set_len(1).unwrap();
        let after = file.as_file().metadata().unwrap();
        assert!(matches!(
            verify_unchanged(&before, &after, 0),
            Err(CoreError::FileChanged)
        ));
    }

    #[test]
    fn changed_mtime_is_detected_without_size_change() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let earlier = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let later = earlier + Duration::from_secs(60);
        file.as_file()
            .set_times(FileTimes::new().set_modified(earlier))
            .unwrap();
        let before = file.as_file().metadata().unwrap();
        file.as_file()
            .set_times(FileTimes::new().set_modified(later))
            .unwrap();
        let after = file.as_file().metadata().unwrap();
        assert_eq!(before.len(), after.len());
        assert!(matches!(
            verify_unchanged(&before, &after, 0),
            Err(CoreError::FileChanged)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn changed_identity_is_detected_even_with_matching_size_and_mtime() {
        let first = tempfile::NamedTempFile::new().unwrap();
        let second = tempfile::NamedTempFile::new().unwrap();
        let timestamp = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        for file in [&first, &second] {
            file.as_file()
                .set_times(FileTimes::new().set_modified(timestamp))
                .unwrap();
        }
        assert!(matches!(
            verify_unchanged(
                &first.as_file().metadata().unwrap(),
                &second.as_file().metadata().unwrap(),
                0
            ),
            Err(CoreError::FileChanged)
        ));
    }
}
