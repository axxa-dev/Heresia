//! Applications and their windows in the table, the read-only demo, the Performance page and Properties' detail tabs.
use super::harness::H;
use super::panel::click_in_panel;
use super::*;
use crate::app::details;
use crate::config::Workspace;

#[test]
fn windowed_application_and_child_are_indented_under_apps() {
    use heresia_core::{ProcessContext, WindowSource};
    let mut h = H::fixture();
    let mut snapshot = crate::view::synthetic(3);
    let parent_key = snapshot.processes[1].key;
    let child_key = snapshot.processes[2].key;
    snapshot.applications.source = WindowSource::DesktopApplications;
    snapshot.applications.owners = vec![parent_key];
    snapshot.applications.observed_windows = vec![parent_key];
    snapshot
        .applications
        .entries
        .push(heresia_core::Application {
            id: "native-app".into(),
            name: "Parent application".into(),
            root: parent_key,
            members: vec![parent_key, child_key],
            profile: Some("Work".into()),
            icon: None,
            usage: None,
        });
    for (index, (name, parent, context)) in [
        ("System launcher", None, ProcessContext::System),
        ("Parent application", Some(1), ProcessContext::User),
        ("Child process", Some(2), ProcessContext::User),
    ]
    .into_iter()
    .enumerate()
    {
        let row = &mut snapshot.processes[index];
        row.name = name.into();
        row.parent_pid = parent;
        row.context = context;
    }
    h.app_mut().set_snapshot(snapshot);
    h.settle();
    assert!(h.visible("Child process").is_none());
    // The arrow at the head of the row, which is the window's left edge.
    let (_, row) = h.label_start("Parent application").unwrap();
    h.click_point((20., row));
    let root = h.visible("▾ Apps · 1").unwrap();
    let parent = h.visible("Parent application").unwrap();
    let profile = h.visible("Work").expect("whose application it is");
    // On the row of the application, above that of the process with the same name.
    assert!(root.1 < profile.1 && profile.1 < parent.1);
    let child = h.visible("Child process").unwrap();
    assert_eq!(
        confirmation::whole_application(h.app(), child_key).as_deref(),
        Some("Parent application · Work"),
        "stopped as a whole, it is asked about by its own name"
    );
    let system = h.visible("System launcher").unwrap();
    assert!(root.1 < parent.1 && parent.1 < child.1 && child.1 < system.1);
    // A row's name starts further right the deeper it is.
    let start = |h: &H, name: &str| h.label_start(name).unwrap().0;
    assert!(start(&h, "Parent application") < start(&h, "Child process"));
    h.click("▾ Apps · 1");
    assert!(h.visible("Parent application").is_none());
    assert!(h.visible("Child process").is_none());
    assert!(h.visible("System launcher").is_some());
}

#[test]
fn application_members_share_the_group_icon_in_tree_and_flat_views() {
    let mut h = H::fixture();
    let mut snapshot = crate::view::synthetic(3);
    let parent = snapshot.processes[1].key;
    let child = snapshot.processes[2].key;
    snapshot.processes[1].name = "App root process".into();
    snapshot.processes[2].name = "App child process".into();
    snapshot.processes[2].parent_pid = Some(parent.pid);
    snapshot.applications.entries.push(heresia_core::Application {
        id: "example-app".into(),
        name: "Application with icon".into(),
        root: parent,
        members: vec![parent, child],
        profile: None,
        icon: Some(heresia_core::ApplicationIcon {
            uri: "example-app.svg".into(),
            bytes: Arc::from(
                &br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18"><circle cx="9" cy="9" r="7" fill="#b0256a"/></svg>"##[..],
            ),
        }),
        usage: None,
    });
    h.window().dispatch(|app, _| {
        app.set_snapshot(snapshot);
        app.toggle_application("example-app");
    });
    h.settle();
    let icon_ids = |h: &mut H, rows: &[&str]| {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let ids: Vec<_> = rows.iter().map(|row| h.icon_left_of(row)).collect();
            // A glyph of several shapes stands there until the picture is decoded, on a thread of its own.
            let picture = |parts: &Vec<(usize, u32)>| matches!(parts[..], [(_, u32::MAX)]);
            if ids.iter().all(|parts| parts.as_ref().is_some_and(picture)) {
                break ids;
            }
            assert!(
                Instant::now() < deadline,
                "icons not ready for {rows:?}: {ids:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
            h.settle();
        }
    };
    let members = ["App root process", "App child process"];
    for member in members {
        assert!(h.laid_out(member).is_some(), "{member} is not expanded");
    }
    let tree = icon_ids(&mut h, &["Application with icon", members[0], members[1]]);
    assert_eq!(
        tree[1..].to_vec(),
        vec![tree[0].clone(); 2],
        "shared artwork in the tree"
    );

    {
        let app = h.app_mut();
        app.config.tree_view = false;
        app.reindex();
    }
    h.settle();
    assert!(h.laid_out("Application with icon").is_none());
    assert_eq!(
        icon_ids(&mut h, &members),
        vec![tree[0].clone(); 2],
        "shared artwork in the flat list"
    );
}

