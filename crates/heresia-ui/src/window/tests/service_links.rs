//! Services and applications linked by their executables: the service panel, the link decisions and their settings.
use super::harness::H;
use super::panel::*;
use super::*;
use crate::app::service_link::Decision;
use crate::config::Workspace;
use crate::jobs::{Client, Request};
use heresia_core::{
    Application, LinkState, ProcessAction, ServiceAction, ServiceDetails, ServiceId, ServiceRow,
    ServiceScope,
};
use std::time::Instant;

fn tool() -> ServiceId {
    ServiceId {
        scope: ServiceScope::System,
        name: "tool.service".into(),
    }
}

/// `Tool` is an application whose own process sits next to the executable of
/// `tool.service`; the service runs two processes of its own, and `other.service` a third.
fn workbench(services: Services, path: PathBuf) -> Workbench {
    let mut app = Workbench::new(Config::default(), path, "test".into(), services, None);
    let mut snapshot = crate::view::synthetic(6);
    let names = [
        "tool-ui",
        "toold",
        "toold-worker",
        "other-daemon",
        "idle-a",
        "idle-b",
    ];
    for (process, name) in snapshot.processes.iter_mut().zip(names) {
        process.name = name.into();
    }
    snapshot.processes[0].executable = Some("/usr/bin/tool-ui".into());
    for index in [1, 2] {
        snapshot.processes[index].service = Some(tool());
        snapshot.processes[index].executable = Some("/usr/bin/tool".into());
    }
    snapshot.processes[3].service = Some(ServiceId {
        scope: ServiceScope::System,
        name: "other.service".into(),
    });
    snapshot.applications.entries = vec![Application {
        id: "tool".into(),
        name: "Tool".into(),
        root: snapshot.processes[0].key,
        members: Vec::new(),
        usage: None,
        icon: None,
        profile: None,
    }];
    snapshot.applications.update_usage(&snapshot.processes);
    let daemon = snapshot.processes[1].key.pid;
    app.set_snapshot(snapshot);
    app.service_state.accept(
        ServiceScope::System,
        Ok(vec![
            ServiceRow {
                name: "tool.service".into(),
                description: "Tool daemon".into(),
                state: "active · running".into(),
                pid: Some(daemon),
            },
            ServiceRow {
                name: "other.service".into(),
                description: "Another daemon".into(),
                state: "active · running".into(),
                pid: None,
            },
        ]),
    );
    app.service_links.accept_executables(
        ServiceScope::System,
        Ok(vec![("tool.service".into(), "/usr/bin/tool".into())]),
    );
    app.service_links.accept_details(
        tool(),
        Ok(ServiceDetails {
            description: "Tool daemon".into(),
            active_state: "active".into(),
            sub_state: "running".into(),
            startup: Some("enabled".into()),
            unit_file: Some("/usr/lib/systemd/system/tool.service".into()),
            restart_policy: Some("on-failure".into()),
            restart_count: Some(2),
            main_pid: Some(daemon),
            ..ServiceDetails::default()
        }),
    );
    app
}

#[test]
fn the_service_overlay_lists_its_processes_and_a_click_shows_the_process() {
    let mut h = H::new(workbench(Services::default(), PathBuf::new()));
    h.click("Services");
    h.click("tool.service");
    assert!(h.visible("Close service properties").is_some());
    assert!(h.visible("Main process").is_some());
    h.click("Processes");
    assert!(h.visible("2 processes").is_some());
    assert!(
        h.visible("toold · main").is_some(),
        "the main PID is marked"
    );
    assert!(
        h.visible("other-daemon").is_none(),
        "another service's process is not a member"
    );
    h.click("toold-worker");
    let app = h.app();
    assert_eq!(app.config.last_workspace, Workspace::Processes);
    assert_eq!(app.selected, Some(app.snapshot.processes[2].key));
    assert!(
        h.visible("Close properties").is_some(),
        "its Properties panel is open"
    );
}

