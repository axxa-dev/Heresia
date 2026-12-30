//! Watching the parent with `ptrace(2)` and capturing it when a signal would end it (see the crate's words).
use crate::report;
use nix::{
    errno::Errno,
    sys::{
        ptrace::{self, Options},
        signal::{Signal, kill},
        wait::{WaitPidFlag, WaitStatus, waitpid},
    },
    unistd::{Pid, getppid},
};
use std::{
    collections::{HashSet, VecDeque},
    fs,
    io::{BufRead, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// How long the other threads get to stop before the dump is written with those that did.
const STOP_WAIT: Duration = Duration::from_secs(3);

pub fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [command, program, folder] = arguments.as_slice() else {
        eprintln!("usage: heresia-diag watch <program> <folder>");
        return ExitCode::from(64);
    };
    // A program name becomes part of a file name: only a plain word is taken.
    if command != "watch"
        || program.is_empty()
        || !program
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        eprintln!("usage: heresia-diag watch <program> <folder>");
        return ExitCode::from(64);
    }
    let folder = PathBuf::from(folder);
    if report::private_folder(&folder).is_err() {
        answer("denied folder");
        return ExitCode::from(1);
    }
    // The parent names this process as its tracer, then says so with one line.
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).is_err() || line.trim() != "traced" {
        return ExitCode::from(1);
    }
    let parent = getppid();
    // After that line the application may leave short notes (`note <text>`), kept for the next report, and ask for a dump of
    // itself while it runs (`dump`, when its interface stopped answering). Read on a thread of their own so that the tracer
    // never waits for them; notes are bounded in number and length. A dump request wakes the tracer with a signal the
    // program ignores by default (`SIGURG`), which the tracer takes instead of delivering.
    let notes = Arc::new(Mutex::new(VecDeque::<String>::new()));
    let dump_wanted = Arc::new(AtomicBool::new(false));
    {
        let (notes, dump_wanted) = (notes.clone(), dump_wanted.clone());
        let _ = std::thread::Builder::new()
            .name("requests".into())
            .spawn(move || {
                for line in std::io::stdin().lock().lines() {
                    let Ok(line) = line else { break };
                    if line == "dump" {
                        if !dump_wanted.swap(true, Ordering::AcqRel) {
                            let _ = kill(parent, Signal::SIGURG);
                        }
                    } else if let (Some(note), Ok(mut kept)) = (report::note(&line), notes.lock()) {
                        if kept.len() == report::MOST_NOTES {
                            kept.pop_front();
                        }
                        kept.push_back(note);
                    }
                }
            });
    }
    let mut watch = Watch {
        process: parent,
        program: program.clone(),
        folder,
        threads: HashSet::new(),
        notes,
        dump_wanted,
    };
    if let Err(error) = watch.attach() {
        answer(&format!("denied {error}"));
        return ExitCode::from(1);
    }
    answer("ready");
    watch.run();
    ExitCode::SUCCESS
}

