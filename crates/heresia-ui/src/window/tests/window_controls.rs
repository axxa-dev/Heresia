//! The window's own surfaces: the support pulse on About, the window controls and their batch.
use super::harness::H;
use super::notices::{list_notices, notification_button};
use super::*;
use crate::config::{ToolbarPosition, WindowButtons};

#[test]
fn about_support_pulse_keeps_its_surface_stable_and_asks_for_frames_only_while_seen() {
    use crate::window::settings_view::SUPPORT_LABEL;
    let mut h = H::fixture();
    h.click("Settings");
    h.click("About");
    // The button while any of it is in the window.
    let button = |h: &H| {
        h.named(SUPPORT_LABEL)
            .filter(|rect| rect.y + rect.h > 0. && rect.y < 780.)
    };
    // A moment later: how soon the window asks for its next frame. The pulse asks every 16 ms.
    let next = |h: &mut H| {
        h.w.advance(Duration::from_millis(48));
        h.w.frame()
    };
    let pulsing = |h: &mut H| next(h).is_some_and(|delay| delay <= Duration::from_millis(16));
    let reveal_button = |h: &mut H| {
        h.reveal_settings(SUPPORT_LABEL);
        // Leave the entire button above the fold for the pixel comparison.
        h.scroll_settings_by(-56.);
    };
    assert!(button(&h).is_none());
    assert!(
        !pulsing(&mut h),
        "nothing moves while the button is out of sight"
    );
    reveal_button(&mut h);
    assert!(pulsing(&mut h));
    let first = button(&h).expect("the button is in sight");
    let first_frame = h.pixels_in(first.inset(2., 2.));
    assert!(pulsing(&mut h));
    assert_eq!(button(&h), Some(first), "the button surface must not move");
    assert_ne!(
        h.pixels_in(first.inset(2., 2.)),
        first_frame,
        "the rendered trace should advance"
    );

    h.scroll_settings_by(-5000.);
    if button(&h).is_none() {
        assert!(!pulsing(&mut h), "out of sight, the pulse stops");
    }
    // The page goes on above it: every section is on one sheet.
    h.scroll_settings_by(5000.);
    h.click("About");
    reveal_button(&mut h);
    assert!(pulsing(&mut h), "scrolling back restarts the pulse");

    h.click("Appearance");
    assert!(h.visible(SUPPORT_LABEL).is_none());
    assert!(!pulsing(&mut h), "leaving About stops the pulse");

    h.click("About");
    reveal_button(&mut h);
    assert!(pulsing(&mut h));
    h.app_mut().config.reduce_motion = true;
    h.settle();
    let resting = button(&h).expect("the button is in sight");
    let still = h.pixels_in(resting.inset(2., 2.));
    assert!(!pulsing(&mut h), "reduced motion asks for no frames");
    assert_eq!(
        h.pixels_in(resting.inset(2., 2.)),
        still,
        "reduced motion is static"
    );
}

#[test]
fn window_controls_are_marks_alone_until_the_pointer_lights_the_one_under_it() {
    let apart = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).map(|(a, b)| a.abs_diff(b)).max().unwrap();
    let mut h = H::fixture();
    for dark in [true, false] {
        h.app_mut().config.dark = dark;
        h.pointer_to((400., 700.));
        h.settle();
        for name in ["Minimize window", "Maximize window", "Close window"] {
            let (x, y, width, height) = h.control_bounds(name);
            assert!(
                (width - 36.).abs() < 0.6 && (height - 36.).abs() < 0.6,
                "{name}"
            );
            let beside_mark = (x + 6., y + height / 2.);
            let corner = h.pixel(x + 1., y + 1.);
            let rest = h.pixel(beside_mark.0, beside_mark.1);
            assert!(
                apart(rest, corner) <= 3,
                "{name} dark={dark}: nothing under the mark"
            );
            h.pointer_to((x + width / 2., y + height / 2.));
            h.settle();
            let lit = h.pixel(beside_mark.0, beside_mark.1);
            assert!(
                apart(lit, corner) >= 14,
                "{name} dark={dark}: {lit:?} is not lit"
            );
            let red = i32::from(lit[0]) - i32::from(lit[1]);
            assert_eq!(
                red > 60,
                name == "Close window",
                "{name} dark={dark}: {lit:?}"
            );
            h.pointer_to((400., 700.));
            h.settle();
        }
    }
}

