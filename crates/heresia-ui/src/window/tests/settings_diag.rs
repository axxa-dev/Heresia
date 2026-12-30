//! The Extensions name, the Settings navigation pictures, the Diagnostics page and the motion of the Settings dialog.
use super::harness::H;
use super::*;
use crate::config::Workspace;
use crate::diagnostics::crash_watch;
use std::collections::BTreeSet;

/// The picture beside a section name in the navigation: its box and the inks of its shapes.
fn icon(h: &H, name: &str) -> (Rect, Vec<u32>) {
    let row = h.bounds(name);
    let scene = h.w.scene();
    let shapes: Vec<(Rect, u32)> = scene
        .primitives
        .iter()
        .filter_map(|primitive| match primitive {
            xen::Primitive::Shape { rect, color, .. }
                if rect.x >= row.x
                    && rect.x + rect.w <= row.x + 60.
                    && rect.y >= row.y
                    && rect.y + rect.h <= row.y + row.h =>
            {
                Some((*rect, *color))
            }
            _ => None,
        })
        .collect();
    let (rect, _) = *shapes
        .first()
        .unwrap_or_else(|| panic!("no picture beside {name}"));
    assert!(
        shapes.iter().all(|(other, _)| *other == rect),
        "one box for the picture of {name}"
    );
    (rect, shapes.into_iter().map(|(_, color)| color).collect())
}

