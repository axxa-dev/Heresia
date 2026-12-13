//! The announcement outside the window, on a desktop.
//!
//! A notice whose sender asked for it to reach outside (`heresia_api::api::Reach::Outside`) is
//! announced by the window while the window is in front. Behind another window, minimised or on
//! another workspace, nobody saw it. It is shown then in a small panel at the edge of the screen,
//! with the card the window draws and the same cross.
//!
//! WHO DRAWS IT. The window program, started a second time by the window with
//! [`heresia_app::NOTICE_PANEL`]: it holds no profile, reads no file and talks to nobody but the
//! window that started it, over its own two pipes. The window hands it what to show ([`Frame`])
//! and takes back what the person did there ([`Answer`]). It is the window's child, so it never
//! outlives the window, and the desktop owner knows nothing of it.
//!
//! WHEN. An announcement reaches outside, and the window is not in front ([`Follower::follow`]).
//! The window starts the panel when that becomes true and stops it when it becomes false; the
//! panel never decides for itself. A notice that stays listed does not hold the panel up: the
//! panel follows the announcement, and what is kept is read in the window.
//!
//! WHERE. Linux only: a panel is placed by the program, which a Wayland compositor does not allow
//! a client to do, so it is drawn through the X server (the one Wayland sessions run for older
//! programs). A session with no X display has no panel; the notice is still in the window. A
//! window that inherited the display but no `XAUTHORITY` gives its panel the authority file of
//! this person's own server (`super::x_authority`), which would otherwise refuse it.
use super::{Workbench, notifications};
use crate::config::{NoticePlace, Renderer};
use heresia_api::api::Severity;
use heresia_plugins::service::Wake;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, SyncSender, TryRecvError, TrySendError, sync_channel},
    time::{Duration, Instant},
};

/// The longest line the window hands the panel: every card with the longest message, escaped,
/// and room to spare.
pub(crate) const MAX_FRAME: usize = 32 * 1024;
/// The longest line the panel hands back.
const MAX_ANSWER: usize = 128;
/// Lines of the panel that say nothing known, after which it is no longer listened to.
const MOST_REFUSED: usize = 16;
/// Answers that wait for the window; a panel that says more is not heard until they are read.
const ANSWERS: usize = 16;
/// The least time between two starts of the panel.
const BETWEEN_STARTS: Duration = Duration::from_secs(5);
/// Panels in a row that ended by themselves, after which none is started again by this window.
const MOST_FAILURES: u8 = 3;
/// How long a panel has been up when it is taken to work: one that cannot draw ends at once.
const PROVEN_AFTER: Duration = Duration::from_secs(2);
/// When a frame the panel was too busy to take is offered again.
const OFFER_AGAIN: Duration = Duration::from_millis(100);
/// The interface scales the toolkit accepts.
const SCALES: std::ops::RangeInclusive<f32> = 0.25..=5.;

/// How the panel looks: what the person chose for the window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Look {
    pub dark: bool,
    pub accent: [u8; 3],
    /// The interface scale the person chose, on top of the desktop's own.
    pub scale: f32,
    /// The size of text relative to the interface scale.
    pub text: f32,
    pub reduce_motion: bool,
    /// The edge of the screen the person chose for it.
    pub place: NoticePlace,
}

/// One announcement as the panel draws it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Card {
    pub id: u64,
    pub source: String,
    pub message: String,
    pub severity: Severity,
    pub count: u32,
}

/// Everything the panel shows, whole each time: nothing of an earlier frame is kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Frame {
    pub look: Look,
    /// Newest first.
    pub cards: Vec<Card>,
}