#[test]
fn a_glyph_moves_once_when_the_pointer_comes_and_rests_without_frames() {
    let mut h = H::fixture();
    h.app_mut().config.reduce_motion = false;
    let (x, y, width, height) = h.control_bounds("Settings");
    let look = |h: &mut H| {
        let mut seen = Vec::new();
        for dy in 0..36 {
            for dx in 0..36 {
                seen.push(h.pixel(x + dx as f32 + 0.5, y + dy as f32 + 0.5));
            }
        }
        seen
    };
    h.pointer_to((x + width / 2., y + height / 2.));
    h.w.frame();
    h.w.advance(Duration::from_millis(200));
    h.w.frame();
    let moving = look(&mut h);
    h.settle();
    let rest = look(&mut h);
    assert_ne!(moving, rest, "it moves");
    h.settle();
    assert_eq!(
        rest,
        look(&mut h),
        "and does not begin again under the pointer"
    );
    h.pointer_to((400., 700.));
    h.settle();
    h.app_mut().config.reduce_motion = true;
    h.pointer_to((x + width / 2., y + height / 2.));
    h.w.frame();
    h.w.advance(Duration::from_millis(200));
    h.w.frame();
    assert_eq!(rest, look(&mut h), "reduced motion: at rest at once");
}

#[test]
fn window_minimize_button_keeps_its_native_gesture_and_recent_request_mark() {
    let mut h = H::fixture();
    assert!(h.view().ui.minimize_requested.is_none());
    h.click("Minimize window");
    assert!(h.view().ui.minimize_requested.is_some());
}

fn window_buttons_on_approach(h: &mut H) {
    h.app_mut().config.window_buttons = WindowButtons::OnApproach;
    h.settle();
}

#[test]
fn header_window_buttons_are_one_batch_of_equal_discs_with_their_names() {
    let mut h = H::fixture();
    let mut previous: Option<(f32, f32)> = None;
    for name in [
        "Settings",
        "Minimize window",
        "Maximize window",
        "Close window",
    ] {
        let (x, y, width, height) = h.control_bounds(name);
        assert!(
            (width - 36.).abs() < 0.6 && (height - 36.).abs() < 0.6,
            "{name} is not a 36 px target around its disc: {width}x{height}"
        );
        if let Some((last_x, last_width)) = previous {
            assert!(
                (x - (last_x + last_width + 4.)).abs() < 0.6,
                "the discs of the batch have one spacing, before {name}"
            );
        }
        previous = Some((x, width));
        assert!((0.0..54.0).contains(&y), "{name} is outside the header");
    }
    let (settings_x, _, settings_width, _) = h.control_bounds("Settings");
    assert!((settings_x + settings_width / 2. - 1034.).abs() < 1.5);
    let (close_x, _, close_width, _) = h.control_bounds("Close window");
    assert!((close_x + close_width / 2. - 1154.).abs() < 1.5);
    assert!(
        h.visible("Notifications").is_none(),
        "the header keeps no notification button while there is nothing to show"
    );
    let selected = |h: &H| {
        h.w.find(xen::Role::Button, "Settings")
            .map(|region| region.value == xen::Value::Selected(true))
    };
    assert_eq!(selected(&h), Some(false));
    h.click("Settings");
    assert_eq!(
        selected(&h),
        Some(true),
        "an open Settings marks its disc as selected"
    );
    h.escape();
    assert_eq!(selected(&h), Some(false));
}

