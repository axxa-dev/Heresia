//! A panel of the window outside the window: the program started a second time as a child, and
//! the two pipes between them.
//!
//! The window hands the panel what to show, whole each time, as one line; the panel hands back
//! what the person did there, as one line each. The panel holds no profile, reads no file and
//! talks to nobody else; it is the window's child, so it never outlives the window. Which panel it
//! is (what it shows, what can be done in it) is the frame's: see [`Wire`].
//!
//! The window never waits on a panel: it is written to, read and ended on threads of their own. A
//! panel that cannot draw ends at once, and is not started over and over ([`Follower::follow`]).
//!
//! Linux only: a panel is placed by the program, which a Wayland compositor does not allow a
//! client to do, so it is drawn through the X server (the one Wayland sessions run for older
//! programs). A session with no X display has no panel. A window that inherited the display but
//! no `XAUTHORITY` gives its panel the authority file of this person's own server
//! (`super::x_authority`), which would otherwise refuse it.
use crate::config::Renderer;
use heresia_plugins::service::Wake;
use std::{
    ffi::OsString,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel},
    time::{Duration, Instant},
};

/// Lines of the panel that say nothing known, after which it is no longer listened to.
const MOST_REFUSED: usize = 16;
/// Answers that wait for the window; a panel that says more is not heard until they are read.
const ANSWERS: usize = 16;
/// The least time between two starts of the panel.
pub(super) const BETWEEN_STARTS: Duration = Duration::from_secs(5);
/// Panels in a row that ended by themselves, after which none is started again by this window.
pub(super) const MOST_FAILURES: u8 = 3;
/// How long a panel has been up when it is taken to work: one that cannot draw ends at once.
const PROVEN_AFTER: Duration = Duration::from_secs(2);
/// When a frame the panel was too busy to take is offered again.
const OFFER_AGAIN: Duration = Duration::from_millis(100);

/// The interface scales the toolkit accepts.
pub(crate) const SCALES: std::ops::RangeInclusive<f32> = 0.25..=5.;

/// What a window hands one kind of panel, and what that panel hands back.
pub(crate) trait Wire: Clone + PartialEq {
    /// What the person did in the panel.
    type Answer: Send + 'static;
    /// The longest line the panel hands back.
    const MOST_ANSWER: usize;
    /// One line for the pipe; `None` when it would be longer than the panel reads.
    fn line(&self) -> Option<String>;
    /// What a line of the panel says; `None` for anything the panel could not have said.
    fn read_answer(line: &str) -> Option<Self::Answer>;
    /// Whether a panel shown this frame can have given `answer`: what names something it was
    /// never shown is not heard.
    fn can_answer(&self, answer: &Self::Answer) -> bool;
    /// Whether the next of its kind says all that `answer` does: one that finds no room is not kept.
    fn passes(_answer: &Self::Answer) -> bool {
        false
    }
}

/// The next line of `reader` without its end, when it is whole, no longer than `most` bytes and
/// text. `None` at the end of what there is to read, and for a line that is none of that: what
/// follows such a line is not read as if it began one.
pub(crate) fn read_line(reader: &mut impl BufRead, most: usize) -> Option<String> {
    let mut line = Vec::new();
    let within = u64::try_from(most).ok()?.checked_add(1)?;
    reader
        .by_ref()
        .take(within)
        .read_until(b'\n', &mut line)
        .ok()?;
    if line.pop() != Some(b'\n') {
        return None;
    }
    String::from_utf8(line).ok()
}

/// Whether the panel may be started now. Not within [`BETWEEN_STARTS`] of the last start, and not
/// again after one ended by itself while the same announcements are on: a panel that cannot draw
/// (no display it may use, a renderer that does not start) ends at once, and each start of it is
/// one more program started for nothing. What is announced next is shown by a new one.
pub(super) fn may_start(since_last: Option<Duration>, ended_by_itself: bool) -> bool {
    !ended_by_itself && since_last.is_none_or(|waited| waited >= BETWEEN_STARTS)
}

/// How the panel is started.
pub(crate) struct Launch {
    pub(super) program: PathBuf,
    pub(super) arguments: Vec<OsString>,
    /// The display whose authority file the panel is told, when this window inherited none.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(super) without_authority: Option<OsString>,
}