#[test]
fn the_service_panel_is_one_panel_with_overview_processes_and_resources() {
    let mut h = H::new(workbench(Services::default(), PathBuf::new()));
    h.click("Services");
    h.click("tool.service");
    assert!(h.visible("Close service properties").is_some());
    assert!(h.visible("Service properties").is_some());
    assert!(h.visible("Quick View").is_none());
    assert!(h.visible("Service Quick View").is_none());
    for text in [
        "Overview",
        "Processes",
        "Resources",
        "Refresh",
        "Main process",
        "Description",
        "Manager",
        "Startup",
        "Unit file",
        "Application",
        "active · running",
    ] {
        assert_eq!(in_panel(&h, text), 1, "{text}");
    }
    assert_eq!(
        in_panel(&h, "State"),
        0,
        "the badge in the header is the state"
    );
    // The startup choice is one of the footer actions, beside Start, Stop and Restart.
    assert_eq!(in_panel(&h, "Disable at startup"), 1);
    let at = |text: &str| {
        panel_texts(&h)
            .into_iter()
            .find(|(shown, _)| shown == text)
            .map(|(_, point)| point)
            .unwrap_or_else(|| panic!("missing {text}"))
    };
    let (start, startup) = (at("Start"), at("Disable at startup"));
    assert!((start.1 - startup.1).abs() < 1. && startup.0 > start.0);
    click_in_panel(&mut h, "Processes");
    assert_eq!(in_panel(&h, "2 processes"), 1);
    assert_eq!(
        in_panel(&h, "Main process"),
        0,
        "each tab shows its own content"
    );
    click_in_panel(&mut h, "Resources");
    assert_eq!(in_panel(&h, "CPU"), 1);
    click_in_panel(&mut h, "Overview");
    assert_eq!(in_panel(&h, "Main process"), 1);
    h.escape();
    let app = h.app();
    assert!(!app.service_state.open && app.service_state.selected.is_none());
    assert!(h.visible("Close service properties").is_none());
}

#[test]
fn the_process_overlay_names_its_service_and_the_link_leads_back_to_it() {
    let mut h = H::new(workbench(Services::default(), PathBuf::new()));
    let daemon = h.app().snapshot.processes[1].key;
    h.window()
        .dispatch(move |app, ui| app.open_inspector(ui, daemon, details::Tab::Overview, false));
    h.settle();
    assert!(h.visible("tool.service (system)").is_some());
    h.click("tool.service (system)");
    let app = h.app();
    assert_eq!(app.config.last_workspace, Workspace::Services);
    assert_eq!(app.service_state.selected.as_deref(), Some("tool.service"));
    assert!(app.service_state.open);
    assert!(h.visible("Close service properties").is_some());
}

#[test]
fn confirming_joins_the_service_to_the_application_and_the_choice_survives_other_saves() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.toml");
    Config::default().save(&path).unwrap();
    let (runtime, client) = crate::jobs::Runtime::start(Arc::new(|| {})).unwrap();
    let app = workbench(
        Services {
            settings_jobs: Some(client),
            ..Services::default()
        },
        path.clone(),
    );
    let (root, daemon) = (app.snapshot.processes[0].key, app.snapshot.processes[1].key);
    let mut h = H::new(app);
    h.window()
        .dispatch(move |app, ui| app.open_inspector(ui, root, details::Tab::Overview, false));
    h.settle();
    assert!(h.visible("Probably related (same path and name)").is_some());
    assert!(
        h.app().snapshot.applications.entries[0].members.is_empty(),
        "a suggestion joins nothing"
    );
    h.click("Confirm");
    {
        let app = h.app();
        assert_eq!(app.config.service_links.len(), 1);
        assert_eq!(app.snapshot.applications.entries[0].members.len(), 2);
        assert!(app.is_via_service(daemon));
    }
    assert!(h.visible("Unlink").is_some());
    let save = |h: &mut H| {
        h.window()
            .dispatch(|app, ui| app.save_preferences(ui, true));
        let app = h.app_mut();
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.settings_saving {
            app.poll();
            assert!(Instant::now() < deadline, "the save did not finish");
            std::thread::yield_now();
        }
    };
    save(&mut h);
    assert_eq!(Config::load(&path).unwrap().service_links.len(), 1);
    h.app_mut().config.dark = false;
    save(&mut h);
    let saved = Config::load(&path).unwrap();
    assert!(!saved.dark);
    assert_eq!(
        saved.service_links.len(),
        1,
        "an unrelated save must not drop the confirmation"
    );
    assert_eq!(saved.service_links[0].state, LinkState::Confirmed);
    h.click("Unlink");
    {
        let app = h.app();
        assert!(app.config.service_links.is_empty());
        assert!(app.snapshot.applications.entries[0].members.is_empty());
        assert!(!app.is_via_service(daemon));
    }
    save(&mut h);
    assert!(Config::load(&path).unwrap().service_links.is_empty());
    drop(h);
    drop(runtime);
}

