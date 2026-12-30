//! Every place of the window in the dark and the light look: what is written can be read on what is under it.
use super::*;
use crate::app::preferences::Section;

const SIZE: (u32, u32) = (1180, 780);

#[test]
fn every_place_opens_in_both_looks_and_its_words_can_be_read() {
    for dark in [true, false] {
        let mut window = demo();
        window.app_mut().app.config.dark = dark;
        settle(&mut window);
        let theme = Palette::of(&window.app().app.config);
        let ratio = |a, b| {
            let (a, b) = (ui::luminance(a), ui::luminance(b));
            (f32::max(a, b) + 0.05) / (f32::min(a, b) + 0.05)
        };
        for (what, ground) in [
            ("page", theme.background),
            ("panel", theme.panel),
            ("a selected row", theme.selected),
        ] {
            assert!(
                ratio(theme.text, ground) >= 7.,
                "text on {what}, dark={dark}"
            );
            assert!(
                ratio(theme.muted, ground) >= 4.5,
                "muted on {what}, dark={dark}"
            );
        }
        assert!(
            ratio(theme.accent, theme.panel) >= 4.5,
            "accent, dark={dark}"
        );
        let look = if dark { "dark" } else { "light" };
        for (name, workspace) in [
            ("Performance", Workspace::Resources),
            ("Services", Workspace::Services),
            ("Containers", Workspace::Containers),
            ("Apps", Workspace::Processes),
        ] {
            open_workspace(&mut window, workspace);
            assert_eq!(window.app().app.config.last_workspace, workspace);
            shot(&mut window, SIZE, &format!("pc-{look}-{name}"));
        }
        window.app_mut().dispatch(|app, fx| app.open_settings(fx));
        settle(&mut window);
        for section in [
            Section::Overview,
            Section::Appearance,
            Section::Display,
            Section::Plugins,
            Section::About,
        ] {
            window.app_mut().app.settings_section = section;
            settle(&mut window);
            assert!(window.app().app.settings_open);
            shot(&mut window, SIZE, &format!("pc-{look}-{section:?}"));
        }
    }
}

#[test]
fn every_theme_can_be_read_whatever_its_colours_are() {
    use heresia_app::themes::{Colors, built_in};
    let ratio = |a, b| {
        let (a, b) = (ui::luminance(a), ui::luminance(b));
        (f32::max(a, b) + 0.05) / (f32::min(a, b) + 0.05)
    };
    for theme in built_in() {
        let palette = Palette::from(theme.colors);
        for ground in [palette.background, palette.panel, palette.selected] {
            assert!(ratio(palette.text, ground) >= 7., "text of {}", theme.name);
            assert!(
                ratio(palette.muted, ground) >= 4.4,
                "quiet text of {}",
                theme.name
            );
        }
        assert!(
            ratio(palette.accent, palette.panel) >= 4.5,
            "accent of {}",
            theme.name
        );
    }
    // A theme that hides its words does not hide them here.
    for grey in [0, 60, 110, 128, 160, 255] {
        let one = [grey; 3];
        let palette = Palette::from(Colors {
            background: one,
            surface: one,
            raised: one,
            text: one,
            muted: one,
            accent: one,
        });
        assert!(ratio(palette.text, palette.background) >= 4.4, "{grey}");
    }
}

/// The Properties beside the window, where the desktop shows it: both in one picture, as they stand.
#[test]
fn properties_beside_the_window_can_be_looked_at() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    let mut snapshot = crate::view::synthetic(8);
    snapshot.processes[0].executable = Some("/opt/example/bin/benchmark-process".into());
    app.set_snapshot(snapshot);
    app.config.inspector_placement = crate::config::InspectorPlacement::Attached;
    let mut h = super::harness::H::sized(app, SIZE);
    h.desktop_with_attached_windows(false);
    super::panel::open_properties(&mut h);
    let panel = h.named("Process properties").unwrap();
    assert!(panel.x >= SIZE.0 as f32 && panel.h > 400.);
    assert!(h.visible("Open file location").is_some());
    let id = h
        .view()
        .ui
        .attached
        .window_of(attached::Shows::One(attached::Who::Properties));
    let size = (panel.w as u32, panel.h as u32);
    let pixels = h.w.satellite_pixels(id.unwrap()).unwrap().to_vec();
    assert_eq!(pixels.len(), (size.0 * size.1) as usize);
    if let Some(folder) = std::env::var_os("HERESIA_SHOTS") {
        picture(&folder, &pixels, size, "beside-properties");
        shot(&mut h.w, SIZE, "beside-window");
    }
}