impl Frame {
    /// What reaches outside now; `None` while no announcement does.
    pub(crate) fn of(app: &Workbench) -> Option<Self> {
        let cards: Vec<Card> = app
            .notifications
            .outside()
            .map(|notice| Card {
                id: notice.id,
                source: notice.source.label().to_owned(),
                message: notice.message.clone(),
                severity: notice.severity,
                count: notice.count,
            })
            .collect();
        if cards.is_empty() {
            return None;
        }
        let config = &app.config;
        let text = if config.scale_text_separately {
            config.text_scale / config.scale
        } else {
            1.
        };
        Some(Self {
            look: Look {
                dark: config.dark,
                accent: config.accent,
                scale: config.scale,
                text,
                reduce_motion: config.reduce_motion,
                place: config.notice_place,
            },
            cards,
        })
    }

    /// One line for the pipe; `None` when it would be longer than the panel reads.
    fn line(&self) -> Option<String> {
        serde_json::to_string(self)
            .ok()
            .filter(|line| line.len() <= MAX_FRAME)
    }

    /// What a line of the window says; `None` for anything the window could not have sent. A
    /// scale outside what the toolkit accepts is brought inside it, so that the panel's size is
    /// worked out with the scale it is drawn at.
    pub(crate) fn read(line: &str) -> Option<Self> {
        let mut frame: Self = serde_json::from_str(line).ok()?;
        let look = &mut frame.look;
        let sound = |value: f32| value.is_finite() && value > 0.;
        if !sound(look.scale) || !sound(look.text) || frame.cards.len() > notifications::OUTSIDE {
            return None;
        }
        look.scale = look.scale.clamp(*SCALES.start(), *SCALES.end());
        look.text = look.text.clamp(*SCALES.start(), *SCALES.end());
        Some(frame)
    }
}

/// What the person did in the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum Answer {
    /// The cross of one card: the notice is removed, as it is by the cross in the window.
    Dismiss { id: u64 },
    /// A press on a card: the window comes forward.
    Open,
}

impl Answer {
    /// One line for the pipe.
    pub(crate) fn line(self) -> String {
        serde_json::to_string(&self).unwrap_or_default()
    }

