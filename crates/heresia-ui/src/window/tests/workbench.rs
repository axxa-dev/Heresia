//! The workbench around the tables: navigation, the executable inspector, the inventory tables, focus and Escape.
use super::harness::H;
use super::*;
use crate::config::Workspace;

#[test]
fn native_navigation_and_settings_use_the_same_workbench() {
    let mut h = H::fixture();
    assert!(h.visible("benchmark-process-00000").is_some());
    h.click("Performance");
    assert_eq!(h.app().config.last_workspace, Workspace::Resources);
    h.click("Services");
    assert_eq!(h.app().config.last_workspace, Workspace::Services);
    h.click("Apps");
    h.click("App actions");
    h.click("Switch to flat list");
    assert!(!h.app().config.tree_view);
    h.click("Settings");
    h.click("Tables & columns");
    assert!(
        h.named("Settings dialog")
            .is_some_and(|dialog| dialog.h > 0.)
    );
    // The rows under the dialog, which takes their presses: their tops, beside the hardware selector that narrows them.
    let row_top = |h: &H, name: &str| {
        let scene = h.w.scene();
        scene
            .described()
            .iter()
            .find(|region| scene.name(region) == name)
            .map(|region| region.bounds.y)
    };
    assert!(
        row_top(&h, "benchmark-process-00000").is_some(),
        "settings keeps the workspace mounted"
    );
    assert!(h.visible("Row density").is_some());
    let before = row_top(&h, "benchmark-process-00001").unwrap()
        - row_top(&h, "benchmark-process-00000").unwrap();
    h.click("Spacious");
    let after = row_top(&h, "benchmark-process-00001").unwrap()
        - row_top(&h, "benchmark-process-00000").unwrap();
    assert!((after - before - 10.).abs() < 1.);
    h.click("Close settings");
    assert!(!h.app().settings_open);
    assert!(h.visible("benchmark-process-00000").is_some());
}

