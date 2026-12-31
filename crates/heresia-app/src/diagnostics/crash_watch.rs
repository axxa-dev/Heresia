//! Opt-in Linux minidumps. Each watched process starts the adjacent `heresia-diag` as its own tracer.
use languages::title;
use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// The folder crash reports are written to, beside the configuration (the same as the incident reports).
pub const FOLDER: &str = "diagnostics";

/// Why crash capture is not running.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Unavailable {
    /// Capture from outside exists on Linux only.
    System,
    /// No `heresia-diag` beside this program (an installation without it, or a build that did not make it).
    Missing,
    /// The helper could not be started or did not answer.
    NotStarted,
    /// The system refuses tracing (Yama `ptrace_scope` 2 or 3, or a debugger is already attached).
    Refused,
}

impl Unavailable {
    pub fn words(self) -> &'static str {
        match self {
            Self::System => title!("Crash capture is available on Linux only"),
            Self::Missing => title!("The crash capture program is not installed beside Heresia"),
            Self::NotStarted => title!("The crash capture program did not start"),
            Self::Refused => {
                title!(
                    "The system does not allow crash capture (ptrace is restricted, or a debugger is attached)"
                )
            }
        }
    }
}

/// How crash capture stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Status {
    #[default]
    Off,
    Starting,
    Watching,
    Unavailable(Unavailable),
}

impl Status {
    pub fn words(self) -> &'static str {
        match self {
            Self::Off => title!("Off"),
            Self::Starting => title!("Starting…"),
            Self::Watching => title!("Watching"),
            Self::Unavailable(why) => why.words(),
        }
    }
}

/// The folder crash reports of this configuration go to.
pub fn folder(config_path: &Path) -> PathBuf {
    crate::config::profile_dir(config_path).join(FOLDER)
}

/// The running helper. Dropping it stops the helper, which releases the window at once.
pub struct CrashWatch {
    #[cfg(target_os = "linux")]
    child: std::process::Child,
    requests: Option<std::process::ChildStdin>,
}

impl CrashWatch {
    /// One request line to the helper, which reads them on a thread of its own, so this never waits for long.
    fn send(&mut self, line: &str) -> bool {
        self.requests.as_mut().is_some_and(|requests| {
            writeln!(requests, "{line}")
                .and_then(|()| requests.flush())
                .is_ok()
        })
    }

    /// Leaves a short note for the next report: the application's own words (stages, counts), never text it was shown.
    pub fn note(&mut self, text: &str) -> bool {
        let line: String = text.chars().filter(|c| !c.is_control()).collect();
        self.send(&format!("note {line}"))
    }

    /// Asks for a dump of the running program (its interface stopped answering); it goes on running.
    pub fn request_dump(&mut self) -> bool {
        self.send("dump")
    }
}

#[cfg(target_os = "linux")]
impl Drop for CrashWatch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Starts watching this process, writing reports of `program` (a plain word) into `folder`. Blocks the calling thread
/// until the helper answers, at most a few seconds: call it off the interface thread.
pub fn start(program: &str, folder: &Path) -> Result<CrashWatch, Unavailable> {
    let helper = std::env::current_exe()
        .map_err(|_| Unavailable::Missing)?
        // Named here as written so that the packaging checks can find it.
        .with_file_name(format!("heresia-diag{}", std::env::consts::EXE_SUFFIX));
    start_with(&helper, program, folder)
}

