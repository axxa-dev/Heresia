//! Always-on self-diagnosis for hangs and crashes.
//!
//! The performance notice reports a slow frame after it ends; a hang never ends a frame and a crash never reaches the notice, so
//! neither left any evidence. This module writes an incident file under `<config dir>/diagnostics/` in three cases:
//!
//! * **hang** — the interface thread has not completed a frame for `HANG_AFTER` while it was supposed to be running: a watchdog
//!   thread writes the last frame stage and process counters and, when crash capture is on, asks `heresia-diag` for a live minidump of every thread,
//!   which holds the interface thread's stack. Nothing runs inside the stuck thread: a probe signal whose handler captured a
//!   backtrace allocated there, which can deadlock a thread stuck inside the allocator and lose the evidence with the process;
//! * **panic** — the panic hook writes the panicking thread, where it panicked and its backtrace, then calls the previous hook.
//!   The panic's message is not written: it is text the code formatted from whatever it held, and nothing guarantees that is
//!   not a secret, a path or an extension's words;
//! * **fatal signal** — not here: with crash capture on, `heresia-diag` writes those from outside as minidumps (`super::crash_watch`).
//!
//! Costs nothing until it fires: the watchdog wakes once a second. Files are plain text, owner-only, at most `REPORT_LIMIT`
//! bytes, named `hang-<utc>.txt` / `crash-<utc>.txt`, capped to the newest `KEEP` per kind. Nothing here captures terminal
//! contents or secrets: only stages, counters, thread names, places in the source and code symbols.
use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

pub const HANG_AFTER: Duration = Duration::from_secs(5);
const KEEP: usize = 20;
/// The most one report holds; a longer backtrace is cut at a line.
const REPORT_LIMIT: usize = 64 * 1024;
const PROBE: Duration = Duration::from_secs(1);

static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
/// Milliseconds since `EPOCH` of the last completed frame; 0 while nothing has run yet.
static LAST_FRAME: AtomicU64 = AtomicU64::new(0);
/// Milliseconds since `EPOCH` at which the frame in progress started.
static FRAME_STARTED: AtomicU64 = AtomicU64::new(0);
/// Whether the interface is expected to be producing frames (set while a frame is in progress or a repaint is scheduled).
static ACTIVE: AtomicBool = AtomicBool::new(false);
static EPOCH: OnceLock<Instant> = OnceLock::new();
/// Short description of what the interface thread is doing now (stage name).
static STAGE: Mutex<&'static str> = Mutex::new("idle");
/// Live-dump hook set from `super::crash_watch::Controller::request_dump` so a hang also yields a minidump of every thread;
/// it says whether a helper was there to ask.
type LiveDump = Box<dyn Fn() -> bool + Send>;
static LIVE_DUMP: Mutex<Option<LiveDump>> = Mutex::new(None);
pub fn set_live_dump(hook: LiveDump) {
    if let Ok(mut slot) = LIVE_DUMP.lock() {
        *slot = Some(hook);
    }
}
type NoteSink = Box<dyn Fn(&str) + Send>;
/// Note sink set from `super::crash_watch::Controller::note`: short context lines the helper writes beside a dump.
static NOTES: Mutex<Option<NoteSink>> = Mutex::new(None);
pub fn set_note_sink(sink: NoteSink) {
    if let Ok(mut slot) = NOTES.lock() {
        *slot = Some(sink);
    }
}
/// Records a line of application context (what changed: backend, pane count, a plugin starting). Cheap; call on change, not per frame.
pub fn note(text: &str) {
    if let Ok(sink) = NOTES.lock()
        && let Some(sink) = sink.as_ref()
    {
        sink(text);
    }
}

fn epoch() -> Instant {
    *EPOCH.get_or_init(Instant::now)
}
fn now_ms() -> u64 {
    epoch().elapsed().as_millis() as u64
}

/// Call once from the interface thread, after the configuration path is known. Idempotent.
pub fn install(config_path: &Path) {
    let directory = super::crash_watch::folder(config_path);
    if DIRECTORY.set(directory).is_err() {
        return;
    }
    let _ = epoch();
    install_panic_hook();
    let _ = std::thread::Builder::new()
        .name("heresia-watchdog".into())
        .spawn(watchdog);
}