#[test]
fn device_information_is_opened_from_the_menu_and_copied_as_text() {
    let mut h = H::fixture();
    let mut snapshot = crate::view::synthetic(2);
    snapshot.memory_total = 16 * 1024 * 1024 * 1024;
    snapshot.hardware.cpu_name = "Example processor".into();
    h.app_mut().set_snapshot(snapshot);
    h.window()
        .dispatch(|app, fx| app.switch_workspace(fx, Workspace::Device));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while h.visible("Architecture").is_none() {
        assert!(std::time::Instant::now() < deadline, "the machine was read");
        h.window().update(std::time::Instant::now());
        h.settle();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(h.visible("Example processor").is_some() && h.visible("16.0 GiB").is_some());
    h.click("Copy");
    assert_eq!(h.app().status, "Copied.");
}

#[test]
fn executable_workspace_displays_the_result_and_failure_from_its_worker() {
    let files = tempfile::tempdir().unwrap();
    let input = files.path().join("file");
    std::fs::write(&input, b"abc").unwrap();
    let (wake, ready) = std::sync::mpsc::channel();
    let (_worker, jobs) = crate::jobs::Runtime::start(Arc::new(move || {
        let _ = wake.send(());
    }))
    .unwrap();
    let app = Workbench::new(
        Config {
            last_workspace: Workspace::Inspect,
            ..Config::default()
        },
        files.path().join("settings.toml"),
        "test".into(),
        Services {
            jobs: Some(jobs),
            ..Services::default()
        },
        None,
    );
    let mut h = H::new(app);
    h.click("Executable path");
    let path = input.display().to_string();
    h.type_text(&path);
    assert_eq!(h.app().inspect_path, path);
    h.click("Inspect locally");
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    h.app_mut().poll();
    h.settle();
    let digest = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    let checksum_on_screen = |h: &H| {
        h.visible(digest)
            .is_some_and(|(x, y)| (0. ..1180.).contains(&x) && (54. ..780.).contains(&y))
    };
    assert!(checksum_on_screen(&h));
    assert!(h.visible("Copy SHA-256").is_some());

    h.app_mut().inspect_path = files.path().join("missing").display().to_string();
    h.settle();
    h.click("Inspect locally");
    ready.recv_timeout(Duration::from_secs(3)).unwrap();
    h.app_mut().poll();
    h.settle();
    assert!(
        h.visible("File not found. Check the executable path.")
            .is_some()
    );
    assert!(h.visible("Copy SHA-256").is_none());
    assert!(!checksum_on_screen(&h));

    // Without a path every button asks for a file: one that is not chosen changes nothing, one that is is read.
    h.app_mut().inspect_path.clear();
    h.settle();
    h.click("Inspect locally");
    h.settle();
    assert!(h.app().inspect_path.is_empty());
    for button in ["Browse…", "Compute SHA-256"] {
        h.app_mut().inspect_path.clear();
        h.app_mut().inspection = crate::app::Inspection::Idle;
        h.settle();
        assert!(!checksum_on_screen(&h));
        crate::window::file_pick::ANSWER
            .with(|answer| answer.replace(Some(Ok(Some(input.clone())))));
        h.click(button);
        h.window().update(std::time::Instant::now());
        ready.recv_timeout(Duration::from_secs(3)).unwrap();
        h.app_mut().poll();
        h.settle();
        assert_eq!(h.app().inspect_path, path);
        assert!(checksum_on_screen(&h), "{button}");
    }
}

#[test]
fn inventory_grid_uses_provider_states_sort_and_properties_independently() {
    use heresia_core::{ServiceRow, ServiceScope};
    let mut h = H::fixture();
    h.app_mut().config.inspector_placement = crate::config::InspectorPlacement::Docked;
    {
        let app = h.app_mut();
        crate::app::demo::populate(app);
        app.service_state.accept(
            ServiceScope::System,
            Ok(vec![
                ServiceRow {
                    name: "a.service".into(),
                    description: "Active worker".into(),
                    state: "active · running".into(),
                    pid: Some(50),
                },
                ServiceRow {
                    name: "b.service".into(),
                    description: "Inactive worker".into(),
                    state: "inactive".into(),
                    pid: None,
                },
            ]),
        );
    }
    h.click("Containers");
    assert!(h.visible("example-builder").unwrap().1 < h.visible("example-database").unwrap().1);
    h.secondary("Name");
    h.click("Sort descending");
    assert!(h.visible("example-database").unwrap().1 < h.visible("example-builder").unwrap().1);
    h.click("example-database");
    h.named_key(NamedKey::ArrowDown);
    assert_eq!(
        h.app().containers.selected().unwrap().name,
        "example-database"
    );
    h.named_key(NamedKey::Enter);
    assert_eq!(
        h.app().containers.selected().unwrap().name,
        "example-builder"
    );
    h.escape();
    h.click("State filter: All states");
    h.click("Only exited");
    assert!(h.visible("example-builder").is_none());
    h.click("example-database");
    assert!(h.visible("Close container properties").is_some());
    let (x, y, width, height) = h.control_bounds("Resize properties");
    let splitter = (x + width / 2., y + height / 2.);
    h.drag(splitter, (splitter.0 - 40., splitter.1));
    let (resized, _, _, _) = h.control_bounds("Resize properties");
    assert!((x - resized - 40.).abs() < 1.);
    h.escape();
    assert!(h.visible("Close container properties").is_none());
    h.named_key(NamedKey::Enter);
    assert!(
        h.visible("Close container properties").is_some(),
        "closing returned focus to the row"
    );
    h.key(KeyValue::Named(NamedKey::F10), xen::Modifiers::SHIFT);
    assert!(
        h.visible("Properties").is_some(),
        "the focused row exposes its context menu"
    );
    h.escape();
    h.escape();
    h.click("Services");
    h.click("State filter: All states");
    h.click("Only active · running");
    assert!(h.visible("b.service").is_none());
    h.click("a.service");
    assert!(h.visible("Close service properties").is_some());
    assert!(h.visible("Main process").is_some());
    let (service_splitter, _, _, _) = h.control_bounds("Resize properties");
    assert_eq!(
        service_splitter, resized,
        "both inventories use the same drawer width"
    );
    h.escape();
    assert!(h.visible("Close service properties").is_none());
    h.click("Containers");
    assert!(h.visible("example-builder").is_none());
}

#[test]
fn a_container_opens_in_the_shared_properties_frame_with_its_tabs() {
    let mut h = H::fixture();
    crate::app::demo::populate(h.app_mut());
    h.click("Containers");
    h.click("example-database");
    assert!(
        h.visible("Close container properties").is_some(),
        "the container opens in the Properties frame"
    );
    let scene = h.w.scene();
    assert!(
        scene
            .described()
            .iter()
            .any(|region| region.role == xen::Role::Dialog
                && scene.name(region) == "Container properties"),
        "floating by default, as a process or a service"
    );
    assert!(
        h.visible("Status").is_some(),
        "the Overview gives the status"
    );
    // The engine's measurements arrive with the next update of the window.
    h.window().dispatch(|app, ui| app.container_tick(ui));
    h.settle();
    h.click("Resources");
    assert!(h.visible("Memory").is_some());
    assert!(h.visible("Network received").is_some());
    h.click("Processes");
    assert!(
        h.visible("Status").is_none(),
        "another tab replaces the Overview"
    );
    h.click("Dock to the right");
    assert_eq!(
        h.app().config.inspector_placement,
        crate::config::InspectorPlacement::Docked
    );
    assert!(
        h.visible("Resize properties").is_some(),
        "docked beside the container list"
    );
    assert!(
        h.visible("example-builder").is_some(),
        "the list stays usable beside it"
    );
    h.click("Close container properties");
    assert!(h.visible("Close container properties").is_none());
    assert!(h.app().containers.selected.is_none());
}

#[test]
fn inventory_keyboard_focus_scrolls_to_a_virtualized_service_without_selecting_it() {
    use heresia_core::{ServiceRow, ServiceScope};
    let mut h = H::fixture();
    h.app_mut().service_state.accept(
        ServiceScope::System,
        Ok((0..100)
            .map(|i| ServiceRow {
                name: format!("worker-{i:02}.service"),
                description: String::new(),
                state: "active".into(),
                pid: None,
            })
            .collect()),
    );
    h.click("Services");
    h.click("worker-00.service");
    assert!(h.visible("worker-99.service").is_none());
    h.named_key(NamedKey::End);
    assert_eq!(
        h.app().service_state.selected.as_deref(),
        Some("worker-00.service")
    );
    assert!(h.visible("worker-99.service").is_some());
    h.named_key(NamedKey::Enter);
    assert_eq!(
        h.app().service_state.selected.as_deref(),
        Some("worker-99.service")
    );
    h.named_key(NamedKey::Home);
    h.named_key(NamedKey::Enter);
    assert_eq!(
        h.app().service_state.selected.as_deref(),
        Some("worker-00.service")
    );
}

#[test]
fn inventory_columns_resize_and_reorder_on_the_table_and_survive_reload() {
    let mut h = H::fixture();
    let profile = tempfile::tempdir().unwrap();
    let settings = profile.path().join("settings.toml");
    {
        let app = h.app_mut();
        crate::app::demo::populate(app);
        app.service_state
            .accept(heresia_core::ServiceScope::System, Ok(Vec::new()));
    }
    h.click("Containers");
    let name = h.visible("Name").unwrap();
    let image = h.visible("Image").unwrap();
    assert!(name.0 < image.0);
    h.drag(image, name);
    assert!(
        h.visible("Image").unwrap().0 < h.visible("Name").unwrap().0,
        "header drag moved the column to the left of Name"
    );
    let (x, y, width, height) = h.control_bounds("Resize Image column");
    let splitter = (x + width / 2., y + height / 2.);
    h.drag(splitter, (splitter.0 + 50., splitter.1));
    let (moved, _, _, _) = h.control_bounds("Resize Image column");
    assert!((moved - x - 50.).abs() < 1.1);
    h.key(KeyValue::Named(NamedKey::ArrowLeft), xen::Modifiers::SHIFT);
    let (adjusted, _, _, _) = h.control_bounds("Resize Image column");
    assert!((moved - adjusted - 24.).abs() < 1.1);

    h.secondary("Name");
    h.click("Hide Engine column");
    assert!(!h.app().settings_open);
    assert!(h.visible("Show Engine column").is_some());
    h.escape();
    {
        let app = h.app_mut();
        assert!(app.config.inventory_columns(Workspace::Containers).hidden[2]);
        app.config.save(&settings).unwrap();
        app.config = Config::load(&settings).unwrap();
    }
    h.settle();
    assert!(h.visible("Engine").is_none());
    assert!(h.visible("Image").unwrap().0 < h.visible("Name").unwrap().0);
    let (reloaded, _, _, _) = h.control_bounds("Resize Image column");
    assert_eq!(adjusted, reloaded);

    h.click("Services");
    assert!(h.visible("Name").unwrap().0 < h.visible("PID").unwrap().0);
    assert!(h.visible("Description").is_some());
}

#[test]
fn focus_loss_suspends_only_for_a_recent_minimize_and_focus_resumes() {
    let mut h = H::fixture();
    h.w.focus(false);
    assert!(!h.app().window_hidden);
    h.w.focus(true);
    // A request two seconds old was ignored by the desktop: losing the focus now is ordinary.
    let earlier = h.view().now() - Duration::from_secs(2);
    h.window().ui.minimize_requested = Some(earlier);
    h.w.focus(false);
    assert!(!h.app().window_hidden, "an ignored request must expire");
    h.w.focus(true);
    let now = h.view().now();
    h.window().ui.minimize_requested = Some(now);
    h.w.focus(false);
    assert!(h.app().window_hidden);
    h.w.focus(true);
    assert!(!h.app().window_hidden);
}

#[test]
fn escape_closes_the_active_dock_before_the_other_pane() {
    let mut h = H::fixture();
    h.open_on_select();
    h.docked_panel();
    h.click("benchmark-process-00000");
    h.click("Show hardware selector");
    h.escape();
    assert!(h.visible("Show hardware selector").is_some());
    assert!(h.visible("Close properties").is_some());
    h.escape();
    assert!(h.visible("Close properties").is_none());
}

#[test]
fn service_table_menu_reviews_the_row_and_escape_does_not_submit() {
    use heresia_core::{ServiceAction, ServiceRow, ServiceScope};
    let mut h = H::fixture();
    h.click("Services");
    h.app_mut().service_state.accept(
        ServiceScope::System,
        Ok(vec![
            ServiceRow {
                name: "alpha.service".into(),
                description: "Alpha worker".into(),
                state: "inactive".into(),
                pid: None,
            },
            ServiceRow {
                name: "beta.service".into(),
                description: "Beta worker".into(),
                state: "active · running".into(),
                pid: Some(214),
            },
        ]),
    );
    h.settle();
    h.click("Search");
    h.type_text("BETA");
    assert!(h.visible("alpha.service").is_none());
    assert!(h.visible("beta.service").is_some());
    h.escape();
    let (_, row_y) = h.visible("beta.service").unwrap();
    h.secondary("beta.service");
    // The menu's Stop, below the row it was opened on.
    let stop = h
        .named("Stop")
        .filter(|stop| stop.y > row_y)
        .map(|stop| (stop.x + stop.w / 2., stop.y + stop.h / 2.))
        .expect("stop control in the row context menu");
    h.click_point(stop);
    assert_eq!(
        h.app().service_state.confirm.as_ref(),
        Some(&(
            heresia_core::ServiceId {
                scope: ServiceScope::System,
                name: "beta.service".into()
            },
            ServiceAction::Stop
        ))
    );
    assert!(h.visible("Stop service?").is_some());
    h.escape();
    assert!(!h.app().service_state.confirming());
    assert!(h.visible("alpha.service").is_some());
}

/// A window that counts the frames the workbench asks it for.
#[derive(Default)]
struct Repaints(std::cell::Cell<usize>);

impl crate::app::lifecycle::UiEffects for Repaints {
    fn request_repaint_after(&self, _: Duration) {
        self.0.set(self.0.get() + 1);
    }
    fn close_popups(&self) {}
    fn clear_scale_edit(&self) {}
    fn copy_text(&self, _: String) {
        unreachable!("these tests do not use the clipboard")
    }
}

#[test]
fn one_update_consumes_queued_replies_while_sampling_is_paused() {
    use crate::app::Inspection;
    use crate::jobs::{Client, Reply};
    let (settings, _settings_requests) = std::sync::mpsc::sync_channel(2);
    let (saved, settings_replies) = std::sync::mpsc::sync_channel(2);
    let (jobs, _job_requests) = std::sync::mpsc::sync_channel(2);
    let (finished, job_replies) = std::sync::mpsc::sync_channel(2);
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services {
            settings_jobs: Some(Client {
                sender: settings,
                replies: settings_replies,
            }),
            jobs: Some(Client {
                sender: jobs,
                replies: job_replies,
            }),
            ..Services::default()
        },
        None,
    );
    app.toggle_pause();
    app.workspace_saves = 2;
    app.busy = true;
    for _ in 0..2 {
        assert!(saved.try_send(Reply::NavigationSaved(Ok(()))).is_ok());
    }
    assert!(
        finished
            .try_send(Reply::Hashed(Ok("finished".into())))
            .is_ok()
    );
    // The queues fit this turn's budget: the turn proves them empty and asks for no further turn.
    assert!(!app.poll());
    assert_eq!(app.workspace_saves, 0);
    assert!(!app.busy);
    assert!(matches!(&app.inspection, Inspection::Checksum(hash) if hash == "finished"));
}

#[test]
fn reply_drain_yields_and_asks_for_another_turn_when_a_queue_exhausts_its_budget() {
    use crate::jobs::{Client, Reply};
    const QUEUED: usize = 32;
    let (sender, _requests) = std::sync::mpsc::sync_channel(2);
    let (saved, replies) = std::sync::mpsc::sync_channel(QUEUED);
    let mut app = Workbench::new(
        Config::default(),
        PathBuf::new(),
        String::new(),
        Services {
            settings_jobs: Some(Client { sender, replies }),
            ..Services::default()
        },
        None,
    );
    app.toggle_pause();
    app.workspace_saves = QUEUED;
    for _ in 0..QUEUED {
        assert!(saved.try_send(Reply::NavigationSaved(Ok(()))).is_ok());
    }
    let window = Repaints::default();
    app.update(&window, false);
    assert!((1..QUEUED - 1).contains(&app.workspace_saves));
    assert!(
        window.0.get() > 0,
        "the reply backlog must ask for another turn"
    );
    // Further turns finish the backlog.
    for _ in 0..QUEUED {
        app.update(&window, false);
    }
    assert_eq!(app.workspace_saves, 0);
}
