use super::*;

#[test]
fn text_follows_the_interface_scale_until_it_is_sized_separately() {
    let mut h = Harness::fixture();
    h.click("Settings");
    assert!(h.visible("Interface and text").is_some());
    assert!(
        h.visible("Text scale").is_none(),
        "no second slider while linked"
    );
    h.link.0.app.borrow_mut().config.scale = 1.25;
    h.settle();
    h.reveal_settings("Scale text separately");
    h.click("Scale text separately");
    {
        let app = h.link.0.app.borrow();
        assert!(app.config.scale_text_separately);
        assert_eq!(app.config.text_scale, 1.25, "starts from what is on screen");
    }
    h.reveal_settings("Text scale");
    assert!(h.visible("Text scale").is_some());
    assert!(h.visible("Interface").is_some());
    h.click("Scale text separately");
    assert!(!h.link.0.app.borrow().config.scale_text_separately);
    assert!(h.visible("Text scale").is_none());
}

#[test]
fn keyboard_changes_only_the_separate_text_size() {
    let mut h = Harness::fixture();
    h.click("Settings");
    h.reveal_settings("Scale text separately");
    h.click("Scale text separately");
    h.reveal_settings("Text scale");
    let (x, y, width, height) = h.control_bounds("Text scale");
    let point = (x + width / 2., y + height / 2.);
    h.runner.click_at(point);
    h.settle();
    let (interface, text) = {
        let app = h.link.0.app.borrow();
        (app.config.scale, app.config.text_scale)
    };
    h.key(Key::Named(NamedKey::ArrowRight), Modifiers::empty());
    let app = h.link.0.app.borrow();
    assert_eq!(app.config.scale, interface);
    assert!((app.config.text_scale - text - 0.05).abs() < 0.001);
}

#[test]
fn choosing_a_renderer_updates_the_saved_choice() {
    let mut h = Harness::fixture();
    h.click("Settings");
    h.runner.scroll_at((690., 520.), (0., -310.));
    h.settle();
    let alternate = Renderer::CHOICES[1];
    h.click(alternate.label());
    assert_eq!(h.link.0.app.borrow().config.renderer, alternate);
    let (_, _, width, _) = h.control_bounds(alternate.label());
    assert!(width > 0., "the selected renderer is named and laid out");
    assert!(h.visible(Renderer::default().label()).is_some());
}

#[test]
fn a_choice_is_taken_from_the_keyboard_with_tab_enter_and_space() {
    let mut h = Harness::fixture();
    h.click("Settings");
    h.runner.scroll_at((690., 520.), (0., -310.));
    h.settle();
    let [first, second, ..] = *Renderer::CHOICES else {
        panic!("keyboard navigation requires at least two renderer choices");
    };
    // Start on the active choice on every platform, including Metal on macOS.
    assert_eq!(h.link.0.app.borrow().config.renderer, first);
    h.click(first.label());
    assert_eq!(h.focused_label().as_deref(), Some(first.label()));
    h.key(Key::Named(NamedKey::Tab), Modifiers::empty());
    assert_eq!(h.focused_label().as_deref(), Some(second.label()));
    assert_eq!(
        h.link.0.app.borrow().config.renderer,
        first,
        "Tab only moves"
    );
    h.key(Key::Named(NamedKey::Enter), Modifiers::empty());
    assert_eq!(
        h.link.0.app.borrow().config.renderer,
        second,
        "Enter takes it"
    );
    h.key(Key::Named(NamedKey::Tab), Modifiers::SHIFT);
    assert_eq!(h.focused_label().as_deref(), Some(first.label()));
    assert_eq!(
        h.link.0.app.borrow().config.renderer,
        second,
        "Shift+Tab only moves"
    );
    h.key(Key::Character(" ".into()), Modifiers::empty());
    assert_eq!(
        h.link.0.app.borrow().config.renderer,
        first,
        "Space takes it"
    );
}

#[test]
fn a_second_choice_is_taken_at_once_while_the_slime_still_flows() {
    for reduced in [false, true] {
        let mut h = Harness::fixture();
        h.link.0.app.borrow_mut().config.reduce_motion = reduced;
        h.settle();
        h.click("Settings");
        h.runner.scroll_at((690., 520.), (0., -310.));
        h.settle();
        if !reduced {
            // Slow enough that the first slime is still on its way when the second choice is made.
            h.runner.animation_clock().set_speed(0.25);
        }
        let first = Renderer::CHOICES[1];
        let second = Renderer::default();
        h.click(first.label());
        assert_eq!(h.link.0.app.borrow().config.renderer, first);
        h.wait(65);
        h.click(second.label());
        assert_eq!(
            h.link.0.app.borrow().config.renderer,
            second,
            "motion reduced: {reduced}"
        );
    }
}

