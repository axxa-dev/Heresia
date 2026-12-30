//! Size-limited file reads: oversized input is rejected, never silently truncated.
use std::{io::Read, path::Path};

pub(crate) fn read_bytes(path: impl AsRef<Path>, limit: usize) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let take = limit.saturating_add(1);
    // Procfs/sysfs report a size of zero. Small cgroup and telemetry reads
    // otherwise grow from an empty Vec through several kernel reads.
    let mut bytes = Vec::with_capacity(take.min(512));
    file.take(take as u64).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= limit).then_some(bytes)
}

pub(crate) fn read_text(path: impl AsRef<Path>, limit: usize) -> Option<String> {
    String::from_utf8(read_bytes(path, limit)?).ok()
}

/// Read a procfs single-record text file from offset zero. The buffer includes
/// one extra byte so oversized or incomplete records are rejected.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn read_proc_record<'a>(file: &std::fs::File, buffer: &'a mut [u8]) -> Option<&'a str> {
    use std::os::unix::fs::FileExt;
    let size = loop {
        match file.read_at(buffer, 0) {
            Ok(size) => break size,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    };
    if size == buffer.len() || (size != 0 && buffer[size - 1] != b'\n') {
        return None;
    }
    std::str::from_utf8(&buffer[..size]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn proc_record_reads_fresh_complete_text_from_the_same_handle() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let mut buffer = [0; 5];
        std::fs::write(file.path(), b"one\n").unwrap();
        assert_eq!(read_proc_record(file.as_file(), &mut buffer), Some("one\n"));
        std::fs::write(file.path(), b"two\n").unwrap();
        assert_eq!(read_proc_record(file.as_file(), &mut buffer), Some("two\n"));
        std::fs::write(file.path(), b"1234\n").unwrap();
        assert_eq!(read_proc_record(file.as_file(), &mut buffer), None);
        std::fs::write(file.path(), b"123").unwrap();
        assert_eq!(read_proc_record(file.as_file(), &mut buffer), None);
    }

    #[test]
    fn accepts_exact_limit_and_rejects_oversized_or_invalid_text() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("value");
        std::fs::write(&path, "abcd").unwrap();
        assert_eq!(read_text(&path, 4).as_deref(), Some("abcd"));
        assert_eq!(read_text(&path, 3), None);
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert_eq!(read_bytes(&path, 2), Some(vec![0xff, 0xfe]));
        assert_eq!(read_text(&path, 2), None);
        assert_eq!(read_text(directory.path().join("missing"), 4), None);

        let value = vec![b'x'; 1024];
        std::fs::write(&path, &value).unwrap();
        assert_eq!(read_bytes(&path, value.len() - 1), None);
        assert_eq!(read_bytes(&path, value.len()), Some(value));
    }
}
