//! The process table and the native workbench around it: launching, sibling order, filters, columns, states,
//! properties, header gestures and tabs.
use super::harness::H;
use super::*;
use crate::config::Workspace;
use crate::view::Sort;
use std::collections::HashSet;
use std::time::Instant;

#[cfg(unix)]
#[test]
fn process_launch_from_the_native_menu_requires_submission_and_starts_the_exact_executable() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = tempfile::tempdir().unwrap();
    let executable = fixture.path().join("fixture executable");
    let marker = fixture.path().join("fixture executable.ran");
    std::fs::write(
        &executable,
        "#!/bin/sh\nprintf '%s\\0' \"$@\" > \"$0.ran\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o700)).unwrap();
    let (wake, ready) = std::sync::mpsc::channel();
    let (_worker, jobs) = crate::jobs::Runtime::start(Arc::new(move || {
        let _ = wake.send(());
    }))
    .unwrap();
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services {
            jobs: Some(jobs),
            ..Services::default()
        },
        None,
    );
    app.set_snapshot(crate::view::synthetic(3));
    let mut h = H::new(app);
    h.click("App actions");
    h.click("Run process…");
    h.click("Run");
    assert!(
        h.visible("Enter an executable name or an absolute path.")
            .is_some()
    );
    h.escape();
    assert!(h.visible("Run process dialog").is_none());
    assert!(!marker.exists());

    h.click("App actions");
    h.click("Run process…");
    h.click("Executable name or path");
    h.type_text(&executable.to_string_lossy());
    h.click("Add argument");
    h.click("Argument 1");
    h.type_text("literal ; text");
    h.click("Add argument");
    h.click("Argument 2");
    h.type_text(&marker.to_string_lossy());
    h.click("Run");
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    h.window().dispatch(|app, ui| {
        app.update(ui, false);
    });
    h.settle();
    assert!(h.visible("Run process dialog").is_none());
    assert!(h.app().status.starts_with("Process started"));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(bytes) = std::fs::read(&marker) {
            let mut values = bytes.split(|&byte| byte == 0);
            assert_eq!(values.next(), Some(b"literal ; text".as_slice()));
            assert!(
                values
                    .next()
                    .is_some_and(|value| value == marker.to_string_lossy().as_bytes())
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "launch did not pass the literal argument"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn dragging_a_process_moves_only_its_sibling_order_and_survives_reopen() {
    let mut snapshot = crate::view::synthetic(5);
    let parent = snapshot.processes[0].key.pid;
    snapshot.processes[1].parent_pid = Some(parent);
    snapshot.processes[2].parent_pid = Some(parent);
    let mut h = H::fixture();
    h.app_mut().set_snapshot(snapshot.clone());
    h.settle();
    let source = h.laid_out("benchmark-process-00002").unwrap();
    let sibling = h.laid_out("benchmark-process-00001").unwrap();
    let root = h.laid_out("benchmark-process-00003").unwrap();
    h.drag(source, (root.0, root.1 - 6.));
    assert!(h.app().config.process_row_order.tree.is_empty());
    h.pointer_to(source);
    h.press_at(source);
    // The engine offers a row's drag once the pointer has moved along the list.
    let target = (sibling.0, sibling.1 - 6.);
    h.pointer_to(target);
    assert!(
        h.ui().processes.dragging(),
        "moving the held row must arm the drag"
    );
    assert!(
        h.visible("Moving process benchmark-process-00002")
            .is_some(),
        "mouse movement must show a ghost"
    );
    assert!(h.laid_out("benchmark-process-00002").unwrap().1 < sibling.1 + 1.);
    assert!(h.app().config.process_row_order.tree.is_empty());
    h.escape();
    assert!(
        h.visible("Moving process benchmark-process-00002")
            .is_none()
    );
    assert!(h.laid_out("benchmark-process-00002").unwrap().1 > sibling.1);
    h.release(target);
    h.settle();
    assert!(h.app().config.process_row_order.tree.is_empty());
    assert!(h.app().selected.is_none());
    h.pointer_to(source);
    h.press_at(source);
    h.settle();
    h.pointer_to(target);
    h.settle();
    h.release(target);
    h.settle();
    assert!(h.laid_out("benchmark-process-00002").unwrap().1 < sibling.1 + 1.);
    assert!(h.app().selected.is_none());
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    h.app().config.save(&path).unwrap();
    let mut restarted = Workbench::new(
        Config::load(&path).unwrap(),
        path,
        String::new(),
        Services::default(),
        None,
    );
    restarted.set_snapshot(snapshot);
    let h = H::new(restarted);
    assert!(
        h.laid_out("benchmark-process-00002").unwrap().1
            < h.laid_out("benchmark-process-00001").unwrap().1
    );
}

#[test]
fn process_table_state_filter_keeps_ancestors_and_can_be_cleared() {
    let mut snapshot = crate::view::synthetic(4);
    snapshot.processes[0].status = "Sleeping".into();
    snapshot.processes[1].status = "Stopped".into();
    snapshot.processes[1].parent_pid = Some(snapshot.processes[0].key.pid);
    let mut h = H::fixture();
    h.app_mut().set_snapshot(snapshot);
    h.settle();
    h.secondary("Name");
    h.click("Filter by state…");
    h.click("Only Stopped");
    assert_eq!(h.app().process_status.as_deref(), Some("Stopped"));
    assert!(h.laid_out("benchmark-process-00000").is_some());
    assert!(h.laid_out("benchmark-process-00001").is_some());
    assert!(h.laid_out("benchmark-process-00002").is_none());
    h.secondary("Name");
    h.click("Clear filters");
    assert!(h.laid_out("benchmark-process-00002").is_some());
    h.secondary("Name");
    h.click("Sort by state");
    assert_eq!(h.app().sort, Sort::State);
}

#[test]
fn process_table_defaults_match_the_visible_column_order() {
    let h = H::fixture();
    let columns = [
        "Name",
        "PID",
        "Memory",
        "CPU %",
        "GPU %",
        "GPU memory",
        "Threads",
        "I/O · interval",
        "Uptime",
        "Publisher",
    ];
    let positions = columns.map(|name| h.laid_out(name).unwrap().0);
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "{positions:?}"
    );
    assert!(h.laid_out("State").is_none());
}

#[test]
fn sampled_process_states_have_distinct_marks_at_their_icons_top_right() {
    let states = ["Runnable", "Sleeping", "Idle", "Stopped", "Zombie"];
    let mut snapshot = crate::view::synthetic(states.len());
    for (row, state) in snapshot.processes.iter_mut().zip(states) {
        row.status = state.into();
    }
    let mut h = H::fixture();
    h.app_mut().set_snapshot(snapshot);
    h.settle();
    let mut glyphs = HashSet::new();
    for (index, state) in states.into_iter().enumerate() {
        let name = format!("State: {state}");
        let (x, y) = h.visible(&name).unwrap_or_else(|| panic!("missing {name}"));
        let (label_x, row_y) = h
            .label_start(&format!("benchmark-process-{index:05}"))
            .unwrap();
        // Small, above the row's middle and right before the name: at the icon's top right corner.
        assert!(
            y < row_y - 3. && x < label_x && label_x - x < 12.,
            "{name} is not at its icon's top right ({x},{y}; name at {label_x},{row_y})"
        );
        // The sign's drawing and inks, as one picture: the same for two states would not tell them apart.
        let mark = h.bounds(&name);
        let scene = h.w.scene();
        let glyph: Vec<(usize, u32)> = scene
            .primitives
            .iter()
            .filter_map(|primitive| match primitive {
                xen::Primitive::Shape {
                    rect, shape, color, ..
                } if *rect == mark => Some((shape.id(), *color)),
                _ => None,
            })
            .collect();
        assert!(!glyph.is_empty(), "missing icon for {state}");
        let width = mark.w;
        assert!(width < 12., "{name} is {width} wide");
        assert!(glyphs.insert(glyph));
        assert!(h.laid_out(state).is_none());
        h.pointer_to((x, y));
        h.wait(200);
        assert!(h.laid_out(&name).is_some(), "tooltip: {name}");
    }
}

#[test]
fn language_choice_redraws_the_native_navigation_and_survives_restart() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    let (_worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
    let mut h = H::new(Workbench::new(
        Config::default(),
        path.clone(),
        String::new(),
        Services {
            settings_jobs: Some(client),
            ..Services::default()
        },
        None,
    ));
    h.click("Settings");
    h.click("Appearance");
    h.click("Română");
    assert!(h.visible("Aspect").is_some());
    h.window()
        .dispatch(|app, ui| app.save_preferences(ui, true));
    let deadline = Instant::now() + Duration::from_secs(3);
    while h.app().settings_saving {
        h.app_mut().poll();
        assert!(Instant::now() < deadline, "preference save did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    h.click("Închide setările");
    assert!(h.visible("Aplicații").is_some());
    assert!(h.visible("Services").is_none());
    let mut reopened = H::new(Workbench::new(
        Config::load(&path).unwrap(),
        path,
        String::new(),
        Services::default(),
        None,
    ));
    assert!(reopened.visible("Servicii").is_some());
    reopened.click("Setări");
    reopened.click("Aspect");
    reopened.click("English");
    assert!(reopened.visible("Appearance").is_some());
}

#[test]
fn process_status_badges_toggle_and_stay_off_after_reopening() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    let (_worker, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
    let mut snapshot = crate::view::synthetic(2);
    snapshot.processes[0].status = "Stopped".into();
    let mut app = Workbench::new(
        Config::default(),
        path.clone(),
        String::new(),
        Services {
            settings_jobs: Some(client),
            ..Services::default()
        },
        None,
    );
    app.set_snapshot(snapshot.clone());
    let mut h = H::new(app);
    assert!(h.visible("State: Stopped").is_some());
    h.click("Settings");
    h.click("Tables & columns");
    h.click("Process status badges");
    h.window()
        .dispatch(|app, ui| app.save_preferences(ui, true));
    let deadline = Instant::now() + Duration::from_secs(3);
    while h.app().settings_saving {
        h.app_mut().poll();
        assert!(Instant::now() < deadline, "preference save did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    h.click("Close settings");
    assert!(h.visible("State: Stopped").is_none());
    assert_eq!(h.app().snapshot.processes[0].status, "Stopped");
    assert!(path.is_file());

    let mut reopened = Workbench::new(
        Config::load(&path).unwrap(),
        path,
        String::new(),
        Services::default(),
        None,
    );
    reopened.set_snapshot(snapshot);
    let mut h = H::new(reopened);
    assert!(h.visible("State: Stopped").is_none());
    h.click("Settings");
    h.click("Tables & columns");
    h.click("Process status badges");
    h.click("Close settings");
    assert!(h.visible("State: Stopped").is_some());
}

#[test]
fn an_application_mark_follows_its_main_process_even_while_collapsed() {
    let mut snapshot = crate::view::synthetic(2);
    snapshot.processes[0].status = "Stopped".into();
    snapshot.processes[1].status = "Sleeping".into();
    let root = snapshot.processes[0].key;
    let child = snapshot.processes[1].key;
    snapshot.processes[1].parent_pid = Some(root.pid);
    snapshot.applications.owners = vec![root];
    snapshot
        .applications
        .entries
        .push(heresia_core::Application {
            id: "example".into(),
            name: "Example application".into(),
            root,
            members: vec![root, child],
            icon: None,
            usage: None,
        });
    let mut h = H::fixture();
    h.app_mut().set_snapshot(snapshot.clone());
    h.settle();
    let (label_x, row_y) = h.label_start("Example application").unwrap();
    assert!(h.laid_out("benchmark-process-00001").is_none());
    let badge = "Main process state: Stopped";
    let (x, y) = h
        .visible(badge)
        .expect("a suspended application is marked, also collapsed");
    assert!(x < label_x && label_x - x < 12. && y < row_y - 3.);
    h.pointer_to((x, y));
    h.wait(200);
    assert!(h.laid_out(badge).is_some());
    h.click("Example application");
    assert!(h.visible("State: Stopped").is_some());
    assert!(h.visible("State: Sleeping").is_some());
    snapshot.processes[0].status = "Runnable".into();
    h.app_mut().set_snapshot(snapshot);
    h.settle();
    assert!(h.visible("Main process state: Runnable").is_some());
    assert!(h.visible("State: Stopped").is_none());
}

#[test]
fn old_state_slot_never_reappears_in_a_custom_column_layout() {
    let config = Config::parse(
        "column_order = [0, 5, 1, 6, 3, 2, 7, 4, 8, 9, 10, 11, 12, 13]\n\
         column_widths = [168, 86, 0, 0, 0, 220, 144, 0, 0, 0, 0, 0, 0, 0]\n\
         hidden_columns = [10, 11, 12]",
    )
    .unwrap();
    let mut app = Workbench::new(
        config,
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(crate::view::synthetic(2));
    let mut h = H::new(app);
    let pid = h.laid_out("PID").unwrap().0;
    let publisher = h.laid_out("Publisher").unwrap().0;
    let memory = h.laid_out("Memory").unwrap().0;
    assert!(pid < publisher && publisher < memory);
    let name_right = h.control_bounds("Resize Name column").0;
    let pid_right = h.control_bounds("Resize PID column").0;
    assert!((pid_right - name_right - 86.).abs() < 0.5);
    assert!(h.laid_out("State").is_none());
    h.secondary("Name");
    h.click("Columns…");
    assert!(h.visible("Hide State column").is_none());
    assert!(h.visible("Show State column").is_none());
}

#[test]
fn concept_properties_open_from_right_click_and_resize_horizontally() {
    let mut h = H::fixture();
    h.app_mut().config.inspector_placement = crate::config::InspectorPlacement::Docked;
    h.secondary("benchmark-process-00000");
    h.click("Properties");
    let (x, y, width, height) = h.control_bounds("Resize properties");
    let origin = (x + width / 2., y + height / 2.);
    assert!(height > width && origin.0 > 500. && origin.0 < 1050.);
    h.drag(origin, (origin.0 - 70., origin.1));
    assert!((h.control_bounds("Resize properties").0 - (x - 70.)).abs() < 2.);
    assert!(h.visible("Close properties").unwrap().0 > origin.0);
}

#[test]
fn process_threads_column_sorts_measured_counts_with_missing_values_last() {
    let mut fixture = serde_json::to_value(crate::view::synthetic(3)).unwrap();
    fixture["processes"][0]["thread_count"] = serde_json::json!(3);
    fixture["processes"][1]["thread_count"] = serde_json::json!(17);
    let mut h = H::fixture();
    h.app_mut()
        .set_snapshot(serde_json::from_value(fixture).unwrap());
    h.settle();
    h.click("Threads");
    let row_y = |h: &H, name| h.laid_out(name).unwrap().1;
    let small = "benchmark-process-00000";
    let large = "benchmark-process-00001";
    let unknown = "benchmark-process-00002";
    assert!(row_y(&h, small) < row_y(&h, large));
    assert!(row_y(&h, large) < row_y(&h, unknown));
    h.click("Threads");
    assert!(row_y(&h, large) < row_y(&h, small));
    assert!(row_y(&h, small) < row_y(&h, unknown));
}

#[test]
fn properties_resource_choice_shows_the_selected_process_and_updates_on_new_samples() {
    let mut fixture = serde_json::to_value(crate::view::synthetic(8)).unwrap();
    fixture["processes"][0]["thread_count"] = serde_json::json!(37);
    let mut h = H::fixture();
    h.app_mut()
        .set_snapshot(serde_json::from_value(fixture.clone()).unwrap());
    h.settle();
    h.secondary("benchmark-process-00000");
    h.click("Properties");
    h.click("Choose metrics");
    h.click("Show Threads chart");
    h.escape();
    assert!(h.laid_out("37 threads").is_some());
    fixture["sequence"] = serde_json::json!(2);
    fixture["processes"][0]["thread_count"] = serde_json::json!(42);
    h.app_mut()
        .set_snapshot(serde_json::from_value(fixture).unwrap());
    h.settle();
    assert!(h.laid_out("42 threads").is_some());
    assert!(h.laid_out("37 threads").is_none());
}

#[test]
fn properties_subprocess_tree_uses_live_ancestry_independently_of_the_main_filter() {
    let mut snapshot = crate::view::synthetic(5);
    let root = &mut snapshot.processes[0];
    root.name = "panel-parent".into();
    root.key.start_time = 2;
    let parent = root.key;
    let child = &mut snapshot.processes[1];
    child.parent_pid = Some(parent.pid);
    child.key.start_time = 3;
    let branch = child.key;
    let grandchild = &mut snapshot.processes[2];
    grandchild.parent_pid = Some(branch.pid);
    grandchild.key.start_time = 4;
    let leaf = grandchild.key;
    snapshot.processes[3].parent_pid = Some(parent.pid); // Started before the current owner of this PID.
    let mut h = H::fixture();
    h.docked_panel();
    {
        let app = h.app_mut();
        app.search = "panel-parent".into();
        app.set_snapshot(snapshot);
    }
    h.settle();
    h.click("panel-parent");
    // The subprocesses close the long Overview: scroll the panel down to them.
    let anchor = h.visible("Command line").expect("the Overview is open");
    h.scroll_at(anchor, (0., -2000.));
    h.settle();
    assert!(h.visible("Subprocesses · 2").is_some());
    let collapse = "Collapse subprocesses of benchmark-process-00001";
    let expand = "Expand subprocesses of benchmark-process-00001";
    let open = "Open benchmark-process-00002 (PID 3)";
    assert!(h.visible(open).is_some());
    assert!(h.visible("Open benchmark-process-00003 (PID 4)").is_none());
    h.click(collapse);
    assert!(h.visible(open).is_none());
    assert_eq!(h.app().selected, Some(parent));
    h.click(expand);
    let tree = h.visible("Subprocesses · 2").expect("the tree is open");
    h.scroll_at(tree, (0., -2000.));
    h.settle();
    h.click(open);
    assert_eq!(h.app().selected, Some(leaf));
    assert_eq!(h.app().search, "panel-parent");
    // What is scrolled out of the panel is not drawn: bring its end into view.
    let anchor = h.visible("Command line").expect("the Overview is open");
    h.scroll_at(anchor, (0., -2000.));
    assert!(h.visible("No subprocesses").is_some());
}

#[test]
fn properties_process_controls_use_the_selected_identity_and_existing_confirmation() {
    let mut snapshot = crate::view::synthetic(4);
    snapshot.processes[0].context = heresia_core::ProcessContext::System;
    let key = snapshot.processes[0].key;
    let mut h = H::fixture();
    h.app_mut().set_snapshot(snapshot);
    h.open_on_select();
    h.settle();
    h.click("benchmark-process-00000");
    h.app_mut()
        .report_control(crate::diagnostics::trail::Event::ProcessControlFinished(
            true,
        ));
    h.settle();
    assert!(h.visible("Dismiss notification").is_some());
    if !heresia_core::ProcessAction::EndTask.supported() {
        h.click("End task");
        let app = h.app();
        assert!(app.pending_control.is_none());
        assert_eq!(app.selected, Some(key));
        assert!(!app.busy);
        return;
    }
    h.click("End task");
    assert!(matches!(
        h.app().pending_control,
        Some(process_actions::PendingControl {
            key: target,
            action: heresia_core::ProcessAction::EndTask,
            tree: false,
            ..
        }) if target == key
    ));
    assert!(h.visible("End task?").is_some());
    h.escape();
    let app = h.app();
    assert!(app.pending_control.is_none());
    assert_eq!(app.selected, Some(key));
    assert!(!app.busy);
}

#[test]
fn properties_close_on_exit_even_if_the_pid_is_reused() {
    let mut snapshot = crate::view::synthetic(4);
    let exited = snapshot.processes[0].key;
    let mut h = H::fixture();
    h.open_on_select();
    h.click("benchmark-process-00000");
    assert!(h.visible("Close properties").is_some());
    {
        let app = h.app_mut();
        app.search = "benchmark-process-00000".into();
        snapshot.sequence += 1;
        snapshot.processes[0].key.start_time += 1;
        app.set_snapshot(snapshot);
    }
    h.settle();
    let app = h.app();
    assert_ne!(app.snapshot.processes[0].key, exited);
    assert!(h.visible("benchmark-process-00000").is_some());
    assert!(h.visible("Resize properties").is_none());
    assert!(app.selected.is_none());
    assert_eq!(app.search, "benchmark-process-00000");
}

#[test]
fn concept_column_resize_does_not_move_columns_or_change_sort() {
    let mut h = H::fixture();
    let name_right = h.control_bounds("Resize Name column").0;
    let (order, sort) = {
        let app = h.app();
        (app.config.column_order, app.sort)
    };
    let (x, y, w, hgt) = h.control_bounds("Resize PID column");
    let start = (x + w / 2., y + hgt / 2.);
    h.drag(start, (start.0 + 50., start.1));
    let after = h.control_bounds("Resize PID column").0 - h.control_bounds("Resize Name column").0;
    assert!((after - (x - name_right + 50.)).abs() < 2.);
    let app = h.app();
    assert_eq!(app.config.column_order, order);
    assert_eq!(app.sort, sort);
}

#[test]
fn process_header_controls_column_visibility_without_opening_settings() {
    let mut h = H::fixture();
    h.secondary("Name");
    h.click("Columns…");
    h.click("Hide CPU % column");
    assert!(h.visible("Show CPU % column").is_some());
    assert!(!h.app().settings_open);
    h.escape();
    assert!(h.visible("CPU %").is_none());
    h.secondary("Name");
    h.click("Columns…");
    h.click("Show CPU % column");
    h.escape();
    assert!(h.visible("CPU %").is_some());
    assert_eq!(h.app().config.last_workspace, Workspace::Processes);
}

#[test]
fn a_measured_column_draws_its_values_over_a_graph_and_only_then_is_everyone_recorded() {
    use crate::config::ProcessMetric;
    use heresia_core::history::Keep;
    let mut h = H::fixture();
    assert!(matches!(h.app().history_kept(), Keep::Only(_)));
    h.secondary("Name");
    h.click("Columns…");
    // Only what is measured over time can be a graph.
    assert!(h.visible("Show PID over a graph").is_none());
    assert!(h.visible("Show Name over a graph").is_none());
    h.click("Show CPU % over a graph");
    assert!(h.visible("Show CPU % as numbers only").is_some());
    assert!(
        h.visible("Hide CPU % column").is_some(),
        "it is still shown"
    );
    assert!(h.app().config.process_column_graphed(2));
    assert_eq!(h.app().history_kept(), Keep::Everyone);
    // While the column is hidden nothing draws the readings, so nobody's are kept.
    h.click("Hide CPU % column");
    assert!(matches!(h.app().history_kept(), Keep::Only(_)));
    h.click("Show CPU % column");
    assert_eq!(h.app().history_kept(), Keep::Everyone);
    h.escape();
    // Each sample adds a reading for every process of the list.
    let first = h.app().snapshot.processes[0].key;
    let last = h.app().snapshot.processes.last().unwrap().key;
    let before = h.app().recent.process(first, ProcessMetric::Cpu).len();
    h.window().dispatch(|app, _| {
        let snapshot = app.snapshot.clone();
        let keep = app.history_kept();
        app.recent.record(&snapshot, keep);
    });
    h.settle();
    assert_eq!(
        h.app().recent.process(first, ProcessMetric::Cpu).len(),
        before + 1
    );
    assert!(!h.app().recent.process(last, ProcessMetric::Cpu).is_empty());
    h.secondary("Name");
    h.click("Columns…");
    h.click("Show CPU % as numbers only");
    assert!(h.visible("Show CPU % over a graph").is_some());
    assert!(h.app().config.process_graph_columns.is_empty());
}

#[cfg(unix)]
#[test]
fn contributed_columns_keep_their_own_headers_and_saved_visibility() {
    use heresia_api::api::Manifest;
    use heresia_plugins::service::Service;
    let mut h = H::fixture();
    {
        let app = h.app_mut();
        app.move_process_column(
            &layout::Id::Core(crate::config::PLUGIN_COLUMN_ANCHOR),
            &layout::Id::Core(1),
        );
        let mut packages = Vec::new();
        for (id, title) in [
            ("first-provider", "First score"),
            ("second-provider", "Second score"),
        ] {
            let manifest = Manifest::parse(&format!(
                r#"
api_version = 2
id = "{id}"
name = "{id}"
version = "1.0.0"
capabilities = ["process-column"]
[[items]]
id = "score"
placement = "process-column"
title = "{title}"
[service]
command = ["cat"]
"#
            ))
            .unwrap();
            let grants: std::collections::BTreeSet<_> =
                manifest.capabilities.iter().copied().collect();
            // Enabled and reviewed: the window's own updates keep only configured extensions running.
            app.config.plugins.insert(
                id.into(),
                crate::config::PluginConfig {
                    enabled: true,
                    digest: "fixture".into(),
                    granted_capabilities: Some(grants.clone()),
                    ..Default::default()
                },
            );
            let worker = Service::spawn(std::path::Path::new("cat"), &[], None, None).unwrap();
            packages.push(crate::plugin_host::Package {
                manifest: manifest.clone(),
                directory: None,
                digest: "fixture".into(),
                launch: crate::plugin_host::Launch::Fixture("cat".into()),
            });
            app.plugins
                .host
                .attach(manifest, "fixture".into(), grants, worker);
        }
        // Installed as well as running: what runs without its package is stopped by the next update.
        app.plugins.set_fixture_packages(packages);
    }
    h.settle();
    assert!(h.visible("First score").is_some());
    assert!(h.visible("Second score").is_some());
    let first = h.visible("First score").unwrap();
    let memory = h.visible("Memory").unwrap();
    let sort = h.app().sort;
    h.pointer_to(first);
    h.press_at(first);
    h.pointer_to(memory);
    h.settle();
    let slot = h.control_bounds("Drop First score here");
    assert!(slot.0 > h.visible("Memory").unwrap().0);
    assert!(h.visible("Moving First score").is_some());
    h.release(memory);
    h.settle();
    assert_eq!(h.app().sort, sort);
    assert!(h.visible("First score").unwrap().0 > h.visible("Memory").unwrap().0);
    assert!(h.visible("Second score").unwrap().0 < h.visible("PID").unwrap().0);
    h.drag(
        h.visible("PID").unwrap(),
        h.visible("Second score").unwrap(),
    );
    assert!(h.visible("PID").unwrap().0 < h.visible("Second score").unwrap().0);
    h.secondary("First score");
    h.click("Columns…");
    let (x, y, w, height) = h.control_bounds("Move Second score");
    let from = (x + w / 2., y + height / 2.);
    h.drag(from, (from.0, from.1 - 32.));
    assert!(h.control_bounds("Move Second score").1 < h.control_bounds("Move PID").1);
    h.click("Hide First score column");
    assert!(h.visible("Show First score column").is_some());
    assert!(h.visible("Hide Second score column").is_some());
    h.escape();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("profile.toml");
    {
        let app = h.app_mut();
        app.config.save(&path).unwrap();
        app.config = Config::load(&path).unwrap();
        assert!(!app.settings_open);
    }
    h.settle();
    assert!(h.visible("First score").is_none());
    assert!(h.visible("Second score").is_some());
    assert!(h.visible("Second score").unwrap().0 < h.visible("PID").unwrap().0);
    h.secondary("Second score");
    h.click("Columns…");
    h.click("Show First score column");
    h.escape();
    assert!(h.visible("First score").unwrap().0 > h.visible("Memory").unwrap().0);
}

#[test]
fn process_grid_keyboard_focus_moves_rows_without_selecting_and_opens_the_context_menu() {
    let mut h = H::fixture();
    h.click("benchmark-process-00000");
    let first = h.app().selected.unwrap();
    h.named_key(NamedKey::ArrowDown);
    assert_eq!(h.app().selected, Some(first));
    h.key(KeyValue::Named(NamedKey::F10), xen::Modifiers::SHIFT);
    let second = h.app().snapshot.processes[1].key;
    assert_eq!(h.app().process_menu.unwrap().0, second);
    h.escape();
    h.named_key(NamedKey::Home);
    h.named_key(NamedKey::Enter);
    assert_eq!(h.app().selected, Some(first));
}

#[test]
fn header_preview_cancels_without_sorting_or_saving() {
    let mut h = H::fixture();
    let (order, sort) = {
        let app = h.app();
        (app.config.column_order, app.sort)
    };
    let source = h.visible("PID").unwrap();
    let target = h.visible("Memory").unwrap();
    h.pointer_to(source);
    h.press_at(source);
    h.pointer_to(target);
    h.settle();
    assert!(h.visible("Moving PID").is_some());
    assert!(h.control_bounds("Drop PID here").0 > h.visible("Memory").unwrap().0);
    h.escape();
    h.release(target);
    h.settle();
    assert!(h.visible("Moving PID").is_none());
    h.drag(source, (target.0, target.1 + 140.));
    let app = h.app();
    assert_eq!(app.config.column_order, order);
    assert_eq!(app.sort, sort);
}

#[test]
fn process_headers_reorder_and_resize_with_distinct_keyboard_gestures() {
    let mut h = H::fixture();
    h.click("PID");
    let sort = h.app().sort;
    let before = h.control_bounds("Resize PID column");
    let name = h.control_bounds("Resize Name column");
    assert!(before.0 > name.0);
    h.key(KeyValue::Named(NamedKey::ArrowLeft), xen::Modifiers::ALT);
    let pid = h.control_bounds("Resize PID column");
    assert!(pid.0 < h.control_bounds("Resize Name column").0);
    h.click("Resize PID column");
    h.named_key(NamedKey::ArrowRight);
    h.key(KeyValue::Named(NamedKey::ArrowRight), xen::Modifiers::SHIFT);
    assert!((h.control_bounds("Resize PID column").0 - pid.0 - 28.).abs() < 2.);
    assert_eq!(h.app().sort, sort);
}

#[test]
fn concept_tab_resize_does_not_switch_workspaces_or_reorder_tabs() {
    let mut h = H::fixture();
    let before = h.control_bounds("Resize Performance tab");
    let order = h.app().config.tab_order.clone();
    let start = (before.0 + before.2 / 2., before.1 + before.3 / 2.);
    h.drag(start, (start.0 + 36., start.1));
    let after = h.control_bounds("Resize Performance tab");
    let app = h.app();
    assert!(after.0 > before.0 + 12.);
    assert_eq!(app.config.tab_order, order);
    assert_eq!(app.config.last_workspace, Workspace::Processes);
}

#[test]
fn tab_spacing_respects_content_widths_and_a_saved_override() {
    let mut h = H::fixture();
    // The distance between the dividers of two neighbours is the gap plus the width of the second.
    let intervals = |h: &H| {
        let [performance, apps, services, containers] =
            ["Performance", "Apps", "Services", "Containers"]
                .map(|tab| h.control_bounds(&format!("Resize {tab} tab")).0);
        [apps - performance, services - apps, containers - services]
    };
    let natural = intervals(&h);
    assert!(
        natural[1] > natural[0] + 10.,
        "a longer label needs more space"
    );
    assert!(natural[2] > natural[1] + 5.);

    h.app_mut().config.tab_gap += 8;
    h.settle();
    for (before, after) in natural.into_iter().zip(intervals(&h)) {
        assert!((after - before - 8.).abs() < 1., "gap changed a tab width");
    }

    let saved_width = 160;
    let gap = {
        let app = h.app_mut();
        app.config
            .tab_widths
            .insert(Workspace::Processes, saved_width);
        f32::from(app.config.tab_gap)
    };
    h.settle();
    let resized = intervals(&h);
    assert!((resized[0] - f32::from(saved_width) - gap).abs() < 1.);
    assert!((resized[1] - natural[1] - 8.).abs() < 1.);
}

#[test]
fn concept_containers_is_a_native_workspace_without_a_provider() {
    let mut h = H::fixture();
    h.click("Containers");
    assert_ne!(h.app().config.last_workspace, Workspace::Processes);
    assert!(h.visible("Refresh containers").is_some());
}

#[test]
fn container_filter_distinguishes_unavailable_from_healthy_and_empty() {
    let mut h = H::fixture();
    h.click("Containers");
    {
        // The fixture has no container worker: the error it reports is not what this test is about.
        let app = h.app_mut();
        app.containers.error = None;
        app.containers.connected.insert("Docker");
        app.containers.busy = false;
    }
    h.settle();
    assert!(h.laid_out("No containers").is_some());
    h.click("Podman");
    assert!(h.laid_out("Podman unavailable").is_some());
    assert!(h.laid_out("No containers").is_none());
    h.click("Docker");
    assert!(h.laid_out("No containers").is_some());
    assert!(h.laid_out("Podman unavailable").is_none());
}

#[test]
fn process_table_distinguishes_unavailable_rss_from_partial_and_zero_rss() {
    let mut encoded = serde_json::to_value(crate::view::synthetic(4)).unwrap();
    encoded["processes"][0]["memory_bytes"] = serde_json::json!(1_048_576);
    encoded["processes"][1]["memory_bytes"] = serde_json::Value::Null;
    encoded["processes"][2]["memory_bytes"] = serde_json::Value::Null;
    encoded["processes"][3]["memory_bytes"] = serde_json::json!(0);
    let mut snapshot: heresia_core::Snapshot = serde_json::from_value(encoded).unwrap();
    snapshot
        .applications
        .entries
        .push(heresia_core::Application {
            id: "partial-rss".into(),
            name: "Partially measured application".into(),
            root: snapshot.processes[0].key,
            members: vec![snapshot.processes[1].key],
            usage: None,
            icon: None,
        });
    snapshot.applications.update_usage(&snapshot.processes);
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    app.set_snapshot(snapshot);
    let h = H::new(app);
    let column = h.bounds("Memory");
    assert!(h.laid_out("1.0 MiB+").is_some());
    // The text drawn in a process's row under the Memory heading.
    let rss_cell = |name: &str| {
        let (_, row_y) = h.laid_out(name).unwrap();
        let scene = h.w.scene();
        scene
            .primitives
            .iter()
            .find_map(|primitive| match primitive {
                xen::Primitive::Text {
                    x, y, size, range, ..
                } if (y + size * 0.6 - row_y).abs() < 6.
                    && (column.x..column.x + column.w).contains(x) =>
                {
                    scene.text.get(range.clone()).map(str::to_owned)
                }
                _ => None,
            })
    };
    assert_eq!(rss_cell("benchmark-process-00002").as_deref(), Some("—"));
    assert_eq!(rss_cell("benchmark-process-00003").as_deref(), Some("0 B"));
}

#[test]
fn an_rss_change_shows_in_its_row_while_hidden_metrics_stay_hidden() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    app.config.hidden_columns.extend([4, 10, 11]);
    let mut snapshot = crate::view::synthetic(3);
    app.set_snapshot(snapshot.clone());
    let mut h = H::new(app);
    snapshot.sequence += 1;
    snapshot.processes[0].read_bytes = Some(50_000);
    snapshot.processes[0].memory_bytes = Some(1_048_576);
    h.app_mut().set_snapshot(snapshot);
    h.settle();
    assert!(h.laid_out("1.0 MiB").is_some());
    assert!(h.laid_out("48.8 KiB").is_none());
}
