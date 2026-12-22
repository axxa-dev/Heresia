//! The bars around the page: the quick graphs, the status bar, the navigation's tabs, and the hardware selector.
use super::harness::H;
use super::*;
use crate::config::{BarPosition, ToolbarPosition, Workspace};

#[test]
fn toolbar_menu_changes_quick_graphs_and_units_without_losing_the_list() {
    let mut h = H::fixture();
    let metric = h
        .app()
        .performance_state
        .model
        .metric("cpu/utilization")
        .unwrap()
        .name
        .clone();
    h.click("App actions");
    h.click("Configure quick graphs");
    assert!(h.visible("Apps toolbar graphs").is_some());
    h.click("MiB");
    h.click("CPU");
    h.click(&metric);
    assert_eq!(
        h.app().config.performance.byte_unit,
        heresia_core::performance::ByteUnit::MiB
    );
    assert_eq!(h.app().config.performance.quick_graphs, ["cpu/utilization"]);
    h.escape();
    assert!(
        h.visible("CPU · Utilization").is_some(),
        "enabled quick graph appears on Apps"
    );
    assert!(h.visible("benchmark-process-00000").is_some());
    h.click("App actions");
    h.click("Configure quick graphs");
    h.click("CPU");
    h.click(&metric);
    assert!(h.app().config.performance.quick_graphs.is_empty());
}

#[test]
fn status_tracks_live_selection_and_paused_refresh() {
    let mut h = H::fixture();
    h.app_mut().config.status_position = BarPosition::Bottom;
    h.settle();
    assert!(h.visible("No selection").is_some());
    assert!(h.visible("Refresh · 1500 ms").is_some());
    h.click("benchmark-process-00000");
    let pid = h.app().snapshot.processes[0].key.pid;
    assert!(
        h.visible(&format!("benchmark-process-00000 · {pid}"))
            .is_some()
    );
    h.click("App actions");
    h.click("Pause live updates");
    assert!(h.visible("Refresh paused").is_some());
    h.click("App actions");
    h.click("Resume live updates");
    assert!(h.visible("Refresh · 1500 ms").is_some());
}

#[test]
fn status_layout_controls_move_and_customize_the_bar_without_changing_navigation() {
    let mut h = H::fixture();
    h.click("Settings");
    h.click("Navigation layout");
    h.click("Status at top");
    h.click("Refresh status");
    h.click("Close settings");
    let top = h.visible("No selection").unwrap().1;
    assert!((54.0..80.0).contains(&top), "{top}");
    assert!(h.visible("Refresh · 1500 ms").is_none());
    h.click("Settings");
    h.click("Status at bottom");
    h.click("Close settings");
    assert!((754.0..780.0).contains(&h.visible("No selection").unwrap().1));
    assert!(h.visible("Refresh · 1500 ms").is_none());
    assert!(h.visible("Apps").unwrap().1 < 54.);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("profile.toml");
    {
        let app = h.app_mut();
        app.config.save(&path).unwrap();
        app.config = Config::load(&path).unwrap();
    }
    h.settle();
    assert!((754.0..780.0).contains(&h.visible("No selection").unwrap().1));
    assert!(h.visible("Refresh · 1500 ms").is_none());
}

#[cfg(unix)]
#[test]
fn status_override_replaces_the_native_slot_and_respects_user_visibility() {
    use crate::config::StatusField;
    use heresia_api::api::Manifest;
    let mut h = H::fixture();
    {
        let app = h.app_mut();
        app.config.status_position = BarPosition::Top;
        let manifest = Manifest::parse(
            r#"
api_version = 2
id = "status-provider"
name = "Test status provider"
version = "1.0.0"
capabilities = ["status", "app-control"]
[[items]]
id = "summary"
title = "Custom status"
placement = "status"
views = ["apps"]
[[items.elements]]
k = "text"
text = "Plugin replaces summary"
[service]
command = ["cat"]
"#,
        )
        .unwrap();
        h.attach_plugin(manifest);
        h.app_mut().plugins.host.overrides.insert(
            "core/status/summary".into(),
            ("status-provider".into(), Some("summary".into())),
        );
    }
    h.settle();
    let replacement = h.visible("Plugin replaces summary").unwrap();
    assert!(replacement.0 < h.visible("Refresh · 1500 ms").unwrap().0);
    assert!(h.visible("No selection").is_none());
    h.click("Services");
    assert!(h.visible("No selection").is_some());
    assert!(h.visible("Plugin replaces summary").is_none());
    h.click("Apps");
    h.app_mut()
        .config
        .hidden_status_fields
        .insert(StatusField::Plugins);
    h.settle();
    assert!(h.visible("No selection").is_some());
    assert!(h.visible("Plugin replaces summary").is_none());
}

