//! The screen as a target, from the window: the two entries of the Apps actions, what the window shows while a window
//! is picked, the process shown in Apps, and the question before a picked window's process is ended.
use super::harness::H;
use super::*;
use crate::jobs::{Client, Reply, Request};
use crate::keybinds::Command;
use heresia_core::window_target::{Picked, Purpose, Reach, hint};
use heresia_core::{ProcessAction, ProcessKey};
use std::sync::mpsc;

/// The owner's side of a worker this test plays: what it was asked, and where its answers go.
struct Worker {
    asked: mpsc::Receiver<Request>,
    answers: mpsc::SyncSender<Reply>,
}

fn worker() -> (Client, Worker) {
    let (sender, asked) = mpsc::sync_channel(2);
    let (answers, replies) = mpsc::sync_channel(2);
    (Client { sender, replies }, Worker { asked, answers })
}

/// A window on Apps with eight processes, whose target worker and general worker are this test.
fn window() -> (H, Worker, Worker) {
    let (h, picks, control, _) = window_with_details();
    (h, picks, control)
}

/// The same, and the worker that is told of a pick called off.
fn window_with_details() -> (H, Worker, Worker, Worker) {
    let (target, picks) = worker();
    let (general, control) = worker();
    let (detail, details) = worker();
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services {
            target_jobs: Some(target),
            jobs: Some(general),
            detail_jobs: Some(detail),
            ..Services::default()
        },
        None,
    );
    app.set_snapshot(crate::view::synthetic(8));
    (H::new(app), picks, control, details)
}

/// What the window shows over everything else while a window to identify is picked.
const CHOOSE: &str = "Click the window to identify";

/// The owner says which windows a press can name, and is then asked to make the screen a target.
fn target(h: &mut H, picks: &Worker, reach: Reach, purpose: Purpose) {
    assert!(matches!(picks.asked.try_recv(), Ok(Request::WindowReach)));
    h.settle();
    assert!(
        h.reads("Asking the desktop which windows it can name…"),
        "that something began is seen at once, however long the desktop takes"
    );
    picks.answers.send(Reply::WindowReach(Some(reach))).unwrap();
    h.window().dispatch(|app, ui| app.window_target_tick(ui));
    h.settle();
    match picks.asked.try_recv() {
        Ok(Request::PickWindow(asked, asker)) => {
            assert_eq!((asked, asker), (purpose, std::process::id()));
        }
        _ => panic!("the screen is made a target"),
    }
}

/// The owner answers that the window of the sixth process was pressed, and the window takes the answer.
fn press(h: &mut H, picks: &Worker, purpose: Purpose, title: &str) -> ProcessKey {
    let key = ProcessKey {
        pid: 6,
        start_time: 1,
    };
    picks
        .answers
        .send(Reply::WindowPicked(
            purpose,
            Ok(Some(Picked {
                key,
                title: title.into(),
            })),
        ))
        .unwrap();
    h.window().dispatch(|app, ui| app.window_target_tick(ui));
    h.window().window_picked();
    h.settle();
    key
}

#[test]
fn identify_window_makes_the_screen_a_target_and_shows_the_pressed_windows_process() {
    let (mut h, picks, _control) = window();
    h.click("App actions");
    h.click("Identify window…");
    target(&mut h, &picks, Reach::Desktop, Purpose::Identify);
    assert!(h.shows(CHOOSE), "the window says what it waits for");
    assert!(h.reads("Right click or Esc cancels"));
    assert!(
        !h.shows("Cancel (Esc)"),
        "the desktop takes every press: a button here would name this window"
    );
    assert_eq!(h.app().selected, None);

    let key = press(&mut h, &picks, Purpose::Identify, "Level 3");
    assert_eq!(h.app().selected, Some(key));
    assert_eq!(h.app().config.last_workspace, Workspace::Processes);
    assert!(h.reads("“Level 3” belongs to benchmark-process-00005 · PID 6."));
    assert!(!h.shows(CHOOSE), "nothing is waited for any more");
    assert!(
        h.app().pending_control.is_none(),
        "identifying asks for nothing and ends nothing"
    );
}