/// The interface thread reports the start of a frame (and the stage it is entering) and its completion.
pub fn frame_started() {
    FRAME_STARTED.store(now_ms().max(1), Ordering::Release);
    ACTIVE.store(true, Ordering::Release);
    set_stage("frame");
}
pub fn frame_finished() {
    LAST_FRAME.store(now_ms().max(1), Ordering::Release);
    ACTIVE.store(false, Ordering::Release);
    set_stage("idle");
}
/// Marks the frame finished when dropped, so every exit path of `logic` (including a panic unwinding through it) counts.
pub struct FrameGuard;
impl Drop for FrameGuard {
    fn drop(&mut self) {
        frame_finished();
    }
}
pub fn set_stage(stage: &'static str) {
    if let Ok(mut current) = STAGE.lock() {
        *current = stage;
    }
}

fn directory() -> Option<&'static Path> {
    DIRECTORY.get().map(PathBuf::as_path)
}

pub(crate) fn stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // UTC calendar from the epoch second, without a time crate: days -> civil date (Howard Hinnant's algorithm).
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn write_incident(kind: &str, body: &str) -> Option<PathBuf> {
    let body = bounded(body);
    let directory = directory()?;
    std::fs::create_dir_all(directory).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700));
    }
    let path = directory.join(format!("{kind}-{}.txt", stamp()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    {
        use std::io::Write;
        options.open(&path).ok()?.write_all(body.as_bytes()).ok()?;
    }
    prune(directory, kind);
    Some(path)
}

fn prune(directory: &Path, kind: &str) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| report_name(name, kind))
                && entry.file_type().is_ok_and(|kind| kind.is_file())
        })
        .map(|entry| entry.path())
        .collect();
    files.sort();
    while files.len() > KEEP {
        let _ = std::fs::remove_file(files.remove(0));
    }
}

pub(super) fn report_name(name: &str, kind: &str) -> bool {
    let Some((date, time)) = name
        .strip_prefix(kind)
        .and_then(|name| name.strip_prefix('-'))
        .and_then(|name| name.strip_suffix("Z.txt"))
        .and_then(|name| name.split_once('T'))
    else {
        return false;
    };
    date.len() == 8
        && time.len() == 6
        && date.bytes().chain(time.bytes()).all(|b| b.is_ascii_digit())
}

fn header(kind: &str) -> String {
    let stage = STAGE.lock().map(|s| *s).unwrap_or("?");
    let mut text = format!(
        "heresia {kind} — version {} — pid {} — stage {stage}\n",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );
    let since = LAST_FRAME.load(Ordering::Acquire);
    if since > 0 {
        text.push_str(&format!(
            "last completed frame {} ms ago\n",
            now_ms().saturating_sub(since)
        ));
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            for line in status.lines() {
                if line.starts_with("VmRSS") || line.starts_with("Threads") {
                    text.push_str(line);
                    text.push('\n');
                }
            }
        }
        if let Ok(tasks) = std::fs::read_dir("/proc/self/task") {
            let names: Vec<String> = tasks
                .flatten()
                .filter_map(|t| std::fs::read_to_string(t.path().join("comm")).ok())
                .map(|n| n.trim().to_owned())
                .collect();
            text.push_str(&format!("threads: {}\n", names.join(", ")));
        }
    }
    text
}

fn watchdog() {
    loop {
        std::thread::sleep(PROBE);
        // Armed only while a frame is in progress: an idle or suspended window has no frame in flight and never trips this.
        if !ACTIVE.load(Ordering::Acquire) {
            continue;
        }
        let started = FRAME_STARTED.load(Ordering::Acquire);
        let age = now_ms().saturating_sub(started);
        if started == 0 || age < HANG_AFTER.as_millis() as u64 {
            continue;
        }
        let mut body = header("hang");
        // The evidence of where the interface thread is stuck is a live minidump of every thread, written by the other
        // process. Without crash capture there is none: nothing is run inside a thread that is stuck.
        let requested = LIVE_DUMP
            .lock()
            .ok()
            .and_then(|hook| hook.as_ref().map(|hook| hook()))
            .unwrap_or(false);
        body.push_str(if requested {
            "\ninterface thread stack: a live minidump was requested; see the helper's report for the outcome\n"
        } else {
            "\ninterface thread stack: no live minidump request was delivered\n"
        });
        if let Some(path) = write_incident("hang", &body) {
            log::error!(
                "interface thread hung for {age} ms; written to {}",
                path.display()
            );
        }
        // One file per hang: wait until a frame completes before probing again.
        while ACTIVE.load(Ordering::Acquire) && FRAME_STARTED.load(Ordering::Acquire) == started {
            std::thread::sleep(PROBE);
        }
    }
}