#[cfg(unix)]
#[test]
fn extension_status_item_names_its_source_and_can_be_hidden_and_shown_again() {
    use heresia_api::api::Manifest;
    let mut h = H::fixture();
    {
        let app = h.app_mut();
        app.config.status_position = BarPosition::Top;
        let manifest = Manifest::parse(
            r#"
api_version = 2
id = "status-provider"
name = "Test status provider"
version = "1.0.0"
capabilities = ["status"]
[[items]]
id = "probe"
title = "Probe"
placement = "status"
[[items.elements]]
k = "text"
text = "WASM probe ready"
[service]
command = ["cat"]
"#,
        )
        .unwrap();
        h.attach_plugin(manifest);
    }
    h.settle();
    assert!(h.visible("WASM probe ready").is_some());
    h.secondary("WASM probe ready");
    assert!(
        // The menu names the extension by its manifest name now that it is installed.
        h.visible("Shown by the Test status provider extension")
            .is_some()
    );
    h.click("Hide this item");
    assert!(h.visible("WASM probe ready").is_none());
    assert!(
        h.app()
            .config
            .hidden_status_items
            .contains("status-provider/probe")
    );
    {
        let app = h.app_mut();
        app.settings_section = crate::app::preferences::Section::Navigation;
        app.settings_open = true;
    }
    h.settle();
    assert!(h.visible("Hidden: Test status provider · probe").is_some());
    h.click("Show");
    {
        let app = h.app_mut();
        assert!(app.config.hidden_status_items.is_empty());
        app.settings_open = false;
    }
    h.settle();
    assert!(h.visible("WASM probe ready").is_some());
}

#[test]
fn notices_stay_visible_while_settings_covers_the_window() {
    let mut h = H::fixture();
    {
        let app = h.app_mut();
        app.settings_open = true;
        app.notify_application(
            "Probe notice",
            heresia_api::api::Severity::Info,
            heresia_api::api::Lifetime::Permanent,
        );
    }
    h.settle();
    // The window is too narrow for a stack beside the dialog: the newest notice sits in its footer, which
    // has no Save button while nothing failed to save.
    let strip = h.laid_out("Application · Probe notice").unwrap();
    let last_section = h.visible("About").unwrap();
    assert!(strip.1 > last_section.1);
    assert!(h.visible("Save preferences").is_none());
    assert!(h.visible("Probe notice").is_none());
    h.click("Dismiss notification");
    assert!(h.app().notifications.entries().is_empty());
    assert!(h.laid_out("Application · Probe notice").is_none());
}

#[test]
fn navigation_merges_graphs_only_at_the_same_edge_and_keeps_menu_on_the_right() {
    let mut h = H::fixture();
    {
        let app = h.app_mut();
        app.config.header_position = ToolbarPosition::Bottom;
        app.config.toolbar_position = ToolbarPosition::Bottom;
        app.config.performance.quick_graphs = vec!["cpu/utilization".into()];
    }
    h.settle();
    let overview = h.visible("Quick graphs").unwrap();
    let card = h.visible("CPU · Utilization").unwrap();
    let nav = h.visible("Apps").unwrap();
    let menu = h.visible("App actions").unwrap();
    assert!((726.0..780.0).contains(&overview.1));
    assert!((nav.1 - overview.1).abs() < 4. && (menu.1 - overview.1).abs() < 4.);
    assert!(overview.0 < card.0 && card.0 < nav.0 && nav.0 < menu.0);
    h.click("Quick graphs");
    assert!(h.visible("Apps toolbar graphs").is_some());
    h.escape();
    h.app_mut().config.toolbar_position = ToolbarPosition::Top;
    h.settle();
    assert!(h.visible("Quick graphs").unwrap().1 < 46.);
    assert!((726.0..780.0).contains(&h.visible("Apps").unwrap().1));
}

