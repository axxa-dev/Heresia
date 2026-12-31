//! The interface and text scales, the renderer choice, motion and a page's own size.
use super::harness::H;
use super::*;
use crate::config::Workspace;
use heresia_app::config::Renderer;

#[test]
fn text_follows_the_interface_scale_until_it_is_sized_separately() {
    let mut h = H::fixture();
    h.click("Settings");
    h.reveal_settings("Interface and text · 100%");
    assert!(
        h.named("Text scale").is_none(),
        "no second slider while linked"
    );
    h.app_mut().config.scale = 1.25;
    h.settle();
    h.reveal_settings("Scale text separately");
    h.click("Scale text separately");
    {
        let app = h.app();
        assert!(app.config.scale_text_separately);
        assert_eq!(app.config.text_scale, 1.25, "starts from what is on screen");
    }
    h.reveal_settings("Interface · 125%");
    h.reveal_settings("Text · 125%");
    h.reveal_settings("Text scale");
    assert!(h.named("Text scale").is_some());
    h.wheel((690., 520.), -4000.);
    h.reveal_settings("Scale text separately");
    h.click("Scale text separately");
    assert!(!h.app().config.scale_text_separately);
    assert!(h.named("Text scale").is_none());
}

#[test]
fn keyboard_changes_only_the_separate_text_size() {
    let mut h = H::fixture();
    h.click("Settings");
    h.reveal_settings("Scale text separately");
    h.click("Scale text separately");
    h.reveal_settings("Text · 100%");
    let slider = h.bounds("Text scale");
    h.click_at(slider.x + slider.w / 2., slider.y + slider.h / 2.);
    let (interface, text) = (h.app().config.scale, h.app().config.text_scale);
    h.named_key(NamedKey::ArrowRight);
    let app = h.app();
    assert_eq!(app.config.scale, interface);
    assert!(
        (app.config.text_scale - text - 0.05).abs() < 0.001,
        "{text} -> {}",
        app.config.text_scale
    );
}

#[test]
fn choosing_a_renderer_updates_the_saved_choice() {
    let mut h = H::fixture();
    h.click("Settings");
    let alternate = Renderer::CHOICES[1];
    h.reveal_settings(alternate.label());
    h.click(alternate.label());
    assert_eq!(h.app().config.renderer, alternate);
    assert!(
        h.bounds(alternate.label()).w > 0.,
        "the selected renderer is named and laid out"
    );
    assert!(h.visible(Renderer::default().label()).is_some());
}

#[test]
fn a_choice_is_taken_from_the_keyboard_with_tab_enter_and_space() {
    let mut h = H::fixture();
    h.click("Settings");
    let [first, second, ..] = *Renderer::CHOICES else {
        panic!("keyboard navigation requires at least two renderer choices");
    };
    h.reveal_settings(second.label());
    // Start on the active choice on every platform, including Metal on macOS.
    assert_eq!(h.app().config.renderer, first);
    // A press takes the keyboard without showing it; Tab goes on from there.
    h.click(first.label());
    h.named_key(NamedKey::Tab);
    assert_eq!(h.focused().as_deref(), Some(second.label()));
    assert_eq!(h.app().config.renderer, first, "Tab only moves");
    h.named_key(NamedKey::Enter);
    assert_eq!(h.app().config.renderer, second, "Enter takes it");
    h.key(KeyValue::Named(NamedKey::Tab), xen::Modifiers::SHIFT);
    assert_eq!(h.focused().as_deref(), Some(first.label()));
    assert_eq!(h.app().config.renderer, second, "Shift+Tab only moves");
    h.key(KeyValue::Character(" "), xen::Modifiers::default());
    assert_eq!(h.app().config.renderer, first, "Space takes it");
}

#[test]
fn a_second_choice_is_taken_at_once_while_the_first_still_moves() {
    for reduced in [false, true] {
        let mut h = H::fixture();
        h.app_mut().config.reduce_motion = reduced;
        h.settle();
        h.click("Settings");
        let first = Renderer::CHOICES[1];
        let second = Renderer::default();
        h.reveal_settings(first.label());
        let (x, y) = h.visible(first.label()).unwrap();
        h.w.click(x, y);
        h.wait(48);
        assert_eq!(h.app().config.renderer, first);
        let (x, y) = h.visible(second.label()).unwrap();
        h.w.click(x, y);
        h.wait(16);
        assert_eq!(h.app().config.renderer, second, "motion reduced: {reduced}");
    }
}