#[test]
fn a_window_owner_uses_its_native_artwork_without_a_registered_application() {
    let mut h = H::fixture();
    let mut snapshot = crate::view::synthetic(2);
    let root = snapshot.processes[0].key;
    let name = "benchmark-process-00000";
    snapshot.applications.source = heresia_core::WindowSource::Win32;
    snapshot.applications.owners = vec![root];
    h.window()
        .dispatch(|app, _| app.set_snapshot(snapshot.clone()));
    h.settle();
    let fallback = h.icon_left_of(name).expect("fallback icon");
    snapshot.applications.window_icons.insert(
        root,
        heresia_core::ApplicationIcon {
            uri: "win32-fixture.svg".into(),
            bytes: Arc::from(
                &br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 18 18"><circle cx="9" cy="9" r="7" fill="#b0256a"/></svg>"##[..],
            ),
        },
    );
    h.window()
        .dispatch(|app, _| app.set_snapshot(snapshot.clone()));
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        h.settle();
        if h.icon_left_of(name).is_some_and(|icon| icon != fallback) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "native window artwork did not render"
        );
        std::thread::sleep(Duration::from_millis(5));
    }

    snapshot.processes[0].key.start_time += 1;
    snapshot.applications.owners = vec![snapshot.processes[0].key];
    h.window().dispatch(|app, _| app.set_snapshot(snapshot));
    h.settle();
    assert_eq!(
        h.icon_left_of(name),
        Some(fallback),
        "a reused PID must not inherit artwork"
    );
}

#[test]
fn multiple_windows_expand_under_their_owner_without_nesting_other_apps() {
    // Wide enough that the page, inside its panel's border and the room around it, still reads whole names.
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        "test".into(),
        Services::default(),
        None,
    );
    app.set_snapshot(crate::view::synthetic(8));
    let mut h = H::sized(app, (1280, 780));
    let mut snapshot = crate::view::synthetic(2);
    let [owner, independent] = [snapshot.processes[0].key, snapshot.processes[1].key];
    snapshot.processes[1].parent_pid = Some(owner.pid);
    snapshot.applications.source = heresia_core::WindowSource::Win32;
    snapshot.applications.owners = vec![owner, independent];
    snapshot.applications.window_titles = [
        (
            owner,
            ["First view", "Second view", "Third view"]
                .map(str::to_owned)
                .to_vec(),
        ),
        (independent, vec!["Independent view".to_owned()]),
    ]
    .into_iter()
    .collect();
    h.window().dispatch(|app, _| app.set_snapshot(snapshot));
    h.settle();
    assert!(h.visible("▾ Apps · 2").is_some());
    assert!(h.visible("3 windows").is_some());
    let (_, owner_y) = h.laid_out("benchmark-process-00000").unwrap();
    let (_, next_y) = h.laid_out("benchmark-process-00001").unwrap();
    for title in ["First view", "Second view", "Third view"] {
        let (_, y) = h.laid_out(title).unwrap();
        assert!(owner_y < y && y < next_y);
    }
    h.window()
        .dispatch(|app, _| app.toggle_process_children(owner));
    h.settle();
    assert!(h.laid_out("First view").is_none());
    assert!(h.laid_out("Third view").is_none());
    assert!(h.laid_out("Independent view").is_some());
    assert!(
        h.visible("3 windows").is_some(),
        "collapsed count must remain visible"
    );
}