impl Launch {
    /// The window program itself as the panel `command` names, drawn with `renderer`; `None`
    /// where no panel can stand: on another system, in a session with no X display, or when this
    /// program cannot say where it is.
    pub(crate) fn here(renderer: Renderer, command: &str) -> Option<Self> {
        let given = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
        let display = given("DISPLAY")?;
        if !cfg!(target_os = "linux") {
            return None;
        }
        Some(Self {
            program: std::env::current_exe().ok()?,
            arguments: vec![
                "--renderer".into(),
                renderer.argument().into(),
                command.into(),
            ],
            without_authority: given("XAUTHORITY").is_none().then_some(display),
        })
    }

    /// A program in the panel's place: a shell that runs `script` with the window's pipes.
    #[cfg(all(test, unix))]
    pub(crate) fn stand_in(script: &str) -> Self {
        Self {
            program: "/bin/sh".into(),
            arguments: vec!["-c".into(), script.into()],
            without_authority: None,
        }
    }
}

/// A started panel. Dropping it stops the panel.
struct Panel<F: Wire> {
    child: Option<Child>,
    started: Instant,
    /// Lines for the panel, written by a thread of their own: the window never waits on the pipe.
    frames: SyncSender<String>,
    answers: Receiver<F::Answer>,
    /// The frame the panel was last handed.
    shown: Option<F>,
}

