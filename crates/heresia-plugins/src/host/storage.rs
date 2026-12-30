use super::services::{Control, Outcome, REFUSED, TOO_LARGE};
use heresia_api::{api::valid_id, service_bus::HOST_PROVIDER};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    mem::size_of,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MAX_VALUE_BYTES: usize = 512 * 1024;
const MAX_TOTAL_BYTES: u64 = 8 * 1024 * 1024;
const MAX_KEYS: usize = 256;
const UNAVAILABLE: &str = "private storage unavailable";
pub(super) const CONFLICT: &str = "storage revision conflict";
const SERIAL_NAME: &str = ".revision";
const REVISION_BYTES: u64 = size_of::<u64>() as u64;
const PREFIX: &str = "value-";
const SUFFIX: &str = ".record";
const BINDING_NAME: &str = ".program";
const MAX_BINDING_BYTES: u64 = 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    /// Empty only for a migrated namespace with no attributable approval.
    program: String,
    next: Option<String>,
}

pub(super) enum Request {
    Get(String),
    Put(String, Value, Option<u64>),
    Delete(String, Option<u64>),
    List,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Key {
    pub(super) key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Put {
    pub(super) key: String,
    pub(super) value: Value,
    pub(super) expect: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Delete {
    pub(super) key: String,
    pub(super) expect: Option<u64>,
}

fn valid_key(key: &str) -> bool {
    (1..=64).contains(&key.len())
        && key.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        })
}

fn entry_name(key: &str) -> Outcome<String> {
    valid_key(key)
        .then(|| format!("{PREFIX}{key}{SUFFIX}"))
        .ok_or(REFUSED)
}

fn exists_dir(path: &Path) -> Outcome<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(UNAVAILABLE),
    }
}

fn ensure_dir(path: &Path) -> Outcome<()> {
    if !exists_dir(path)? {
        fs::create_dir_all(path).map_err(|_| UNAVAILABLE)?;
        if !exists_dir(path)? {
            return Err(UNAVAILABLE);
        }
    }
    Ok(())
}

fn lock(
    root: &Path,
    plugin: &str,
    create: bool,
    control: Option<&Control>,
) -> Outcome<Option<(File, PathBuf)>> {
    if !valid_id(plugin) || plugin.eq_ignore_ascii_case(HOST_PROVIDER) {
        return Err(REFUSED);
    }
    let directory = root.join(plugin);
    if create {
        ensure_dir(root)?;
        ensure_dir(&directory)?;
    } else if !exists_dir(root)? || !exists_dir(&directory)? {
        return Ok(None);
    }
    let path = directory.join(".lock");
    if fs::symlink_metadata(&path).is_ok_and(|metadata| !metadata.is_file()) {
        return Err(UNAVAILABLE);
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|_| UNAVAILABLE)?;
    // Exclusive OS file lock for this profile and plugin. An unavailable
    // peer cannot leave this worker waiting beyond its deadline.
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(control) = control {
            control.check()?;
        }
        match crate::file_lock::try_lock(&file) {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(_) => return Err(UNAVAILABLE),
        }
    }
    Ok(Some((file, directory.join("storage"))))
}

pub(super) fn run(
    root: &Path,
    plugin: &str,
    program: &str,
    request: Request,
    control: &Control,
) -> Outcome<Value> {
    let key = match &request {
        Request::Get(key) | Request::Put(key, ..) | Request::Delete(key, _) => {
            Some(entry_name(key)?)
        }
        Request::List => None,
    };
    control.check()?;
    let write = matches!(&request, Request::Put(..));
    let Some((_guard, path)) = lock(root, plugin, write, Some(control))? else {
        return absent(&request);
    };
    control.check()?;
    if write {
        ensure_dir(&path)?;
    } else if !exists_dir(&path)? {
        return absent(&request);
    }
    let needs_binding = needs_binding(&path, program, control)?;
    let commit = || -> Outcome<()> {
        control.before_side_effect()?;
        if needs_binding {
            write_binding(&path, program, None)?;
        }
        Ok(())
    };
    let target = key.map(|key| path.join(key));
    match request {
        Request::Get(_) => {
            let reply = read(target.as_deref().ok_or(REFUSED)?)?;
            if needs_binding {
                commit()?;
            }
            Ok(reply)
        }
        Request::Put(key, value, expect) => {
            let target = target.ok_or(REFUSED)?;
            let current = record(&target)?.map_or(0, |(revision, _)| revision);
            check_revision(expect, current)?;
            let bytes = serde_json::to_vec(&value).map_err(|_| REFUSED)?;
            if bytes.len() > MAX_VALUE_BYTES {
                return Err(TOO_LARGE);
            }
            let mut existing = entries(&path, control)?;
            let serial = read_serial(&path)?;
            if (serial == 0 && !existing.is_empty()) || serial < current {
                return Err(UNAVAILABLE);
            }
            let revision = serial.checked_add(1).ok_or(UNAVAILABLE)?;
            if !existing.contains_key(&key) && existing.len() >= MAX_KEYS {
                return Err(TOO_LARGE);
            }
            existing.insert(key, bytes.len() as u64);
            if existing.values().sum::<u64>() > MAX_TOTAL_BYTES {
                return Err(TOO_LARGE);
            }
            let pending = stage(&path, revision, &bytes)?;
            let serial = stage(&path, revision, &[])?;
            commit()?;
            // Reserve the revision durably before publishing the value. A crash
            // may lose a number but must never make an old revision current again.
            serial
                .persist(path.join(SERIAL_NAME))
                .map_err(|_| UNAVAILABLE)?;
            sync_directory(&path)?;
            pending.persist(target).map_err(|_| UNAVAILABLE)?;
            sync_directory(&path)?;
            Ok(json!({"revision": revision}))
        }
        Request::Delete(_, expect) => {
            let target = target.ok_or(REFUSED)?;
            let current = record(&target)?.map_or(0, |(revision, _)| revision);
            check_revision(expect, current)?;
            if current != 0 || needs_binding {
                commit()?;
            }
            if current != 0 {
                fs::remove_file(target).map_err(|_| UNAVAILABLE)?;
                sync_directory(&path)?;
            }
            Ok(json!({"revision": current}))
        }
        Request::List => {
            let keys = entries(&path, control)?.into_keys().collect::<Vec<_>>();
            if needs_binding {
                commit()?;
            }
            Ok(json!({"keys": keys}))
        }
    }
}

