//! The screen as a target: the person points at a window, and its process is shown in Apps or asked to end. While it is
//! one the window shows nothing else (`crate::window`, "pick_view"), so that nobody has to guess.
//!
//! A person who asks with the key while they are in another window means that window: it is taken as it is, and nothing
//! is left to point at. Only where the desktop does not say which one that is, the screen is made a target.
use super::lifecycle::UiEffects;
use super::notifications::Source;
use super::process_actions::PendingControl;
use super::{ProcessKey, Reply, Request, Workbench};
use crate::locale::{t, tr};
use heresia_api::api::{Lifetime, Severity};
use heresia_core::ProcessAction;
use heresia_core::window_target::{Picked, Purpose, Reach, hint};
use languages::title;
use std::time::Instant;

/// The screen while it is a target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) purpose: Purpose,
    /// Which windows a press can name, and so where it can be called off.
    pub(crate) reach: Reach,
    /// When it became one: it is one for `heresia_core::window_target::LIMIT`.
    pub(crate) since: Instant,
}

/// What the workbench keeps while the screen is a target and right after.
#[derive(Default)]
pub(crate) struct State {
    /// What the window being picked is for, from the moment it is asked for.
    pub(crate) picking: Option<Purpose>,
    /// The screen is a target now.
    pub(crate) target: Option<Target>,
    /// The screen has just become a target, or a question about ending a process waits in this window: said outside the
    /// window by the window, which knows whether it is in front.
    pub(crate) outside: Option<String>,
    /// A process to show in Apps, for the window to take: showing it scrolls the table, which is the window's.
    pub(crate) show: Option<ProcessKey>,
    /// The window is to come forward: a pick that started while it was behind ends with something to look at.
    pub(crate) raise: bool,
}

const NO_WORKER: &str = title!("Windows cannot be picked from the screen in this session.");
const NO_REACH: &str = title!("Windows cannot be picked from the screen on this desktop.");
/// The question before a process is ended is in this window, which another one may cover.
const ASKS: &str = title!("Heresia asks in its window whether to end it.");
/// GNOME names a window to its own shell alone, and its piece for that is not there yet.
const ADD_PICKER: &str = title!(
    "On GNOME only the desktop's own shell can say which window you click. Add the window picker here once, then sign out and in: from then on every window is marked under the pointer."
);
/// The piece is there and the shell has not read it yet.
const PICKER_WAITS: &str =
    title!("The window picker was added and starts with your next session: sign out and in again.");

impl Workbench {
    /// Take the window that has the keyboard, another program's: the person asked with the key while they were in it.
    /// Where the desktop does not say which one that is, the screen is made a target. A pick that waits is called off.
    pub(crate) fn take_current_window(&mut self, ui: &impl UiEffects, purpose: Purpose) {
        if self.window_target.picking.is_some()
            || self.demo
            || !self.ask_target(Request::CurrentWindow(purpose))
        {
            self.pick_window(ui, purpose);
        }
    }

    fn accept_current_window(
        &mut self,
        ui: &impl UiEffects,
        purpose: Purpose,
        window: Option<Picked>,
    ) {
        // This program's own window is not one to ask about: it is where a pick begins.
        match window.filter(|window| window.key.pid != std::process::id()) {
            Some(window) => self.accept_window_picked(purpose, Ok(Some(window))),
            None if self.window_target.picking.is_none() => self.pick_window(ui, purpose),
            None => {}
        }
    }

    /// Make the screen a target. One pick at a time; a second request while one waits calls that one off. The desktop
    /// is first asked which windows it lets a press name, so that the person is told before they press.
    pub(crate) fn pick_window(&mut self, ui: &impl UiEffects, purpose: Purpose) {
        if self.give_up_window() {
            return;
        }
        if self.demo {
            self.status = t!("Demo preview: the screen is not made a target.").into();
            return;
        }
        if self.ask_target(Request::WindowReach) {
            self.window_target.picking = Some(purpose);
        } else {
            self.say_target(tr(NO_WORKER).into(), Severity::Warning);
        }
        ui.request_repaint();
    }

    /// Call off the pick that waits for a press, if one does. Where the screen is a target, a press ends it there.
    pub(crate) fn give_up_window(&mut self) -> bool {
        let waits = self.window_target.picking.is_some();
        if waits && self.window_target.target.is_none() {
            // The desktop has not said yet which windows a press names: the screen does not become a target.
            self.window_target.picking = None;
        } else if waits && let Some(client) = &self.detail_jobs {
            let _ = client.sender.try_send(Request::GiveUpWindow);
        }
        waits
    }