impl<F: Wire> Panel<F> {
    fn start(launch: &Launch, wake: &Wake) -> std::io::Result<Self> {
        let mut command = Command::new(&launch.program);
        command
            .args(&launch.arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            // Through the X server, where a program may place its own window: see the module's words.
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET");
        // Asked at every start: the session's server may have started, or changed, since the last.
        #[cfg(target_os = "linux")]
        if let Some(authority) = launch
            .without_authority
            .as_deref()
            .and_then(super::x_authority::authority_file)
        {
            command.env("XAUTHORITY", authority);
        }
        let mut child = command.spawn()?;
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let (frames, queued) = sync_channel::<String>(1);
        let (heard, answers) = sync_channel(ANSWERS);
        // From here the panel is stopped with what holds it, whatever else fails.
        let panel = Self {
            child: Some(child),
            started: Instant::now(),
            frames,
            answers,
            shown: None,
        };
        let (Some(mut input), Some(output)) = (input, output) else {
            return Err(std::io::Error::other("the panel has no pipes"));
        };
        std::thread::Builder::new()
            .name("panel-out".into())
            .spawn(move || {
                for line in queued {
                    if writeln!(input, "{line}")
                        .and_then(|()| input.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })?;
        let wake = wake.clone();
        std::thread::Builder::new()
            .name("panel-in".into())
            .spawn(move || {
                let mut output = BufReader::new(output);
                let mut refused = 0;
                while let Some(line) = read_line(&mut output, F::MOST_ANSWER) {
                    match F::read_answer(&line) {
                        // A window that is busy finds the last of what passes, and everything else the person did:
                        // this thread waits for room, and the panel's pipe holds what comes meanwhile.
                        Some(answer) if F::passes(&answer) => {
                            if heard.try_send(answer).is_ok() {
                                wake();
                            }
                        }
                        Some(answer) => {
                            if heard.send(answer).is_err() {
                                break;
                            }
                            wake();
                        }
                        None => {
                            refused += 1;
                            if refused > MOST_REFUSED {
                                break;
                            }
                        }
                    }
                }
                drop(heard);
                // It ended, or stopped making sense: the window looks at it again.
                wake();
            })?;
        Ok(panel)
    }

    fn ended(&mut self) -> bool {
        self.child
            .as_mut()
            .is_none_or(|child| !matches!(child.try_wait(), Ok(None)))
    }

    /// Hands the panel `frame` unless it has it; `again` is set when it was too busy to take it.
    fn offer(&mut self, frame: &F, again: &mut Option<Duration>) {
        if self.shown.as_ref() == Some(frame) {
            return;
        }
        let Some(line) = frame.line() else {
            return;
        };
        match self.frames.try_send(line) {
            Ok(()) => self.shown = Some(frame.clone()),
            Err(TrySendError::Full(_)) => *again = Some(OFFER_AGAIN),
            // Its pipe is closed: the panel is ending, and the next look finds it ended.
            Err(TrySendError::Disconnected(_)) => {}
        }
    }

    /// Takes what the person did since the last look; false when the panel is no longer heard. An
    /// answer counts only when the frame the panel was shown allows it.
    fn hear(&mut self, answers: &mut Vec<F::Answer>) -> bool {
        for _ in 0..ANSWERS {
            match self.answers.try_recv() {
                Ok(answer) => {
                    if self
                        .shown
                        .as_ref()
                        .is_some_and(|frame| frame.can_answer(&answer))
                    {
                        answers.push(answer);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
        true
    }
}

impl<F: Wire> Drop for Panel<F> {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = child.kill();
        // Its end is waited for on a thread of its own, so the window never waits for it.
        if !matches!(child.try_wait(), Ok(Some(_))) {
            let _ = std::thread::Builder::new()
                .name("panel-end".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
    }
}

/// What one look at the panel leaves the window to do.
pub(crate) struct Step<A> {
    /// What the person did in the panel since the last look.
    pub answers: Vec<A>,
    /// When to look again although nothing else changes.
    pub again: Option<Duration>,
}

impl<A> Default for Step<A> {
    fn default() -> Self {
        Self {
            answers: Vec::new(),
            again: None,
        }
    }
}

/// Keeps the panel up exactly while it is wanted.
pub(crate) struct Follower<F: Wire> {
    wake: Wake,
    panel: Option<Panel<F>>,
    pub(super) last_start: Option<Instant>,
    pub(super) ended_by_itself: bool,
    pub(super) failures: u8,
}

impl<F: Wire> Follower<F> {
    /// `wake` is called, from another thread, when the panel answered or ended.
    pub(crate) fn new(wake: Wake) -> Self {
        Self {
            wake,
            panel: None,
            last_start: None,
            ended_by_itself: false,
            failures: 0,
        }
    }

    /// One look. `frame` is what reaches outside now, if anything does; the panel shows it while
    /// the window is not in front, and is stopped otherwise. `launch` is `None` where no panel
    /// can stand. Never waits: the panel is written to, read and ended on threads of their own.
    pub(crate) fn follow(
        &mut self,
        frame: Option<&F>,
        window_in_front: bool,
        launch: Option<&Launch>,
    ) -> Step<F::Answer> {
        let mut step = Step::default();
        // A panel that ended by itself (it could not draw, its display went, the system closed
        // it) is not one that is shown.
        if self.panel.as_mut().is_some_and(Panel::ended) {
            self.failed();
        }
        if frame.is_none() {
            self.ended_by_itself = false;
        }
        match (frame.filter(|_| !window_in_front), self.panel.as_mut()) {
            (Some(frame), Some(panel)) => panel.offer(frame, &mut step.again),
            (Some(frame), None) if self.failures < MOST_FAILURES => {
                let since_last = self.last_start.map(|at| at.elapsed());
                if !may_start(since_last, self.ended_by_itself) {
                    // Too soon after the last start: the window looks again when it may.
                    if !self.ended_by_itself {
                        step.again = since_last.map(|waited| BETWEEN_STARTS.saturating_sub(waited));
                    }
                } else if let Some(launch) = launch {
                    self.last_start = Some(Instant::now());
                    match Panel::start(launch, &self.wake) {
                        Ok(mut panel) => {
                            panel.offer(frame, &mut step.again);
                            self.panel = Some(panel);
                        }
                        Err(_) => self.failed(),
                    }
                }
            }
            // Panels kept ending by themselves: none is started any more.
            (Some(_), None) => {}
            (None, Some(panel)) => {
                if panel.started.elapsed() >= PROVEN_AFTER {
                    self.failures = 0;
                }
                self.panel = None;
            }
            (None, None) => {}
        }
        if self
            .panel
            .as_mut()
            .is_some_and(|panel| !panel.hear(&mut step.answers))
        {
            self.failed();
        }
        step
    }

    /// What the panel was last handed, while it is up.
    pub(crate) fn shown(&self) -> Option<&F> {
        self.panel.as_ref()?.shown.as_ref()
    }

    fn failed(&mut self) {
        self.panel = None;
        self.ended_by_itself = true;
        self.failures = self.failures.saturating_add(1);
    }

    #[cfg(test)]
    pub(crate) fn up(&self) -> bool {
        self.panel.is_some()
    }
}
