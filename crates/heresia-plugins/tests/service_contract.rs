use heresia_api::api::Manifest;

const HEADER: &str = r#"
api_version = 2
id = "consumer"
name = "Consumer"
version = "0.1.0"
capabilities = ["service-bridge"]
[service]
kind = "wasm"
abi = 1
file = "module.wasm"
"#;

#[test]
fn service_declarations_require_explicit_provider_version_and_unique_members() {
    let good = format!(
        r#"{HEADER}
[[imports]]
provider = "probe"
service = "lookup"
version = 1
methods = ["read"]
events = ["changed"]
"#
    );
    assert!(Manifest::parse(&good).is_ok());
    assert!(Manifest::parse(&good.replace("version = 1", "version = 0")).is_err());
    assert!(
        Manifest::parse(&good.replace("provider = \"probe\"", "provider = \"consumer\"")).is_err()
    );
    assert!(Manifest::parse(&good.replace("[\"read\"]", "[\"read\", \"read\"]")).is_err());
}

#[cfg(unix)]
#[test]
fn same_transport_enforces_member_grants_and_routes_only_to_the_named_provider() {
    use heresia_api::api::{Capability, Event};
    use heresia_plugins::{host::Host, service::Service};
    use std::{
        collections::BTreeSet,
        path::Path,
        time::{Duration, Instant},
    };

    let consumer = Manifest::parse(&format!(
        r#"{}[[imports]]
provider = "provider"
service = "data"
version = 1
methods = ["read"]
"#,
        HEADER.replace(
            "capabilities = [\"service-bridge\"]",
            "capabilities = [\"service-bridge\", \"notifications\", \"process-data\"]",
        )
    ))
    .unwrap();
    let provider = Manifest::parse(
        r#"
api_version = 2
id = "provider"
name = "Provider"
version = "0.1.0"
capabilities = ["service-bridge"]
[service]
kind = "wasm"
abi = 1
file = "module.wasm"
[[exports]]
service = "data"
version = 1
description = "Read a test value"
consumers = ["consumer"]
[exports.methods.read]
description = "Read the fixture"
capability = "process-data"
"#,
    )
    .unwrap();
    let service = |script: &str| {
        Service::spawn(
            Path::new("/bin/sh"),
            &["-c".into(), script.into()],
            None,
            None,
        )
        .unwrap()
    };
    for granted in [false, true] {
        let mut host = Host::default();
        host.attach(provider.clone(), "provider-revision".into(), BTreeSet::from([Capability::ServiceBridge]),
            service(r#"while IFS= read -r event; do case "$event" in
                *'"kind":"call"'*'"ticket":1'*)
                    printf '%s\n' '{"op":"service","request":{"kind":"reply","ticket":1,"value":"routed-value"}}' ;;
                *'"event":"stop"'*) break ;;
            esac; done"#));
        let mut grants = BTreeSet::from([Capability::ServiceBridge, Capability::Notifications]);
        if granted {
            grants.insert(Capability::ProcessData);
        }
        host.attach(consumer.clone(), "consumer-revision".into(), grants,
            service(r#"while IFS= read -r event; do case "$event" in
                *'"event":"start"'*)
                    printf '%s\n' '{"op":"service","request":{"kind":"call","id":5,"route":{"provider":"provider","service":"data","version":1,"member":"read"},"payload":null}}' ;;
                *'"routed-value"'*) printf '%s\n' '{"op":"notify","message":"authorized"}' ;;
                *'"Err"'*) printf '%s\n' '{"op":"notify","message":"denied"}' ;;
                *'"event":"stop"'*) break ;;
            esac; done"#));
        host.send_to(
            "consumer",
            &Event::Start {
                api: 2,
                host_version: "0.1.0".into(),
                settings: Default::default(),
                elements: Vec::new(),
                commands: Vec::new(),
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        let outcome = loop {
            host.poll();
            if let Some(notice) = host.notices.pop_front() {
                break notice.message;
            }
            assert!(Instant::now() < deadline, "the service never replied");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(outcome, if granted { "authorized" } else { "denied" });
    }
}

#[cfg(unix)]
#[test]
fn a_retired_worker_reads_revocation_and_gets_a_correlated_refusal_without_polling_host() {
    use heresia_api::{
        api::{Capability, Event},
        service_bus::{Delivery, ROUTE_DENIED},
    };
    use heresia_plugins::{host::Host, service::Service};
    use std::{
        collections::BTreeSet,
        path::Path,
        time::{Duration, Instant},
    };
    let folder = tempfile::tempdir().unwrap();
    let log = folder.path().join("frames.jsonl");
    let manifest = Manifest::parse(HEADER).unwrap();
    let grants = BTreeSet::from([Capability::ServiceBridge]);
    let worker = Service::spawn(
        Path::new("/bin/sh"),
        &["-c".into(), r#"
            while IFS= read -r frame; do
                printf '%s\n' "$frame" >> "$1"
                case "$frame" in
                    *'"event":"permissions"'*'"active":false'*)
                        printf '%s\n' '{"op":"notify","message":"revoked"}'
                        printf '%s\n' '{"op":"service","request":{"kind":"call","id":101,"route":{"provider":"provider","service":"data","version":1,"member":"read"},"payload":null}}' ;;
                    *'"kind":"reply"'*'"id":101'*) exit 0 ;;
                esac
            done
        "#.into(), "fixture".into(), log.to_str().unwrap().into()],
        None,
        Some(&grants),
    ).unwrap();
    let mut host = Host::default();
    host.attach(manifest, "fixture".into(), grants.clone(), worker);
    let start = Event::Start {
        api: 2,
        host_version: "test".into(),
        settings: Default::default(),
        elements: vec![],
        commands: vec![],
    };
    host.send_to("consumer", &start).unwrap();
    let frames = || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Event>(line).ok())
            .collect::<Vec<_>>()
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    while frames().len() < 2 {
        assert!(
            Instant::now() < deadline,
            "worker did not receive its startup grant"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        frames(),
        vec![
            Event::Permissions {
                active: true,
                granted: grants.clone(),
                revoked: BTreeSet::new()
            },
            start,
        ]
    );
    host.retire_permissions("consumer");
    assert!(!host.running.contains_key("consumer"));
    let deadline = Instant::now() + Duration::from_secs(3);
    let observed = loop {
        let observed = frames();
        if observed.len() >= 5 {
            break observed;
        }
        assert!(
            Instant::now() < deadline,
            "worker did not receive revocation and refusal"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(
        observed[2],
        Event::Permissions {
            active: false,
            granted: BTreeSet::new(),
            revoked: grants,
        }
    );
    assert_eq!(observed[3], Event::OperationDenied);
    assert_eq!(
        observed[4],
        Event::Service {
            delivery: Delivery::Reply {
                id: 101,
                result: Err(ROUTE_DENIED.into())
            },
        }
    );
    assert!(host.poll().is_empty());
}

#[test]
fn native_sdk_writes_only_after_a_grant_and_before_revocation() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    let mut child = Command::new(env!("CARGO_BIN_EXE_heresia-plugin-example"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let events =
        br#"{"event":"panel","item":"glance","placements":[{"view":"before grant","side":"left"}]}
{"event":"permissions","active":true,"granted":["side-panel","status"],"revoked":[]}
{"event":"panel","item":"glance","placements":[{"view":"granted","side":"left"}]}
{"event":"permissions","active":false,"granted":[],"revoked":["side-panel","status"]}
{"event":"panel","item":"glance","placements":[{"view":"after revocation","side":"left"}]}
{"event":"stop"}
"#;
    child.stdin.take().unwrap().write_all(events).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let frames: Vec<serde_json::Value> = output
        .stdout
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).unwrap())
        .collect();
    let panels: Vec<_> = frames
        .iter()
        .filter(|frame| frame["item"]["id"] == "glance")
        .collect();
    assert!(!panels.is_empty());
    for panel in &panels {
        assert!(
            panel["item"]["elements"]
                .as_array()
                .unwrap()
                .iter()
                .any(|node| node["text"] == "Shown: left of granted."),
            "the SDK emitted a panel outside the authorized interval"
        );
    }
    assert_eq!(frames.len(), 2 * panels.len());
    assert_eq!(
        frames
            .iter()
            .filter(|frame| frame["item"]["id"] == "count")
            .count(),
        panels.len()
    );
}