/// [`start`] with the helper at a given path (tests use the one Cargo built).
#[cfg(target_os = "linux")]
pub fn start_with(helper: &Path, program: &str, folder: &Path) -> Result<CrashWatch, Unavailable> {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
        sync::mpsc,
        time::Duration,
    };
    if !helper.is_file() {
        return Err(Unavailable::Missing);
    }
    let mut child = Command::new(helper)
        .arg("watch")
        .arg(program)
        .arg(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Unavailable::NotStarted)?;
    let output = child.stdout.take();
    let requests = child.stdin.take();
    let mut watch = CrashWatch { child, requests };
    let pid = i32::try_from(watch.child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
        .ok_or(Unavailable::NotStarted)?;
    rustix::process::set_ptracer(rustix::process::PTracer::ProcessID(pid))
        .map_err(|_| Unavailable::Refused)?;
    let output = output.ok_or(Unavailable::NotStarted)?;
    if !watch.send("traced") {
        return Err(Unavailable::NotStarted);
    }
    // The answer is read on its own thread so that a helper that never answers costs a bounded wait, not a hang.
    let (sender, answer) = mpsc::channel();
    std::thread::Builder::new()
        .name("crash-watch-start".into())
        .spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(output).read_line(&mut line);
            let _ = sender.send(line);
        })
        .map_err(|_| Unavailable::NotStarted)?;
    match answer.recv_timeout(Duration::from_secs(5)) {
        Ok(line) if line.trim() == "ready" => Ok(watch),
        Ok(line) if line.starts_with("denied") => Err(Unavailable::Refused),
        _ => Err(Unavailable::NotStarted),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn start_with(
    _helper: &Path,
    _program: &str,
    _folder: &Path,
) -> Result<CrashWatch, Unavailable> {
    Err(Unavailable::System)
}

/// Keeps crash capture of this process as the person wants it, without making the interface wait: the helper is started
/// and stopped on a thread of its own, and every change of [`Status`] is handed to `on_change` there.
#[derive(Clone)]
pub struct Controller {
    wanted: std::sync::mpsc::Sender<bool>,
    status: Arc<Mutex<Status>>,
    watch: Arc<Mutex<Option<CrashWatch>>>,
}

impl Controller {
    /// A controller for `program`, writing into `folder`; capture is off until [`Controller::set`].
    pub fn new(
        program: &'static str,
        folder: PathBuf,
        on_change: impl Fn(Status) + Send + 'static,
    ) -> Self {
        let (wanted, requests) = std::sync::mpsc::channel::<bool>();
        let status = Arc::new(Mutex::new(Status::Off));
        let watch: Arc<Mutex<Option<CrashWatch>>> = Arc::new(Mutex::new(None));
        let (shared, held) = (status.clone(), watch.clone());
        let publish = move |next: Status| {
            let changed = shared
                .lock()
                .map(|mut current| std::mem::replace(&mut *current, next) != next)
                .unwrap_or(false);
            if changed {
                on_change(next);
            }
        };
        // A thread that cannot be made leaves capture off; `set` then sends into a closed channel and nothing happens.
        let _ = std::thread::Builder::new()
            .name("crash-watch".into())
            .spawn(move || {
                // Ends, stopping the helper, when every controller is dropped.
                while let Ok(first) = requests.recv() {
                    // Only the newest wish counts: a switch flipped several times while the helper started is one change.
                    let on = requests.try_iter().last().unwrap_or(first);
                    let running = held.lock().map(|watch| watch.is_some()).unwrap_or(false);
                    match (on, running) {
                        (true, false) => {
                            publish(Status::Starting);
                            match start(program, &folder) {
                                Ok(started) => {
                                    if let Ok(mut watch) = held.lock() {
                                        *watch = Some(started);
                                    }
                                    publish(Status::Watching);
                                }
                                Err(why) => publish(Status::Unavailable(why)),
                            }
                        }
                        (false, _) => {
                            if let Ok(mut watch) = held.lock() {
                                *watch = None;
                            }
                            publish(Status::Off);
                        }
                        (true, true) => {}
                    }
                }
                if let Ok(mut watch) = held.lock() {
                    *watch = None;
                }
            });
        Self {
            wanted,
            status,
            watch,
        }
    }

    /// Switches capture on or off. Returns at once; the change follows on the controller's thread.
    pub fn set(&self, on: bool) {
        let _ = self.wanted.send(on);
    }

    pub fn status(&self) -> Status {
        self.status.lock().map_or(Status::Off, |status| *status)
    }

    /// A short note for the next report, when capture runs. Notes are the application's own words (stages, counts),
    /// never text it was shown.
    pub fn note(&self, text: &str) {
        if let Ok(mut watch) = self.watch.try_lock()
            && let Some(watch) = watch.as_mut()
        {
            let _ = watch.note(text);
        }
    }

    /// Asks the helper for a dump of the running window (its interface thread stopped answering). Returns whether a
    /// helper was there to ask.
    pub fn request_dump(&self) -> bool {
        self.watch
            .lock()
            .ok()
            .and_then(|mut watch| watch.as_mut().map(CrashWatch::request_dump))
            .unwrap_or(false)
    }
}

/// What a file in the diagnostics folder is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Kind {
    /// A minidump written by the crash capture helper, with its few lines of text beside it.
    Dump,
    /// A text report the application itself wrote when it hung or panicked.
    Incident,
}

/// One report in the folder: its file name, size and when it was written.
#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct Report {
    pub file: String,
    pub bytes: u64,
    pub unix_seconds: u64,
    pub kind: Kind,
}

