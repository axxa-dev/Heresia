//! The announcement outside the window, on a desktop.
//!
//! A notice whose sender asked for it to reach outside (`heresia_api::api::Reach::Outside`) is
//! announced by the window while the window is in front. Behind another window, minimised or on
//! another workspace, nobody saw it. It is shown then in a small panel at the edge of the screen,
//! with the card the window draws and the same cross.
//!
//! WHO DRAWS IT. The window program, started a second time by the window with
//! [`heresia_app::NOTICE_PANEL`], as every panel of the window is (`super::panel_link`). The
//! window hands it what to show ([`Frame`]) and takes back what the person did there
//! ([`Answer`]).
//!
//! WHEN. An announcement reaches outside, and the window is not in front ([`Follower::follow`]).
//! The window starts the panel when that becomes true and stops it when it becomes false; the
//! panel never decides for itself. A notice that stays listed does not hold the panel up: the
//! panel follows the announcement, and what is kept is read in the window.
//!
//! WHERE. Where a panel can stand at all (`super::panel_link`): a session with no X display has
//! none, and the notice is still in the window.
pub(crate) use super::panel_link::Launch;
use super::{
    Workbench, notifications,
    panel_link::{self, SCALES},
};
use crate::config::NoticePlace;
use crate::locale::tr;
use heresia_api::api::Severity;
use serde::{Deserialize, Serialize};

/// The longest line the window hands the panel: every card with the longest message, escaped,
/// and room to spare.
pub(crate) const MAX_FRAME: usize = 32 * 1024;
/// The longest line the panel hands back.
const MAX_ANSWER: usize = 128;

/// How the panel looks: what the person chose for the window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Look {
    pub dark: bool,
    pub accent: [u8; 3],
    /// The colours of the theme that is worn, where it is not Heresia's own.
    #[serde(default)]
    pub colors: Option<heresia_app::themes::Colors>,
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
                source: tr(notice.source.label()).to_owned(),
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
                colors: config.theme.as_ref().map(|theme| theme.colors),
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
impl panel_link::Wire for Frame {
    type Answer = Answer;
    const MOST_ANSWER: usize = MAX_ANSWER;

    fn line(&self) -> Option<String> {
        Frame::line(self)
    }

    fn read_answer(line: &str) -> Option<Answer> {
        Answer::read(line)
    }

    /// A cross counts only for a card the panel was shown.
    fn can_answer(&self, answer: &Answer) -> bool {
        match answer {
            Answer::Dismiss { id } => self.cards.iter().any(|card| card.id == *id),
            Answer::Open => true,
        }
    }
}

/// Keeps the notification panel up exactly while it is wanted.
pub(crate) type Follower = panel_link::Follower<Frame>;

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

#[cfg(test)]
mod tests {
    use super::panel_link::{BETWEEN_STARTS, may_start};
    use heresia_plugins::service::Wake;
    type Step = super::panel_link::Step<Answer>;
    use super::panel_link::read_line;
    use super::*;
    use crate::{app::Services, config::Config};
    use heresia_api::api::{Lifetime, Reach};
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };

    fn look() -> Look {
        Look {
            dark: true,
            accent: [10, 132, 255],
            colors: None,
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
                colors: None,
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
            for attempt in 1..=crate::app::panel_link::MOST_FAILURES {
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