#[test]
fn main_navigation_respects_the_saved_tab_order_and_visibility() {
    let mut h = H::fixture();
    {
        let app = h.app_mut();
        // The default puts Performance first; a saved order with Apps ahead of it must win.
        app.config.tab_order.swap(0, 1);
        app.config.hidden_tabs.push(Workspace::Services);
    }
    h.settle();
    assert!(
        h.visible("Heresia").is_none(),
        "navigation owns the titlebar"
    );
    assert!(h.visible("Apps").unwrap().0 < h.visible("Settings").unwrap().0);
    assert!(h.visible("Apps").unwrap().0 < h.visible("Performance").unwrap().0);
    assert!(h.visible("Services").is_none());
    h.click("Performance");
    assert_eq!(h.app().config.last_workspace, Workspace::Resources);
}

#[test]
fn compact_header_keeps_the_native_workspaces_and_settings_reachable() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(crate::view::synthetic(8));
    app.config.performance.quick_graphs = vec!["cpu/utilization".into(), "memory/used".into()];
    let mut h = H::sized(app, (620, 400));
    assert!(h.visible("Heresia").is_none());
    for title in ["Apps", "Performance", "Services", "Containers", "Settings"] {
        let (x, y) = h
            .visible(title)
            .unwrap_or_else(|| panic!("hidden: {title}"));
        assert!((0.0..620.0).contains(&x) && (0.0..54.0).contains(&y));
    }
    assert!(h.visible("CPU · Utilization").is_none());
    h.click("Quick graphs");
    assert!(h.visible("Apps toolbar graphs").is_some());
    h.escape();
    h.click("Services");
    assert_eq!(h.app().config.last_workspace, Workspace::Services);
    h.click("Settings");
    assert!(h.app().settings_open);
}

#[test]
fn dragging_a_workspace_tab_changes_order_without_opening_it_and_persists() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workbench.toml");
    let config = Config::default();
    config.save(&path).unwrap();
    let (_worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
    let mut h = H::new(Workbench::new(
        config,
        path.clone(),
        "test".into(),
        Services {
            settings_jobs: Some(client),
            ..Default::default()
        },
        None,
    ));
    let source = h.visible("Services").unwrap();
    let target = h.visible("Apps").unwrap();
    h.pointer_to(source);
    h.press_at(source);
    h.pointer_to(target);
    h.settle();
    let drag_x = h.control_bounds("Moving Services").0;
    h.pointer_to((target.0 + 20., target.1));
    h.settle();
    assert!(h.control_bounds("Moving Services").0 > drag_x);
    h.release(target);
    h.settle();
    assert!(h.visible("Services").unwrap().0 < h.visible("Apps").unwrap().0);
    assert_eq!(h.app().config.last_workspace, Workspace::Processes);
    // Services lands on Apps, the second tab of the default order, and takes its place.
    let moved = [
        Workspace::Resources,
        Workspace::Services,
        Workspace::Processes,
    ];
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let saved = Config::load(&path).unwrap();
        if saved.tab_order[..3] == moved {
            assert_eq!(saved.last_workspace, Workspace::Processes);
            break;
        }
        assert!(Instant::now() < deadline, "tab order was not saved");
        std::thread::sleep(Duration::from_millis(10));
    }
    h.click("Services");
    assert_eq!(h.app().config.last_workspace, Workspace::Services);
}

#[test]
fn releasing_in_the_free_header_space_moves_a_tab_to_the_end() {
    let mut h = H::fixture();
    let source = h.visible("Apps").unwrap();
    let (last_x, _, last_width, _) = h.control_bounds("Resize Containers tab");
    let (actions_x, _, _, _) = h.control_bounds("App actions");
    let last_edge = last_x + last_width;
    assert!(actions_x > last_edge, "the header has a free drop region");
    h.drag(source, ((last_edge + actions_x) / 2., source.1));
    assert!(h.visible("Containers").unwrap().0 < h.visible("Apps").unwrap().0);
    assert_eq!(h.app().config.last_workspace, Workspace::Processes);
}