#[test]
fn process_glyphs_distinguish_system_evidence_without_guessing_from_names() {
    use heresia_core::ProcessContext;

    let mut h = H::fixture();
    let mut snapshot = crate::view::synthetic(4);
    for (row, (name, context, executable)) in snapshot.processes.iter_mut().zip([
        ("scope alpha", ProcessContext::System, None),
        ("scope beta", ProcessContext::System, Some("/test/alpha")),
        ("scope gamma", ProcessContext::User, Some("/test/beta")),
        ("scope delta", ProcessContext::Unknown, None),
    ]) {
        row.name = name.into();
        row.context = context;
        row.executable = executable.map(PathBuf::from);
    }
    h.app_mut().set_snapshot(snapshot.clone());
    h.settle();
    let icon = |h: &H, name: &str| {
        h.icon_left_of(name)
            .unwrap_or_else(|| panic!("no visible glyph for {name}"))
    };
    let missing_system_path = icon(&h, "scope alpha");
    let known_system_path = icon(&h, "scope beta");
    let program = icon(&h, "scope gamma");
    assert_ne!(missing_system_path, known_system_path);
    assert_ne!(known_system_path, program);
    assert_ne!(missing_system_path, program);
    assert_eq!(icon(&h, "scope delta"), program);

    snapshot.sequence += 1;
    snapshot.processes[0].name = "scope renamed".into();
    h.app_mut().set_snapshot(snapshot);
    h.settle();
    assert_eq!(icon(&h, "scope renamed"), missing_system_path);
}

#[test]
fn read_only_demo_displays_real_views_with_example_members_and_container_details() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let mut h = H::new(app);
    h.settle();
    assert!(h.laid_out("Demo · read-only example data").is_some());
    for value in [
        "Example Studio",
        "12.00",
        "736.0 MiB",
        "33.00+",
        "576.0 MiB+",
    ] {
        assert!(h.laid_out(value).is_some(), "demo did not show {value}");
    }
    assert!(h.visible("studio-renderer").is_none());
    h.click("Example Studio");
    let ui = h.visible("studio-ui").unwrap();
    let renderer = h.visible("studio-renderer").unwrap();
    let daemon = h.visible("studio-daemon").unwrap();
    let indexer = h.visible("studio-indexer").unwrap();
    assert!(ui.1 < renderer.1 && renderer.1 < daemon.1 && daemon.1 < indexer.1);
    let start = |h: &H, name: &str| h.label_start(name).unwrap().0;
    assert!(
        start(&h, "studio-renderer") > start(&h, "studio-ui")
            && start(&h, "studio-indexer") > start(&h, "studio-daemon")
    );
    assert!(h.laid_out("7.50").is_some());
    h.click("Containers");
    h.click("example-builder");
    h.window().dispatch(|app, ui| app.container_tick(ui));
    h.settle();
    h.click("Processes");
    assert!(h.laid_out("build-worker").is_some());
    h.click("Stop");
    assert!(h.app().containers.pending.is_none());
    h.click("Close container properties");
    h.click("Docker");
    assert!(h.laid_out("No containers").is_some());
}

