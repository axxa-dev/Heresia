//! Keyboard shortcuts outside the window: the "Open Heresia" command, the switch, the desktop
//! shortcut card, and the one-press rule shared with the window's own key events.
use super::harness::H;
use super::*;
use crate::keybinds::{self, Command};
use heresia_app::desktop_shortcut::{Desktop, Status};

fn paused(harness: &H) -> bool {
    harness.app().paused
}

#[test]
fn open_heresia_is_listed_with_its_default_key() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Search");
    h.type_text("keyboard shortcuts");
    assert!(h.visible("Appearance").is_none(), "the filter is active");
    h.click("Binds");
    h.reveal_settings("Open Heresia");
    assert!(h.visible("Open Heresia").is_some());
    assert!(
        h.visible("Ctrl+Shift+Escape").is_some(),
        "the default binding is what the desktop shortcut registers"
    );
}

#[test]
fn the_outside_switch_changes_preferences_only_on_supported_platforms() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Binds");
    assert!(
        h.visible("Also while the window is not in front").is_some(),
        "the outside switch belongs to Binds"
    );
    assert!(!h.app().config.bindings_outside);
    h.click("Also while the window is not in front");
    let supported = cfg!(any(target_os = "linux", windows));
    assert_eq!(h.app().config.bindings_outside, supported);
    let changed = h.app().config.clone();
    assert_eq!(
        Config::default().same_preferences(&changed),
        !supported,
        "only a supported toggle may arm the automatic save"
    );
    h.click("Also while the window is not in front");
    assert!(!h.app().config.bindings_outside);
}

#[test]
fn one_press_runs_once_whichever_path_reports_it() {
    let mut h = H::fixture();
    assert!(!paused(&h));
    h.window()
        .dispatch(|app, ui| app.run_command(ui, Command::Pause));
    assert!(paused(&h));
    // The desktop reports the same physical press just after the window's own key event.
    h.window()
        .dispatch(|app, ui| app.run_command(ui, Command::Pause));
    assert!(
        paused(&h),
        "a second report of one press must not run the command again"
    );
    std::thread::sleep(ONE_PRESS + std::time::Duration::from_millis(60));
    h.window()
        .dispatch(|app, ui| app.run_command(ui, Command::Pause));
    assert!(!paused(&h), "a later press runs normally");
}

#[test]
fn open_heresia_does_nothing_inside_the_window_but_the_desktop_key_can_raise_it() {
    let mut h = H::fixture();
    let before = {
        let app = h.app();
        (
            app.settings_open,
            app.config.last_workspace,
            app.config.keybinds.clone(),
        )
    };
    h.window()
        .dispatch(|app, ui| app.run_command(ui, Command::Open));
    let after = {
        let app = h.app();
        (
            app.settings_open,
            app.config.last_workspace,
            app.config.keybinds.clone(),
        )
    };
    assert_eq!(before, after, "the window is already in front");
}

/// One press, shared by the window's key event and the desktop's report.
const ONE_PRESS: std::time::Duration = std::time::Duration::from_millis(300);

fn status(desktop: Desktop, registered: bool, note: &str) -> Status {
    Status {
        desktop,
        launcher: Some(PathBuf::from("/home/alexi/.local/bin/heresia")),
        chord: Some("<Primary><Shift>Escape".into()),
        registered,
        registered_chord: registered.then(|| "<Primary><Shift>Escape".into()),
        conflict: None,
        replaceable: None,
        note: note.into(),
    }
}

#[test]
fn the_desktop_shortcut_card_reports_what_the_desktop_holds() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Binds");
    assert!(
        h.visible("Desktop shortcut").is_some(),
        "the card is part of Binds"
    );
    h.app_mut().shortcuts.outside.desktop = Some(status(
        Desktop::Gnome,
        false,
        "Not registered. The desktop starts Heresia when you press the key, even after it was closed.",
    ));
    h.settle();
    assert!(
        h.visible("Not registered. The desktop starts Heresia when you press the key, even after it was closed.")
            .is_some()
    );
    assert!(h.visible("Register with the desktop").is_some());
    assert!(
        h.visible("Remove from the desktop").is_some(),
        "removal stays available and is refused by the click handler while nothing is registered"
    );
    assert!(
        h.visible("Starts: /home/alexi/.local/bin/heresia")
            .is_some()
    );
}

#[test]
fn a_registered_desktop_shortcut_is_shown_as_such() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Binds");
    h.app_mut().shortcuts.outside.desktop = Some(status(
        Desktop::Gnome,
        true,
        "<Primary><Shift>Escape opens Heresia from the desktop, even when it is not running.",
    ));
    h.settle();
    assert!(
        h.visible(
            "<Primary><Shift>Escape opens Heresia from the desktop, even when it is not running."
        )
        .is_some()
    );
}

#[test]
fn a_system_without_the_entry_offers_no_buttons_but_says_why() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Binds");
    h.app_mut().shortcuts.outside.desktop = Some(status(
        Desktop::Windows,
        false,
        "Ctrl+Shift+Esc belongs to Task Manager on Windows. Heresia can take Task Manager's place in Settings.",
    ));
    h.settle();
    assert!(
        h.visible(
            "Ctrl+Shift+Esc belongs to Task Manager on Windows. Heresia can take Task Manager's place in Settings."
        )
        .is_some()
    );
    assert!(h.visible("Register with the desktop").is_none());
}

#[test]
fn a_conflict_is_shown_before_anything_is_registered() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Binds");
    let mut conflicted = status(Desktop::Gnome, false, "Not registered.");
    conflicted.conflict = Some(
        "<Primary><Shift>Escape is already used by org.gnome.desktop.wm.keybindings cycle-windows."
            .into(),
    );
    h.app_mut().shortcuts.outside.desktop = Some(conflicted);
    h.settle();
    assert!(
        h.visible(
            "<Primary><Shift>Escape is already used by org.gnome.desktop.wm.keybindings cycle-windows."
        )
        .is_some()
    );
}

