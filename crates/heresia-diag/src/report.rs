//! The files of one crash: the minidump, a few lines of text beside it, and how many are kept.
//!
//! A minidump holds where every thread was; [`crate::clean`] takes out what the program worked with before the file is
//! written. The folder is the user's alone (0700), each file too (0600), and nothing is ever sent anywhere. The person reads,
//! shares or deletes them from the Diagnostics page.
use crate::clean::REDACTED;
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// The most crash dumps kept, of every program together; the oldest go first.
pub const KEEP: usize = 10;
/// The largest minidump written. A window with many threads stays far below it; past it the writer drops stack memory.
pub const SIZE_LIMIT: u64 = 64 * 1024 * 1024;
/// Every crash dump is named `crash-<program>-<milliseconds since 1970>.dmp`, its text the same with `.txt`.
pub const PREFIX: &str = "crash-";
pub const DUMP_EXTENSION: &str = "dmp";

/// Makes `folder` (and its parents) and leaves it readable by the user only.
pub fn private_folder(folder: &Path) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700))
}

/// A NEW file only the user can read; an existing path is never followed or overwritten.
pub fn private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// The path of the next dump of `program` in `folder`.
pub fn dump_path(folder: &Path, program: &str) -> PathBuf {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    folder.join(format!("{PREFIX}{program}-{millis}.{DUMP_EXTENSION}"))
}

/// The most notes the application may leave for the next report, and the longest one; the oldest go first.
pub const MOST_NOTES: usize = 64;
pub const LONGEST_NOTE: usize = 256;

/// One note as the application sent it, kept only as plain, bounded text.
pub fn note(line: &str) -> Option<String> {
    let text: String = line
        .strip_prefix("note ")?
        .chars()
        .filter(|c| !c.is_control())
        .take(LONGEST_NOTE)
        .collect();
    (!text.is_empty()).then_some(text)
}

/// What the text beside a dump says about the crash.
pub struct Crash<'a> {
    pub program: &'a str,
    pub signal: &'a str,
    pub code: i32,
    pub thread: &'a str,
    /// What the application said it was doing, newest last (its own closed vocabulary; see `heresia_app::diagnostics::trail`).
    pub notes: &'a [String],
    pub written: Result<(), String>,
}

/// The few lines beside a dump: what crashed, the application's notes and how to read the dump.
pub fn summary(crash: &Crash<'_>) -> String {
    let outcome = match &crash.written {
        Ok(()) => "The minidump beside this file was written.".to_owned(),
        Err(error) => format!("The minidump could not be written completely: {error}"),
    };
    let mut notes = String::new();
    for note in crash.notes {
        notes.push_str("  ");
        notes.push_str(note);
        notes.push('\n');
    }
    format!(
        "Heresia crash report\nprogram: {}\nversion: {}\nsignal: {} (code {})\nthread: {}\nnotes from the application (newest last):\n{notes}\n{outcome}\n\
         Read it with `minidump-stackwalk <file>` (rust-minidump) or a debugger. It says where every thread was. What the\n\
         program worked with is left out: of its stacks and registers only addresses and small numbers are kept. What it was\n\
         started with, and the names and folders of files that are not the system's, are written as {REDACTED}. Share it only\n\
         with someone you trust.\n",
        crash.program,
        env!("CARGO_PKG_VERSION"),
        crash.signal,
        crash.code,
        crash.thread,
    )
}

/// Removes the oldest crash dumps (and their text) past [`KEEP`]. Other files in the folder are not this helper's.
pub fn keep_newest(folder: &Path) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut dumps: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(PREFIX) && name.ends_with(&format!(".{DUMP_EXTENSION}"))
        })
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    if dumps.len() <= KEEP {
        return;
    }
    dumps.sort();
    for (_, path) in &dumps[..dumps.len() - KEEP] {
        let _ = fs::remove_file(path);
        let _ = fs::remove_file(path.with_extension("txt"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_dumps_and_their_text_are_kept_and_other_files_are_not_touched() {
        let folder = tempfile::tempdir().unwrap();
        for n in 0..KEEP + 3 {
            let dump = folder
                .path()
                .join(format!("{PREFIX}heresia-ui-{n:03}.{DUMP_EXTENSION}"));
            fs::write(&dump, b"d").unwrap();
            fs::write(dump.with_extension("txt"), b"t").unwrap();
            let when = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000 + n as u64);
            File::options()
                .write(true)
                .open(&dump)
                .unwrap()
                .set_modified(when)
                .unwrap();
        }
        fs::write(folder.path().join("stall-1.txt"), b"stall").unwrap();
        keep_newest(folder.path());
        let mut left: Vec<String> = fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left.len(), KEEP * 2 + 1);
        assert!(left.contains(&"stall-1.txt".to_owned()));
        assert!(
            !left
                .iter()
                .any(|name| name.contains("-000.") || name.contains("-002."))
        );
        assert!(left.contains(&format!("{PREFIX}heresia-ui-003.{DUMP_EXTENSION}")));
    }

    #[test]
    fn a_new_report_file_is_private_and_never_replaces_one_that_exists() {
        let folder = tempfile::tempdir().unwrap();
        let inner = folder.path().join("diagnostics");
        private_folder(&inner).unwrap();
        assert_eq!(
            fs::metadata(&inner).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let path = inner.join("crash-x-1.dmp");
        private_file(&path).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(private_file(&path).is_err());
    }

    #[test]
    fn a_note_is_plain_bounded_text_and_any_other_line_is_not_a_note() {
        assert_eq!(note("note Frame: layout").as_deref(), Some("Frame: layout"));
        assert_eq!(note("note a\u{1b}[31mb\n").as_deref(), Some("a[31mb"));
        assert_eq!(
            note(&format!("note {}", "x".repeat(1000))).map(|n| n.len()),
            Some(LONGEST_NOTE)
        );
        assert_eq!(note("note "), None);
        assert_eq!(note("dump"), None);
        assert_eq!(note("traced"), None);
    }
}
