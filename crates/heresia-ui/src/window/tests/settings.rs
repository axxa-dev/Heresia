//! The Settings dialog: its sections, choices, search, About and the shortcut editor.
use super::harness::H;
use super::*;
use crate::app::preferences::Section;
use crate::config::WindowButtons;

#[test]
fn settings_preset_and_about_escape_keep_workspace_accessible() {
    let mut h = H::fixture();
    assert!(!h.shows("About"));
    h.click("Settings");
    assert!(h.app().config.dark);
    h.click("Dark theme");
    assert!(!h.app().config.dark);
    h.reveal_settings("150%");
    h.click("150%");
    assert_eq!(h.app().config.scale, 1.5);
    h.click("About");
    assert_eq!(h.app().settings_section, Section::About);
    for section in [
        "Appearance",
        "Tables & columns",
        "Navigation layout",
        "Binds",
        "Extensions",
    ] {
        assert!(h.shows(section), "About hid {section}");
    }
    assert!(h.shows(concat!(
        "VERSION ",
        env!("CARGO_PKG_VERSION"),
        " · ",
        env!("CARGO_PKG_LICENSE")
    )));
    h.escape();
    assert!(!h.app().settings_open);
    assert!(!h.shows("About"));
    h.click("Services");
    assert_eq!(h.app().config.last_workspace, Workspace::Services);
}

#[test]
fn about_support_only_dispatches_the_declared_url_on_deliberate_activation() {
    use settings_view::{KO_FI_URL, SUPPORT_LABEL};
    let mut h = H::fixture();
    h.click("Settings");
    h.click("About");
    assert!(
        h.ui().settings.opened.is_empty(),
        "opening About opens no page"
    );
    h.reveal_settings(SUPPORT_LABEL);
    assert!(
        h.ui().settings.opened.is_empty(),
        "scrolling to the button opens no page"
    );
    h.click(SUPPORT_LABEL);
    assert_eq!(h.ui().settings.opened, [KO_FI_URL]);
}

#[test]
fn navigation_settings_choose_where_the_window_buttons_live() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Navigation layout");
    assert!(h.shows("Always shown"));
    h.click("Show on approach");
    assert_eq!(h.app().config.window_buttons, WindowButtons::OnApproach);
    h.click("Always shown");
    assert_eq!(h.app().config.window_buttons, WindowButtons::AlwaysShown);
}

#[test]
fn settings_search_opens_about_for_its_credits() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Search");
    h.type_text("iconpark");
    assert!(h.shows("About"));
    assert!(!h.shows("Appearance"));
    h.reveal_settings("IconPark");
}

#[test]
fn shortcut_editor_adds_conflict_checks_and_removes_independent_bindings() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Binds");
    let same_row = |h: &H, control: &str| {
        let (label_x, label_y) = h.visible("Focus search").expect("the Focus search row");
        let (control_x, control_y) = h
            .visible(control)
            .unwrap_or_else(|| panic!("{control} is shown"));
        assert!(
            control_x > label_x && (control_y - label_y).abs() <= 12.,
            "{control} should be beside Focus search, not on a second row"
        );
    };
    same_row(&h, "Ctrl+F");
    same_row(&h, "Add shortcut: Focus search");
    h.click("Add shortcut: Focus search");
    h.named_key(NamedKey::F3);
    same_row(&h, "Ctrl+F");
    same_row(&h, "F3");
    h.click("F3");
    h.named_key(NamedKey::F5);
    assert!(h.shows("F3"), "a conflicting replacement keeps the old key");
    h.click("F3");
    h.escape();
    assert!(h.shows("F3"));
    h.click("F3");
    h.named_key(NamedKey::Backspace);
    assert!(!h.shows("F3"));
    assert!(h.shows("Ctrl+F"));
}

#[test]
fn scaling_keeps_preview_separate_from_the_committed_preference_until_release() {
    let mut h = H::fixture();
    h.click("Settings");
    h.reveal_settings("Interface scale");
    let slider = h.bounds("Interface scale");
    let y = slider.y + slider.h / 2.;
    let (start, end) = (
        (slider.x + slider.w * 0.2, y),
        (slider.x + slider.w * 0.6, y),
    );
    h.w.press(xen::Pointer::Mouse, start.0, start.1);
    h.w.frame();
    assert_eq!(h.app().config.scale, 1.);
    for step in 1..=8 {
        let t = step as f32 / 8.;
        h.w.move_to(xen::Pointer::Mouse, start.0 + (end.0 - start.0) * t, y);
        h.w.frame();
    }
    assert_eq!(
        h.app().config.scale,
        1.,
        "nothing is committed while the slider is held"
    );
    let draft = h.ui().scale_draft.expect("the drag has a draft");
    assert!(draft > 1.25);
    h.w.release(xen::Pointer::Mouse, end.0, end.1);
    h.settle();
    assert_eq!(h.app().config.scale, draft);
    assert!(h.ui().scale_draft.is_none());
}