    /// Say something about the pick. The status line is hidden unless the person asked for it, so it is announced as
    /// well, also outside this window: the window that was pressed may be over it by then.
    pub(crate) fn say_target(&mut self, text: String, severity: Severity) {
        self.end_target_hint();
        self.notifications.post(
            Source::Application,
            text.clone(),
            severity,
            Lifetime::Temporary,
            heresia_api::api::Reach::Outside,
            Instant::now(),
        );
        self.status = text;
    }

    /// What the person was told to press is of no use once they pressed or gave up.
    fn end_target_hint(&mut self) {
        let told: Vec<u64> = self
            .notifications
            .entries()
            .iter()
            .filter(|notice| {
                notice.source == Source::Application
                    && [Reach::Desktop, Reach::Focus, Reach::X11]
                        .iter()
                        .any(|reach| notice.message == hint(*reach))
            })
            .map(|notice| notice.id)
            .collect();
        for id in told {
            self.notifications.dismiss(id);
        }
    }

    fn ask_target(&self, request: Request) -> bool {
        self.target_jobs
            .as_ref()
            .is_some_and(|client| client.sender.try_send(request).is_ok())
    }

    fn accept_window_reach(&mut self, reach: Option<Reach>) {
        // The answer to a pick that was called off, or a second one to the pick that goes on.
        if self.window_target.target.is_some() {
            return;
        }
        let Some(purpose) = self.window_target.picking else {
            return;
        };
        // Naming the windows of X11 programs alone is of little use where the desktop would name them all with a piece
        // the person can add: that is offered instead.
        let outside = &self.shortcuts.outside;
        if reach.is_none_or(|reach| reach == Reach::X11)
            && outside.picker_offer == heresia_app::shell_picker::Offer::Here
            && let Some(piece) = outside.picker.as_ref().filter(|piece| piece.supported)
        {
            let addable = piece.addable();
            self.window_target.picking = None;
            if addable {
                self.settings_open = true;
                self.settings_section = super::preferences::Section::Keyboard;
            }
            let told = if addable {
                tr(ADD_PICKER)
            } else {
                tr(PICKER_WAITS)
            };
            self.say_target(told.into(), Severity::Info);
            return;
        }
        match reach {
            Some(reach) if self.ask_target(Request::PickWindow(purpose, std::process::id())) => {
                self.window_target.target = Some(Target {
                    purpose,
                    reach,
                    since: Instant::now(),
                });
                self.window_target.outside = Some(hint(reach).into());
                self.status = hint(reach).into();
            }
            Some(_) => {
                self.window_target.picking = None;
                self.say_target(tr(NO_WORKER).into(), Severity::Warning);
            }
            None => {
                self.window_target.picking = None;
                self.say_target(tr(NO_REACH).into(), Severity::Warning);
            }
        }
    }

    /// Take what the person pressed, if they have.
    pub(crate) fn window_target_tick(&mut self, ui: &impl UiEffects) {
        if self.drain_replies(
            |app| app.target_jobs.as_ref(),
            |app, reply| match reply {
                Reply::CurrentWindow(purpose, window) => {
                    app.accept_current_window(ui, purpose, window);
                }
                Reply::WindowReach(reach) => app.accept_window_reach(reach),
                Reply::WindowPicked(purpose, result) if app.window_target.picking.is_some() => {
                    app.accept_window_picked(purpose, result);
                }
                _ => {}
            },
            |app| {
                app.target_jobs = None;
                app.window_target.target = None;
                if app.window_target.picking.take().is_some() {
                    app.say_target(tr(NO_WORKER).into(), Severity::Warning);
                }
            },
        ) {
            ui.request_repaint();
        }
    }