#[test]
fn kill_window_asks_before_ending_the_process_and_names_the_window() {
    let (mut h, picks, control) = window();
    h.click("App actions");
    h.click("Kill window…");
    target(&mut h, &picks, Reach::X11, Purpose::End);
    assert!(h.shows("Click the X11 window to end"));
    assert!(
        h.reads("This desktop keeps its other windows to itself. Heresia asks before its process is ended."),
        "both are said before the press"
    );
    let key = press(&mut h, &picks, Purpose::End, "Level 3");
    assert!(h.shows("Force end?"));
    assert!(h.shows("benchmark-process-00005 · PID 6"));
    assert!(h.reads("This is the process of the window “Level 3”."));
    assert!(h.reads("The process stops immediately without saving its work."));
    assert!(
        control.asked.try_recv().is_err(),
        "nothing is ended before the answer"
    );
    assert_eq!(h.focused().as_deref(), Some("Cancel"));

    h.click("Force end");
    match control.asked.try_recv() {
        Ok(Request::ControlProcess {
            key: ended,
            action: ProcessAction::ForceEnd,
            tree: false,
        }) => assert_eq!(ended, key),
        _ => panic!("the confirmed process is the one that is ended"),
    }
}

#[test]
fn a_refused_question_and_a_pick_given_up_end_nothing() {
    let (mut h, picks, control) = window();
    h.click("App actions");
    h.click("Kill window…");
    target(&mut h, &picks, Reach::Desktop, Purpose::End);
    press(&mut h, &picks, Purpose::End, "");
    assert!(h.reads("This is the process of the window you picked."));
    h.click("Cancel");
    assert!(h.app().pending_control.is_none());

    h.click("App actions");
    h.click("Kill window…");
    target(&mut h, &picks, Reach::Desktop, Purpose::End);
    picks
        .answers
        .send(Reply::WindowPicked(Purpose::End, Ok(None)))
        .unwrap();
    h.window().dispatch(|app, ui| app.window_target_tick(ui));
    h.window().window_picked();
    h.settle();
    assert_eq!(h.app().status, "No window was picked.");
    assert!(h.app().notifications.announced().next().is_none());
    assert!(h.app().pending_control.is_none());
    assert!(control.asked.try_recv().is_err());
}

#[test]
fn the_keys_of_both_commands_start_a_pick_and_the_demo_offers_neither_entry() {
    let (mut h, picks, _control) = window();
    // The default key of Kill window, pressed in the window.
    h.key(
        KeyValue::Named(NamedKey::Escape),
        xen::Modifiers::CONTROL | xen::Modifiers::ALT,
    );
    target(&mut h, &picks, Reach::Desktop, Purpose::End);
    // The screen is a target once: a command while it is one asks for nothing.
    h.window().dispatch(|app, ui| {
        app.pick_window(ui, Purpose::Identify);
    });
    assert!(picks.asked.try_recv().is_err());
    picks
        .answers
        .send(Reply::WindowPicked(Purpose::End, Ok(None)))
        .unwrap();
    h.window().dispatch(|app, ui| app.window_target_tick(ui));
    // And the default key of Identify window.
    h.key(
        KeyValue::Character("i"),
        xen::Modifiers::CONTROL | xen::Modifiers::ALT,
    );
    target(&mut h, &picks, Reach::Desktop, Purpose::Identify);

    let mut demo = H::new({
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            "test".into(),
            Services::default(),
            None,
        );
        crate::app::demo::populate(&mut app);
        app
    });
    demo.click("App actions");
    assert!(demo.shows("Refresh now"));
    assert!(!demo.shows("Identify window…"));
    assert!(!demo.shows("Kill window…"));
    assert!(demo.visible("Identify a window").is_none());
}