/// Run the workbench's update until `condition` holds, for at most two seconds.
fn update(h: &mut H, condition: &dyn Fn(&H) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        h.window().dispatch(|app, ui| {
            app.update(ui, false);
        });
        h.settle();
        if condition(h) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "diagnostics job did not finish"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn every_settings_section_has_its_own_picture_and_the_extension_section_is_named_extensions() {
    let mut h = H::fixture();
    h.click("Settings");
    assert!(
        h.visible("Plugins").is_none(),
        "the section is no longer called Plugins"
    );
    let rows = [
        "Overview",
        "Language",
        "Appearance",
        "Display",
        "Tables & columns",
        "Navigation layout",
        "Monitoring",
        "Binds",
        "Extensions",
        "Permissions",
        "Diagnostics",
        "About",
    ];
    for name in rows {
        let (rect, _) = icon(&h, name);
        assert_eq!((rect.w, rect.h), (22., 22.), "{name} has a 22 px picture");
    }
    // One row is 40 px tall with 4 px between rows; Display stands between these two.
    let first = h.bounds("Appearance");
    let second = h.bounds("Tables & columns");
    assert_eq!(first.h, 40.);
    assert!(
        ((second.y - first.y) - 88.).abs() <= 1.,
        "rows are 40 px plus 4 px apart, found {}",
        second.y - first.y
    );
    h.click("Extensions");
    assert_eq!(h.app().settings_section, preferences::Section::Plugins);
    assert!(h.visible("Rescan extensions").is_some());
}

#[test]
fn a_settings_icon_keeps_its_theme_contrast_when_another_tab_is_selected() {
    for dark in [true, false] {
        let mut h = H::fixture();
        h.app_mut().config.dark = dark;
        h.settle();
        h.click("Settings");
        h.click("Binds");
        let selected = icon(&h, "Binds").1;
        h.click("Appearance");
        let unselected = icon(&h, "Binds").1;
        assert_eq!(
            selected, unselected,
            "tab selection must not wash out the icon"
        );
    }
}

#[test]
fn an_unselected_settings_icon_changes_with_the_configured_accent() {
    let mut h = H::fixture();
    h.app_mut().config.accent = [225, 98, 72];
    h.settle();
    h.click("Settings");
    let first = icon(&h, "Binds").1;
    h.app_mut().config.accent = [74, 165, 235];
    h.settle();
    let second = icon(&h, "Binds").1;
    assert_ne!(first, second, "the inactive icon ignored the new accent");
}

#[test]
fn report_ages_and_sizes_read_as_a_person_says_them() {
    use crate::window::notice_view::{age_words, size_words};
    assert_eq!(age_words(0, 30), "just now");
    assert_eq!(age_words(0, 60), "1 minute ago");
    assert_eq!(age_words(0, 300), "5 minutes ago");
    assert_eq!(age_words(0, 3_600), "1 hour ago");
    assert_eq!(age_words(0, 3 * 86_400), "3 days ago");
    // The clock moved backwards: a report from the future is not a negative time.
    assert_eq!(age_words(100, 50), "just now");
    assert_eq!(size_words(0), "0 KiB");
    assert_eq!(size_words(1), "1 KiB");
    assert_eq!(size_words(1024), "1 KiB");
    assert_eq!(size_words(1025), "2 KiB");
    assert_eq!(size_words(3 * 1024 * 1024 + 512 * 1024), "3.5 MiB");
}

#[test]
fn the_diagnostics_page_lists_hang_reports_beside_dumps_and_deletes_both() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("diagnostics");
    std::fs::create_dir_all(&folder).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let write = |name: &str, body: &[u8], seconds: u64| {
        let path = folder.join(name);
        std::fs::write(&path, body).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
            .unwrap();
    };
    write("crash-heresia-ui-1700000000000.dmp", &[0; 1536], now - 300);
    write("crash-heresia-ui-1700000000000.txt", b"text", now - 300);
    // A hang the application wrote itself: listed, and deleted with the rest.
    write("hang-20260101T000000Z.txt", b"x", now - 3 * 86_400);
    let (_worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
    let mut app = Workbench::new(
        Config::default(),
        temp.path().join("settings.toml"),
        "test".into(),
        Services {
            settings_jobs: Some(client),
            ..Services::default()
        },
        None,
    );
    app.set_snapshot(crate::view::synthetic(4));
    let mut h = H::new(app);
    h.click("Settings");
    h.click("Diagnostics");
    assert!(h.visible("crash-heresia-ui-1700000000000.dmp").is_none());
    update(&mut h, &|h| {
        h.visible("crash-heresia-ui-1700000000000.dmp").is_some()
    });
    assert!(h.visible("crash-heresia-ui-1700000000000.dmp").is_some());
    assert!(h.visible("hang-20260101T000000Z.txt").is_some());
    assert!(
        h.visible("5 minutes ago · 2 KiB").is_some(),
        "age and size are said as a person reads them"
    );
    assert!(h.visible("3 days ago · 1 KiB").is_some());
    assert!(h.visible("Desktop backend").is_some());
    assert!(h.visible("This window").is_some());
    assert!(h.visible("Off").is_some());

    h.click("Delete reports");
    update(&mut h, &|h| h.visible("No crash reports.").is_some());
    assert!(crash_watch::reports(&folder).unwrap().is_empty());
    assert!(!folder.join("hang-20260101T000000Z.txt").exists());
    assert!(!folder.join("crash-heresia-ui-1700000000000.dmp").exists());
    assert!(h.visible("hang-20260101T000000Z.txt").is_none());
    assert!(h.visible("No crash reports.").is_some());
}

#[test]
fn diagnostics_say_the_renderer_the_window_reported_and_the_saved_preference_when_it_differs() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Diagnostics");
    assert!(
        h.visible("This window does not report a native renderer.")
            .is_some(),
        "nothing is claimed before the window reports"
    );
    {
        let app = h.app_mut();
        app.renderer_backend = Some("Vulkan");
        app.renderer = "Vulkan · Example GPU".into();
        app.config.renderer = crate::config::Renderer::Vulkan;
    }
    h.settle();
    assert!(h.visible("Renderer: Vulkan").is_some());
    assert!(h.visible("Graphics device: Example GPU").is_some());
    // A preference changed in Settings applies when the window starts again.
    h.app_mut().config.renderer = crate::config::Renderer::Software;
    h.settle();
    assert!(
        h.visible("Renderer: Vulkan (preference: Software)")
            .is_some()
    );
    let summary = crate::window::notice_view::diagnostic_summary(h.app());
    assert!(summary.contains("Renderer: Vulkan\n"));
    assert!(summary.contains("Saved preference: Software"));
    assert!(
        !summary.contains("Example GPU"),
        "the summary names no device"
    );
}

#[test]
fn an_extension_row_shows_the_time_its_worker_took_to_answer() {
    let manifest = heresia_api::api::Manifest::parse(
        "api_version = 2\nid = 'probe'\nname = 'Probe'\nversion = '1.0.0'\n\
         [service]\ncommand = ['cat']",
    )
    .unwrap();
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(crate::view::synthetic(4));
    app.config.plugins.insert(
        "probe".into(),
        crate::config::PluginConfig {
            enabled: true,
            digest: "reviewed".into(),
            granted_capabilities: Some(BTreeSet::new()),
            ..Default::default()
        },
    );
    app.plugins
        .set_fixture_packages(vec![crate::plugin_host::Package {
            manifest,
            directory: None,
            digest: "reviewed".into(),
            launch: crate::plugin_host::Launch::Fixture("cat".into()),
        }]);
    app.plugins.set_fixture_start_ms("probe", 182);
    let summary = crate::window::notice_view::diagnostic_summary(&app);
    assert!(summary.contains("Slowest extension start: 182 ms"));
    assert!(!summary.contains("Probe") && !summary.contains("probe"));
    let mut h = H::new(app);
    h.click("Settings");
    h.click("Extensions");
    assert!(h.visible("Probe").is_some());
    assert!(
        h.visible("Started in 182 ms").is_some(),
        "the row says how long the worker took to answer"
    );
}