#[test]
fn the_service_submenu_is_offered_only_for_exact_or_confirmed_links() {
    let mut app = workbench(Services::default(), PathBuf::new());
    let key = |app: &Workbench, index: usize| app.snapshot.processes[index].key;
    let (root, daemon, idle) = (key(&app, 0), key(&app, 1), key(&app, 4));
    let titles = |entries: &[menu::Entry<processes::context_actions::Action>]| {
        entries
            .iter()
            .filter(|entry| entry.id.starts_with("service:"))
            .map(|entry| entry.title.clone())
            .collect::<Vec<_>>()
    };
    let menu = processes::context_actions::entries(&app, daemon).unwrap();
    assert_eq!(titles(&menu), ["Service: tool.service"]);
    let end = menu.iter().position(|entry| entry.id == "end").unwrap();
    assert_eq!(menu[end + 1].id, "service:system:tool.service");
    let leaf = |entries: &[menu::Entry<_>], title: &str| -> bool {
        let branch = entries
            .iter()
            .find(|entry| entry.id.starts_with("service:"))
            .unwrap();
        let menu::Kind::Branch(groups) = &branch.kind else {
            panic!("a submenu");
        };
        groups
            .iter()
            .flatten()
            .find(|entry| entry.title == title)
            .unwrap()
            .enabled
    };
    assert!(
        !leaf(&menu, "Start service"),
        "a running service is not started"
    );
    assert!(leaf(&menu, "Stop service"));
    assert!(leaf(&menu, "Restart service"));
    assert!(leaf(&menu, "Show service"));
    assert!(titles(&processes::context_actions::entries(&app, root).unwrap()).is_empty());
    assert!(titles(&processes::context_actions::entries(&app, idle).unwrap()).is_empty());
    let group = processes::app_menu::entries(&app, "tool").unwrap();
    assert!(
        group.iter().all(|entry| !entry.id.starts_with("service:")),
        "a suggestion is not a link"
    );
    app.decide_link("tool", &tool(), Decision::Confirm);
    let group = processes::app_menu::entries(&app, "tool").unwrap();
    assert_eq!(
        group
            .iter()
            .filter(|entry| entry.id.starts_with("service:"))
            .count(),
        1
    );
    app.service_links.accept_details(
        tool(),
        Ok(ServiceDetails {
            active_state: "inactive".into(),
            sub_state: "dead".into(),
            ..ServiceDetails::default()
        }),
    );
    let group = processes::app_menu::entries(&app, "tool").unwrap();
    let branch = group
        .iter()
        .find(|entry| entry.id.starts_with("service:"))
        .unwrap();
    let menu::Kind::Branch(groups) = &branch.kind else {
        panic!("a submenu");
    };
    let enabled = |title: &str| {
        groups
            .iter()
            .flatten()
            .find(|entry| entry.title == title)
            .unwrap()
            .enabled
    };
    assert!(enabled("Start service"));
    assert!(!enabled("Stop service") && !enabled("Restart service"));
}

