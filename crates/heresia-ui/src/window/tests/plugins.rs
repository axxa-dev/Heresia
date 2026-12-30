//! Extensions in the window: their placements, permission review, settings fields, and the native confirmation.
use super::harness::H;
use super::*;
use crate::config::Workspace;

#[cfg(unix)]
fn fixture_plugin_runtime() -> (crate::plugin_host::Lifecycle, crate::plugin_host::Runtime) {
    crate::plugin_host::Lifecycle::start(std::path::Path::new("settings.toml"), Arc::new(|| {}))
        .unwrap()
}

#[cfg(unix)]
fn wait_for_plugin_state(h: &mut H, id: &str, expected: crate::plugin_host::PluginState) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.window().dispatch(|app, ui| app.poll_package_change(ui));
        if h.app().plugins.state(id) == expected {
            h.settle();
            return;
        }
        assert!(
            Instant::now() < deadline,
            "plugin did not reach {expected:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(unix)]
#[test]
fn plugin_placements_and_confirmation_use_the_native_controls() {
    use crate::plugin_host::{Launch, Package};
    use heresia_api::{api::Manifest, layout::Attachment};
    let manifest = Manifest::parse(r#"
api_version = 2
id = "demo"
name = "Demo"
version = "1.0.0"
capabilities = ["workspace", "process-column", "process-menu", "side-panel", "status", "device-card", "settings-section"]
[workspace_options]
page = "add_page"
[[settings]]
key = "add_page"
label = "Add Demo page"
kind = { type = "toggle" }
default = false
[[actions]]
id = "stop"
label = "Stop it"
confirm = "Really stop?"
destructive = true
[[items]]
id = "page"
placement = "workspace"
title = "Demo page"
elements = [{ k = "table", columns = ["Name"], rows = [{ key = "row-1", cells = ["first row"], menu = [{ label = "Stop", action = "stop" }] }, { key = "row-2", cells = ["other row"] }] }]
[[items]]
id = "score"
placement = "process-column"
title = "Score"
[[items]]
id = "menu"
placement = "process-menu"
title = "Demo"
elements = [{ k = "button", text = "Demo stop", action = "stop" }]
[[items]]
id = "panel"
placement = "side-panel"
title = "Demo panel"
elements = [{ k = "text", text = "panel body" }]
[[items]]
id = "device"
placement = "device-card"
title = "Synthetic device"
elements = [{ k = "text", text = "Extension measurements" }]
[[items]]
id = "settings"
placement = "settings-section"
title = "Demo settings"
elements = [{ k = "button", text = "Demo settings action", action = "stop" }]
[service]
command = ["cat"]
"#).unwrap();
    let (_lifecycle, runtime) = fixture_plugin_runtime();
    let mut h = H::fixture();
    {
        let app = h.app_mut();
        app.plugins = runtime;
        app.config.plugins.insert(
            "demo".into(),
            crate::config::PluginConfig {
                enabled: true,
                digest: "test-approved".into(),
                granted_capabilities: Some(manifest.capabilities.iter().copied().collect()),
                ..Default::default()
            },
        );
        app.plugins.set_fixture_packages(vec![Package {
            manifest,
            directory: None,
            digest: "test-approved".into(),
            launch: Launch::Fixture(super::harness::QUIET_WORKER.into()),
        }]);
        app.config.hidden_tabs.push(Workspace::PluginView);
        app.start_plugin("demo");
    }
    wait_for_plugin_state(
        &mut h,
        "demo",
        crate::plugin_host::PluginState::Running { responded: false },
    );
    h.docked_panel();
    h.click("benchmark-process-00000");
    let can_force_end = heresia_core::ProcessAction::ForceEnd.supported();
    h.key(KeyValue::Named(NamedKey::Delete), xen::Modifiers::SHIFT);
    if can_force_end {
        h.named_key(NamedKey::Tab);
        assert_eq!(h.focused().as_deref(), Some("Force end"));
    } else {
        assert!(h.app().pending_control.is_none());
    }
    h.window().dispatch(|app, _| {
        assert!(
            app.request_plugin_action(plugin_view::Trigger {
                plugin: "demo".into(),
                action: "stop".into(),
                target: serde_json::Value::Null,
            })
            .unwrap()
            .is_some()
        );
    });
    h.settle();
    assert!(h.visible("Stop it?").is_some());
    assert_eq!(h.focused().as_deref(), Some("Cancel"));
    h.named_key(NamedKey::Enter);
    assert!(!h.app().plugin_confirm_open());
    if can_force_end {
        assert!(h.app().pending_control.is_some());
        assert_eq!(h.focused().as_deref(), Some("Cancel"));
        h.escape();
    }
    assert!(h.app().pending_control.is_none());
    // Restore the full-width table before checking the contributed column.
    h.click("Close properties");
    assert!(h.visible("Close properties").is_none());

    h.click("Settings");
    h.click("Extensions");
    h.click("Demo settings action");
    assert_eq!(h.focused().as_deref(), Some("Cancel"));
    h.click("Cancel");
    assert!(h.app().plugin_ui.confirm.is_none());
    assert!(h.visible("Demo settings action").is_some());
    h.click("Review permissions");
    assert_eq!(
        h.app()
            .plugin_permissions
            .review
            .as_ref()
            .map(|review| review.id.as_str()),
        Some("demo"),
    );
    h.click("Extensions");
    assert!(h.visible("Open Demo page").is_none());
    assert!(h.visible("Demo page").is_none());
    h.window().dispatch(|app, ui| {
        app.navigate_view(ui, "plugin:demo/page");
        assert!(app.settings_open);
        assert!(app.plugins.host.item("demo", "page").is_none());
    });
    h.click("Add Demo page");
    #[cfg(target_os = "linux")]
    h.window().dispatch(|app, ui| {
        let response = app
            .plugin_cli(
                crate::plugin_cli::Command::Page {
                    plugin: "demo".into(),
                    page: "page".into(),
                },
                ui,
            )
            .unwrap();
        assert_eq!(response["page"]["title"], "Demo page");
        assert!(app.settings_open);
        assert_ne!(app.config.last_workspace, Workspace::PluginView);
        assert_eq!(app.plugins.host.pages().count(), 0);
    });
    h.click("Navigation layout");
    h.reveal_settings("Show plugin workspace tabs");
    h.click("Show plugin workspace tabs");
    h.escape();
    assert!(
        h.icon_left_of("Demo page").is_some(),
        "extension tab has a glyph"
    );
    let page = h.visible("Demo page").unwrap();
    let apps = h.visible("Apps").unwrap();
    h.drag(page, apps);
    assert!(h.visible("Demo page").unwrap().0 < h.visible("Apps").unwrap().0);
    assert_eq!(h.app().config.last_workspace, Workspace::Processes);
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("layout.toml");
    {
        let app = h.app_mut();
        app.config.save(&path).unwrap();
        app.config = Config::load(&path).unwrap();
    }
    h.settle();
    assert!(h.visible("Demo page").unwrap().0 < h.visible("Apps").unwrap().0);
    h.drag(h.visible("Apps").unwrap(), h.visible("Demo page").unwrap());
    assert!(h.visible("Apps").unwrap().0 < h.visible("Demo page").unwrap().0);
    h.click("Demo page");
    assert!(!h.app().settings_open);
    assert!(h.visible("first row").is_some());
    h.click("Show hardware selector");
    assert!(h.visible("Devices").is_some());
    assert!(h.visible("first row").is_some());
    assert_eq!(h.app().config.last_workspace, Workspace::PluginView);
    h.click("Hide hardware selector");
    h.type_text("first");
    assert!(h.visible("other row").is_some());
    h.click("Search");
    h.type_text("first");
    assert!(h.visible("first row").is_some());
    assert!(h.visible("other row").is_none());
    h.escape();
    assert!(h.visible("other row").is_some());
    h.secondary("first row");
    h.click("Stop");
    {
        let app = h.app();
        let confirmation = app.plugin_ui.confirm.as_ref().expect("review row action");
        assert_eq!(confirmation.trigger.target, serde_json::json!("row-1"));
    }
    h.click("Cancel");
    h.click("Apps");
    let header = h.visible("Name").expect("the process table is open");
    h.scroll_at(header, (-320., 0.));
    h.settle();
    assert!(h.visible("Score").is_some());
    h.scroll_at(header, (320., 0.));
    h.settle();
    h.app_mut()
        .set_side_panel("apps", Attachment::Right, Some("plugin:demo/panel".into()));
    h.settle();
    assert!(h.visible("panel body").is_some());
    // The panel's width is the person's: the handle on its edge toward the page widens it, and that is kept.
    let wide = |h: &H| {
        h.app()
            .config
            .side_panel_widths
            .get("plugin:demo/panel")
            .copied()
    };
    assert_eq!(
        wide(&h),
        None,
        "until it is resized it is as wide as it was made"
    );
    h.drag((950., 400.), (890., 400.));
    let widened = wide(&h).expect("the width the pointer made is kept");
    assert!(
        (270..=290).contains(&widened),
        "dragged 60 to the left, a panel at the right edge is about that much wider: {widened}"
    );
    // A drag far past what a panel is made at is kept at the widest, never beyond.
    h.drag((950. - f32::from(widened - 220), 400.), (-2000., 400.));
    assert!(wide(&h).is_some_and(|width| width <= crate::config::SIDE_PANEL_WIDTH_RANGE.1));
    h.secondary("benchmark-process-00000");
    // The fixture service only echoes messages and has no host effects.
    // Contributed actions live in a submenu named after the plugin's manifest.
    h.click("Demo");
    h.click("Demo stop");
    assert!(h.visible("Stop it?").is_some());
    h.click("Cancel");
    assert!(!h.app().plugin_confirm_open());
    h.click("Show hardware selector");
    h.click("Synthetic device");
    assert!(h.visible("Extension measurements").is_some());
    assert_eq!(h.app().config.last_workspace, Workspace::Resources);
    {
        let app = h.app_mut();
        app.config
            .plugins
            .get_mut("demo")
            .unwrap()
            .granted_capabilities
            .as_mut()
            .unwrap()
            .remove(&heresia_api::api::Capability::Workspace);
        let Workbench {
            plugins, config, ..
        } = &mut *app;
        plugins.enforce_approvals(&config.plugins);
        assert_eq!(app.plugins.host.generation("demo"), None);
        let view = app.plugins.views(&app.config.plugins).next().unwrap();
        assert!(view.failure.unwrap().contains("re-approval"));
    }
}

/// A running extension with two side panels, one that holds a canvas and one that does not.
#[cfg(unix)]
fn canvas_panel_fixture() -> H {
    use heresia_api::api::Manifest;
    let manifest = Manifest::parse(
        r#"
api_version = 2
id = "demo"
name = "Demo"
version = "1.0.0"
capabilities = ["side-panel", "hosted-page", "canvas"]
[[items]]
id = "panel"
placement = "side-panel"
title = "Ink panel"
elements = [{ k = "canvas", id = "ink", label = "Ink", height = 120 }]
[[items]]
id = "plain"
placement = "side-panel"
title = "Plain panel"
elements = [{ k = "text", text = "plain body" }]
[service]
command = ["cat"]
"#,
    )
    .unwrap();
    let mut h = H::fixture();
    h.attach_plugin(manifest);
    h.settle();
    h
}

#[cfg(unix)]
#[test]
fn a_side_panel_that_holds_a_canvas_is_mounted_only_while_it_is_shown() {
    use heresia_api::layout::Attachment;
    let mut h = canvas_panel_fixture();
    // What the window does on each of its frames: show what the view has and tell the extensions about it.
    let frame = |h: &mut H| {
        h.settle();
        h.window().dispatch(|app, ui| app.plugin_frame(ui));
    };
    let mounted = |h: &H, item: &str| h.app().plugins.host.mount_of("demo", item).cloned();
    frame(&mut h);
    assert!(mounted(&h, "panel").is_none(), "nothing shows it yet");
    h.app_mut()
        .set_side_panel("apps", Attachment::Right, Some("plugin:demo/panel".into()));
    frame(&mut h);
    assert!(h.visible("Ink panel").is_some());
    let mount = mounted(&h, "panel").expect("shown beside the view, it is mounted");
    // It stays mounted for as long as it is shown, whatever else is redrawn.
    frame(&mut h);
    assert_eq!(mounted(&h, "panel"), Some(mount.clone()));
    // A panel with nothing to draw is never mounted.
    h.app_mut()
        .set_side_panel("apps", Attachment::Left, Some("plugin:demo/plain".into()));
    frame(&mut h);
    assert!(h.visible("plain body").is_some());
    assert!(mounted(&h, "plain").is_none());
    assert_eq!(mounted(&h, "panel"), Some(mount.clone()));
    // The same panel at both edges is one mount.
    h.app_mut()
        .set_side_panel("apps", Attachment::Left, Some("plugin:demo/panel".into()));
    frame(&mut h);
    assert_eq!(h.app().plugins.host.pages().count(), 1);
    assert_eq!(mounted(&h, "panel"), Some(mount.clone()));
    // Another view does not show it: it is let go, and mounted afresh when the view returns.
    h.click("Services");
    frame(&mut h);
    assert!(mounted(&h, "panel").is_none());
    h.click("Apps");
    frame(&mut h);
    let again = mounted(&h, "panel").expect("shown again");
    assert_ne!(again.token, mount.token, "a mount is never reused");
    // Settings covers the page and its panels.
    h.click("Settings");
    frame(&mut h);
    assert!(mounted(&h, "panel").is_none());
    h.escape();
    frame(&mut h);
    assert!(mounted(&h, "panel").is_some());
    // Taking it off the view ends the mount.
    h.app_mut().set_side_panel("apps", Attachment::Left, None);
    h.app_mut().set_side_panel("apps", Attachment::Right, None);
    frame(&mut h);
    assert_eq!(h.app().plugins.host.pages().count(), 0);
}

/// A running extension that offers two windows to attach to this one, one of which holds a canvas.
#[cfg(unix)]
fn attached_window_fixture() -> H {
    use heresia_api::api::Manifest;
    let manifest = Manifest::parse(
        r#"
api_version = 2
id = "demo"
name = "Demo"
version = "1.0.0"
capabilities = ["attached-window", "hosted-page", "canvas"]
[[items]]
id = "meter"
placement = "attached-window"
title = "Demo meter"
width = 120
height = 120
attach = { side = "bottom", offset = 200 }
elements = [{ k = "text", text = "meter body" }]
[[items]]
id = "ink"
placement = "attached-window"
title = "Demo ink"
width = 200
height = 160
elements = [{ k = "canvas", id = "ink", label = "Ink", height = 90 }]
[service]
command = ["cat"]
"#,
    )
    .unwrap();
    let mut h = H::fixture();
    h.attach_plugin(manifest);
    h.settle();
    h
}

#[cfg(unix)]
#[test]
fn the_window_of_an_extension_stands_beside_this_one_once_the_person_chose_it() {
    use heresia_api::layout::{Attached, Side};
    const METER: &str = "plugin:demo/meter";
    let mut h = attached_window_fixture();
    let frame = |h: &mut H| {
        h.settle();
        h.window().dispatch(|app, ui| app.plugin_frame(ui));
        h.settle();
    };
    // The windows beside this one that show something, the widest first.
    let shown = |h: &H| -> Vec<Rect> {
        let named = h.w.scene().satellites();
        let mut shown: Vec<Rect> = named.iter().map(|one| one.bounds).collect();
        shown.sort_by(|a, b| b.w.total_cmp(&a.w));
        let resting = shown.split_off(shown.len() - h.ui().attached.resting());
        assert!(resting.iter().all(|one| (one.w, one.h) == (1., 1.)));
        shown
    };
    // Where the desktop shows no attached windows there is nothing to choose.
    h.secondary("Apps");
    assert!(h.visible("Beside the window").is_none());
    h.escape();
    h.desktop_with_attached_windows(false);
    assert!(shown(&h).is_empty(), "an extension shows none by itself");
    h.secondary("Apps");
    assert!(h.visible("Beside the window").is_some());
    h.click("Demo meter");
    frame(&mut h);
    // Its own size, outside the window, where the extension asked for it first.
    assert_eq!(shown(&h), [Rect::new(200., 780., 120., 120.)]);
    assert!(h.visible("meter body").is_some());
    let own = h.w.scene();
    let inside = own.described().iter().map(|region| own.name(region));
    assert!(!inside.into_iter().any(|name| name == "Move Demo meter"));
    // Carried by its strip to the right side, where it is kept; the page takes none of it.
    let strip = h.visible("Move Demo meter").unwrap();
    h.drag(strip, (600., 300.));
    assert_eq!(
        shown(&h),
        [Rect::new(200., 780., 120., 120.)],
        "not into the page"
    );
    let strip = h.visible("Move Demo meter").unwrap();
    h.drag(strip, (1240., 409.));
    let right = shown(&h);
    assert_eq!(right, [Rect::new(1180., 400., 120., 120.)]);
    let kept = h.app().config.attached_windows.get(METER).copied();
    assert_eq!(
        kept,
        Some(Attached {
            side: Side::Right,
            offset: 400.
        })
    );
    // A second one, which starts at the start of the right side, stands clear of it, and the page behind Settings has
    // nothing to do with either.
    h.secondary("Apps");
    h.click("Demo ink");
    frame(&mut h);
    let two = shown(&h);
    assert_eq!(two.len(), 2);
    assert_eq!((two[0].x, two[0].w, two[0].h), (1180., 200., 160.));
    assert_eq!(two[1], right[0], "the one that was there did not move");
    assert!(two[1].y + two[1].h <= two[0].y || two[0].y + two[0].h <= two[1].y);
    // It draws on a canvas: mounted while it is shown, whatever page the window is on, and not after.
    let mounted = |h: &H| h.app().plugins.host.mount_of("demo", "ink").is_some();
    assert!(mounted(&h));
    h.click("Settings");
    frame(&mut h);
    assert!(mounted(&h) && shown(&h).len() == 2);
    h.escape();
    h.desktop_with_attached_windows(true);
    frame(&mut h);
    assert!(
        !mounted(&h),
        "a window that fills the screen has none beside it"
    );
    h.desktop_with_attached_windows(false);
    frame(&mut h);
    assert!(mounted(&h));
    h.click("Hide Demo ink");
    frame(&mut h);
    assert!(!mounted(&h));
    assert_eq!(shown(&h), right);
    // Its cross and the menu are the same choice.
    h.secondary("Apps");
    let entry = h
        .visible_in_window("Demo meter")
        .expect("its entry in the menu");
    h.click_point(entry);
    frame(&mut h);
    assert!(shown(&h).is_empty());
    assert!(h.app().config.attached_windows.is_empty());
}

#[cfg(unix)]
#[test]
fn native_permission_review_saves_only_the_selected_grant_and_retires_the_service() {
    use crate::plugin_host::{Launch, Package, PluginState};
    use heresia_api::api::{Capability, Manifest};
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("workbench.toml");
    let config = Config::default();
    config.save(&path).unwrap();
    let (_worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
    let mut app = Workbench::new(
        config,
        path.clone(),
        "test".into(),
        Services {
            settings_jobs: Some(client),
            ..Default::default()
        },
        None,
    );
    app.settings_open = true;
    app.settings_section = preferences::Section::Plugins;
    let (_lifecycle, runtime) = fixture_plugin_runtime();
    app.plugins = runtime;
    let packages = vec![Package {
        manifest: Manifest::parse(
            r#"
api_version = 2
id = "permission-probe"
name = "Permission probe"
version = "1.0.0"
capabilities = ["workspace", "process-data", "service-bridge"]
[reasons]
process-data = "Names the processes it draws."
[service]
command = ["cat"]
[[exports]]
service = "test"
version = 1
description = "Test service"
[exports.methods.get]
description = "Read test data"
capability = "process-data"
"#,
        )
        .unwrap(),
        directory: None,
        digest: "test-revision".into(),
        launch: Launch::Fixture(super::harness::QUIET_WORKER.into()),
    }];
    let mut h = H::new(app);
    // The window's first plugin update scans the package directory; the fixture stands in for what it finds.
    h.window().dispatch(|app, ui| app.plugin_frame(ui));
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.app().plugins.discovering() {
        h.window().dispatch(|app, ui| app.poll_package_change(ui));
        assert!(Instant::now() < deadline, "the package scan did not finish");
        std::thread::sleep(Duration::from_millis(2));
    }
    h.app_mut().plugins.set_fixture_packages(packages);
    h.settle();
    h.click("Permissions");
    h.click("Permission probe");
    assert!(
        h.visible("The author says: “Names the processes it draws.”")
            .is_some()
    );
    assert!(
        h.visible("Take everything back").is_none(),
        "nothing was given"
    );
    let scroll_point = h.visible("Permissions for Permission probe").unwrap();
    h.scroll_at(scroll_point, (0., -400.));
    h.settle();
    assert!(h.visible("permission-probe.test.get").is_some());
    h.scroll_at(scroll_point, (0., 400.));
    h.settle();
    // Looking at a review and closing it grants nothing.
    assert!(h.visible("Approve as shown").is_some());
    h.click("Permission probe");
    assert!(h.visible("Permissions for Permission probe").is_none());
    assert!(h.app().config.plugins.is_empty());
    h.click("Permission probe");
    // A switch is saved as it changes: there is nothing else to press.
    h.click("Workspace");
    assert_eq!(h.app().plugins.host.workers().len(), 0);

    fn finish_save(h: &mut H) {
        assert!(h.app().settings_saving);
        let deadline = Instant::now() + Duration::from_secs(3);
        while h.app().settings_saving {
            h.app_mut().poll();
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        h.settle();
    }

    finish_save(&mut h);
    let id = "permission-probe";
    assert!(
        h.visible("Approve as shown").is_none(),
        "the first switch approved the package with exactly what it shows"
    );
    assert_eq!(h.app().plugins.host.generation(id), None);
    assert!(!Config::load(&path).unwrap().plugins[id].enabled);
    h.click("Extensions");
    h.click("Enable");
    assert!(
        h.laid_out("Starting · Verifying package and launching worker")
            .is_some()
    );
    wait_for_plugin_state(&mut h, id, PluginState::Running { responded: false });
    let original = h.app().plugins.host.generation(id).unwrap();
    assert_eq!(
        Config::load(&path).unwrap().plugins[id].granted_capabilities,
        Some([Capability::Workspace].into())
    );
    assert_eq!(
        *h.app().plugins.host.grants(id).unwrap(),
        [Capability::Workspace].into()
    );
    h.click("Permissions");
    h.click("Permission probe");
    assert!(h.visible("Save preferences").is_none());
    let invalid = fixture.path().join("target-is-directory");
    std::fs::create_dir(&invalid).unwrap();
    h.app_mut().config_path = invalid;
    // Switching the grant off retires the service at once, even though the save then fails.
    h.click("Workspace");
    assert_eq!(h.app().plugins.host.generation(id), None);
    finish_save(&mut h);
    assert!(h.app().preferences_control.error.is_some());
    assert_eq!(h.app().plugins.host.generation(id), None);
    assert_eq!(
        Config::load(&path).unwrap().plugins[id].granted_capabilities,
        Some([Capability::Workspace].into())
    );
    h.app_mut().config_path = path.clone();
    // A failed save is the one time the footer offers to save by hand.
    h.click("Save preferences");
    finish_save(&mut h);
    wait_for_plugin_state(&mut h, id, PluginState::Running { responded: false });
    assert_eq!(
        Config::load(&path).unwrap().plugins[id].granted_capabilities,
        Some(Default::default())
    );
    {
        let app = h.app();
        assert!(app.plugins.host.grants(id).unwrap().is_empty());
        assert_ne!(app.plugins.host.generation(id), Some(original));
    }
    h.click("Extensions");
    assert!(h.visible("Permissions…").is_none());
    assert!(h.visible("Process inventory").is_none());
    h.click("Disable");
    assert_eq!(h.app().plugins.host.generation(id), None);
    assert!(
        h.laid_out("Stopping · Waiting for worker cleanup")
            .is_some()
    );
    wait_for_plugin_state(&mut h, id, PluginState::Stopped);
    h.click("Permissions");
    h.click("Permission probe");
    assert!(h.visible("Permissions for Permission probe").is_some());
    h.click("Process inventory");
    finish_save(&mut h);
    let saved = Config::load(&path).unwrap();
    assert!(!saved.plugins[id].enabled);
    assert_eq!(
        saved.plugins[id].granted_capabilities,
        Some([Capability::ProcessData].into())
    );
    assert_eq!(h.app().plugins.host.generation(id), None);
    h.click("Extensions");
    h.click("Enable");
    wait_for_plugin_state(&mut h, id, PluginState::Running { responded: false });
    assert_eq!(
        *h.app().plugins.host.grants(id).unwrap(),
        [Capability::ProcessData].into()
    );
    // One press takes back all of them; the extension stays enabled and starts again with none.
    h.click("Permissions");
    h.click("Permission probe");
    h.click("Workspace");
    finish_save(&mut h);
    let granted = |path: &std::path::Path| {
        let saved = Config::load(path).unwrap();
        saved.plugins[id].granted_capabilities.clone().unwrap()
    };
    assert_eq!(granted(&path).len(), 2);
    h.click("Take everything back");
    finish_save(&mut h);
    assert!(granted(&path).is_empty());
    assert!(Config::load(&path).unwrap().plugins[id].enabled);
    assert!(h.visible("Take everything back").is_none());
    wait_for_plugin_state(&mut h, id, PluginState::Running { responded: false });
    assert!(h.app().plugins.host.grants(id).unwrap().is_empty());
}

fn plugin_catalog_fixture() -> Workbench {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    let manifest = heresia_api::api::Manifest::parse(
        r#"
api_version = 2
id = "settings-probe"
name = "Settings probe"
version = "1.0.0"
[service]
kind = "wasm"
abi = 1
file = "fixture.wasm"
[[settings]]
key = "text"
label = "Ordinary text"
kind = { type = "text" }
default = "Initial value"
[[settings]]
key = "choice"
label = "Choose an option"
kind = { type = "choice", options = [
    "First moderately long manifest choice",
    "Second moderately long manifest choice",
    "Third moderately long manifest choice",
    "Fourth moderately long manifest choice",
    "Fifth moderately long manifest choice",
] }
default = "First moderately long manifest choice"
"#,
    )
    .unwrap();
    app.plugins
        .set_fixture_packages(vec![crate::plugin_host::Package {
            manifest,
            directory: None,
            digest: "settings-probe-revision".into(),
            launch: crate::plugin_host::Launch::Wasm("fixture.wasm".into()),
        }]);
    app.settings_open = true;
    app.settings_section = preferences::Section::Plugins;
    app
}

#[test]
fn plugin_text_tracks_external_commits_without_overwriting_unsaved_edits() {
    let id = "settings-probe";
    let value = |h: &H| h.app().plugin_settings_values(id)["text"].clone();
    let set = |h: &mut H, text: &str| {
        h.window().dispatch(|app, ui| {
            app.change_plugin_setting(ui, id, "text".into(), serde_json::json!(text));
        });
        h.settle();
    };
    let mut h = H::new(plugin_catalog_fixture());
    set(&mut h, "First external value");
    h.click("Apply");
    assert_eq!(value(&h), "First external value");

    h.click("First external value");
    h.named_key(NamedKey::End);
    h.type_text("x");
    set(&mut h, "Second external value");
    h.click("Apply");
    assert_eq!(value(&h), "First external valuex");

    set(&mut h, "Third external value");
    h.click("Apply");
    assert_eq!(value(&h), "Third external value");
}

#[test]
fn plugin_text_field_grows_with_the_available_settings_width() {
    let narrow = H::sized(plugin_catalog_fixture(), (760, 780));
    let wide = H::new(plugin_catalog_fixture());
    let width = |h: &H| h.control_bounds("Ordinary text").2;
    assert!(width(&wide) > width(&narrow) + 100.);
}

#[test]
fn plugin_choices_wrap_in_a_narrow_window_and_the_last_option_is_reachable() {
    let mut h = H::sized(plugin_catalog_fixture(), (760, 780));
    let option = "Fifth moderately long manifest choice";
    let first = h.visible("First moderately long manifest choice").unwrap();
    let last = h.visible(option).unwrap();
    assert!(last.1 > first.1, "the options must use more than one row");
    assert!(last.0 < 760., "the last option must fit inside the window");
    h.click(option);
    assert_eq!(
        h.app().plugin_settings_values("settings-probe")["choice"],
        option
    );
}

#[test]
fn plugin_secret_text_field_never_preloads_a_value() {
    use heresia_api::api::{Setting, SettingKind};
    let mut app = plugin_catalog_fixture();
    let id = "settings-probe";
    let mut package = app.plugins.package(id).unwrap().clone();
    package.manifest.settings.push(Setting {
        key: "masked".into(),
        label: "Masked field".into(),
        default: serde_json::Value::Null,
        kind: SettingKind::Text {
            secret: true,
            max_length: 80,
        },
        help: String::new(),
    });
    app.plugins.set_fixture_packages(vec![package]);
    app.config
        .plugins
        .entry(id.into())
        .or_default()
        .settings
        .insert(
            "masked".into(),
            toml::Value::String("synthetic fixture".into()),
        );
    let mut h = H::new(app);
    assert!(h.visible("Masked field").is_some());
    // Neither the stored value nor a mask of it is drawn, before or while the field is edited.
    for _ in 0..2 {
        assert!(h.visible("synthetic fixture").is_none());
        assert!(h.visible("••••••").is_none());
        h.click("Masked field");
    }
}

#[test]
fn the_place_of_a_local_package_can_be_typed_as_soon_as_it_is_asked_for() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Extensions");
    h.click("Install local extension…");
    h.type_text("/a/package");
    assert!(h.shows("/a/package"), "nothing had to be pressed first");
}

/// Settings on the review of a package from outside a store, whose warning is still to be read.
fn install_review_fixture() -> H {
    let mut app = plugin_catalog_fixture();
    let manifest = app
        .plugins
        .package("settings-probe")
        .unwrap()
        .manifest
        .clone();
    app.plugin_permissions.management = Some(
        crate::app::plugin_control::PackageManagement::Install(crate::plugin_host::InstallPrompt {
            ticket: 7,
            verified_store: false,
            document: Box::new(heresia_app::plugin_cli::InstallReview {
                manifest,
                digest: "reviewed".into(),
                licence: "The licence of the probe".into(),
                notice: "The notice of the probe".into(),
            }),
        }),
    );
    let mut h = H::new(app);
    h.settle();
    h
}

fn middle(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2., r.y + r.h / 2.)
}

/// Scroll the text of the review down until its end was shown.
fn read_the_warning(h: &mut H) {
    let at = h
        .visible("Install notice · package outside the store")
        .expect("the warning is shown");
    for _ in 0..12 {
        h.scroll_at((at.0, at.1 + 110.), (0., 80.));
    }
}

#[test]
fn a_package_from_outside_is_agreed_to_by_reading_and_a_whole_hold() {
    let mut h = install_review_fixture();
    if !h.shows("Hold to agree") {
        let locked = middle(h.bounds("Read to the end"));
        h.hold(locked, locked);
        h.wait(3_000);
        h.release(locked);
        assert!(!h.shows("License"), "nothing is agreed to unread");
        read_the_warning(&mut h);
    }
    let agree = middle(h.bounds("Hold to agree"));

    h.hold(agree, agree);
    h.wait(1_000);
    assert!(h.shows("Keep holding"));
    h.release(agree);
    assert!(h.shows("Hold to agree"), "let go too early");

    h.hold(agree, agree);
    h.wait(1_000);
    h.move_held(agree, (agree.0, agree.1 + 80.));
    h.wait(3_000);
    h.release((agree.0, agree.1 + 80.));
    assert!(h.shows("Hold to agree"), "let go elsewhere");

    h.hold(agree, agree);
    h.wait(1_000);
    h.window().ui.catalog.disarm();
    h.wait(3_000);
    h.release(agree);
    assert!(h.shows("Hold to agree"), "the window lost the keyboard");

    h.hold(agree, agree);
    h.wait(2_700);
    assert!(h.shows("Let go to agree"));
    h.release(agree);
    assert!(h.shows("The licence of the probe"));
}

#[test]
fn a_keyboard_agrees_by_pressing_twice() {
    let mut h = install_review_fixture();
    read_the_warning(&mut h);
    h.click("Extensions");
    for _ in 0..40 {
        if h.focused().as_deref() == Some("Hold to agree") {
            break;
        }
        h.named_key(NamedKey::Tab);
    }
    assert_eq!(h.focused().as_deref(), Some("Hold to agree"));
    h.named_key(NamedKey::Enter);
    assert!(h.shows("Press again to agree"));
    assert!(!h.shows("The licence of the probe"), "once is not enough");
    h.named_key(NamedKey::Enter);
    assert!(h.shows("The licence of the probe"));
}