#[test]
fn performance_shows_collected_temperature_and_cpu_fields_as_native_measurements() {
    let mut h = H::fixture();
    let mut snapshot = crate::view::synthetic(8);
    snapshot.sequence = 2;
    snapshot.cpu_percent = 36.0;
    snapshot.hardware.cpu_temperature_c = Some(74.3);
    snapshot.hardware.cpu_temperature_limit_c = Some(95.);
    snapshot.hardware.cpu_frequency_mhz = Some(4294);
    h.app_mut().set_snapshot(snapshot);
    h.settle();
    h.click("Performance");
    for reading in [
        "Live measurements",
        "Package temperature",
        "74.3 °C",
        "95.0 °C",
        "100.0%",
        "4.29 GHz",
    ] {
        assert!(
            h.visible(reading).is_some(),
            "missing measurement: {reading}"
        );
    }
    let scene = h.w.scene();
    let plot_endpoints: Vec<_> = scene
        .primitives
        .iter()
        .filter(|primitive| {
            matches!(primitive, xen::Primitive::Text { range, clip, .. }
                if scene.text.get(range.clone()) == Some("Latest sample") && clip.w > 0. && clip.h > 0.)
        })
        .collect();
    assert_eq!(
        plot_endpoints.len(),
        1,
        "CPU utilization and temperature share one time plot"
    );
}

#[test]
fn compact_performance_keeps_device_previews_and_model_names() {
    let mut app = Workbench::new(
        Config {
            last_workspace: Workspace::Resources,
            ..Config::default()
        },
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    let mut snapshot = crate::view::synthetic(8);
    snapshot.hardware.cpu_name = "Test processor".into();
    snapshot.hardware.cpu_temperature_c = Some(74.3);
    snapshot.cpu_percent = 36.;
    app.set_snapshot(snapshot);
    let h = H::sized(app, (590, 400));
    let summary = h.visible("36.0% · 74.3 °C").expect("CPU summary");
    assert!(
        summary.0 > 80. && summary.0 < 260.,
        "the preview has space beside the summary"
    );
    assert!(
        h.visible("Physical memory and swap").is_some(),
        "the unselected device keeps its description"
    );
}

#[test]
fn demo_devices_have_distinct_histories_and_can_be_selected_without_saving() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let mut h = H::new(app);
    h.click("Performance");
    for summary in [
        "4.0 GiB / 16.0 GiB",
        "3.1% · 45.9 °C",
        "2.2% · 32.9 °C",
        "99.4%",
        "0.0%",
    ] {
        assert!(
            h.visible(summary).is_some(),
            "missing device summary: {summary}"
        );
    }
    h.click("NVMe 1 (nvme1n1)");
    let app = h.app();
    assert_eq!(
        app.config.performance.selected.as_deref(),
        Some("drive/nvme1n1")
    );
    assert!(app.performance_control.error.is_none());
    assert!(!app.performance_pending());
    let model = &app.performance_state.model;
    let first = model.history("drive/nvme0n1/activity").unwrap();
    let second = model.history("drive/nvme1n1/activity").unwrap();
    assert_eq!(
        first.back().unwrap().time_millis - first.front().unwrap().time_millis,
        60_000
    );
    assert!(first.iter().zip(second).any(|(a, b)| a.value != b.value));
}

