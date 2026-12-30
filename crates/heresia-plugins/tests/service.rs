use heresia_api::api::{
    Capability, Event, Manifest, Operation, Placement, ProcessInfo, ProcessRef,
};
use heresia_plugins::host::Host;
use heresia_plugins::service::{Service, ServiceState};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

fn fixture() -> Service {
    Service::spawn(
        Path::new(env!("CARGO_BIN_EXE_heresia-plugin-fixture")),
        &[],
        None,
        None,
    )
    .unwrap()
}

fn start() -> Event {
    Event::Start {
        api: 2,
        host_version: "test".into(),
        settings: BTreeMap::from([("k".into(), serde_json::json!(1))]),
        elements: vec![],
        commands: vec![],
    }
}

fn next(service: &mut Service) -> Operation {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(incoming) = service.try_operation() {
            if let Ok(operation) = incoming {
                return operation;
            }
            continue;
        }
        assert!(Instant::now() < deadline, "no operation arrived");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn message(operation: Operation) -> String {
    match operation {
        Operation::Notify { message, .. } => message,
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn events_in_and_pushed_operations_out() {
    let mut service = fixture();
    service.send(&start()).unwrap();
    assert!(matches!(next(&mut service), Operation::Upsert { item } if item.id == "status"));
    service
        .send(&Event::Action {
            action: "probe".into(),
            target: serde_json::json!("abc"),
        })
        .unwrap();
    assert_eq!(message(next(&mut service)), "action probe target \"abc\"");
    // A malformed line is rejected without ending the session.
    service
        .send(&Event::Action {
            action: "garbage".into(),
            target: serde_json::Value::Null,
        })
        .unwrap();
    assert_eq!(message(next(&mut service)), "after garbage");
    assert_eq!(service.state(), ServiceState::Running);
    let rows: Vec<ProcessInfo> = (0..3)
        .map(|pid| ProcessInfo {
            process: ProcessRef { pid, start: 1 },
            name: "x".into(),
            executable: None,
        })
        .collect();
    service
        .send(&Event::Processes {
            reset: true,
            added: rows,
            removed: vec![],
        })
        .unwrap();
    assert_eq!(
        message(next(&mut service)),
        "processes reset=true added=3 removed=0"
    );
    service.shutdown();
    assert_ne!(service.state(), ServiceState::Running);
}

#[test]
fn pushed_operation_notifies_host_without_a_poll_timer() {
    let mut service = fixture();
    let (wake, ready) = std::sync::mpsc::sync_channel(1);
    service.set_wake(std::sync::Arc::new(move || {
        let _ = wake.try_send(());
    }));
    service.send(&start()).unwrap();
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(matches!(
        service.try_operation(),
        Some(Ok(Operation::Upsert { item })) if item.id == "status"
    ));
}

#[test]
fn floods_and_oversized_frames_stop_the_service() {
    for action in ["flood", "unterminated"] {
        let mut service = fixture();
        service
            .send(&Event::Action {
                action: action.into(),
                target: serde_json::Value::Null,
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while service.state() == ServiceState::Running {
            assert!(
                Instant::now() < deadline,
                "{action} did not stop the service"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            service.state(),
            ServiceState::Stopped("protocol violation or flood")
        );
    }
}

#[test]
fn exit_is_observed_and_events_after_it_fail_softly() {
    let mut service = fixture();
    service
        .send(&Event::Action {
            action: "exit".into(),
            target: serde_json::Value::Null,
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while service.state() == ServiceState::Running {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(matches!(service.state(), ServiceState::Stopped(_)));
}

#[test]
fn host_enforces_grants_independently_of_live_manifest_and_transports() {
    let manifest = Manifest::parse(
        r#"
api_version = 2
id = "probe"
name = "Probe"
version = "1.0.0"
capabilities = ["status", "notifications", "process-data", "app-control"]
[[items]]
id = "static-status"
placement = "status"
title = "Static status"
[service]
command = ["fixture"]
"#,
    )
    .unwrap();
    let mut host = Host::default();
    host.attach(
        manifest.clone(),
        "reviewed".into(),
        [Capability::Notifications].into(),
        fixture(),
    );
    let generation = host.running["probe"].generation;
    assert!(
        host.items(Placement::Status).is_empty(),
        "static contributions need grants"
    );
    let processes = Event::Processes {
        reset: true,
        added: vec![],
        removed: vec![],
    };
    assert!(host.send_to("probe", &processes).is_err());
    host.broadcast(&processes);
    host.send_to("probe", &start()).unwrap();
    for action in ["request-control", "sentinel"] {
        host.send_to(
            "probe",
            &Event::Action {
                action: action.into(),
                target: serde_json::Value::Null,
            },
        )
        .unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while host.notices.is_empty() {
        assert!(
            host.poll().is_empty(),
            "a declared but ungranted command must not dispatch"
        );
        assert!(Instant::now() < deadline, "sentinel did not return");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        host.notices.len(),
        1,
        "only the sentinel event was permitted"
    );
    assert!(host.notices[0].message.starts_with("action sentinel "));
    assert!(
        host.items(Placement::Status).is_empty(),
        "dynamic contributions also need grants"
    );

    host.attach(
        manifest,
        "reviewed".into(),
        [
            Capability::Status,
            Capability::ProcessData,
            Capability::Notifications,
        ]
        .into(),
        fixture(),
    );
    assert_ne!(host.running["probe"].generation, generation);
    assert_eq!(host.items(Placement::Status)[0].1.id, "static-status");
    host.send_to("probe", &processes).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while host.notices.len() == 1 {
        assert!(host.poll().is_empty());
        assert!(Instant::now() < deadline, "granted event was not delivered");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        host.notices[1].message,
        "processes reset=true added=0 removed=0"
    );
}

#[test]
fn a_workspace_offer_cannot_supply_its_own_consent_or_add_an_undeclared_canvas() {
    use serde_json::json;
    let manifest = Manifest::parse(
        r#"
api_version = 2
id = "probe"
name = "Pages"
version = "0.1.0"
capabilities = ["workspace", "hosted-page", "canvas", "notifications"]
[workspace_options]
page = "allow_page"
[[settings]]
key = "allow_page"
label = "Allow page"
kind = {type = "toggle"}
default = false
[service]
command = ["fixture"]
"#,
    )
    .unwrap();
    let grants = manifest.capabilities.iter().copied().collect();
    let mut host = Host::default();
    host.attach(manifest, "reviewed".into(), grants, fixture());
    let offer = |host: &mut Host, id: &str, elements| {
        host.notices.clear();
        host.send_to(
            "probe",
            &Event::Action {
                action: "workspace-offer".into(),
                target: json!({"id":id, "elements":elements}),
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            assert!(
                host.poll().is_empty(),
                "guest tried to change a native choice"
            );
            if host
                .notices
                .iter()
                .any(|notice| notice.message == "offer sent")
            {
                break;
            }
            assert!(Instant::now() < deadline, "guest did not send its offer");
            std::thread::sleep(Duration::from_millis(3));
        }
    };
    offer(&mut host, "page", json!([]));
    assert!(host.item("probe", "page").is_none());
    host.set_pages(&[("probe", "page")]);
    assert!(host.mount_of("probe", "page").is_none());
    host.set_workspace_options("probe", &["allow_page".into()].into());
    offer(&mut host, "other", json!([]));
    assert!(host.item("probe", "other").is_none());
    offer(
        &mut host,
        "page",
        json!([{"k":"canvas","id":"hidden","label":"Hidden","height":180}]),
    );
    assert!(host.item("probe", "page").is_none());
    offer(&mut host, "page", json!([]));
    host.set_pages(&[("probe", "page")]);
    assert!(host.mount_of("probe", "page").is_some());
    host.set_workspace_options("probe", &Default::default());
    assert!(host.mount_of("probe", "page").is_none());
    offer(&mut host, "page", json!([]));
    assert!(host.item("probe", "page").is_none());
}

#[test]
fn a_page_and_the_panels_beside_it_are_mounted_together_and_each_ends_alone() {
    use serde_json::json;
    let manifest = Manifest::parse(
        r#"
api_version = 2
id = "probe"
name = "Pages"
version = "0.1.0"
capabilities = ["workspace", "side-panel", "hosted-page", "canvas", "notifications"]
[workspace_options]
page = "allow_page"
[[settings]]
key = "allow_page"
label = "Allow page"
kind = {type = "toggle"}
default = false
[service]
command = ["fixture"]
"#,
    )
    .unwrap();
    let grants = manifest.capabilities.iter().copied().collect();
    let mut host = Host::default();
    host.attach(manifest, "reviewed".into(), grants, fixture());
    host.set_workspace_options("probe", &["allow_page".into()].into());
    let canvas = json!([{"k":"canvas","id":"ink","label":"Ink","height":120}]);
    let offer = |host: &mut Host, id: &str, placement: &str, elements: &serde_json::Value| {
        host.notices.clear();
        host.send_to(
            "probe",
            &Event::Action {
                action: "workspace-offer".into(),
                target: json!({"id":id, "placement":placement, "elements":elements}),
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !host
            .notices
            .iter()
            .any(|notice| notice.message == "offer sent")
        {
            host.poll();
            assert!(Instant::now() < deadline, "guest did not send its offer");
            std::thread::sleep(Duration::from_millis(3));
        }
    };
    offer(&mut host, "page", "workspace", &json!([]));
    offer(&mut host, "left", "side-panel", &canvas);
    offer(&mut host, "right", "side-panel", &canvas);
    offer(&mut host, "plain", "side-panel", &json!([]));
    offer(&mut host, "extra", "side-panel", &canvas);
    for id in ["page", "left", "right", "plain", "extra"] {
        assert!(host.item("probe", id).is_some(), "{id} was published");
    }
    // The page and two panels are mounted, each with a mount of its own. A panel with nothing to draw is not mounted,
    // and neither is anything past the most.
    host.set_pages(&[
        ("probe", "page"),
        ("probe", "left"),
        ("probe", "plain"),
        ("probe", "right"),
        ("probe", "extra"),
    ]);
    let tokens: Vec<_> = ["page", "left", "right"]
        .into_iter()
        .map(|id| host.mount_of("probe", id).expect(id).token)
        .collect();
    assert_eq!(host.pages().count(), 3);
    assert!(tokens[0] != tokens[1] && tokens[1] != tokens[2] && tokens[0] != tokens[2]);
    for id in ["plain", "extra"] {
        assert!(host.mount_of("probe", id).is_none(), "{id} is not mounted");
    }
    // Showing the same things again changes nothing; showing fewer ends only what left.
    host.set_pages(&[("probe", "page"), ("probe", "left"), ("probe", "right")]);
    assert_eq!(host.mount_of("probe", "left").unwrap().token, tokens[1]);
    host.set_pages(&[("probe", "right"), ("probe", "extra")]);
    assert!(host.mount_of("probe", "page").is_none());
    assert!(host.mount_of("probe", "left").is_none());
    assert_eq!(host.mount_of("probe", "right").unwrap().token, tokens[2]);
    let extra = host.mount_of("probe", "extra").unwrap().token;
    assert!(extra != tokens[2]);
    // A panel that loses its canvas is no longer mounted, and the one beside it is untouched.
    offer(&mut host, "extra", "side-panel", &json!([]));
    host.set_pages(&[("probe", "right"), ("probe", "extra")]);
    assert!(host.mount_of("probe", "extra").is_none());
    assert_eq!(host.mount_of("probe", "right").unwrap().token, tokens[2]);
    // Retiring the extension ends all of its mounts.
    host.stop("probe");
    assert_eq!(host.pages().count(), 0);
}

#[test]
fn process_count_replies_only_to_the_granted_requester() {
    let manifest = |id| {
        Manifest::parse(&format!(
            r#"
api_version = 2
id = "{id}"
name = "Inventory"
version = "1.0.0"
capabilities = ["notifications", "process-data"]
[service]
command = ["fixture"]
"#,
        ))
        .unwrap()
    };
    let mut host = Host::default();
    for (id, granted) in [("caller", true), ("observer", true), ("ungranted", false)] {
        let mut grants = std::collections::BTreeSet::from([Capability::Notifications]);
        if granted {
            grants.insert(Capability::ProcessData);
        }
        host.attach(manifest(id), "reviewed".into(), grants, fixture());
    }
    host.sync_processes(&[ProcessInfo {
        process: ProcessRef {
            pid: 173,
            start: 13,
        },
        name: "test-process".into(),
        executable: None,
    }]);
    for id in ["caller", "ungranted"] {
        host.send_to(
            id,
            &Event::Action {
                action: "read-count".into(),
                target: serde_json::Value::Null,
            },
        )
        .unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut denied = false;
    let mut received = false;
    loop {
        host.poll();
        for notice in host.notices.drain(..) {
            if notice.message.starts_with("count ") {
                assert_eq!(notice.source, "caller");
                assert_eq!(notice.message, "count 1");
                received = true;
            } else if notice.message == "operation denied" {
                assert_eq!(notice.source, "ungranted");
                denied = true;
            }
        }
        if received && denied {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "expected count reply and permission refusal"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn host_delivers_a_workstation_inventory_in_guest_sized_batches() {
    let manifest = Manifest::parse(
        r#"
api_version = 2
id = "inventory"
name = "Inventory"
version = "1.0.0"
capabilities = ["notifications", "process-data"]
[service]
command = ["fixture"]
"#,
    )
    .unwrap();
    let mut host = Host::default();
    host.attach(
        manifest,
        "reviewed".into(),
        [Capability::Notifications, Capability::ProcessData].into(),
        fixture(),
    );
    let rows: Vec<_> = (1..=729)
        .map(|pid| ProcessInfo {
            process: ProcessRef { pid, start: 1 },
            name: "fixture-process".into(),
            executable: Some(format!("/fixture/{}", "x".repeat(80))),
        })
        .collect();

    let long_rows: Vec<_> = rows[..24]
        .iter()
        .cloned()
        .map(|mut row| {
            row.executable = Some(format!("/fixture/{}", "x".repeat(4096)));
            row
        })
        .collect();
    for (inventory, totals, max_per_event) in [
        (&rows[..], (729, 0), 256),
        (&[][..], (0, 729), 256),
        (&long_rows[..], (24, 0), 12),
    ] {
        host.sync_processes(inventory);
        host.send_to(
            "inventory",
            &Event::Action {
                action: "sentinel".into(),
                target: serde_json::Value::Null,
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let (mut added, mut removed, mut first) = (0, 0, true);
        loop {
            host.poll();
            let mut finished = false;
            for notice in host.notices.drain(..) {
                if notice.message.starts_with("action sentinel ") {
                    finished = true;
                    break;
                }
                let fields: Vec<_> = notice.message.split_ascii_whitespace().collect();
                assert_eq!(fields[0], "processes");
                assert_eq!(fields[1] == "reset=true", first && totals.0 > 0);
                first = false;
                let a: usize = fields[2].strip_prefix("added=").unwrap().parse().unwrap();
                let r: usize = fields[3].strip_prefix("removed=").unwrap().parse().unwrap();
                assert!(
                    a + r <= max_per_event,
                    "guest received {a} additions and {r} removals in one turn"
                );
                added += a;
                removed += r;
            }
            if finished {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the worker did not finish processing inventory"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!((added, removed), totals);
    }
}