#[test]
fn ending_an_application_submits_the_confirmed_group_only_once() {
    let (sender, requests) = std::sync::mpsc::sync_channel(8);
    let (_replies, receiver) = std::sync::mpsc::channel();
    let mut app = workbench(
        Services {
            jobs: Some(Client {
                sender,
                replies: receiver,
            }),
            ..Services::default()
        },
        PathBuf::new(),
    );
    let mut snapshot = (*app.snapshot).clone();
    let root = snapshot.processes[0].key;
    let child = snapshot.processes[1].key;
    let worker = snapshot.processes[2].key;
    snapshot.processes[1].parent_pid = Some(root.pid);
    snapshot.processes[2].parent_pid = Some(child.pid);
    snapshot.processes[3].parent_pid = Some(root.pid);
    snapshot.applications.entries[0].members = vec![child, worker];
    app.set_snapshot(snapshot);
    let mut h = H::new(app);

    h.secondary("Tool");
    assert!(h.visible("Copy").is_some());
    assert!(h.visible("Customize menu…").is_some());
    if !ProcessAction::EndTask.supported() {
        assert!(h.visible("End all processes").is_none());
        assert!(h.app().pending_group.is_none());
        assert!(requests.try_recv().is_err());
        return;
    }
    h.click("End");
    h.click("End all processes");
    assert!(h.visible("End all processes?").is_some());
    assert!(h.visible("Tool · 3 process(es)").is_some());
    assert_eq!(h.focused().as_deref(), Some("Cancel"));
    h.escape();
    assert!(
        !requests
            .try_iter()
            .any(|request| matches!(request, Request::ControlProcesses { .. }))
    );

    h.secondary("Tool");
    h.click("End");
    h.click("End all processes");
    h.click("End all");
    let sent: Vec<_> = requests
        .try_iter()
        .filter_map(|request| match request {
            Request::ControlProcesses { keys, action } => Some((keys, action)),
            _ => None,
        })
        .collect();
    assert_eq!(sent, [(vec![worker, child, root], ProcessAction::EndTask)]);
}

#[test]
fn ending_a_service_process_warns_and_can_stop_the_service_instead() {
    let (sender, requests) = std::sync::mpsc::sync_channel(4);
    let (_replies, receiver) = std::sync::mpsc::channel();
    let app = workbench(
        Services {
            jobs: Some(Client {
                sender,
                replies: receiver,
            }),
            ..Services::default()
        },
        PathBuf::new(),
    );
    let daemon = app.snapshot.processes[1].clone();
    let mut h = H::new(app);
    h.app_mut()
        .request_control(&daemon, ProcessAction::EndTask, false);
    h.settle();
    if !ProcessAction::EndTask.supported() {
        assert!(h.app().pending_control.is_none());
        assert!(h.visible("Stop service").is_none());
        assert!(requests.try_recv().is_err());
        return;
    }
    assert_eq!(
        h.app()
            .pending_control
            .as_ref()
            .and_then(|pending| pending.service.clone()),
        Some(tool())
    );
    assert!(h.visible("End task?").is_some());
    assert!(h.visible("Stop service").is_some());
    h.escape();
    assert!(h.app().pending_control.is_none());
    assert!(requests.try_recv().is_err(), "cancelling sends nothing");

    h.app_mut()
        .request_control(&daemon, ProcessAction::ForceEnd, false);
    h.settle();
    h.click("Stop service");
    match requests.try_recv() {
        Ok(Request::ControlService {
            scope,
            name,
            action,
        }) => assert_eq!(
            (scope, name.as_str(), action),
            (ServiceScope::System, "tool.service", ServiceAction::Stop)
        ),
        _ => panic!("the service is stopped through the service control path"),
    }
    assert!(
        requests.try_recv().is_err(),
        "the process itself is left alone"
    );
    h.app_mut().busy = false;

    h.app_mut()
        .request_control(&daemon, ProcessAction::EndTask, false);
    h.settle();
    h.click("End task");
    assert!(matches!(
        requests.try_recv(),
        Ok(Request::ControlProcess {
            action: ProcessAction::EndTask,
            tree: false,
            ..
        })
    ));
}

#[test]
fn settings_list_the_saved_choices_and_remove_them() {
    let mut app = workbench(Services::default(), PathBuf::new());
    app.decide_link("tool", &tool(), Decision::Dismiss);
    heresia_core::set_link(
        &mut app.config.service_links,
        "old.app",
        &ServiceId {
            scope: ServiceScope::System,
            name: "old.service".into(),
        },
        LinkState::Confirmed,
    );
    app.open_settings(&lifecycle::TestWindow);
    app.settings_section = crate::app::preferences::Section::Tables;
    let mut h = H::new(app);
    assert!(h.visible("Linked services").is_some());
    // The list sits below this page's size choices.
    h.scroll_at((690., 520.), (0., -400.));
    h.settle();
    assert!(
        h.visible("Tool · tool.service (system) · Dismissed")
            .is_some()
    );
    assert!(
        h.visible("old.app · old.service (system) · Confirmed · unit not found")
            .is_some()
    );
    h.click("Remove");
    assert_eq!(h.app().config.service_links.len(), 1);
}