#[test]
fn native_demo_shows_service_scopes_and_process_metadata() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let mut h = H::new(app);
    h.click("Services");
    h.window().dispatch(|app, ui| app.service_tick(ui));
    h.settle();
    assert!(h.visible("example-network").is_some());
    h.click("example-network");
    h.window().dispatch(|app, ui| app.service_link_tick(ui));
    h.settle();
    assert!(h.visible("Example network service").is_some());
    let selected = heresia_core::ServiceId {
        scope: heresia_core::ServiceScope::System,
        name: "example-network".into(),
    };
    assert_eq!(
        h.app()
            .service_links
            .details(&selected)
            .and_then(|result| result.as_ref().ok())
            .and_then(|details| details.main_pid),
        Some(1220),
    );
    h.escape();
    #[cfg(target_os = "linux")]
    {
        h.click("User");
        assert_eq!(
            h.app().service_state.scope(),
            heresia_core::ServiceScope::User,
        );
        h.window().dispatch(|app, ui| app.service_tick(ui));
        h.settle();
        assert!(h.visible("example-agent").is_some());
        assert!(h.visible("example-network").is_none());
    }

    h.click("Apps");
    assert_eq!(h.app().config.last_workspace, Workspace::Processes);
    h.secondary("Example Studio");
    h.click("Properties");
    let key = h.app().selected.unwrap();
    let tab_y = h.visible("Modules").unwrap().1;
    for (tab, entry) in [
        ("Modules", "libexample-runtime.so"),
        ("Threads", "Main thread"),
        ("Handles", "demo-session.log"),
    ] {
        // "Threads" is also a column header in the inventory behind Properties: the tab is on the tabs' row.
        let scene = h.w.scene();
        let point = scene
            .described()
            .iter()
            .rev()
            .find(|region| {
                region.target.is_some()
                    && scene.name(region) == tab
                    && (region.bounds.y + region.bounds.h / 2. - tab_y).abs() < 2.
            })
            .map(|region| {
                (
                    region.bounds.x + region.bounds.w / 2.,
                    region.bounds.y + region.bounds.h / 2.,
                )
            })
            .expect("Properties tab");
        h.click_point(point);
        h.window()
            .dispatch(|app, ui| app.process_detail_tick(ui, key));
        h.settle();
        assert!(h.visible(entry).is_some(), "{tab} has no demo rows");
    }

    let app = h.app();
    assert!(app.jobs.is_none() && app.detail_jobs.is_none());
    let history = app
        .performance_state
        .model
        .history("network-total/receive")
        .unwrap();
    let samples: Vec<_> = history.iter().filter_map(|sample| sample.value).collect();
    assert!(samples.len() > 1 && samples.windows(2).any(|pair| pair[0] != pair[1]));
}

#[test]
fn native_demo_can_confirm_end_all_without_changing_the_sample() {
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services::default(),
        None,
    );
    crate::app::demo::populate(&mut app);
    let before = app.snapshot.clone();
    let mut h = H::new(app);
    h.secondary("Example Studio");
    h.click("End");
    h.click("End all processes");
    assert!(h.visible("Example Studio · 4 process(es)").is_some());
    h.click("End all");
    let app = h.app();
    assert!(app.pending_control.is_none() && app.pending_group.is_none());
    assert!(Arc::ptr_eq(&app.snapshot, &before));
    assert!(app.status.contains("no processes were changed"));
}

#[test]
fn group_disclosure_and_column_drag_are_independent() {
    let mut h = H::fixture();
    let mut snapshot = crate::view::synthetic(8);
    let root = snapshot.processes[0].key;
    snapshot.applications.source = heresia_core::WindowSource::DesktopApplications;
    snapshot.applications.observed_windows = vec![root];
    snapshot
        .applications
        .entries
        .push(heresia_core::Application {
            id: "example".into(),
            name: "Example".into(),
            root,
            members: vec![root],
            usage: None,
            profile: None,
            icon: None,
        });
    h.app_mut().set_snapshot(snapshot);
    h.settle();
    let header = h.visible("Name").expect("the table owns one column header");
    assert!(header.1 < h.visible("▾ Apps · 1").unwrap().1);
    let sort = h.app().sort;
    h.click("▾ Apps · 1");
    assert!(h.visible("Example").is_none());
    assert_eq!(h.visible("Name"), Some(header));
    assert_eq!(h.app().sort, sort);
    h.click("▸ Apps · 1");
    assert!(h.visible("Example").is_some());
    let source = h.visible("PID").unwrap();
    let target = h.visible("Memory").unwrap();
    h.pointer_to(source);
    h.press_at(source);
    h.pointer_to(target);
    h.release(target);
    h.settle();
    assert_eq!(&h.app().config.column_order[..3], [0, 3, 1]);
    assert_eq!(h.app().sort, sort);
}