fn absent(request: &Request) -> Outcome<Value> {
    Ok(match request {
        Request::Get(_) => json!({"value": null, "revision": 0}),
        Request::List => json!({"keys": []}),
        Request::Delete(_, expect) => {
            check_revision(*expect, 0)?;
            json!({"revision": 0})
        }
        Request::Put(..) => return Err(UNAVAILABLE),
    })
}

fn check_revision(expect: Option<u64>, current: u64) -> Outcome<()> {
    if expect.is_none_or(|expect| expect == current) {
        Ok(())
    } else {
        Err(CONFLICT)
    }
}

fn stage(path: &Path, revision: u64, bytes: &[u8]) -> Outcome<tempfile::NamedTempFile> {
    let mut pending = tempfile::Builder::new()
        .prefix(".pending-")
        .tempfile_in(path)
        .map_err(|_| UNAVAILABLE)?;
    pending
        .write_all(&revision.to_be_bytes())
        .map_err(|_| UNAVAILABLE)?;
    pending.write_all(bytes).map_err(|_| UNAVAILABLE)?;
    pending.as_file().sync_all().map_err(|_| UNAVAILABLE)?;
    Ok(pending)
}

fn read_serial(path: &Path) -> Outcome<u64> {
    let path = path.join(SERIAL_NAME);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Ok(metadata) if metadata.is_file() && metadata.len() == REVISION_BYTES => {}
        _ => return Err(UNAVAILABLE),
    }
    read_revision(&mut File::open(path).map_err(|_| UNAVAILABLE)?)
}

fn read_revision(file: &mut File) -> Outcome<u64> {
    let mut revision = [0_u8; size_of::<u64>()];
    file.read_exact(&mut revision).map_err(|_| UNAVAILABLE)?;
    let revision = u64::from_be_bytes(revision);
    (revision != 0).then_some(revision).ok_or(UNAVAILABLE)
}

fn record(path: &Path) -> Outcome<Option<(u64, File)>> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Ok(metadata)
            if metadata.is_file()
                && (REVISION_BYTES + 1..=REVISION_BYTES + MAX_VALUE_BYTES as u64)
                    .contains(&metadata.len()) => {}
        _ => return Err(UNAVAILABLE),
    }
    let mut file = File::open(path).map_err(|_| UNAVAILABLE)?;
    Ok(Some((read_revision(&mut file)?, file)))
}

fn read(path: &Path) -> Outcome<Value> {
    let Some((revision, mut file)) = record(path)? else {
        return Ok(json!({"value": null, "revision": 0}));
    };
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_VALUE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| UNAVAILABLE)?;
    if bytes.len() > MAX_VALUE_BYTES {
        return Err(UNAVAILABLE);
    }
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| UNAVAILABLE)?;
    Ok(json!({"value": value, "revision": revision}))
}