#[test]
fn window_batch_on_approach_opens_outside_the_bar_and_leaves_after_a_grace() {
    let mut h = H::fixture();
    window_buttons_on_approach(&mut h);
    assert!(h.visible("Minimize window").is_none());
    let trigger = h.visible("Window controls").unwrap();
    assert!(
        (trigger.0 - 1155.).abs() < 1.5,
        "the window button is the far-right anchor of the header"
    );
    let actions_before = h.visible("App actions").unwrap();
    let search_before = h.visible("Search").unwrap();
    assert!(
        actions_before.0 < search_before.0 && search_before.0 < trigger.0,
        "the page's actions keep their place before the search"
    );
    h.pointer_to(search_before);
    assert!(
        !h.view().batch_open(),
        "reaching for the search summons nothing"
    );
    h.pointer_to(trigger);
    assert!(h.view().batch_open());
    for name in [
        "Settings",
        "Minimize window",
        "Maximize window",
        "Close window",
    ] {
        let (x, y, width, _) = h.control_bounds(name);
        assert!(
            y >= trigger.1 + 27.,
            "{name} lies over the header instead of under it: {y}"
        );
        assert!(x >= 0. && x + width <= 1180., "{name} leaves the window");
    }
    let close_x = h.visible("Close window").unwrap().0;
    assert!(
        (close_x - trigger.0).abs() < 8.,
        "Close comes out under the button that summoned the batch"
    );
    assert_eq!(
        h.visible("Search").unwrap(),
        search_before,
        "the header does not reflow and the batch covers none of it"
    );
    assert_eq!(h.visible("App actions").unwrap(), actions_before);
    h.pointer_to((600., 300.));
    assert!(
        h.view().batch_open(),
        "the batch leaves after a grace, not instantly"
    );
    h.wait(600);
    assert!(!h.view().batch_open());
    assert!(h.visible("Minimize window").is_none());
}

#[test]
fn window_batch_on_approach_opens_beside_the_notification_button_not_over_it() {
    for edge in [ToolbarPosition::Top, ToolbarPosition::Bottom] {
        let mut h = H::fixture();
        h.app_mut().config.header_position = edge;
        window_buttons_on_approach(&mut h);
        let trigger = h.visible("Window controls").unwrap();
        h.pointer_to(trigger);
        let alone = h.visible("Close window").unwrap().0;
        assert!(
            (alone - trigger.0).abs() < 8.,
            "{edge:?}: with nothing in the corner the batch ends under its button"
        );
        h.pointer_to((600., 300.));
        h.wait(600);
        list_notices(&mut h, 1);
        let button = notification_button(&h);
        let (button_left, button_top, button_bottom) = (button.x, button.y, button.y + button.h);
        h.pointer_to(trigger);
        assert!(h.view().batch_open());
        let (x, y, width, height) = h.control_bounds("Close window");
        assert!(
            y < button_bottom && y + height > button_top,
            "{edge:?}: the batch and the notification button share the corner's rows"
        );
        assert!(
            x + width < button_left,
            "{edge:?}: Close ends at {}, over the notification button from {button_left}",
            x + width
        );
        h.click("Notifications");
        assert!(
            h.visible("Notification list").is_some(),
            "{edge:?}: the button under the open batch's corner still opens its list"
        );
    }
}

#[test]
fn window_batch_on_approach_fits_a_compact_header_at_the_bottom_edge() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(crate::view::synthetic(8));
    app.config.window_buttons = WindowButtons::OnApproach;
    app.config.header_position = ToolbarPosition::Bottom;
    let mut h = H::sized(app, (620, 400));
    let trigger = h.visible("Window controls").unwrap();
    assert!(
        trigger.0 < 620. && trigger.1 > 300.,
        "the window button is the far-right anchor of the bottom header: {trigger:?}"
    );
    h.pointer_to(trigger);
    for name in [
        "Settings",
        "Minimize window",
        "Maximize window",
        "Close window",
    ] {
        let (x, y, width, height) = h.control_bounds(name);
        assert!(
            x >= 0. && x + width <= 620. && y >= 0. && y + height <= trigger.1 - 27.,
            "{name} does not open over the compact bottom header: {x} {y} {width} {height}"
        );
    }
    h.pointer_to((300., 200.));
    h.wait(600);
    assert!(h.visible("Minimize window").is_none());
}