#[test]
fn detail_virtual_rows_stay_fixed_and_reset_scroll_for_another_tab() {
    let mut h = H::fixture();
    h.open_on_select();
    h.click("benchmark-process-00000");
    // The panel overlays the still-mounted process table, which also has a Threads label.
    click_in_panel(&mut h, "Modules");
    let key = h.app().snapshot.processes[0].key;
    let inject = |h: &mut H, key, kind, prefix: &str| {
        {
            let app = h.app_mut();
            app.details.query = Some((key, kind));
            app.details.result = Some(Ok(heresia_core::ProcessDetails {
                key,
                kind,
                truncated: false,
                general: None,
                rows: (0..206)
                    .map(|index| heresia_core::DetailEntry {
                        name: format!("{prefix}{index:03}"),
                        value: "0123456789abcdef · readable mapping ".repeat(8),
                    })
                    .collect(),
            }));
        }
        h.settle();
    };
    inject(&mut h, key, heresia_core::DetailKind::Modules, "module");
    let first = h.visible("module000").expect("first module");
    let second = h.visible("module001").expect("second module");
    assert!((second.1 - first.1 - 24.).abs() < 0.5);
    h.scroll_at(first, (0., -266.));
    h.settle();
    assert!(h.visible("module000").is_none());
    click_in_panel(&mut h, "Threads");
    assert!(
        h.app().details.tab == crate::app::details::Tab::Threads,
        "the Threads tab in Properties was not selected"
    );
    inject(&mut h, key, heresia_core::DetailKind::Threads, "thread");
    assert!(h.visible("thread000").is_some());
    let other = h.app().snapshot.processes[1].key;
    h.window()
        .dispatch(|app, ui| app.open_inspector(ui, other, details::Tab::Overview, false));
    h.settle();
    click_in_panel(&mut h, "Modules");
    inject(&mut h, other, heresia_core::DetailKind::Modules, "other");
    assert!(h.visible("other000").is_some());
}

#[test]
fn inspector_long_cells_fit_their_row_in_every_native_detail_tab() {
    use heresia_core::{DetailEntry, DetailKind, ProcessDetails};

    let mut h = H::fixture();
    let key = h.app().snapshot.processes[0].key;
    for scale in [1., 2.] {
        {
            let app = h.app_mut();
            app.config.scale_text_separately = true;
            app.config.text_scale = scale;
        }
        for (tab, kind) in [
            (details::Tab::Modules, DetailKind::Modules),
            (details::Tab::Handles, DetailKind::Handles),
            (details::Tab::Threads, DetailKind::Threads),
        ] {
            let row = |index| DetailEntry {
                name: format!(
                    "/fixture/{index}/{}",
                    "some-font-cache-directory/".repeat(8)
                ),
                value: format!("{index} · {}", "0123456789abcdef · read/write ".repeat(8)),
            };
            h.window()
                .dispatch(|app, ui| app.open_inspector(ui, key, tab, false));
            {
                let app = h.app_mut();
                app.details.query = Some((key, kind));
                app.details.result = Some(Ok(ProcessDetails {
                    key,
                    kind,
                    truncated: false,
                    general: None,
                    rows: (0..8).map(row).collect(),
                }));
            }
            h.settle();
            // A cell too long for its row is cut short; its start still says which row it is.
            let cell = |h: &H, start: &str| {
                let scene = h.w.scene();
                scene
                    .primitives
                    .iter()
                    .find_map(|primitive| match primitive {
                        xen::Primitive::Text { y, size, range, .. }
                            if scene
                                .text
                                .get(range.clone())
                                .is_some_and(|text| text.starts_with(start)) =>
                        {
                            Some((*y, *size))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("{tab:?} at {scale}: no cell starting {start}"))
            };
            for (first, second) in [("/fixture/0/", "/fixture/1/"), ("0 · ", "1 · ")] {
                let (a, b) = (cell(&h, first), cell(&h, second));
                assert!(
                    a.1 > 0. && a.0 + a.1 <= b.0,
                    "{tab:?} at {scale}: {a:?} overlaps {b:?}"
                );
            }
        }
    }
}