    fn accept_window_picked(&mut self, purpose: Purpose, result: Result<Option<Picked>, String>) {
        self.window_target.picking = None;
        self.window_target.target = None;
        self.window_target.outside = None;
        let Picked { key, title } = match result {
            Ok(Some(picked)) => picked,
            Ok(None) => {
                // The person gave up and knows it: nothing is announced.
                self.end_target_hint();
                self.status = t!("No window was picked.").into();
                return;
            }
            Err(error) => {
                self.say_target(error, Severity::Warning);
                return;
            }
        };
        self.end_target_hint();
        self.window_target.raise = true;
        let Some(name) = self
            .snapshot
            .processes
            .iter()
            .find(|process| process.key == key)
            .map(|process| process.name.clone())
        else {
            self.say_target(
                t!(
                    "That window belongs to process {pid}, which is not in the list.",
                    pid = key.pid
                ),
                Severity::Warning,
            );
            return;
        };
        let found = if title.is_empty() {
            t!(
                "That window belongs to {name} · PID {pid}.",
                name = name,
                pid = key.pid
            )
        } else {
            t!(
                "“{title}” belongs to {name} · PID {pid}.",
                title = title,
                name = name,
                pid = key.pid
            )
        };
        match purpose {
            Purpose::Identify => {
                self.say_target(found, Severity::Info);
                self.window_target.show = Some(key);
            }
            Purpose::End => {
                self.window_target.outside = Some(format!("{found} {}", tr(ASKS)));
                // Ending the process of a window somebody pointed at always asks first, with the window named.
                self.pending_group = None;
                self.pending_control = Some(PendingControl {
                    key,
                    name,
                    action: ProcessAction::ForceEnd,
                    tree: false,
                    service: self.services_of(key).first().cloned(),
                    window: Some(title),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Services, config::Config, jobs::Client};
    use std::{path::PathBuf, sync::mpsc, time::Duration};

    struct Ui;
    impl UiEffects for Ui {
        fn request_repaint_after(&self, _: Duration) {}
        fn close_popups(&self) {}
        fn clear_scale_edit(&self) {}
        fn copy_text(&self, _: String) {}
    }

    /// A process the workbench lists.
    const LISTED: ProcessKey = ProcessKey {
        pid: 1250,
        start_time: 1,
    };

    /// A workbench with a few processes listed, whose target worker is this test.
    fn workbench() -> (Workbench, mpsc::Receiver<Request>, mpsc::SyncSender<Reply>) {
        let (sender, asked) = mpsc::sync_channel(2);
        let (answers, replies) = mpsc::sync_channel(2);
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::from("/profile/settings.toml"),
            "test".into(),
            Services {
                target_jobs: Some(Client { sender, replies }),
                ..Services::default()
            },
            None,
        );
        crate::app::demo::populate(&mut app);
        app.demo = false;
        assert!(
            app.snapshot
                .processes
                .iter()
                .any(|process| process.key == LISTED && process.name == "audio-session")
        );
        (app, asked, answers)
    }

    /// What the window announces now, oldest first.
    fn announced(app: &Workbench) -> Vec<String> {
        app.notifications
            .announced()
            .map(|notice| notice.message.clone())
            .collect()
    }

    fn picked(key: ProcessKey, title: &str) -> Result<Option<Picked>, String> {
        Ok(Some(Picked {
            key,
            title: title.into(),
        }))
    }

    #[test]
    fn one_pick_is_asked_at_a_time_and_a_pressed_window_is_shown_in_apps() {
        let (mut app, asked, answers) = workbench();
        app.pick_window(&Ui, Purpose::Identify);
        assert!(matches!(asked.try_recv(), Ok(Request::WindowReach)));
        answers.send(Reply::WindowReach(Some(Reach::X11))).unwrap();
        app.window_target_tick(&Ui);
        assert!(matches!(
            asked.try_recv(),
            Ok(Request::PickWindow(Purpose::Identify, _))
        ));
        // Asked for again, whatever for, it is called off; the answer to that comes from the screen.
        app.pick_window(&Ui, Purpose::End);
        assert_eq!(app.window_target.picking, Some(Purpose::Identify));
        assert!(asked.try_recv().is_err(), "the screen is a target once");
        let target = app
            .window_target
            .target
            .expect("the window shows that it is one");
        assert_eq!(
            (target.purpose, target.reach),
            (Purpose::Identify, Reach::X11)
        );
        assert_eq!(
            (app.status.as_str(), app.window_target.outside.as_deref()),
            (hint(Reach::X11), Some(hint(Reach::X11))),
            "the person is told which windows answer before they press, wherever they look"
        );
        answers
            .send(Reply::WindowPicked(
                Purpose::Identify,
                picked(LISTED, "Mixer"),
            ))
            .unwrap();
        app.window_target_tick(&Ui);
        assert_eq!(app.window_target.show, Some(LISTED));
        assert!(app.window_target.raise);
        assert!(app.window_target.picking.is_none() && app.window_target.target.is_none());
        assert_eq!(app.window_target.outside, None);
        assert_eq!(app.status, "“Mixer” belongs to audio-session · PID 1250.");
        assert_eq!(
            announced(&app),
            ["“Mixer” belongs to audio-session · PID 1250."],
            "what was found is announced"
        );
        assert!(app.pending_control.is_none());
    }

    #[test]
    fn the_window_the_person_is_in_is_taken_as_it_is_and_nothing_is_left_to_press() {
        let (mut app, asked, answers) = workbench();
        app.take_current_window(&Ui, Purpose::Identify);
        assert!(matches!(
            asked.try_recv(),
            Ok(Request::CurrentWindow(Purpose::Identify))
        ));
        let found = picked(LISTED, "Mixer").unwrap();
        answers
            .send(Reply::CurrentWindow(Purpose::Identify, found))
            .unwrap();
        app.window_target_tick(&Ui);
        assert_eq!(app.window_target.show, Some(LISTED));
        assert_eq!(app.status, "“Mixer” belongs to audio-session · PID 1250.");
        assert!(asked.try_recv().is_err(), "the screen is no target");
        // The other command asks before it ends anything, here as after a press.
        app.take_current_window(&Ui, Purpose::End);
        let found = picked(LISTED, "Mixer").unwrap();
        answers
            .send(Reply::CurrentWindow(Purpose::End, found))
            .unwrap();
        app.window_target_tick(&Ui);
        assert_eq!(app.pending_control.clone().unwrap().key, LISTED);
        let said = app.window_target.outside.clone().unwrap();
        assert!(said.contains("“Mixer” belongs to audio-session") && said.ends_with(ASKS));
    }

    #[test]
    fn where_nobody_says_which_window_that_is_the_screen_becomes_a_target() {
        let own = ProcessKey {
            pid: std::process::id(),
            start_time: 1,
        };
        for answer in [Ok(None), picked(own, "Heresia")] {
            let (mut app, asked, answers) = workbench();
            app.take_current_window(&Ui, Purpose::Identify);
            assert!(matches!(asked.try_recv(), Ok(Request::CurrentWindow(_))));
            answers
                .send(Reply::CurrentWindow(Purpose::Identify, answer.unwrap()))
                .unwrap();
            app.window_target_tick(&Ui);
            assert!(matches!(asked.try_recv(), Ok(Request::WindowReach)));
            assert_eq!(app.window_target.picking, Some(Purpose::Identify));
            // The key again calls that off, and does not take the window the person is in.
            app.take_current_window(&Ui, Purpose::Identify);
            assert_eq!(app.window_target.picking, None);
            assert!(asked.try_recv().is_err());
            // Called off before the desktop answered, the screen does not become one after all.
            answers
                .send(Reply::WindowReach(Some(Reach::Focus)))
                .unwrap();
            app.window_target_tick(&Ui);
            assert!(asked.try_recv().is_err() && app.window_target.target.is_none());
        }
    }

    #[test]
    fn a_pick_begun_again_before_the_desktop_answered_waits_for_one_press_and_not_for_two() {
        let (mut app, asked, answers) = workbench();
        for _ in 0..3 {
            app.pick_window(&Ui, Purpose::Identify);
        }
        let questions = asked.try_iter().count();
        assert_eq!(questions, 2, "begun, called off and begun");
        for _ in 0..questions {
            answers
                .send(Reply::WindowReach(Some(Reach::Focus)))
                .unwrap();
        }
        app.window_target_tick(&Ui);
        assert_eq!(asked.try_iter().count(), 1);
        for name in ["Mixer", "Other"] {
            answers
                .send(Reply::WindowPicked(Purpose::Identify, picked(LISTED, name)))
                .unwrap();
            app.window_target_tick(&Ui);
        }
        assert_eq!(
            app.status, "“Mixer” belongs to audio-session · PID 1250.",
            "nothing is named that nobody asked for"
        );
    }

    #[test]
    fn a_gnome_desktop_that_names_no_window_offers_the_piece_that_does() {
        use heresia_app::shell_picker::{Files, Offer, Status};
        let piece = |files, enabled| Status {
            files,
            enabled,
            supported: true,
            loaded: false,
            note: String::new(),
        };
        let asks = |piece: Status, reach| {
            let (mut app, asked, answers) = workbench();
            app.shortcuts.outside.picker_offer = Offer::Here;
            app.shortcuts.outside.picker = Some(piece);
            app.pick_window(&Ui, Purpose::Identify);
            assert!(matches!(asked.try_recv(), Ok(Request::WindowReach)));
            answers.send(Reply::WindowReach(reach)).unwrap();
            app.window_target_tick(&Ui);
            let picks = matches!(asked.try_recv(), Ok(Request::PickWindow(..)));
            (picks, app.settings_open, announced(&app))
        };
        // Not added: Settings opens where it is, and says why. Nothing on the screen waits for a press.
        for reach in [Some(Reach::X11), None] {
            let said = asks(piece(Files::Absent, false), reach);
            assert_eq!(said, (false, true, vec![ADD_PICKER.to_owned()]));
        }
        // Added, and the session is still the old one.
        let said = asks(piece(Files::Current, true), Some(Reach::X11));
        assert_eq!(said, (false, false, vec![PICKER_WAITS.to_owned()]));
        // A shell that says which window has the keyboard names every window as it is.
        let said = asks(piece(Files::Absent, false), Some(Reach::Focus));
        assert_eq!(said, (true, false, Vec::new()));
    }

    #[test]
    fn ending_a_pressed_window_always_asks_first_and_names_the_window() {
        let (mut app, asked, answers) = workbench();
        app.pick_window(&Ui, Purpose::End);
        answers
            .send(Reply::WindowReach(Some(Reach::Desktop)))
            .unwrap();
        app.window_target_tick(&Ui);
        assert_eq!(app.window_target.target.unwrap().purpose, Purpose::End);
        answers
            .send(Reply::WindowPicked(Purpose::End, picked(LISTED, "Mixer")))
            .unwrap();
        app.window_target_tick(&Ui);
        let pending = app.pending_control.clone().expect("the question is shown");
        assert_eq!(pending.key, LISTED);
        assert_eq!(pending.action, ProcessAction::ForceEnd);
        assert_eq!(pending.window.as_deref(), Some("Mixer"));
        assert!(announced(&app).is_empty(), "the question is what is shown");
        assert!(app.window_target.show.is_none());
        assert!(matches!(
            asked.try_iter().last(),
            Some(Request::PickWindow(Purpose::End, _))
        ));
        app.resolve_process_confirmation(false);
        assert!(app.pending_control.is_none(), "refusing ends nothing");
    }

    #[test]
    fn giving_up_an_error_and_an_unlisted_process_end_and_show_nothing() {
        let (mut app, asked, answers) = workbench();
        let stranger = ProcessKey {
            pid: 9,
            start_time: 1,
        };
        for (reply, status) in [
            (Ok(None), "No window was picked."),
            (
                Err("That is not a window.".to_owned()),
                "That is not a window.",
            ),
            (
                picked(stranger, ""),
                "That window belongs to process 9, which is not in the list.",
            ),
        ] {
            app.pick_window(&Ui, Purpose::End);
            assert!(matches!(asked.try_recv(), Ok(Request::WindowReach)));
            answers
                .send(Reply::WindowPicked(Purpose::End, reply))
                .unwrap();
            app.window_target_tick(&Ui);
            assert_eq!(app.status, status);
            assert!(app.pending_control.is_none());
            assert!(app.window_target.show.is_none());
            assert!(app.window_target.picking.is_none());
        }
    }

    #[test]
    fn the_demo_and_a_session_without_the_worker_never_make_the_screen_a_target() {
        let (mut app, asked, answers) = workbench();
        app.demo = true;
        app.pick_window(&Ui, Purpose::Identify);
        assert!(asked.try_recv().is_err());
        assert!(app.window_target.picking.is_none());
        app.demo = false;
        app.pick_window(&Ui, Purpose::Identify);
        assert!(matches!(asked.try_recv(), Ok(Request::WindowReach)));
        answers.send(Reply::WindowReach(None)).unwrap();
        app.window_target_tick(&Ui);
        assert_eq!(
            app.status, NO_REACH,
            "a desktop that names no window is said so"
        );
        assert!(
            asked.try_recv().is_err(),
            "and its screen is never a target"
        );
        assert!(app.window_target.picking.is_none());
        app.target_jobs = None;
        app.pick_window(&Ui, Purpose::Identify);
        assert_eq!(app.status, NO_WORKER);
        assert!(app.window_target.picking.is_none());
    }
}