#[test]
fn workspace_context_menu_moves_a_tab_without_activating_it() {
    let mut h = H::fixture();
    h.secondary("Services");
    h.click("Move tab left");
    h.secondary("Services");
    h.click("Move tab left");
    assert!(h.visible("Services").unwrap().0 < h.visible("Performance").unwrap().0);
    assert_eq!(h.app().config.last_workspace, Workspace::Processes);
    h.secondary("Services");
    h.click("Move tab right");
    assert!(h.visible("Performance").unwrap().0 < h.visible("Services").unwrap().0);
}

#[test]
fn quick_graphs_stay_at_the_bottom_and_open_the_pinned_metric() {
    let mut h = H::fixture();
    h.app_mut().config.toolbar_position = ToolbarPosition::Bottom;
    h.settle();
    h.click("App actions");
    h.click("Configure quick graphs");
    h.click("CPU");
    h.click("Utilization");
    h.click("CPU");
    h.click("Physical memory and swap");
    h.click("Memory used");
    h.escape();
    // The middle of each pinned tile, which its legend names.
    let tile = |h: &H, legend: &str| {
        let scene = h.w.scene();
        scene
            .described()
            .iter()
            .find(|region| scene.name(region).starts_with(&format!("{legend}: ")))
            .map(|region| {
                (
                    region.bounds.x + region.bounds.w / 2.,
                    region.bounds.y + region.bounds.h / 2.,
                )
            })
    };
    let cpu = tile(&h, "CPU · Utilization").expect("CPU graph legend");
    let memory = tile(&h, "Memory · Memory used").expect("memory graph legend");
    assert!(
        (cpu.1 - memory.1).abs() < 1. && (120. ..145.).contains(&(memory.0 - cpu.0)),
        "pinned metrics share one compact row"
    );
    assert!(
        h.visible("No selection").is_none(),
        "the quick-graph footer has no second status row"
    );
    assert!(cpu.1 > 650., "quick graphs belong below the process list");

    assert!(
        cpu.1 > h.visible("App actions").unwrap().1,
        "the quick graph remains below the titlebar",
    );
    h.click("CPU · Utilization");
    let app = h.app();
    assert_eq!(app.config.last_workspace, Workspace::Resources);
    assert_eq!(
        app.config.performance.focus_metric.as_deref(),
        Some("cpu/utilization")
    );
}

#[test]
fn devices_selector_does_not_navigate_until_a_device_is_selected() {
    let mut h = H::fixture();
    for (tab, workspace) in [
        ("Apps", Workspace::Processes),
        ("Services", Workspace::Services),
        ("Containers", Workspace::Containers),
    ] {
        if tab == "Apps" {
            let before = h.laid_out("benchmark-process-00000").unwrap();
            h.click("Show hardware selector");
            // The narrower name column shortens the row's name.
            let after = h.laid_out("benchmark-process…").unwrap();
            assert!(after.0 > before.0 && (after.1 - before.1).abs() < 1.);
            let (x, y, width, height) = h.control_bounds("Resize hardware selector");
            let grip = (x + width / 2., y + height / 2.);
            h.drag(grip, (grip.0 + 38., grip.1));
            assert!((h.control_bounds("Resize hardware selector").0 - x - 38.).abs() < 2.);
            h.click("Settings");
            // Settings covers the window; the selector stays drawn beneath it, out of reach.
            let scene = h.w.scene();
            assert!(
                scene
                    .described()
                    .iter()
                    .any(|region| region.blocked && scene.name(region) == "Devices")
            );
            h.click("Close settings");
            h.click("Hide hardware selector");
        }
        h.click(tab);
        assert!(h.visible("Devices").is_none());
        h.click("Show hardware selector");
        assert!(h.visible("Physical memory and swap").is_some());
        assert_eq!(h.app().config.last_workspace, workspace);
        h.click("Hide hardware selector");
        assert!(h.visible("Devices").is_none());
    }
    h.click("Show hardware selector");
    h.click("Apps");
    assert!(h.visible("Physical memory and swap").is_some());
    h.click("Physical memory and swap");
    let app = h.app();
    assert_eq!(app.config.last_workspace, Workspace::Resources);
    assert_eq!(app.config.hardware_panel_open, Some(true));
    assert_eq!(app.config.performance.selected.as_deref(), Some("memory"));
    assert!(
        h.visible("Memory used").is_some(),
        "selection opened the device detail"
    );
}