#[test]
fn workspace_tabs_ease_the_incoming_content_unless_motion_is_reduced() {
    let position = |h: &Harness| h.visible("State filter: All states").unwrap().1;
    for reduced in [false, true] {
        let mut h = Harness::fixture();
        h.runner.animation_clock().set_speed(0.25);
        h.link.0.app.borrow_mut().config.reduce_motion = reduced;
        h.settle();
        let tab_y = h.visible("Services").unwrap().1;
        h.click("Services");
        let start = position(&h);
        h.wait(80);
        let sample = position(&h);
        assert_eq!(h.visible("Services").unwrap().1, tab_y);
        h.wait(950);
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
    use freya_engine::prelude::SkImage;
    for reduced in [false, true] {
        let mut h = Harness::fixture();
        h.runner.animation_clock().set_speed(0.25);
        {
            let mut app = h.link.0.app.borrow_mut();
            app.config.dark = true;
            app.config.reduce_motion = reduced;
        }
        h.settle();
        let tint = |h: &mut Harness, tab: &str| {
            let (x, y) = h.visible(tab).unwrap();
            let frame = SkImage::from_encoded(h.runner.render())
                .and_then(|image| image.make_raster_image(None, None))
                .unwrap();
            frame
                .peek_pixels()
                .unwrap()
                .get_color((x.round() as i32, (y - 11.).round() as i32))
                .b()
        };
        let selected = tint(&mut h, "Apps");
        assert!(selected > 0);
        let location = h.visible("Services");
        h.click("Services");
        h.wait(110);
        let (leaving, entering) = (tint(&mut h, "Apps"), tint(&mut h, "Services"));
        assert_eq!(h.visible("Services"), location);
        h.wait(760);
        assert_eq!(tint(&mut h, "Apps"), 0);
        assert_eq!(tint(&mut h, "Services"), selected);
        if reduced {
            assert_eq!((leaving, entering), (0, selected));
        } else {
            assert!((1..selected).contains(&leaving), "{leaving} of {selected}");
            assert!(
                (1..selected).contains(&entering),
                "{entering} of {selected}"
            );
        }
    }
}

#[test]
fn reduce_motion_disables_the_toolkit_clock_and_restores_only_its_own_change() {
    let mut h = Harness::fixture();
    let clock = h.runner.animation_clock().clone();
    clock.enable();
    h.link.0.app.borrow_mut().config.reduce_motion = true;
    h.settle();
    assert!(clock.speed() >= AnimationClock::DISABLED_SPEED);
    h.link.0.app.borrow_mut().config.reduce_motion = false;
    h.settle();
    assert_eq!(clock.speed(), AnimationClock::DEFAULT_SPEED);
    // A clock disabled by someone else is left alone.
    clock.disable();
    h.link.0.app.borrow_mut().config.reduce_motion = true;
    h.settle();
    h.link.0.app.borrow_mut().config.reduce_motion = false;
    h.settle();
    assert!(clock.speed() >= AnimationClock::DISABLED_SPEED);
}

#[test]
fn a_page_size_enlarges_only_that_pages_rows_pictures_and_text() {
    let mut h = Harness::fixture();
    let measure = |h: &Harness| {
        let area = |matches: &dyn Fn(&str) -> bool| {
            h.runner
                .find(|node, element| {
                    let label = Label::try_downcast(element)?;
                    let area = node.layout().area;
                    (matches(label.text.as_ref()) && area.width() > 0.).then_some(area)
                })
                .unwrap()
        };
        let first = area(&|text| text == "benchmark-process-00000");
        let second = area(&|text| text == "benchmark-process-00001");
        (
            (second.center().y - first.center().y).abs(),
            first.height(),
            area(&|text| text.starts_with("▾ ")).height(),
            area(&|text| text == "Apps").height(),
        )
    };
    let (row, text, group, tab) = measure(&h);
    h.click("Settings");
    h.click("Tables & columns");
    h.reveal_settings("150%");
    h.click("150%");
    assert_eq!(
        h.link
            .0
            .app
            .borrow()
            .config
            .page_scale(Workspace::Processes),
        1.5
    );
    h.escape();
    let (scaled_row, scaled_text, scaled_group, scaled_tab) = measure(&h);
    assert!(
        (scaled_row / row - 1.5).abs() < 0.05,
        "rows: {row} -> {scaled_row}"
    );
    assert!(scaled_text / text > 1.3, "names: {text} -> {scaled_text}");
    assert!(
        scaled_group / group > 1.3,
        "group heading: {group} -> {scaled_group}"
    );
    assert_eq!(scaled_tab, tab, "the navigation keeps its size");
    h.click("Services");
    assert_eq!(
        h.link.0.app.borrow().config.page_scale(Workspace::Services),
        1.
    );
}