#[test]
fn the_window_shows_nothing_else_while_a_window_is_picked_and_every_press_on_it_calls_that_off() {
    let (mut h, picks, _control, details) = window_with_details();
    let ways: [fn(&mut H); 4] = [
        |h| h.click("Cancel (Esc)"),
        |h| h.click_at(20., 400.),
        H::escape,
        |h| {
            h.key(
                KeyValue::Character("i"),
                xen::Modifiers::CONTROL | xen::Modifiers::ALT,
            );
        },
    ];
    for call_off in ways {
        h.click("Identify a window");
        target(&mut h, &picks, Reach::Focus, Purpose::Identify);
        assert!(h.shows(CHOOSE));
        assert!(h.reads("It comes forward. Its process is named here and shown in Apps."));
        // What lies under it takes no press and no key.
        let selected = h.app().selected;
        h.key(
            KeyValue::Named(NamedKey::ArrowDown),
            xen::Modifiers::default(),
        );
        h.type_text("bench");
        assert_eq!(h.app().selected, selected);
        assert!(h.app().search.is_empty());
        assert!(
            details
                .asked
                .try_iter()
                .all(|asked| !matches!(asked, Request::GiveUpWindow))
        );
        call_off(&mut h);
        let told = details
            .asked
            .try_iter()
            .filter(|asked| matches!(asked, Request::GiveUpWindow));
        assert_eq!(told.count(), 1);
        assert!(picks.asked.try_recv().is_err(), "nothing else is asked");
        assert!(h.shows(CHOOSE), "until the pick says that it ended");
        picks
            .answers
            .send(Reply::WindowPicked(Purpose::Identify, Ok(None)))
            .unwrap();
        h.window().dispatch(|app, ui| app.window_target_tick(ui));
        h.settle();
        assert!(!h.shows(CHOOSE));
        assert!(h.app().notifications.announced().next().is_none());
        assert!(h.visible("Identify a window").is_some());
    }
}

#[test]
fn a_key_pressed_in_another_window_is_about_that_window_and_in_this_one_begins_a_pick() {
    let (mut h, picks, _control) = window();
    let key = ProcessKey {
        pid: 6,
        start_time: 1,
    };
    // The desktop reports the key while another window has the keyboard.
    h.window().ui.focused = false;
    h.window().run_outside_command(Command::IdentifyWindow);
    assert!(matches!(
        picks.asked.try_recv(),
        Ok(Request::CurrentWindow(Purpose::Identify))
    ));
    let title = "Level 3".to_owned();
    picks
        .answers
        .send(Reply::CurrentWindow(
            Purpose::Identify,
            Some(Picked { key, title }),
        ))
        .unwrap();
    h.window().dispatch(|app, ui| app.window_target_tick(ui));
    h.window().window_picked();
    h.settle();
    assert_eq!(h.app().selected, Some(key));
    assert!(picks.asked.try_recv().is_err() && !h.shows(CHOOSE));
    // The same key while this window has it: there is a window to point at.
    h.window().ui.focused = true;
    h.window().run_outside_command(Command::KillWindow);
    target(&mut h, &picks, Reach::Desktop, Purpose::End);
    assert!(h.shows("Click the window to end"));
}

#[cfg(unix)]
#[test]
fn what_the_window_shows_is_said_outside_it_only_while_it_is_not_in_front() {
    for in_front in [true, false] {
        let (mut h, picks, _control) = window();
        h.window().ui.panel_launch = Some(crate::app::notice_panel::Launch::stand_in(
            "cat > /dev/null",
        ));
        h.window().ui.focused = in_front;
        h.window()
            .dispatch(|app, ui| app.pick_window(ui, Purpose::Identify));
        target(&mut h, &picks, Reach::Focus, Purpose::Identify);
        h.window().window_picked();
        let said = |h: &H| -> Vec<String> {
            let announced = h.app().notifications.announced();
            announced.map(|notice| notice.message.clone()).collect()
        };
        let hint = (!in_front).then(|| hint(Reach::Focus).to_owned());
        assert_eq!(said(&h), Vec::from_iter(hint));
        press(&mut h, &picks, Purpose::Identify, "Level 3");
        assert_eq!(
            said(&h),
            ["“Level 3” belongs to benchmark-process-00005 · PID 6."]
        );
    }
}