#[test]
fn workspace_tabs_ease_the_incoming_content_unless_motion_is_reduced() {
    let position = |h: &H| h.bounds("State filter: All states").y;
    for reduced in [false, true] {
        let mut h = H::fixture();
        h.app_mut().config.reduce_motion = reduced;
        h.settle();
        let tab_y = h.visible("Services").unwrap().1;
        let (x, y) = h.visible("Services").unwrap();
        h.w.click(x, y);
        h.w.frame();
        let start = position(&h);
        h.wait(64);
        let sample = position(&h);
        assert_eq!(h.visible("Services").unwrap().1, tab_y);
        h.wait(400);
        let end = position(&h);
        if reduced {
            assert_eq!((start, sample), (end, end));
        } else {
            assert!(start > sample && sample > end, "{start} → {sample} → {end}");
        }
        h.click("Services");
        assert_eq!(
            position(&h),
            end,
            "reselecting the active tab does not replay"
        );
    }
}

#[test]
fn workspace_buttons_transition_their_fill_without_moving_in_the_toolbar() {
    for reduced in [false, true] {
        let mut h = H::fixture();
        h.app_mut().config.dark = true;
        h.app_mut().config.reduce_motion = reduced;
        h.settle();
        // The top middle of a tab's tinted face, above its picture and title.
        let tint = |h: &mut H, tab: &str| {
            let face = h.bounds(tab);
            let (x, y) = (
                (face.x + face.w / 2.).round() as usize,
                (face.y + (face.h - 28.) / 2. + 2.).round() as usize,
            );
            h.w.pixels()[y * 1180 + x]
        };
        let (selected, unselected) = (tint(&mut h, "Apps"), tint(&mut h, "Services"));
        assert_ne!(selected, unselected);
        let location = h.bounds("Services");
        let (x, y) = h.visible("Services").unwrap();
        h.w.click(x, y);
        h.wait(96);
        let (leaving, entering) = (tint(&mut h, "Apps"), tint(&mut h, "Services"));
        assert_eq!(h.bounds("Services"), location);
        h.wait(400);
        assert_eq!(tint(&mut h, "Apps"), unselected);
        assert_eq!(tint(&mut h, "Services"), selected);
        if reduced {
            assert_eq!((leaving, entering), (unselected, selected));
        } else {
            assert!(
                ![selected, unselected].contains(&leaving),
                "{leaving:x} between {unselected:x} and {selected:x}"
            );
            assert!(
                ![selected, unselected].contains(&entering),
                "{entering:x} between {unselected:x} and {selected:x}"
            );
        }
    }
}

#[test]
fn a_page_size_enlarges_only_that_pages_rows_and_text() {
    let mut h = H::fixture();
    let measure = |h: &H| {
        let scene = h.w.scene();
        // Each run of text that matches, top to bottom: its top and its size.
        let runs = |matches: &dyn Fn(&str) -> bool| -> Vec<(f32, f32)> {
            scene
                .primitives
                .iter()
                .filter_map(|primitive| match primitive {
                    xen::Primitive::Text { y, size, range, .. }
                        if matches(scene.text.get(range.clone()).unwrap_or_default()) =>
                    {
                        Some((*y, *size))
                    }
                    _ => None,
                })
                .collect()
        };
        // A name too long for its column at a larger size is cut short.
        let names = runs(&|text| text.starts_with("benchmark-pro"));
        let (first, second) = (names[0], names[1]);
        (
            (second.0 - first.0).abs(),
            first.1,
            runs(&|text| text == "Apps")[0].1,
        )
    };
    let (row, text, tab) = measure(&h);
    h.click("Settings");
    h.click("Tables & columns");
    h.reveal_settings("150%");
    h.click("150%");
    assert_eq!(h.app().config.page_scale(Workspace::Processes), 1.5);
    h.escape();
    let (scaled_row, scaled_text, scaled_tab) = measure(&h);
    assert!(
        (scaled_row / row - 1.5).abs() < 0.05,
        "rows: {row} -> {scaled_row}"
    );
    assert!(scaled_text / text > 1.3, "names: {text} -> {scaled_text}");
    assert_eq!(scaled_tab, tab, "the navigation keeps its size");
    h.click("Services");
    assert_eq!(h.app().config.page_scale(Workspace::Services), 1.);
}
