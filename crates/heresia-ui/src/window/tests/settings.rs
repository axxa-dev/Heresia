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
    h.click("Appearance");
    h.click("Heresia by day");
    assert!(!h.app().config.dark);
    h.reveal_settings("150%");
    h.click("150%");
    assert_eq!(h.app().config.scale, 1.5);
    h.click("About");
    assert_eq!(h.app().settings_section, Section::About);
    for section in [
        "Overview",
        "Language",
        "Appearance",
        "Display",
        "Tables & columns",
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
    h.type_text("marcellus");
    assert!(h.shows("About"));
    assert!(!h.shows("Appearance"));
    h.reveal_settings("Marcellus");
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

#[test]
fn a_theme_is_added_from_a_file_changed_kept_under_a_name_and_removed() {
    use heresia_app::themes::{self, Colors, Theme};
    let profile = tempfile::tempdir().unwrap();
    let settings = profile.path().join("settings.toml");
    // A file of another profile is a theme file like any other.
    let elsewhere = tempfile::tempdir().unwrap();
    let moss = Theme {
        name: "Moss".into(),
        colors: Colors {
            background: [12, 17, 12],
            ..Colors::NIGHT
        },
    };
    themes::keep(&elsewhere.path().join("settings.toml"), &moss).unwrap();
    let file = std::fs::read_dir(elsewhere.path().join("themes"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut h = H::fixture();
    h.app_mut().config_path = settings.clone();
    h.click("Settings");
    h.click("Appearance");
    file_pick::ANSWER.with(|answer| answer.replace(Some(Ok(Some(file)))));
    h.reveal_settings("Add a theme file…");
    h.click("Add a theme file…");
    h.window().update(std::time::Instant::now());
    h.settle();
    assert_eq!(h.app().config.worn(), moss);
    assert_eq!(themes::kept(&settings), std::slice::from_ref(&moss));
    // One colour of it is changed, and the result kept beside it.
    h.reveal_settings("Panels");
    h.click("Panels");
    h.reveal_settings("Red");
    let red = h.bounds("Red");
    h.click_at(red.x + red.w / 2., red.y + red.h / 2.);
    let mine = h.app().config.worn().colors;
    assert_ne!(mine.surface, moss.colors.surface);
    assert_eq!(mine.background, moss.colors.background);
    h.reveal_settings("Keep");
    h.click("Name of the theme");
    h.type_text("Mine");
    h.click("Keep");
    let kept: Vec<_> = (themes::kept(&settings).into_iter())
        .map(|theme| theme.name)
        .collect();
    assert_eq!(kept, ["Mine", "Moss"]);
    assert_eq!(h.app().config.worn().name, "Mine");
    h.click("Appearance");
    h.reveal_settings("Remove this theme");
    h.click("Remove this theme");
    assert_eq!(themes::kept(&settings), [moss]);
    assert_eq!(h.app().config.worn().colors, mine, "it is still worn");
}

#[test]
fn the_section_that_is_read_is_the_one_shown_as_chosen() {
    let mut h = H::fixture();
    h.click("Settings");
    assert_eq!(h.app().settings_section, Section::Overview);
    h.click("Monitoring");
    assert_eq!(h.app().settings_section, Section::Monitoring);
    h.click("Display");
    assert!(h.shows("Interface scaling"));
    for _ in 0..80 {
        h.wheel((690., 420.), -64.);
    }
    assert_eq!(h.app().settings_section, Section::Overview);
    // It goes on to the very end, through every section in the order of the column.
    let mut read = vec![Section::Overview];
    for _ in 0..400 {
        h.wheel((690., 420.), 64.);
        let now = h.app().settings_section;
        if read.last() != Some(&now) {
            read.push(now);
        }
    }
    for section in [Section::Keyboard, Section::Plugins, Section::Diagnostics] {
        assert!(read.contains(&section), "{section:?} in {read:?}");
    }
    assert_eq!(read.last(), Some(&Section::About));
    assert!(h.shows("About"));
}

#[test]
fn the_notice_of_risks_is_folded_once_it_was_read_and_opens_again_by_its_title() {
    const TITLE: &str = "IMPORTANT: SYSTEM AND DATA RISKS";
    let mut h = H::fixture();
    h.click("Settings");
    assert!(!h.app().config.risk_notice_seen);
    h.click("About");
    h.reveal_settings("Application updates");
    assert!(h.app().config.risk_notice_seen, "its end was in sight");
    let tall = |h: &H| h.bounds(TITLE).y;
    let open = h.visible("Application updates").unwrap().1 - tall(&h).max(0.);
    h.escape();
    h.settle();
    h.click("Settings");
    h.click("About");
    h.reveal_settings("Application updates");
    let title = h.bounds(TITLE).y;
    let folded = h.visible("Application updates").unwrap().1 - title;
    assert!(folded < 90. && open > folded, "{folded} {open}");
    let support = h
        .visible(settings_view::SUPPORT_LABEL)
        .expect("the support is over it")
        .1;
    assert!(support < title);
    h.click(TITLE);
    assert!(
        h.visible("Application updates")
            .is_none_or(|at| at.1 > title + 90.)
    );
}