#[test]
fn a_key_held_by_another_custom_shortcut_can_be_given_to_heresia_on_request() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Binds");
    let mut conflicted = status(Desktop::Gnome, false, "Not registered.");
    conflicted.conflict = Some(
        "<Primary><Shift>Escape is already used by the desktop shortcut “Mission Center”.".into(),
    );
    conflicted.replaceable = Some("Mission Center".into());
    h.app_mut().shortcuts.outside.desktop = Some(conflicted.clone());
    h.settle();
    assert!(
        h.visible("Use the key for Heresia instead of “Mission Center”")
            .is_some()
    );
    conflicted.replaceable = None;
    h.app_mut().shortcuts.outside.desktop = Some(conflicted);
    h.settle();
    assert!(
        h.visible("Use the key for Heresia instead of “Mission Center”")
            .is_none(),
        "a key the desktop itself holds is never offered"
    );
}

#[test]
fn windows_offers_the_sign_in_helper_instead_of_a_desktop_entry() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Binds");
    let mut refused = status(Desktop::Windows, false, "Not registered.");
    refused.conflict = Some(
        "Ctrl+Shift+Esc belongs to Task Manager on Windows; a sign-in helper cannot hold it."
            .into(),
    );
    h.app_mut().shortcuts.outside.desktop = Some(refused);
    h.settle();
    assert!(
        h.visible(
            "Ctrl+Shift+Esc belongs to Task Manager on Windows; a sign-in helper cannot hold it."
        )
        .is_some()
    );
    assert!(h.visible("Start the helper with Windows").is_some());
    assert!(h.visible("Remove the helper").is_some());
    assert!(h.visible("Register with the desktop").is_none());
}

#[test]
fn windows_offers_task_managers_place_for_ctrl_shift_esc_and_gives_it_back() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Binds");
    let offered =
        heresia_app::open_key::task_manager_status(Some(std::path::Path::new("/h/heresia")), false);
    h.app_mut().shortcuts.outside.desktop = Some(offered.clone());
    h.settle();
    assert!(h.visible(&offered.note).is_some());
    assert!(h.visible("Replace Task Manager").is_some());
    assert!(
        h.visible("Start the helper with Windows").is_none(),
        "the sign-in helper cannot hold Ctrl+Shift+Esc"
    );
    let replaced =
        heresia_app::open_key::task_manager_status(Some(std::path::Path::new("/h/heresia")), true);
    h.app_mut().shortcuts.outside.desktop = Some(replaced.clone());
    h.settle();
    assert!(h.visible(&replaced.note).is_some());
    assert!(h.visible("Replace Task Manager").is_none());
    assert!(
        h.visible("Give Ctrl+Shift+Esc back to Task Manager")
            .is_some()
    );
}

#[test]
fn the_key_unbound_shape_still_parses_and_the_outside_list_stays_safe() {
    // Not a rendering check: the settings editor stores these texts, and the outside registration
    // reads them back through the same parser.
    let overrides = keybinds::Overrides::from([(
        "refresh".to_owned(),
        keybinds::BindingOverride::Single("Ctrl+Shift+R".into()),
    )]);
    let map = keybinds::Keymap::build(&overrides).unwrap();
    let offered = keybinds::outside_strokes(&overrides, &map);
    assert!(offered.contains(&(Command::Refresh, keybinds::parse("Ctrl+Shift+R").unwrap())));
    assert!(
        !offered
            .iter()
            .any(|(command, _)| matches!(command, Command::EndTask | Command::ForceEnd))
    );
}

fn piece(
    files: heresia_app::shell_picker::Files,
    enabled: bool,
    note: &str,
) -> heresia_app::shell_picker::Status {
    heresia_app::shell_picker::Status {
        files,
        enabled,
        supported: true,
        loaded: false,
        note: note.into(),
    }
}

#[test]
fn the_window_picker_card_is_shown_only_where_the_desktop_takes_it() {
    use heresia_app::shell_picker::{Files, Offer};
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Binds");
    assert!(
        h.visible("Window picker for GNOME").is_none(),
        "another desktop has no such card"
    );
    let outside = &mut h.app_mut().shortcuts.outside;
    outside.picker_offer = Offer::Here;
    outside.picker = Some(piece(Files::Absent, false, "Not added."));
    h.settle();
    h.reveal_settings("Window picker for GNOME");
    assert!(h.visible("Not added.").is_some());
    assert!(h.visible("Add to GNOME Shell").is_some());
    assert!(h.visible("Remove from GNOME Shell").is_some());

    let outside = &mut h.app_mut().shortcuts.outside;
    outside.picker = Some(piece(
        Files::Current,
        true,
        "Added. GNOME loads it when a session starts: sign out and in again.",
    ));
    outside.picker_error = Some("Could not write GNOME's extension settings.".into());
    h.settle();
    assert!(
        h.visible("Added. GNOME loads it when a session starts: sign out and in again.")
            .is_some(),
        "the person is told when it starts working"
    );
    assert!(
        h.visible("Could not write GNOME's extension settings.")
            .is_some()
    );
}

#[test]
fn inside_a_sandbox_the_window_picker_card_says_why_and_offers_nothing() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Binds");
    h.app_mut().shortcuts.outside.picker_offer = heresia_app::shell_picker::Offer::Sandboxed;
    h.settle();
    h.reveal_settings("Window picker for GNOME");
    assert!(h.reads("but not from inside Flatpak: here"));
    assert!(h.visible("Add to GNOME Shell").is_none());
    assert!(h.visible("Remove from GNOME Shell").is_none());
}