/// `body` cut to `REPORT_LIMIT` at the end of a line.
fn bounded(body: &str) -> &str {
    if body.len() <= REPORT_LIMIT {
        return body;
    }
    let mut end = REPORT_LIMIT;
    while !body.is_char_boundary(end) {
        end -= 1;
    }
    let cut = &body[..end];
    cut.rfind('\n').map_or(cut, |line| &cut[..=line])
}

/// What a panic report says: the thread, the place in the source and the backtrace. Not the message (see the module).
fn panic_body(thread: &str, place: Option<&std::panic::Location<'_>>, backtrace: &str) -> String {
    let mut body = header("crash");
    let place = place.map_or_else(
        || "unknown".to_owned(),
        |place| format!("{}:{}", place.file(), place.line()),
    );
    body.push_str(&format!(
        "panic on thread {thread} at {place}\n\n{backtrace}"
    ));
    body
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let body = panic_body(
            std::thread::current().name().unwrap_or("?"),
            info.location(),
            &std::backtrace::Backtrace::force_capture().to_string(),
        );
        if let Some(path) = write_incident("crash", &body) {
            eprintln!("heresia: crash report written to {}", path.display());
        }
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stamp_is_utc_calendar() {
        let s = stamp();
        assert_eq!(s.len(), 16, "{s}");
        assert!(s.ends_with('Z') && s.contains('T'));
    }
    #[test]
    fn incidents_are_written_and_pruned() {
        let temp = tempfile::tempdir_in(
            std::env::var_os("TMPDIR")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir),
        )
        .unwrap();
        let directory = temp.path().join("diagnostics");
        for i in 0..(KEEP + 3) {
            std::fs::create_dir_all(&directory).unwrap();
            std::fs::write(
                directory.join(format!("hang-20260101T0000{i:02}Z.txt")),
                "x",
            )
            .unwrap();
        }
        prune(&directory, "hang");
        assert_eq!(std::fs::read_dir(&directory).unwrap().count(), KEEP);
    }

    #[test]
    fn pruning_panic_reports_preserves_minidumps_and_their_notes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        for second in 0..KEEP + 3 {
            std::fs::write(
                path.join(format!("crash-20260101T0000{second:02}Z.txt")),
                "incident",
            )
            .unwrap();
        }
        let dump = path.join("crash-heresia-ui-1700000000000.dmp");
        let companion = dump.with_extension("txt");
        std::fs::write(&dump, "dump").unwrap();
        std::fs::write(&companion, "context").unwrap();

        prune(path, "crash");

        assert!(dump.is_file() && companion.is_file());
        assert_eq!(std::fs::read_dir(path).unwrap().count(), KEEP + 2);
        assert!(!path.join("crash-20260101T000002Z.txt").exists());
        assert!(path.join("crash-20260101T000003Z.txt").is_file());
    }
    #[test]
    fn a_panic_report_names_the_place_and_not_the_message_and_is_bounded() {
        let place = std::panic::Location::caller();
        let body = panic_body("main", Some(place), "frame\n");
        assert!(body.contains(&format!(
            "panic on thread main at {}:{}",
            place.file(),
            place.line()
        )));
        assert!(body.ends_with("frame\n"));
        let long = format!("{}é\n", "line\n".repeat(REPORT_LIMIT));
        let cut = bounded(&long);
        assert!(
            cut.len() <= REPORT_LIMIT && cut.ends_with('\n'),
            "{}",
            cut.len()
        );
        assert_eq!(bounded("short"), "short");
    }
}