#[test]
fn the_performance_page_opens_with_its_hardware_selector_every_time() {
    let mut h = H::fixture();
    let shown = |h: &H| h.visible("Resize hardware selector").is_some();
    // Closed beside the process list, where it is an extra.
    h.window()
        .dispatch(|app, ui| app.set_device_sidebar(ui, false, true));
    h.settle();
    assert!(!shown(&h));
    assert_eq!(h.app().config.hardware_panel_open, Some(false));
    h.window()
        .dispatch(|app, ui| app.switch_workspace(ui, Workspace::Resources));
    h.settle();
    assert!(shown(&h), "the Performance page opens with its selector");
    // Hidden while on the page, it is hidden there and nowhere remembered.
    h.window()
        .dispatch(|app, ui| app.set_device_sidebar(ui, false, true));
    h.settle();
    assert!(!shown(&h));
    h.window()
        .dispatch(|app, ui| app.switch_workspace(ui, Workspace::Processes));
    h.settle();
    assert!(!shown(&h), "beside the list it is as it was left there");
    h.window()
        .dispatch(|app, ui| app.switch_workspace(ui, Workspace::Resources));
    h.settle();
    assert!(shown(&h), "and the page opens with it again");
    // Left open beside the list, it is still open there after a visit to the page where it was hidden.
    h.window().dispatch(|app, ui| {
        app.switch_workspace(ui, Workspace::Processes);
        app.set_device_sidebar(ui, true, true);
        app.switch_workspace(ui, Workspace::Resources);
        app.set_device_sidebar(ui, false, true);
        app.switch_workspace(ui, Workspace::Services);
    });
    h.settle();
    assert!(shown(&h));
    assert_eq!(h.app().config.hardware_panel_open, Some(true));
}

#[test]
fn device_options_use_arrow_wrap_and_home_end_to_change_the_real_detail() {
    let mut h = H::fixture();
    h.click("Performance");
    let (first, last) = {
        let app = h.app();
        let devices = app
            .config
            .performance
            .ordered_devices(app.performance_state.model.catalog(), false);
        (devices[0].id.clone(), devices.last().unwrap().id.clone())
    };
    let selected = |h: &H| h.app().config.performance.selected.clone();
    h.click("CPU");
    h.named_key(NamedKey::End);
    assert_eq!(selected(&h), Some(last.clone()));
    h.named_key(NamedKey::ArrowDown);
    assert_eq!(selected(&h), Some(first.clone()));
    h.named_key(NamedKey::ArrowUp);
    assert_eq!(selected(&h), Some(last));
    h.named_key(NamedKey::Home);
    assert_eq!(selected(&h), Some(first));
}

#[test]
fn concept_performance_search_opens_the_selector_and_filters_by_device_description() {
    let mut h = H::fixture();
    h.click("Performance");
    h.click("Hide hardware selector");
    h.click("Search");
    h.type_text("Physical memory");
    let scope = contextual_search::Scope::Performance;
    assert_eq!(h.app().search_query(&scope), "Physical memory");
    assert!(h.view().search_is_open(&scope));
    assert!(h.visible("Hide hardware selector").is_some());
    assert!(h.laid_out("Physical memory and swap").is_some());
    assert!(h.visible("Memory used").is_some());
    assert!(h.laid_out("CPU").is_none());
    h.escape();
    assert!(h.laid_out("CPU").is_some());
    assert_eq!(h.app().config.last_workspace, Workspace::Resources);
}