#[test]
fn window_batch_on_approach_ignores_the_press_that_was_already_on_its_way() {
    let mut h = H::fixture();
    window_buttons_on_approach(&mut h);
    let trigger = h.visible("Window controls").unwrap();
    h.pointer_to(trigger);
    assert!(h.visible("Minimize window").is_some());
    h.click("Minimize window");
    assert!(
        h.view().ui.minimize_requested.is_none(),
        "a disc that just appeared does not take the press"
    );
    // A moment later the disc takes it.
    h.wait(1000);
    h.click("Minimize window");
    assert!(h.view().ui.minimize_requested.is_some());
}

#[test]
fn window_batch_on_approach_closes_on_escape_and_its_keyboard_path_stays_open() {
    let (settings, minimize) = ("Settings", "Minimize window");
    let mut h = H::fixture();
    window_buttons_on_approach(&mut h);
    let trigger = h.visible("Window controls").unwrap();
    h.pointer_to(trigger);
    assert!(h.view().batch_open());
    h.escape();
    assert!(!h.view().batch_open());
    assert!(h.visible(minimize).is_none());

    let mut focused = false;
    for _ in 0..80 {
        h.named_key(NamedKey::Tab);
        if h.focused().as_deref() == Some("Window controls") {
            focused = true;
            break;
        }
    }
    assert!(focused, "Tab reaches the actions button");
    h.named_key(NamedKey::ArrowDown);
    assert!(h.view().batch_open());
    assert_eq!(
        h.focused().as_deref(),
        Some(settings),
        "Down moves focus into the batch"
    );
    h.named_key(NamedKey::Tab);
    assert_eq!(h.focused().as_deref(), Some(minimize));
    h.pointer_to((600., 300.));
    h.wait(600);
    assert!(h.view().batch_open(), "focus inside keeps the batch open");
    h.escape();
    assert!(!h.view().batch_open());
}

#[test]
fn window_controls_button_pins_the_batch_on_every_page() {
    let mut h = H::fixture();
    window_buttons_on_approach(&mut h);
    assert!(h.visible("App actions").is_some());
    assert!(h.visible("Window controls").is_some());
    h.click("Services");
    assert!(h.visible("App actions").is_none());
    let trigger = h.visible("Window controls").unwrap();
    h.pointer_to(trigger);
    assert!(h.visible("Minimize window").is_some());
    h.click("Window controls");
    h.pointer_to((500., 300.));
    h.wait(600);
    assert!(
        h.visible("Minimize window").is_some(),
        "a press on the window button pins the batch"
    );
    h.click("Window controls");
    assert!(h.visible("Minimize window").is_none());
}

#[test]
fn window_batch_on_approach_keeps_the_page_actions_button_working() {
    let mut h = H::fixture();
    window_buttons_on_approach(&mut h);
    h.click("App actions");
    assert!(h.visible("Switch to flat list").is_some());
    assert!(!h.view().batch_open());
}

#[test]
fn window_buttons_setting_defaults_to_always_shown_and_old_profiles_keep_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    let config = Config::default();
    assert_eq!(config.window_buttons, WindowButtons::AlwaysShown);
    config.save(&path).unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(
        !saved.contains("window_buttons"),
        "the default keeps a profile readable by the previous build"
    );
    assert_eq!(
        Config::load(&path).unwrap().window_buttons,
        WindowButtons::AlwaysShown
    );
    assert_eq!(
        Config::parse(&saved).unwrap().window_buttons,
        WindowButtons::AlwaysShown,
        "a profile without the key loads unchanged"
    );
    let mut changed = Config::load(&path).unwrap();
    changed.window_buttons = WindowButtons::OnApproach;
    changed.save(&path).unwrap();
    assert_eq!(
        Config::load(&path).unwrap().window_buttons,
        WindowButtons::OnApproach
    );
    assert!(
        !Config::default().same_preferences(&changed),
        "changing the placement must arm the automatic save"
    );
}