/// The crash reports in `folder`, newest first: every minidump (its text beside it is part of it, not a second
/// report) and every incident text the application wrote when it hung or panicked. A folder that does not exist
/// holds none.
pub fn reports(folder: &Path) -> std::io::Result<Vec<Report>> {
    let entries = match std::fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut files: Vec<(String, u64, u64)> = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Some(file) = entry.file_name().into_string().ok() else {
            continue;
        };
        if kind_of(&file).is_none() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let Some(unix_seconds) = meta
            .modified()
            .ok()
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|elapsed| elapsed.as_secs())
        else {
            continue;
        };
        files.push((file, meta.len(), unix_seconds));
    }
    let dumps: Vec<String> = files
        .iter()
        .filter(|(file, _, _)| kind_of(file) == Some(Kind::Dump))
        .map(|(file, _, _)| file.clone())
        .collect();
    let mut found: Vec<Report> = files
        .into_iter()
        .filter_map(|(file, bytes, unix_seconds)| {
            let kind = kind_of(&file)?;
            if kind == Kind::Incident && dumps.contains(&dump_of(&file)) {
                return None;
            }
            Some(Report {
                file,
                bytes,
                unix_seconds,
                kind,
            })
        })
        .collect();
    found.sort_by(|a, b| {
        b.unix_seconds
            .cmp(&a.unix_seconds)
            .then_with(|| b.file.cmp(&a.file))
    });
    Ok(found)
}

fn kind_of(file: &str) -> Option<Kind> {
    if super::incident::report_name(file, "hang") || super::incident::report_name(file, "crash") {
        return Some(Kind::Incident);
    }
    let (stem, extension) = file.rsplit_once('.')?;
    let (program, stamp) = stem.strip_prefix("crash-")?.rsplit_once('-')?;
    if stamp.is_empty()
        || stamp.len() > 39
        || !stamp.bytes().all(|b| b.is_ascii_digit())
        || !matches!(program, "heresia" | "heresia-ui" | "heresia-ui-hang")
    {
        return None;
    }
    match extension {
        "dmp" => Some(Kind::Dump),
        "txt" => Some(Kind::Incident),
        _ => None,
    }
}

fn dump_of(text: &str) -> String {
    format!("{}.dmp", text.trim_end_matches(".txt"))
}

/// Deletes every report in `folder` (each dump with its text, and every incident text) and nothing else. Returns how
/// many reports went.
pub fn delete_reports(folder: &Path) -> std::io::Result<usize> {
    use std::io::ErrorKind;
    let mut removed = 0;
    for report in reports(folder)? {
        let file = folder.join(&report.file);
        match std::fs::remove_file(&file) {
            Ok(()) => removed += 1,
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        if report.kind == Kind::Dump {
            match std::fs::remove_file(file.with_extension("txt")) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_are_dumps_and_incident_texts_newest_first_and_deleting_takes_every_one() {
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str, seconds: u64, body: &[u8]| {
            let path = folder.path().join(name);
            std::fs::write(&path, body).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
                .unwrap();
        };
        at("crash-heresia-ui-1.dmp", 100, b"dump");
        at("crash-heresia-ui-hang-2.dmp", 200, b"dump");
        // The text beside a dump belongs to that dump: it is not a report of its own.
        at("crash-heresia-ui-hang-2.txt", 201, b"text");
        // A hang report the application wrote itself is one, and so is a panic report without a dump.
        at("hang-20260101T000001Z.txt", 50, b"incident");
        at("crash-20260101T000002Z.txt", 60, b"incident");
        at("crash-not-a-report.txt", 40, b"not a report");
        std::fs::write(folder.path().join("notes.txt"), b"not a report").unwrap();
        let found = reports(folder.path()).unwrap();
        assert_eq!(
            found
                .iter()
                .map(|report| (report.file.as_str(), report.kind))
                .collect::<Vec<_>>(),
            [
                ("crash-heresia-ui-hang-2.dmp", Kind::Dump),
                ("crash-heresia-ui-1.dmp", Kind::Dump),
                ("crash-20260101T000002Z.txt", Kind::Incident),
                ("hang-20260101T000001Z.txt", Kind::Incident),
            ]
        );
        assert_eq!(found[0].bytes, 4);
        assert_eq!(found[3].unix_seconds, 50);
        assert_eq!(delete_reports(folder.path()).unwrap(), 4);
        let left: Vec<String> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(left.len(), 2);
        assert!(left.iter().any(|name| name == "notes.txt"));
        assert!(left.iter().any(|name| name == "crash-not-a-report.txt"));
    }

    #[test]
    fn a_missing_helper_is_named_and_every_status_has_its_own_words() {
        let folder = tempfile::tempdir().unwrap();
        let missing = start_with(
            &folder.path().join("heresia-diag"),
            "heresia-ui",
            folder.path(),
        );
        let expected = if cfg!(target_os = "linux") {
            Unavailable::Missing
        } else {
            Unavailable::System
        };
        assert_eq!(missing.err(), Some(expected));
        let all = [
            Status::Off,
            Status::Starting,
            Status::Watching,
            Status::Unavailable(Unavailable::System),
            Status::Unavailable(Unavailable::Missing),
            Status::Unavailable(Unavailable::NotStarted),
            Status::Unavailable(Unavailable::Refused),
        ];
        let words: std::collections::BTreeSet<&str> =
            all.iter().map(|status| status.words()).collect();
        assert_eq!(words.len(), all.len());
    }
}