#[test]
fn concept_devices_drag_from_the_card_without_opening_edit_or_changing_workspace() {
    let mut h = H::fixture();
    {
        let app = h.app_mut();
        let preferences = &mut app.config.performance;
        preferences.order = ["cpu", "detached-drive", "memory", "io"]
            .map(String::from)
            .to_vec();
        preferences.hidden.insert("io".into());
    }
    h.click("Show hardware selector");
    assert!(h.visible("Edit hardware devices").is_some());
    let source = h.laid_out("Memory").expect("visible Memory card");
    let cpu = h.laid_out("CPU").expect("visible CPU card");
    h.drag(source, (source.0, cpu.1));
    assert!(h.laid_out("Memory").unwrap().1 < h.laid_out("CPU").unwrap().1);
    let app = h.app();
    assert_eq!(app.config.last_workspace, Workspace::Processes);
    assert!(!app.edit_devices);
    assert_eq!(
        &app.config.performance.order[..4],
        ["memory", "detached-drive", "cpu", "io"]
    );
}

#[test]
fn editing_devices_reorders_and_hides_without_resetting_history() {
    let mut h = H::fixture();
    h.app_mut().config.hardware_panel_width = 144;
    let mut snapshot = crate::view::synthetic(8);
    snapshot.sequence += 1;
    snapshot.hardware.drives = (0..16)
        .map(|index| heresia_core::Drive {
            id: format!("test-{index}"),
            name: format!("Test disk {index}"),
            capacity_bytes: 1_000_000_000,
            ..Default::default()
        })
        .collect();
    h.app_mut().set_snapshot(snapshot);
    h.settle();
    assert!(h.visible("Hide Memory").is_none());
    let [cpu, memory] = ["cpu", "memory"].map(|id| {
        let app = h.app();
        let device = app
            .performance_state
            .model
            .catalog()
            .devices
            .iter()
            .find(|device| device.id == id)
            .unwrap();
        device.name.clone()
    });
    let history = || {
        h.app()
            .performance_state
            .model
            .history("cpu/utilization")
            .unwrap()
            .iter()
            .map(|sample| (sample.time_millis, sample.value))
            .collect::<Vec<_>>()
    };
    let before = history();
    h.click("Performance");
    h.click("Hide hardware selector");
    assert_eq!(h.app().device_sidebar, Some(false));
    h.secondary("Performance");
    h.click("Choose visible devices");
    assert_eq!(h.app().device_sidebar, Some(true));
    let source = h.visible(&format!("Reorder {memory}")).unwrap();
    let (x, y) = h.visible(&format!("Reorder {cpu}")).unwrap();
    let target = (x, y - 8.);
    h.pointer_to(source);
    h.press_at(source);
    h.pointer_to(target);
    h.settle();
    assert!(h.visible(&format!("Moving {memory}")).is_some());
    assert!(
        h.control_bounds(&format!("Reorder {memory}")).1
            < h.control_bounds(&format!("Reorder {cpu}")).1,
        "the list already reorders while the pointer is held"
    );
    assert!(h.app().config.performance.order.is_empty());
    h.escape();
    assert!(h.visible(&format!("Moving {memory}")).is_none());
    assert!(h.visible("Done editing devices").is_some());
    h.release(target);
    assert!(h.app().config.performance.order.is_empty());
    h.pointer_to(source);
    h.press_at(source);
    h.pointer_to(target);
    h.release(target);
    h.settle();
    assert_eq!(
        h.app().config.performance.order.first().map(String::as_str),
        Some("memory")
    );
    h.click(&format!("Hide {memory}"));
    assert!(h.visible(&format!("Show {memory}")).is_some());
    assert!(
        h.control_bounds(&format!("Reorder {memory}")).1
            < h.control_bounds(&format!("Reorder {cpu}")).1
    );
    assert!(h.app().config.performance.hidden.contains("memory"));
    assert!(
        ({
            let app = h.app();
            app.performance_state
                .model
                .history("cpu/utilization")
                .unwrap()
                .iter()
                .map(|sample| (sample.time_millis, sample.value))
                .collect::<Vec<_>>()
        }) == before
    );
    h.click("Done editing devices");
    assert!(h.laid_out(&memory).is_none());
    h.click("Edit hardware devices");
    h.click(&format!("Show {memory}"));
    h.click("Done editing devices");
    assert!(h.laid_out(&memory).is_some());
    assert!(!h.app().edit_devices);
}
