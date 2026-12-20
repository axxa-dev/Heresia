//! How the application gets bytes from the store: it runs the separate `heresia-store-fetch` helper
//! and reads back what that wrote. The application never opens a connection for this itself.
//!
//! What the helper returns is UNTRUSTED bytes. Nothing here checks them; the store and update
//! modules do, against a compiled-in key and what it signed, before any byte is unpacked or used.
//!
//! The helper is found beside the application's own executable, never through `PATH`. It runs with
//! an empty environment (no proxy variables, nothing personal), is killed when it does not finish in
//! time, and writes to a NEW file inside a private directory that is removed afterwards.
use crate::store::trust::Refusal;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The helper's file name, beside the application's executable.
pub const HELPER: &str = "heresia-store-fetch";
/// Longest the helper may run. Its own deadline is shorter; this is the application's last word.
pub const HELPER_DEADLINE: Duration = Duration::from_secs(90);
/// The helper's exit status for GitHub's rate limit.
const HELPER_LIMITED: i32 = 3;
/// The file, in the store's private directory, that holds until when (seconds since the Unix epoch)
/// GitHub limits this network: no request leaves before then, also after a restart.
const HOLD_FILE: &str = "limited-until";
/// Longest a hold lasts, whatever was said: GitHub's own window is an hour.
const LONGEST_HOLD: u64 = 60 * 60;

pub const FAILED: Refusal = Refusal("The extension store could not be reached");
/// What a person is told while GitHub refuses this network's requests: its limit is per network
/// address, so other devices or programs behind the same one count too.
pub const LIMITED: Refusal = Refusal(
    "GitHub is limiting requests from this network for now; the store will try again later",
);

/// Something that fetches one named file from the store, at most `limit` bytes. Blocking.
pub trait StoreFetcher: Send + Sync {
    fn fetch(&self, name: &str, limit: usize) -> Result<Vec<u8>, Refusal>;
}

/// The production fetcher: the `heresia-store-fetch` helper process.
pub struct HelperFetcher {
    helper: PathBuf,
    /// The store's private directory: the rate-limit hold and each fetch's scratch folder.
    scratch: PathBuf,
}

impl HelperFetcher {
    /// The helper beside the running executable, with its private state in `scratch`.
    pub fn beside(scratch: PathBuf) -> Result<Self, Refusal> {
        let helper = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.canonicalize().ok())
            .map(|exe| exe.with_file_name(format!("{HELPER}{}", std::env::consts::EXE_SUFFIX)))
            .filter(|helper| helper.is_file())
            .ok_or(Refusal(
                "The store helper is missing from this installation",
            ))?;
        Ok(Self { helper, scratch })
    }
}

impl StoreFetcher for HelperFetcher {
    fn fetch(&self, name: &str, limit: usize) -> Result<Vec<u8>, Refusal> {
        if let Some(refusal) = held(&self.scratch) {
            return Err(refusal);
        }
        crate::store::private_directory(&self.scratch).map_err(|_| FAILED)?;
        let work = tempfile::Builder::new()
            .prefix("fetch-")
            .tempdir_in(&self.scratch)
            .map_err(|_| FAILED)?;
        let output = work.path().join("body");
        let mut command = Command::new(&self.helper);
        command
            .env_clear()
            .args([name, &limit.to_string()])
            .arg(&output)
            .current_dir(work.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // Windows sockets need the system root to load their providers; nothing else is passed.
        #[cfg(windows)]
        if let Some(root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", root);
        }
        let mut child = command.spawn().map_err(|_| FAILED)?;
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() < HELPER_DEADLINE => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(FAILED);
                }
            }
        };
        match status.code() {
            Some(0) => read_bounded(&output, limit),
            Some(HELPER_LIMITED) => {
                let until = read_bounded(&output, 20)
                    .ok()
                    .and_then(|bytes| std::str::from_utf8(&bytes).ok()?.trim().parse().ok())
                    .unwrap_or_else(|| epoch_now().saturating_add(60));
                Err(hold(&self.scratch, until))
            }
            _ => Err(FAILED),
        }
    }
}

fn epoch_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// [`LIMITED`] while a hold kept in `scratch` lasts; `None` once it has passed, when there is none,
/// or when it cannot be read (a damaged hold must not keep the store away).
pub fn held(scratch: &Path) -> Option<Refusal> {
    let until: u64 = read_bounded(&scratch.join(HOLD_FILE), 20)
        .ok()
        .and_then(|bytes| std::str::from_utf8(&bytes).ok()?.trim().parse().ok())?;
    let now = epoch_now();
    (now < until && until <= now.saturating_add(LONGEST_HOLD)).then_some(LIMITED)
}