#[test]
fn a_store_link_waits_for_the_open_review_and_never_installs_a_missing_id() {
    use crate::app::plugin_control::PackageManagement;
    let mut h = H::fixture();
    let app = h.app_mut();
    app.plugin_permissions.management = Some(PackageManagement::Source);
    app.show_store_entry("superseded".into());
    app.show_store_entry("absent".into());
    assert!(matches!(
        app.plugin_permissions.management,
        Some(PackageManagement::Source)
    ));
    assert!(app.distribution.selected_entry.is_none());
    app.cancel_package_management();
    h.window().dispatch(|app, ui| app.distribution_tick(ui));
    let app = h.app();
    assert_eq!(app.distribution.selected_entry.as_deref(), Some("absent"));
    assert!(app.settings_open);
    assert!(app.plugin_permissions.management.is_none());
    assert!(!app.distribution.store_loading());
    h.settle();
    h.click("Show all extensions");
    assert!(h.app().distribution.selected_entry.is_none());
}

#[test]
fn a_window_left_on_the_extensions_workspace_shows_it_with_settings_closed() {
    let mut h = H::fixture();
    {
        let app = h.app_mut();
        app.config.last_workspace = Workspace::Plugins;
        app.settings_open = false;
    }
    h.settle();
    assert!(
        h.visible("Rescan extensions").is_some(),
        "the Extensions page is drawn, not a blank overlay"
    );
    assert!(
        h.visible("Capture crashes").is_none(),
        "the Diagnostics page is not what is shown"
    );
}

#[test]
fn the_settings_dialog_fades_only_with_motion_allowed_and_reaches_both_endpoints() {
    // How opaque the dialog is drawn: the layers around its first section's name, multiplied; `None` when closed.
    let opacity = |h: &H| -> Option<f32> {
        let scene = h.w.scene();
        let name = scene.primitives.iter().position(|primitive| {
            matches!(primitive, xen::Primitive::Text { range, .. } if scene.text.get(range.clone()) == Some("Appearance"))
        })?;
        let mut starts = Vec::new();
        let mut opacity = 1.;
        for (index, primitive) in scene.primitives.iter().enumerate() {
            match primitive {
                xen::Primitive::LayerStart | xen::Primitive::RoundedStart { .. } => {
                    starts.push(index)
                }
                xen::Primitive::LayerEnd { opacity: layer }
                    if starts
                        .pop()
                        .is_some_and(|start| start < name && name < index) =>
                {
                    opacity *= layer;
                }
                _ => {}
            }
        }
        Some(opacity)
    };
    let mut h = H::fixture();
    // Reduce motion: opening and closing are immediate.
    h.app_mut().config.reduce_motion = true;
    h.settle();
    let (x, y) = h.visible("Settings").unwrap();
    h.w.click(x, y);
    h.w.frame();
    assert_eq!(opacity(&h), Some(1.));
    h.w.key(xen::Keystroke::new(KeyValue::Named(NamedKey::Escape)));
    h.w.frame();
    assert_eq!(opacity(&h), None);
    // With motion allowed the dialog shows a partial frame before each endpoint.
    h.app_mut().config.reduce_motion = false;
    h.settle();
    h.w.click(x, y);
    h.wait(48);
    assert!(
        opacity(&h).is_some_and(|alpha| alpha > 0. && alpha < 1.),
        "{:?}",
        opacity(&h)
    );
    h.wait(300);
    assert_eq!(opacity(&h), Some(1.));
    h.w.key(xen::Keystroke::new(KeyValue::Named(NamedKey::Escape)));
    h.wait(48);
    assert!(
        opacity(&h).is_some_and(|alpha| alpha > 0. && alpha < 1.),
        "{:?}",
        opacity(&h)
    );
    h.wait(300);
    assert!(
        h.visible("Appearance").is_none(),
        "a closed dialog draws nothing"
    );
    assert_eq!(opacity(&h), None);
}