fn entries(path: &Path, control: &Control) -> Outcome<BTreeMap<String, u64>> {
    let mut table = BTreeMap::new();
    for (index, entry) in fs::read_dir(path).map_err(|_| UNAVAILABLE)?.enumerate() {
        control.check()?;
        // Include a bounded allowance for temp files left by a crash.
        if index >= MAX_KEYS + 16 {
            return Err(UNAVAILABLE);
        }
        let entry = entry.map_err(|_| UNAVAILABLE)?;
        let name = entry.file_name();
        let name = name.to_str().ok_or(UNAVAILABLE)?;
        if matches!(name, SERIAL_NAME | BINDING_NAME) {
            continue;
        }
        let Some(key) = name
            .strip_prefix(PREFIX)
            .and_then(|n| n.strip_suffix(SUFFIX))
        else {
            if name.starts_with(".pending-") && entry.file_type().is_ok_and(|kind| kind.is_file()) {
                fs::remove_file(entry.path()).map_err(|_| UNAVAILABLE)?;
                continue;
            }
            return Err(UNAVAILABLE);
        };
        let metadata = entry.metadata().map_err(|_| UNAVAILABLE)?;
        let size = metadata
            .len()
            .checked_sub(REVISION_BYTES)
            .ok_or(UNAVAILABLE)?;
        if !valid_key(key) || !metadata.is_file() || size == 0 || size > MAX_VALUE_BYTES as u64 {
            return Err(UNAVAILABLE);
        }
        table.insert(key.to_owned(), size);
        if table.len() > MAX_KEYS {
            return Err(UNAVAILABLE);
        }
    }
    Ok(table)
}

fn sync_directory(path: &Path) -> Outcome<()> {
    #[cfg(unix)]
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| UNAVAILABLE)?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn valid_program(program: &str) -> bool {
    !program.is_empty() && program.len() <= 128 && program.is_ascii()
}

fn read_binding(directory: &Path) -> Outcome<Option<Binding>> {
    let path = directory.join(BINDING_NAME);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Ok(meta) if meta.is_file() && meta.len() <= MAX_BINDING_BYTES => {}
        _ => return Err(UNAVAILABLE),
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|_| UNAVAILABLE)?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(UNAVAILABLE);
    }
    serde_json::from_reader(file.take(MAX_BINDING_BYTES + 1))
        .map(Some)
        .map_err(|_| UNAVAILABLE)
}

fn write_binding(directory: &Path, program: &str, next: Option<&str>) -> Outcome<()> {
    let mut pending = tempfile::Builder::new()
        .prefix(".pending-")
        .tempfile_in(directory)
        .map_err(|_| UNAVAILABLE)?;
    serde_json::to_writer(
        &mut pending,
        &Binding {
            program: program.to_owned(),
            next: next.map(str::to_owned),
        },
    )
    .map_err(|_| UNAVAILABLE)?;
    pending.as_file().sync_all().map_err(|_| UNAVAILABLE)?;
    pending
        .persist(directory.join(BINDING_NAME))
        .map_err(|_| UNAVAILABLE)?;
    sync_directory(directory)
}

fn needs_binding(directory: &Path, program: &str, control: &Control) -> Outcome<bool> {
    if !valid_program(program) {
        return Err(UNAVAILABLE);
    }
    match read_binding(directory)? {
        Some(binding) if binding.program == program => Ok(false),
        Some(binding) if binding.next.as_deref() == Some(program) => Ok(true),
        None if read_serial(directory)? == 0 && entries(directory, control)?.is_empty() => Ok(true),
        _ => Err(UNAVAILABLE),
    }
}

pub(super) fn prepare_update(
    root: &Path,
    plugin: &str,
    current: &str,
    successor: &str,
) -> Outcome<()> {
    if !valid_program(current) || !valid_program(successor) {
        return Err(UNAVAILABLE);
    }
    if let Some((_guard, directory)) = lock(root, plugin, false, None)?
        && exists_dir(&directory)?
    {
        let binding = read_binding(&directory)?.ok_or(UNAVAILABLE)?;
        if binding.program != current && binding.next.as_deref() != Some(current) {
            return Err(UNAVAILABLE);
        }
        // Before the installer publishes the replacement, the current program can still
        // use its data. Only the exact successor may take ownership after it is enabled.
        write_binding(&directory, current, Some(successor))?;
    }
    Ok(())
}

pub(super) fn bind_migrated(root: &Path, plugin: &str, approved: Option<&str>) -> Outcome<()> {
    if let Some((_guard, directory)) = lock(root, plugin, false, None)?
        && exists_dir(&directory)?
    {
        if read_binding(&directory)?.is_some() {
            return Err(UNAVAILABLE);
        }
        write_binding(
            &directory,
            approved
                .filter(|revision| valid_program(revision))
                .unwrap_or(""),
            None,
        )?;
    }
    Ok(())
}

pub(super) fn remove(root: &Path, plugin: &str) -> Outcome<()> {
    if let Some((_guard, directory)) = lock(root, plugin, false, None)?
        && exists_dir(&directory)?
    {
        fs::remove_dir_all(directory).map_err(|_| UNAVAILABLE)?;
    }
    Ok(())
}