/// GitHub said it limits this network until `until`: keep that in `scratch`, bounded, and say so.
pub fn hold(scratch: &Path, until: u64) -> Refusal {
    let until = until.min(epoch_now().saturating_add(LONGEST_HOLD));
    let _ = crate::store::write_atomic(&scratch.join(HOLD_FILE), until.to_string().as_bytes());
    LIMITED
}

/// A file of at most `limit` bytes, refusing a larger one, a link or anything that is not a plain
/// file WITHOUT reading it all: whoever wrote it is not relied on to have capped it.
pub fn read_bounded(path: &Path, limit: usize) -> Result<Vec<u8>, Refusal> {
    const UNREADABLE: Refusal = Refusal("A file from the store could not be read");
    let metadata = fs::symlink_metadata(path).map_err(|_| UNREADABLE)?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(UNREADABLE);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| UNREADABLE)?;
    if bytes.len() > limit {
        return Err(UNREADABLE);
    }
    Ok(bytes)
}

/// A fetcher over files held in memory, for tests that must not touch a process or a network.
#[cfg(any(test, all(feature = "store-demo", target_os = "linux")))]
pub(crate) mod fake {
    use super::*;
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    #[derive(Clone, Default)]
    pub(crate) struct MapFetcher {
        pub(crate) files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
        pub(crate) asked: Arc<Mutex<Vec<String>>>,
    }

    impl MapFetcher {
        pub(crate) fn put(&self, name: &str, bytes: impl Into<Vec<u8>>) {
            self.files
                .lock()
                .unwrap()
                .insert(name.to_owned(), bytes.into());
        }
    }

    impl StoreFetcher for MapFetcher {
        fn fetch(&self, name: &str, limit: usize) -> Result<Vec<u8>, Refusal> {
            self.asked.lock().unwrap().push(name.to_owned());
            let bytes = self
                .files
                .lock()
                .unwrap()
                .get(name)
                .cloned()
                .ok_or(FAILED)?;
            (bytes.len() <= limit).then_some(bytes).ok_or(FAILED)
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(directory: &Path, body: &str) -> HelperFetcher {
        let helper = directory.join(HELPER);
        fs::write(&helper, format!("#!/bin/sh\n{body}")).unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        HelperFetcher {
            helper,
            scratch: directory.join("store"),
        }
    }

    #[test]
    fn the_helper_runs_with_an_empty_environment_and_its_bytes_come_back_bounded() {
        let directory = tempfile::tempdir().unwrap();
        let helper = script(
            directory.path(),
            "test \"$#\" = 3 || exit 9\ntest -z \"${HOME+x}\" || exit 8\ntest \"$1\" = app-tags || exit 7\nprintf hello > \"$3\"\n",
        );
        assert_eq!(helper.fetch("app-tags", 5).unwrap(), b"hello");
        assert_eq!(
            helper.fetch("app-tags", 4),
            Err(Refusal("A file from the store could not be read"))
        );
        // Each fetch's scratch folder is gone afterwards.
        let left: Vec<_> = fs::read_dir(directory.path().join("store"))
            .unwrap()
            .flatten()
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn a_rate_limit_holds_every_request_until_it_ends_and_survives_a_new_helper() {
        let directory = tempfile::tempdir().unwrap();
        let until = epoch_now() + 120;
        let helper = script(
            directory.path(),
            &format!("printf {until} > \"$3\"\nexit 3\n"),
        );
        assert_eq!(helper.fetch("app-tags", 64), Err(LIMITED));
        // The helper is not asked again: it would fail the test by exiting 9.
        let again = script(directory.path(), "exit 9\n");
        assert_eq!(again.fetch("app-tags", 64), Err(LIMITED));
        // A hold far away is cut to an hour; one in the past holds nothing.
        hold(&directory.path().join("store"), epoch_now() + 86_400);
        assert_eq!(held(&directory.path().join("store")), Some(LIMITED));
        hold(&directory.path().join("store"), 5);
        assert_eq!(held(&directory.path().join("store")), None);
        assert_eq!(again.fetch("app-tags", 64), Err(FAILED));
    }

    #[test]
    fn a_helper_that_fails_or_writes_a_link_gives_nothing() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("secret"), b"not for the store").unwrap();
        let helper = script(
            directory.path(),
            &format!(
                "ln -s {} \"$3\"\n",
                directory.path().join("secret").display()
            ),
        );
        assert!(helper.fetch("app-tags", 64).is_err());
        assert_eq!(
            script(directory.path(), "exit 1\n").fetch("app-tags", 64),
            Err(FAILED)
        );
    }
}