/// A question is asked between two blades that are drawn as its card comes in.
#[test]
fn a_question_is_held_between_blades_that_are_drawn_as_it_comes_in() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(crate::view::synthetic(8));
    let mut h = super::harness::H::sized(app, SIZE);
    h.app_mut().config.reduce_motion = false;
    for severity in [Severity::Info, Severity::Success, Severity::Error] {
        h.app_mut().notifications.post(
            crate::app::notifications::Source::Application,
            format!("{severity:?}: what has happened, in a line or two"),
            severity,
            Lifetime::Permanent,
            Reach::Inside,
            Instant::now(),
        );
    }
    h.settle();
    if !heresia_core::ProcessAction::ForceEnd.supported() {
        return;
    }
    h.click("benchmark-process-00000");
    let blades = |h: &super::harness::H| {
        // Painted over everything else, so the last two of their width.
        let shapes = h.w.scene().primitives.iter().rev();
        let mut tall = shapes.filter_map(|primitive| match primitive {
            xen::Primitive::Shape { rect, .. } if rect.w == 5. => Some(rect.h),
            _ => None,
        });
        (tall.next().unwrap(), tall.next().unwrap())
    };
    let mut stroke = xen::Keystroke::new(KeyValue::Named(NamedKey::Delete));
    stroke.modifiers = xen::Modifiers::SHIFT;
    h.w.key(stroke);
    h.wait(32);
    let (left, right) = blades(&h);
    assert_eq!(left, right);
    shot(&mut h.w, SIZE, "question-coming");
    h.wait(300);
    let (whole, _) = blades(&h);
    assert!(left < whole, "{left} of {whole}");
    shot(&mut h.w, SIZE, "question");
}

/// The scene of the Ko-fi button through one round, and in the light look.
#[test]
fn the_support_scene_can_be_looked_at() {
    use crate::window::settings_view::SUPPORT_LABEL;
    for (dark, name) in [(true, "tip-dark"), (false, "tip-light")] {
        let mut h = super::harness::H::fixture();
        h.app_mut().config.dark = dark;
        h.click("Settings");
        h.click("About");
        h.reveal_settings(SUPPORT_LABEL);
        h.scroll_settings_by(-130.);
        assert!(h.named(SUPPORT_LABEL).is_some_and(|button| button.h > 90.));
        for part in 0..5 {
            shot(&mut h.w, (1180, 780), &format!("{name}-{part}"));
            h.wait(1300);
        }
    }
}

/// What one frame of a scrolled list costs, without its drawing:
/// `cargo test --release -p heresia-ui scroll_cost -- --ignored --nocapture`.
#[test]
#[ignore = "a tool: it measures"]
fn scroll_cost() {
    for (phone, size) in [(false, (1920, 1080)), (true, (412, 915))] {
        let mut app = crate::app::Workbench::new(
            crate::config::Config::default(),
            Default::default(),
            String::new(),
            Default::default(),
            None,
        );
        app.set_snapshot(crate::view::synthetic(800));
        let mut h = super::harness::H::sized(app, size);
        h.window().ui.phone.on = phone;
        h.settle();
        let middle = (size.0 as f32 / 2., size.1 as f32 / 2.);
        let frames = 600;
        let started = std::time::Instant::now();
        for frame in 0..frames {
            h.wheel_only(middle, if frame % 200 < 100 { 20. } else { -20. });
        }
        let each = started.elapsed().as_secs_f64() * 1000. / f64::from(frames);
        let (texts, all) = h.primitives();
        println!("phone {phone}: {each:.3} ms a frame, {all} primitives, {texts} texts");
    }
}