    fn read(line: &str) -> Option<Self> {
        serde_json::from_str(line).ok()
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

/// Where a panel of size `panel` stands on a screen, as its top left corner in the desktop's
/// pixels. `screen` is the screen's top left corner and its size; `margin` what is kept clear
/// between the panel and the edge it stands at. At the top and the bottom it is centred across;
/// at a side it is centred down. A panel larger than the screen, or a margin larger than what is
/// left, never puts it off the screen: it is kept inside, flush with the top left when it does
/// not fit at all.
pub(crate) fn origin(
    place: NoticePlace,
    screen: ((i32, i32), (u32, u32)),
    panel: (u32, u32),
    margin: u32,
) -> (i32, i32) {
    let ((left, top), (width, height)) = screen;
    // What is left over in each direction: nothing when the panel does not fit.
    let (across, down) = (
        width.saturating_sub(panel.0),
        height.saturating_sub(panel.1),
    );
    let (near_x, near_y) = (margin.min(across), margin.min(down));
    let (x, y) = match place {
        NoticePlace::Top => (across / 2, near_y),
        NoticePlace::Bottom => (across / 2, down - near_y),
        NoticePlace::Left => (near_x, down / 2),
        NoticePlace::Right => (across - near_x, down / 2),
    };
    (
        left.saturating_add_unsigned(x),
        top.saturating_add_unsigned(y),
    )
}

/// Whether the panel may be started now. Not within [`BETWEEN_STARTS`] of the last start, and not
/// again after one ended by itself while the same announcements are on: a panel that cannot draw
/// (no display it may use, a renderer that does not start) ends at once, and each start of it is
/// one more program started for nothing. What is announced next is shown by a new one.
fn may_start(since_last: Option<Duration>, ended_by_itself: bool) -> bool {
    !ended_by_itself && since_last.is_none_or(|waited| waited >= BETWEEN_STARTS)
}

/// How the panel is started.
pub(crate) struct Launch {
    program: PathBuf,
    arguments: Vec<OsString>,
    /// The display whose authority file the panel is told, when this window inherited none.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    without_authority: Option<OsString>,
}

impl Launch {
    /// The window program itself as the panel, drawn with `renderer`; `None` where no panel can
    /// stand: on another system, in a session with no X display, or when this program cannot say
    /// where it is.
    pub(crate) fn here(renderer: Renderer) -> Option<Self> {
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
                heresia_app::NOTICE_PANEL.into(),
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
struct Panel {
    child: Option<Child>,
    started: Instant,
    /// Lines for the panel, written by a thread of their own: the window never waits on the pipe.
    frames: SyncSender<String>,
    answers: Receiver<Answer>,
    /// The frame the panel was last handed.
    shown: Option<Frame>,
}

impl Panel {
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
            .name("notice-panel-out".into())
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
            .name("notice-panel-in".into())
            .spawn(move || {
                let mut output = BufReader::new(output);
                let mut refused = 0;
                while let Some(line) = read_line(&mut output, MAX_ANSWER) {
                    match Answer::read(&line) {
                        // An answer there is no room for is not kept: the person can give it again.
                        Some(answer) => {
                            if heard.try_send(answer).is_ok() {
                                wake();
                            }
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
    fn offer(&mut self, frame: &Frame, again: &mut Option<Duration>) {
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

    /// Takes what the person did since the last look; false when the panel is no longer heard. A
    /// cross counts only for a card the panel was shown.
    fn hear(&mut self, answers: &mut Vec<Answer>) -> bool {
        for _ in 0..ANSWERS {
            match self.answers.try_recv() {
                Ok(Answer::Dismiss { id }) => {
                    let shown = self.shown.as_ref();
                    if shown.is_some_and(|frame| frame.cards.iter().any(|card| card.id == id)) {
                        answers.push(Answer::Dismiss { id });
                    }
                }
                Ok(Answer::Open) => answers.push(Answer::Open),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
        true
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = child.kill();
        // Its end is waited for on a thread of its own, so the window never waits for it.
        if !matches!(child.try_wait(), Ok(Some(_))) {
            let _ = std::thread::Builder::new()
                .name("notice-panel-end".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
    }
}

/// What one look at the panel leaves the window to do.
#[derive(Default)]
pub(crate) struct Step {
    /// What the person did in the panel since the last look.
    pub answers: Vec<Answer>,
    /// When to look again although nothing else changes.
    pub again: Option<Duration>,
}

/// Keeps the panel up exactly while it is wanted.
pub(crate) struct Follower {
    wake: Wake,
    panel: Option<Panel>,
    last_start: Option<Instant>,
    ended_by_itself: bool,
    failures: u8,
}

impl Follower {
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
        frame: Option<&Frame>,
        window_in_front: bool,
        launch: Option<&Launch>,
    ) -> Step {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Services, config::Config};
    use heresia_api::api::{Lifetime, Reach};

    fn look() -> Look {
        Look {
            dark: true,
            accent: [10, 132, 255],
            scale: 1.,
            text: 1.,
            reduce_motion: false,
            place: NoticePlace::Bottom,
        }
    }

    fn card(id: u64) -> Card {
        Card {
            id,
            source: "Probe".into(),
            message: format!("Notice {id}"),
            severity: Severity::Warning,
            count: 1,
        }
    }

    fn frame(ids: &[u64]) -> Frame {
        Frame {
            look: look(),
            cards: ids.iter().copied().map(card).collect(),
        }
    }

    fn workbench() -> Workbench {
        Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services::default(),
            None,
        )
    }

    fn extension() -> notifications::Source {
        notifications::Source::Extension {
            id: "probe".into(),
            generation: 1,
            label: "Probe".into(),
        }
    }

    fn post(app: &mut Workbench, message: &str, reach: Reach, now: Instant) {
        app.notifications.post(
            extension(),
            message.into(),
            Severity::Info,
            Lifetime::Permanent,
            reach,
            now,
        );
    }

    #[test]
    fn only_announcements_that_reach_outside_are_framed_newest_first_with_the_windows_look() {
        let mut app = workbench();
        let now = Instant::now();
        assert!(Frame::of(&app).is_none(), "nothing is announced");
        post(&mut app, "Inside", Reach::Inside, now);
        assert!(
            Frame::of(&app).is_none(),
            "an announcement for the window only"
        );
        post(&mut app, "First", Reach::Outside, now);
        post(&mut app, "Second", Reach::Outside, now);
        app.config.dark = false;
        app.config.accent = [1, 2, 3];
        app.config.scale = 1.5;
        app.config.scale_text_separately = true;
        app.config.text_scale = 3.;
        app.config.reduce_motion = true;
        app.config.notice_place = NoticePlace::Left;
        let frame = Frame::of(&app).expect("two reach outside");
        let said: Vec<_> = frame
            .cards
            .iter()
            .map(|card| (card.source.as_str(), card.message.as_str(), card.count))
            .collect();
        assert_eq!(said, [("Probe", "Second", 1), ("Probe", "First", 1)]);
        assert_eq!(
            frame.look,
            Look {
                dark: false,
                accent: [1, 2, 3],
                scale: 1.5,
                text: 2.,
                reduce_motion: true,
                place: NoticePlace::Left,
            }
        );
    }

    #[test]
    fn a_kept_notice_leaves_the_frame_with_its_announcement_and_a_repeat_brings_it_back() {
        let mut app = workbench();
        let now = Instant::now();
        post(&mut app, "Disk is failing", Reach::Outside, now);
        let later = now + Duration::from_secs(8);
        app.notifications.tick(later, |_, _| true);
        assert_eq!(app.notifications.entries().len(), 1, "it stays listed");
        assert!(
            Frame::of(&app).is_none(),
            "what is kept is read in the window"
        );
        post(&mut app, "Disk is failing", Reach::Outside, later);
        let frame = Frame::of(&app).expect("announced again");
        assert_eq!(frame.cards[0].count, 2);
        // Reach belongs to the announcement: the same words said for the window only stay there.
        post(&mut app, "Disk is failing", Reach::Inside, later);
        assert!(Frame::of(&app).is_none());
    }

    #[test]
    fn no_more_cards_reach_outside_than_the_panel_shows() {
        let mut app = workbench();
        let now = Instant::now();
        for number in 0..5 {
            post(&mut app, &format!("Notice {number}"), Reach::Outside, now);
        }
        let frame = Frame::of(&app).expect("announcements reach outside");
        let said: Vec<_> = frame
            .cards
            .iter()
            .map(|card| card.message.as_str())
            .collect();
        assert_eq!(said, ["Notice 4", "Notice 3", "Notice 2"]);
    }

    #[test]
    fn a_frame_is_one_line_that_reads_back_and_the_longest_one_fits() {
        let sent = frame(&[2, 1]);
        let line = sent.line().expect("a line");
        assert!(!line.contains('\n'));
        assert_eq!(Frame::read(&line), Some(sent));
        // The longest messages the API admits, every character of them escaped.
        let longest = Frame {
            look: look(),
            cards: (0..notifications::OUTSIDE as u64)
                .map(|id| Card {
                    message: "\"".repeat(1024),
                    source: "\\".repeat(64),
                    ..card(id)
                })
                .collect(),
        };
        let line = longest.line().expect("the longest frame fits");
        assert_eq!(Frame::read(&line), Some(longest));
    }

    #[test]
    fn a_line_the_window_could_not_have_sent_is_not_a_frame() {
        let line = frame(&[1]).line().unwrap();
        for bad in [
            String::new(),
            "{}".into(),
            "not json".into(),
            line.replace("\"dark\":true", "\"dark\":true,\"more\":1"),
            line.replace("\"scale\":1.0", "\"scale\":0.0"),
            line.replace("\"scale\":1.0", "\"scale\":-2.0"),
            line.replace("\"text\":1.0", "\"text\":null"),
            line.replace("\"count\":1", "\"count\":-1"),
            line.replace("\"severity\":\"warning\"", "\"severity\":\"loud\""),
            frame(&[1, 2, 3, 4]).line().unwrap(),
        ] {
            assert_eq!(Frame::read(&bad), None, "{bad}");
        }
        // A scale beyond what the toolkit draws at is brought inside it.
        let huge = Frame::read(&line.replace("\"scale\":1.0", "\"scale\":40.0")).unwrap();
        assert_eq!(huge.look.scale, 5.);
    }

    #[test]
    fn answers_are_two_short_words_and_nothing_else_is_one() {
        assert_eq!(Answer::Open.line(), r#""open""#);
        assert_eq!(Answer::Dismiss { id: 7 }.line(), r#"{"dismiss":{"id":7}}"#);
        for answer in [Answer::Open, Answer::Dismiss { id: u64::MAX }] {
            assert!(answer.line().len() <= MAX_ANSWER);
            assert_eq!(Answer::read(&answer.line()), Some(answer));
        }
        for bad in [
            "",
            "open",
            r#""close""#,
            r#"{"dismiss":{}}"#,
            r#"{"dismiss":{"id":-1}}"#,
            r#"{"dismiss":{"id":1,"all":true}}"#,
            r#"{"open":{}}"#,
        ] {
            assert_eq!(Answer::read(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_line_is_read_whole_within_its_length_or_not_at_all() {
        let mut input = std::io::Cursor::new(b"one\ntwo\n\nlast".to_vec());
        assert_eq!(read_line(&mut input, 8).as_deref(), Some("one"));
        assert_eq!(read_line(&mut input, 3).as_deref(), Some("two"));
        assert_eq!(read_line(&mut input, 8).as_deref(), Some(""));
        assert_eq!(read_line(&mut input, 8), None, "no end of line");
        assert_eq!(read_line(&mut input, 8), None, "nothing left");
        let mut long = std::io::Cursor::new(b"12345\nnext\n".to_vec());
        assert_eq!(read_line(&mut long, 4), None, "longer than allowed");
        let mut not_text = std::io::Cursor::new(vec![0xff, 0xfe, b'\n']);
        assert_eq!(read_line(&mut not_text, 8), None);
    }

    #[test]
    fn the_panel_stands_at_the_edge_the_person_chose_and_never_off_the_screen() {
        use NoticePlace::{Bottom, Left, Right, Top};
        let screen = ((1920, 0), (2560, 1440));
        let panel = (330, 80);
        let centred = 1920 + (2560 - 330) / 2;
        assert_eq!(origin(Top, screen, panel, 56), (centred, 56));
        assert_eq!(origin(Bottom, screen, panel, 56), (centred, 1440 - 80 - 56));
        assert_eq!(
            origin(Left, screen, panel, 16),
            (1920 + 16, (1440 - 80) / 2)
        );
        assert_eq!(
            origin(Right, screen, panel, 16),
            (1920 + 2560 - 330 - 16, (1440 - 80) / 2)
        );
        // Taller, it grows away from its edge.
        assert_eq!(origin(Bottom, screen, (330, 240), 56).1, 1440 - 240 - 56);
        // Too little room for the margin, then for the panel itself.
        let small = ((0, 0), (340, 100));
        assert_eq!(origin(Top, small, panel, 56), (5, 20));
        assert_eq!(origin(Bottom, small, panel, 56), (5, 0));
        assert_eq!(origin(Right, small, panel, 16), (0, 10));
        for place in [Top, Bottom, Left, Right] {
            assert_eq!(
                origin(place, ((-800, 30), (300, 60)), panel, 56),
                (-800, 30)
            );
        }
    }

    #[test]
    fn a_panel_is_not_started_again_at_once_nor_after_it_ended_by_itself() {
        assert!(may_start(None, false));
        assert!(!may_start(Some(Duration::from_secs(1)), false));
        assert!(may_start(Some(BETWEEN_STARTS), false));
        assert!(
            !may_start(Some(BETWEEN_STARTS * 10), true),
            "one that ended by itself waits for the next announcement"
        );
        assert!(!may_start(None, true));
    }

    /// The follower with a real program in the panel's place.
    #[cfg(unix)]
    mod with_a_program {
        use super::*;
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        fn stand_in(script: &str) -> Launch {
            Launch::stand_in(script)
        }

        fn counting_wake() -> (Wake, Arc<AtomicUsize>) {
            let count = Arc::new(AtomicUsize::new(0));
            let counted = count.clone();
            let wake: Wake = Arc::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
            });
            (wake, count)
        }

        /// Looks until `done` says so, as the window does on every wake.
        fn look_until(
            follower: &mut Follower,
            frame: Option<&Frame>,
            launch: &Launch,
            mut done: impl FnMut(&Follower, &Step) -> bool,
        ) -> Vec<Answer> {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut answers = Vec::new();
            loop {
                let step = follower.follow(frame, false, Some(launch));
                let finished = done(follower, &step);
                answers.extend(step.answers);
                if finished {
                    return answers;
                }
                assert!(Instant::now() < deadline, "the panel did not get there");
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        #[test]
        fn the_panel_is_up_only_while_an_announcement_reaches_outside_and_the_window_is_behind() {
            let (wake, _) = counting_wake();
            let launch = stand_in("while IFS= read -r line; do :; done");
            let mut follower = Follower::new(wake);
            let shown = frame(&[1]);
            follower.follow(None, false, Some(&launch));
            assert!(!follower.up(), "nothing reaches outside");
            follower.follow(Some(&shown), true, Some(&launch));
            assert!(!follower.up(), "the window shows it itself");
            follower.follow(Some(&shown), false, None);
            assert!(!follower.up(), "no panel can stand here");
            follower.follow(Some(&shown), false, Some(&launch));
            assert!(follower.up());
            follower.follow(Some(&shown), true, Some(&launch));
            assert!(!follower.up(), "the window came forward");
            // Not started again at once: the window is told when to look again instead.
            let step = follower.follow(Some(&shown), false, Some(&launch));
            assert!(!follower.up());
            assert!(step.again.is_some_and(|wait| wait <= BETWEEN_STARTS));
        }

        #[test]
        fn the_panel_is_handed_each_frame_once_and_its_answers_come_back() {
            let (wake, woken) = counting_wake();
            // Says for every frame it is handed which card to remove: the first of that frame.
            let launch = stand_in(
                r#"while IFS= read -r line; do
                    id=${line##*\"cards\":\[\{\"id\":}
                    printf '{"dismiss":{"id":%s}}\n"open"\n' "${id%%,*}"
                done"#,
            );
            let mut follower = Follower::new(wake);
            let first = frame(&[4, 3]);
            let answers = look_until(&mut follower, Some(&first), &launch, |_, step| {
                step.answers.contains(&Answer::Open)
            });
            assert_eq!(answers, [Answer::Dismiss { id: 4 }, Answer::Open]);
            assert!(
                woken.load(Ordering::SeqCst) > 0,
                "an answer wakes the window"
            );
            // The same frame is not handed again, so nothing more is answered.
            std::thread::sleep(Duration::from_millis(150));
            assert!(
                follower
                    .follow(Some(&first), false, Some(&launch))
                    .answers
                    .is_empty()
            );
            let second = frame(&[3]);
            let answers = look_until(&mut follower, Some(&second), &launch, |_, step| {
                step.answers.contains(&Answer::Open)
            });
            assert_eq!(answers, [Answer::Dismiss { id: 3 }, Answer::Open]);
        }

        #[test]
        fn a_cross_for_a_card_the_panel_was_never_shown_and_words_it_made_up_are_not_heard() {
            let (wake, _) = counting_wake();
            let launch = stand_in(
                r#"IFS= read -r line
                   printf '%s\n' '{"dismiss":{"id":99}}' 'clear everything' '{"dismiss":{"id":1}}'
                   while IFS= read -r line; do :; done"#,
            );
            let mut follower = Follower::new(wake);
            let shown = frame(&[1]);
            let answers = look_until(&mut follower, Some(&shown), &launch, |_, step| {
                !step.answers.is_empty()
            });
            assert_eq!(answers, [Answer::Dismiss { id: 1 }]);
            assert!(follower.up(), "one unknown line does not end it");
        }

        #[test]
        fn a_panel_that_talks_nonsense_is_stopped_and_not_started_again_for_the_same_announcement()
        {
            let (wake, _) = counting_wake();
            let launch = stand_in("while :; do echo nonsense; done");
            let mut follower = Follower::new(wake);
            let shown = frame(&[1]);
            let answers = look_until(&mut follower, Some(&shown), &launch, |follower, _| {
                !follower.up()
            });
            assert!(answers.is_empty());
            assert!(follower.ended_by_itself);
            follower.last_start = None;
            follower.follow(Some(&shown), false, Some(&launch));
            assert!(!follower.up(), "the same announcement is not tried again");
        }

        /// Asks this person's own running session, so it is run by hand on a desktop
        /// (`--ignored`): a window that inherited the display but no authority still gives its
        /// panel the session server's own file.
        #[cfg(target_os = "linux")]
        #[test]
        #[ignore = "asks the live desktop session for its X server's authority file"]
        fn a_panel_started_without_an_inherited_authority_is_told_the_sessions_own() {
            let display = std::env::var_os("DISPLAY").expect("a desktop session with an X display");
            let (wake, _) = counting_wake();
            // Says it was pressed only when it was told a file that is there.
            let launch = Launch {
                without_authority: Some(display),
                ..stand_in(
                    r#"IFS= read -r line
                       [ -f "$XAUTHORITY" ] && [ -r "$XAUTHORITY" ] && printf '"open"\n'
                       while IFS= read -r line; do :; done"#,
                )
            };
            let mut follower = Follower::new(wake);
            let shown = frame(&[1]);
            let answers = look_until(&mut follower, Some(&shown), &launch, |follower, step| {
                !step.answers.is_empty() || !follower.up()
            });
            assert_eq!(
                answers,
                [Answer::Open],
                "the panel was told no authority file"
            );
        }

        #[test]
        fn a_panel_that_ends_by_itself_waits_for_the_next_announcement_and_three_in_a_row_end_it() {
            let (wake, woken) = counting_wake();
            let launch = stand_in("exit 3");
            let mut follower = Follower::new(wake);
            let shown = frame(&[1]);
            for attempt in 1..=MOST_FAILURES {
                // The next announcement, long enough after the last start.
                follower.follow(None, false, Some(&launch));
                follower.last_start = None;
                follower.follow(Some(&shown), false, Some(&launch));
                look_until(&mut follower, Some(&shown), &launch, |follower, _| {
                    !follower.up()
                });
                assert_eq!(follower.failures, attempt);
                follower.last_start = None;
                follower.follow(Some(&shown), false, Some(&launch));
                assert!(!follower.up(), "not again for what is still announced");
            }
            assert!(woken.load(Ordering::SeqCst) > 0, "its end wakes the window");
            follower.follow(None, false, Some(&launch));
            follower.last_start = None;
            follower.follow(Some(&shown), false, Some(&launch));
            assert!(!follower.up(), "no panel is started any more");
            // A program that is not there fails the same way, without a panel ever being up.
            let mut follower = Follower::new(Arc::new(|| {}));
            let missing = Launch {
                program: "/nonexistent/heresia-notice-panel".into(),
                arguments: Vec::new(),
                without_authority: None,
            };
            follower.follow(Some(&shown), false, Some(&missing));
            assert!(!follower.up());
            assert_eq!(follower.failures, 1);
        }
    }
}