fn answer(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

struct Watch {
    process: Pid,
    program: String,
    folder: PathBuf,
    threads: HashSet<Pid>,
    notes: Arc<Mutex<VecDeque<String>>>,
    dump_wanted: Arc<AtomicBool>,
}

/// The threads of `process` now, from `/proc`.
fn threads_of(process: Pid) -> Vec<Pid> {
    fs::read_dir(format!("/proc/{process}/task"))
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
                .map(Pid::from_raw)
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `process` has a handler of its own for `signal` (the `SigCgt` mask in `/proc`): the program will deal with it.
fn caught(process: Pid, signal: Signal) -> bool {
    let Ok(status) = fs::read_to_string(format!("/proc/{process}/status")) else {
        return false;
    };
    status
        .lines()
        .find_map(|line| line.strip_prefix("SigCgt:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .is_some_and(|mask| mask & (1u64 << (signal as i32 - 1)) != 0)
}

/// The signals whose default action ends the program with a core: the crashes worth a dump.
fn crash_signal(signal: Signal) -> bool {
    matches!(
        signal,
        Signal::SIGSEGV
            | Signal::SIGBUS
            | Signal::SIGILL
            | Signal::SIGFPE
            | Signal::SIGABRT
            | Signal::SIGSYS
    )
}

fn thread_name(thread: Pid) -> String {
    fs::read_to_string(format!("/proc/{thread}/comm"))
        .map(|name| {
            name.trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(16)
                .collect()
        })
        .unwrap_or_default()
}

impl Watch {
    /// Attaches to every thread of the process, until a pass over `/proc` finds none new. Threads made later are
    /// attached by the kernel (`PTRACE_O_TRACECLONE`). Seizing does not stop a thread.
    fn attach(&mut self) -> Result<(), Errno> {
        let options = Options::PTRACE_O_TRACECLONE | Options::PTRACE_O_TRACEEXEC;
        ptrace::seize(self.process, options)?;
        self.threads.insert(self.process);
        loop {
            let mut fresh = false;
            for thread in threads_of(self.process) {
                if self.threads.contains(&thread) {
                    continue;
                }
                match ptrace::seize(thread, options) {
                    Ok(()) => {
                        self.threads.insert(thread);
                        fresh = true;
                    }
                    // Gone between the listing and the call.
                    Err(Errno::ESRCH) => {}
                    Err(error) => return Err(error),
                }
            }
            if !fresh {
                return Ok(());
            }
        }
    }

    fn run(&mut self) {
        loop {
            let status = match waitpid(None, Some(WaitPidFlag::__WALL)) {
                Ok(status) => status,
                Err(Errno::EINTR) => continue,
                // No traced thread is left.
                Err(_) => return,
            };
            match status {
                WaitStatus::PtraceEvent(thread, _, event) if event == libc::PTRACE_EVENT_EXEC => {
                    // The program replaced itself: the new one starts its own helper if it wants one.
                    self.release_all(thread);
                    return;
                }
                WaitStatus::PtraceEvent(thread, _, event) => {
                    if event == libc::PTRACE_EVENT_CLONE
                        && let Ok(new) = ptrace::getevent(thread)
                        && let Ok(new) = i32::try_from(new)
                    {
                        self.threads.insert(Pid::from_raw(new));
                    }
                    // A new thread's first stop, a clone, or a group stop: carry on. (ptrace offers no safe way to keep
                    // a group stop while traced, so a SIGSTOP reaches the program as a pause that ends at once.)
                    let _ = ptrace::cont(thread, None);
                }
                // A dump asked for by the application (a hang): the marker signal it caused is the wake-up, never delivered.
                WaitStatus::Stopped(thread, Signal::SIGURG)
                    if self.dump_wanted.swap(false, Ordering::AcqRel) =>
                {
                    if !self.live_dump(thread) {
                        return;
                    }
                }
                WaitStatus::Stopped(thread, signal)
                    if crash_signal(signal) && !caught(self.process, signal) =>
                {
                    self.capture(thread, signal);
                    return;
                }
                WaitStatus::Stopped(thread, signal) => {
                    let _ = ptrace::cont(thread, signal);
                }
                WaitStatus::Exited(thread, _) | WaitStatus::Signaled(thread, _, _) => {
                    self.threads.remove(&thread);
                    if self.threads.is_empty() {
                        return;
                    }
                }
                _ => {}
            }
        }
    }

    /// Lets every thread go and stops watching.
    fn release_all(&mut self, stopped: Pid) {
        for thread in self.threads.iter().filter(|thread| **thread != stopped) {
            let _ = ptrace::detach(*thread, None);
        }
        let _ = ptrace::detach(stopped, None);
    }

    /// Stops every thread but `blamed` (which is already in a signal stop) in a group stop, waiting at most `STOP_WAIT`.
    fn stop_others(&mut self, blamed: Pid) {
        let _ = kill(self.process, Signal::SIGSTOP);
        let mut stopped = HashSet::new();
        let deadline = Instant::now() + STOP_WAIT;
        while stopped.len() < self.threads.len().saturating_sub(1) && Instant::now() < deadline {
            match waitpid(None, Some(WaitPidFlag::__WALL)) {
                // The thread that took the SIGSTOP: let it start the group stop.
                Ok(WaitStatus::Stopped(thread, Signal::SIGSTOP)) => {
                    let _ = ptrace::cont(thread, Signal::SIGSTOP);
                }
                Ok(WaitStatus::PtraceEvent(thread, _, event))
                    if event == libc::PTRACE_EVENT_STOP =>
                {
                    if thread != blamed {
                        stopped.insert(thread);
                    }
                }
                Ok(WaitStatus::PtraceEvent(thread, _, event)) => {
                    if event == libc::PTRACE_EVENT_CLONE
                        && let Ok(new) = ptrace::getevent(thread)
                        && let Ok(new) = i32::try_from(new)
                    {
                        self.threads.insert(Pid::from_raw(new));
                    }
                    let _ = ptrace::cont(thread, None);
                }
                Ok(WaitStatus::Stopped(thread, other)) => {
                    let _ = ptrace::cont(thread, other);
                }
                Ok(WaitStatus::Exited(thread, _) | WaitStatus::Signaled(thread, _, _)) => {
                    self.threads.remove(&thread);
                }
                Ok(_) | Err(Errno::EINTR) => {}
                Err(_) => break,
            }
        }
        // Detached, a thread in the group stop stays stopped; `blamed` joins the stop before it runs again. The writer then
        // attaches to the stopped threads itself.
        self.release_all(blamed);
    }

    /// Writes the dump of the stopped program (named after `blamed`) and its text, then keeps the newest.
    fn report(
        &self,
        name: &str,
        blamed: Pid,
        signal: Option<(Signal, i32)>,
        words: &str,
        thread: &str,
    ) {
        let path = report::dump_path(&self.folder, name);
        let written = write_dump(&path, self.process, blamed, signal);
        let notes: Vec<String> = self
            .notes
            .lock()
            .map(|kept| kept.iter().cloned().collect())
            .unwrap_or_default();
        let summary = report::summary(&report::Crash {
            program: name,
            signal: words,
            code: signal.map_or(0, |(_, code)| code),
            thread,
            notes: &notes,
            written,
        });
        let _ = report::private_file(&path.with_extension("txt"))
            .and_then(|mut file| file.write_all(summary.as_bytes()));
        report::keep_newest(&self.folder);
    }

    /// `blamed` is stopped with a signal that will end the program. Stops the whole program, hands it to the minidump
    /// writer stopped, then lets it go on to end as it would have.
    fn capture(&mut self, blamed: Pid, signal: Signal) {
        let code = ptrace::getsiginfo(blamed).map_or(0, |info| info.si_code);
        let thread = thread_name(blamed);
        self.stop_others(blamed);
        self.report(
            &self.program,
            blamed,
            Some((signal, code)),
            signal.as_str(),
            &thread,
        );
        // The signal was held back while the dump was written. It is sent again, now that nothing traces the program and
        // no handler of it catches the signal, so the program ends exactly as it would have: a fault would recur by itself
        // when its instruction runs again, but a signal sent by `kill` or `raise` would not.
        let _ = kill(self.process, signal);
        let _ = kill(self.process, Signal::SIGCONT);
    }

    /// The application asked for a dump of itself while it runs (its interface stopped answering). `woken` is the thread
    /// that took the marker signal. The program is stopped, dumped with its main thread (the interface's) named, let go
    /// on, and watched again. Returns whether watching goes on.
    fn live_dump(&mut self, woken: Pid) -> bool {
        let main = self.process;
        let thread = thread_name(main);
        self.stop_others(woken);
        self.report(
            &format!("{}-hang", self.program),
            main,
            None,
            "none (the application reported a hang)",
            &thread,
        );
        let _ = kill(self.process, Signal::SIGCONT);
        self.threads.clear();
        self.attach().is_ok()
    }
}

fn write_dump(
    path: &Path,
    process: Pid,
    blamed: Pid,
    signal: Option<(Signal, i32)>,
) -> Result<(), String> {
    // Nothing of it is on the disk before it is clean.
    let mut dump = std::io::Cursor::new(Vec::new());
    let mut writer = minidump_writer::minidump_writer::MinidumpWriterConfig::new(
        process.as_raw(),
        blamed.as_raw(),
    );
    writer
        .set_minidump_size_limit(report::SIZE_LIMIT)
        .stop_timeout(STOP_WAIT)
        .sanitize_stack();
    let written = writer
        .write(&mut dump)
        .map(drop)
        .map_err(|error| error.to_string());
    let signal = signal.map(|(signal, code)| (signal as u32, code));
    let mut dump = dump.into_inner();
    if crate::clean::finish(&mut dump, signal).is_none() {
        return written.and(Err("nothing was kept: it could not be made clean".into()));
    }
    report::private_file(path)
        .and_then(|mut file| file.write_all(&dump))
        .map_err(|error| error.to_string())?;
    written
}
