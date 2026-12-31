#![cfg(target_os = "linux")]

use heresia_api::{
    api::{
        ApplicationInfo, Capability, Event, HostCommand, HostElement, Manifest, Placement,
        ProcessInfo, ProcessRef,
    },
    layout::Attachment,
    surface::{Input, Point, raster::Bitmap},
};
use heresia_app::config::StatusField;
use heresia_plugins::{
    host::{Effect, Host},
    service::Service,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const PROBE: &str = "test";
const PEER: &str = "api-test-peer";
const PLACEMENTS: [(&str, Placement); 8] = [
    ("main", Placement::Workspace),
    ("panel", Placement::SidePanel),
    ("column", Placement::ProcessColumn),
    ("menu", Placement::ProcessMenu),
    ("inspect", Placement::InspectorTab),
    ("status", Placement::Status),
    ("settings", Placement::SettingsSection),
    ("device", Placement::DeviceCard),
];

fn probe_package() -> (Manifest, PathBuf) {
    let directory = PathBuf::from(
        std::env::var_os("HERESIA_TEST_GUEST")
            .expect("set HERESIA_TEST_GUEST to the staged Test package"),
    );
    let manifest = std::fs::read_to_string(directory.join(heresia_api::api::MANIFEST_FILE))
        .expect("read the staged Test manifest");
    let manifest = Manifest::parse(&manifest).expect("parse the staged Test manifest");
    assert_eq!(manifest.id, PROBE);
    let heresia_api::api::Service::Wasm { file, .. } = &manifest.service else {
        panic!("Test must declare a WASM service");
    };
    let module = directory.join(file);
    assert!(
        module.is_file(),
        "the Test package is missing its WASM module"
    );
    (manifest, module)
}

fn attach(host: &mut Host, path: &Path, manifest: Manifest, grants: BTreeSet<Capability>) {
    let worker = Path::new(if grants.contains(&Capability::Canvas) {
        env!("CARGO_BIN_EXE_heresia-wasm-canvas-host")
    } else {
        env!("CARGO_BIN_EXE_heresia-wasm-host")
    });
    let service =
        Service::spawn_with_os_args(worker, &[path.as_os_str().into()], None, Some(&grants))
            .unwrap();
    let id = manifest.id.clone();
    let settings = manifest
        .settings
        .iter()
        .map(|setting| {
            let value = if setting.is_secret() {
                Value::Bool(false)
            } else {
                setting.default.clone()
            };
            (setting.key.clone(), value)
        })
        .collect();
    host.attach(manifest, "test revision".into(), grants, service);
    host.send_to(
        &id,
        &Event::Start {
            api: 2,
            host_version: "0.1.0".into(),
            settings,
            elements: vec![HostElement {
                id: StatusField::Summary.host_id().unwrap().into(),
                placement: Placement::Status,
                label: StatusField::Summary.label().into(),
            }],
            commands: [
                "navigate",
                "select-process",
                "show-inspector",
                "open-settings",
                "refresh",
            ]
            .into_iter()
            .map(|name| HostCommand {
                name: name.into(),
                description: "fixture".into(),
            })
            .collect(),
        },
    )
    .unwrap();
}

fn action(host: &mut Host, action: &str, target: Value) {
    host.send_to(
        PROBE,
        &Event::Action {
            action: action.into(),
            target,
        },
    )
    .unwrap();
}

#[track_caller]
fn drain(host: &mut Host, check: impl Fn(&Host) -> bool) -> Vec<Effect> {
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut effects = Vec::new();
    loop {
        effects.extend(host.poll());
        if check(host) {
            return effects;
        }
        assert!(host.failures.is_empty(), "guest stopped prematurely");
        assert!(
            Instant::now() < deadline,
            "guest did not complete the requested API check"
        );
        std::thread::sleep(Duration::from_millis(3));
    }
}

fn field<'a>(host: &'a Host, name: &str) -> Option<&'a str> {
    use heresia_api::api::Node;
    host.item(PROBE, "settings")
        .or_else(|| host.item(PROBE, "main"))?
        .elements
        .iter()
        .find_map(|node| match node {
            Node::Fields { pairs } => pairs
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str()),
            _ => None,
        })
}

#[test]
#[ignore = "requires the staged Test package directory: HERESIA_TEST_GUEST=/path/to/test"]
fn wasm_sdk_filters_operations_before_the_host_transport() {
    use heresia_api::api::Operation;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    let (_, module) = probe_package();
    // Observe raw stdout, so a passing test cannot be due to host-side admission.
    let mut worker = Command::new(env!("CARGO_BIN_EXE_heresia-wasm-host"))
        .arg(module)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = worker.stdin.take().unwrap();
    let grants = BTreeSet::from([
        Capability::Workspace,
        Capability::HostedPage,
        Capability::Canvas,
    ]);
    for event in [
        Event::Start {
            api: 2,
            host_version: "test".into(),
            settings: [("add_to_page".into(), json!(true))].into(),
            elements: vec![],
            commands: vec![],
        },
        Event::Permissions {
            active: true,
            granted: grants.clone(),
            revoked: BTreeSet::new(),
        },
        Event::Action {
            action: "echo".into(),
            target: json!("probe-row"),
        },
        Event::Permissions {
            active: false,
            granted: BTreeSet::new(),
            revoked: grants,
        },
    ] {
        serde_json::to_writer(&mut input, &event).unwrap();
        input.write_all(b"\n").unwrap();
    }
    drop(input);
    let output = worker.wait_with_output().unwrap();
    assert!(output.status.success());
    let operations: Vec<Operation> = serde_json::Deserializer::from_slice(&output.stdout)
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    let [Operation::Upsert { item }] = operations.as_slice() else {
        panic!(
            "only the granted page update should cross the transport; got {} operations",
            operations.len()
        );
    };
    assert_eq!(item.placement, Placement::Workspace);
    assert!(item.elements.iter().any(|element| matches!(element,
        heresia_api::api::Node::Fields { pairs } if pairs.iter().any(|(key, value)|
            key == "Last action target" && value == "probe-row"))));
}

#[test]
fn search_alias_manifest_rejects_ungranted_invalid_and_unconfirmed_commands() {
    let manifest = Manifest::parse(
        r#"
api_version = 2
id = "search-manifest-fixture"
name = "Search manifest fixture"
version = "0.1.0"
capabilities = ["search-commands"]

[service]
kind = "wasm"
abi = 1
file = "fixture.wasm"

[[actions]]
id = "sparkle"
label = "Sparkle"

[[search_commands]]
alias = "SPARKLE"
action = "sparkle"
effect = "sparkle"
"#,
    )
    .unwrap();
    let mut invalid = manifest.clone();
    invalid
        .capabilities
        .retain(|cap| *cap != Capability::SearchCommands);
    assert!(invalid.validate().is_err());
    let mut invalid = manifest.clone();
    invalid.search_commands[0].alias = ">SPARKLE".into();
    assert!(invalid.validate().is_err());
    let mut invalid = manifest.clone();
    invalid.search_commands[0].action = "missing".into();
    assert!(invalid.validate().is_err());
    let mut invalid = manifest.clone();
    let mut duplicate = invalid.search_commands[0].clone();
    duplicate.alias.make_ascii_lowercase();
    invalid.search_commands.push(duplicate);
    assert!(invalid.validate().is_err());
    let mut invalid = manifest;
    invalid
        .actions
        .iter_mut()
        .find(|action| action.id == "sparkle")
        .unwrap()
        .destructive = true;
    assert!(invalid.validate().is_err());
}

#[test]
#[ignore = "requires the staged Test package directory: HERESIA_TEST_GUEST=/path/to/test"]
fn actual_probe_tags_application_ids_and_loses_tags_with_its_grant() {
    let (manifest, module) = probe_package();
    let mut host = Host::default();
    let editor = ApplicationInfo {
        id: "org.example.Editor.desktop".into(),
        name: "Editor".into(),
    };
    let viewer = ApplicationInfo {
        id: "org.example.Viewer.desktop".into(),
        name: "Viewer".into(),
    };
    host.sync_applications([viewer.clone(), editor.clone()]);
    attach(
        &mut host,
        &module,
        manifest.clone(),
        BTreeSet::from([Capability::ApplicationTag]),
    );
    let tagged = |host: &Host, id: &str| host.application_tags(id).eq([("test", "Test")]);
    drain(&mut host, |host| {
        tagged(host, &editor.id) && tagged(host, &viewer.id)
    });

    let mut renamed = editor.clone();
    renamed.name = "Renamed editor".into();
    host.sync_applications([renamed.clone(), viewer.clone()]);
    assert!(tagged(&host, &editor.id));
    assert_eq!(host.application_tags("Editor").count(), 0);

    host.sync_applications([renamed]);
    assert!(tagged(&host, &editor.id));
    assert_eq!(host.application_tags(&viewer.id).count(), 0);
    host.retire_permissions(PROBE);
    assert_eq!(host.application_tags(&editor.id).count(), 0);

    attach(
        &mut host,
        &module,
        manifest,
        BTreeSet::from([Capability::SettingsSection]),
    );
    host.sync_applications([editor.clone(), viewer.clone()]);
    action(&mut host, "echo", json!("probe-row"));
    drain(&mut host, |host| {
        field(host, "Last action target") == Some("probe-row")
    });
    assert_eq!(host.application_tags(&editor.id).count(), 0);
    assert_eq!(host.application_tags(&viewer.id).count(), 0);
}

#[test]
#[ignore = "requires the staged Test package directory: HERESIA_TEST_GUEST=/path/to/test"]
fn actual_probe_worker_exercises_api_placements_and_capability_revocation() {
    let (manifest, module) = probe_package();
    let module = module.as_path();
    let peer = Manifest::parse(include_str!(
        "../../heresia-plugins/tests/fixtures/api-test-peer/heresia-plugin.toml"
    ))
    .unwrap();
    let all = manifest
        .capabilities
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    assert_eq!(all.len(), 17);
    let process = ProcessInfo {
        process: ProcessRef {
            pid: 42,
            start: 123_456,
        },
        name: "Disposable fixture".into(),
        executable: None,
    };
    let mut host = Host::default();
    // What the guest asks about the past reaches the application's reader bounded and as it was asked.
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    host.set_history_reader({
        let asked = std::sync::Arc::clone(&asked);
        move |query| {
            asked.lock().unwrap().push(query.clone());
            Some(json!({
                "from_ms": query.from_ms,
                "to_ms": query.to_ms,
                "step_ms": 200_000,
                "oldest_ms": null,
                "traces": [{
                    "metric": "cpu/utilization", "device": "Processor", "name": "Utilization",
                    "unit": "percent", "maximum": 100.0,
                    "points": [[12.5, 40.0], null, [20.0, 20.0]],
                }],
                "gaps": [[query.from_ms + 200_000, query.from_ms + 400_000]],
            }))
        }
    });
    attach(
        &mut host,
        module,
        peer,
        BTreeSet::from([Capability::ServiceBridge]),
    );
    attach(&mut host, module, manifest.clone(), all.clone());
    drain(&mut host, |host| host.item(PROBE, "settings").is_some());
    assert!(host.item(PROBE, "main").is_none());
    assert!(host.item(PROBE, "surface").is_none());
    assert!(host.item(PROBE, "second").is_none());
    host.set_workspace_options(PROBE, &["add_to_page".into()].into());
    host.send_to(
        PROBE,
        &Event::Settings {
            settings: [("add_to_page".into(), json!(true))].into(),
        },
    )
    .unwrap();
    assert!(host.search_command("SPARK").unwrap().is_none());
    assert!(host.search_command(">SPARKLE").unwrap().is_none());
    assert!(host.search_command("SPARKLE anything").unwrap().is_none());
    let mut duplicate = manifest.clone();
    duplicate.id = "duplicate-probe".into();
    attach(&mut host, module, duplicate, all.clone());
    assert!(host.search_command("sparkle").is_err());
    host.stop("duplicate-probe");
    let (owner, binding) = host.search_command(" SpArKlE ").unwrap().unwrap();
    assert_eq!(owner, PROBE);
    let id = binding.action.clone();
    action(&mut host, &id, Value::Null);
    drain(&mut host, |host| {
        field(host, "SPARKLE executions") == Some("1")
    });
    action(&mut host, "card-add", Value::Null);
    action(&mut host, "panel", Value::Null);
    // The later notification is received after Layout, not just after the panel's Upsert.
    action(&mut host, "notify", Value::Null);
    let layout = drain(&mut host, |host| {
        host.notices
            .iter()
            .any(|notice| notice.message == "API probe notification")
            && PLACEMENTS.iter().all(|(id, place)| {
                host.item(PROBE, id)
                    .is_some_and(|item| item.placement == *place)
            })
    });
    assert!(layout.iter().any(|effect| matches!(effect, Effect::Layout { view, side: Attachment::Right, panel: Some(panel) } if view == "performance" && panel == "plugin:test/panel")));
    for (configured, expected) in [(true, "present (not displayed)"), (false, "not set")] {
        host.send_to(
            PROBE,
            &Event::Settings {
                settings: [
                    ("probe_secret".into(), json!(configured)),
                    ("add_to_page".into(), json!(true)),
                ]
                .into(),
            },
        )
        .unwrap();
        drain(&mut host, |host| {
            field(host, "Test secret") == Some(expected)
        });
    }
    assert_eq!(field(&host, "Recorded history"), Some("not read"));
    action(&mut host, "read-history", Value::Null);
    drain(&mut host, |host| {
        field(host, "Recorded history") == Some("1 measurements, 2 of 3 points recorded, 1 gaps")
    });
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].to_ms - asked[0].from_ms, 600_000);
        assert_eq!(asked[0].metrics, ["cpu/utilization", "memory/used"]);
        assert_eq!(asked[0].points, 60);
    }
    host.sync_processes(std::slice::from_ref(&process));
    action(&mut host, "read-graph", Value::Null);
    drain(&mut host, |host| {
        use heresia_api::api::Node;
        host.item(PROBE, "settings").is_some_and(|item| {
            item.elements.iter().any(|node| matches!(node, Node::Card { c, .. }
                if c.iter().any(|node| matches!(node, Node::Sparkline { values, .. } if values == &[1.]))))
        })
    });
    drain(&mut host, |host| {
        host.cell(PROBE, "column", &process.process)
            .is_some_and(|cell| cell.text == "Observed")
    });
    host.send_to(
        PROBE,
        &Event::Select {
            view: "apps".into(),
            process: Some(process.clone()),
        },
    )
    .unwrap();
    drain(&mut host, |host| {
        field(host, "Selection event") == Some("process")
    });
    action(&mut host, "select", Value::Null);
    action(&mut host, "open-settings", Value::Null);
    action(&mut host, "refresh", Value::Null);
    action(&mut host, "echo", json!("sparkline"));
    let commands = drain(&mut host, |host| {
        field(host, "Last action target") == Some("sparkline")
    })
    .into_iter()
    .filter_map(|effect| match effect {
        Effect::Command { name, args, .. } => Some((name, args)),
        _ => None,
    })
    .collect::<Vec<_>>();
    assert_eq!(
        commands,
        [
            ("navigate".into(), json!({"view":"apps"})),
            ("select-process".into(), json!({"pid":42,"start":123456})),
            (
                "show-inspector".into(),
                json!({"tab":"plugin:test/inspect"})
            ),
            ("open-settings".into(), json!({"section":"plugins"})),
            ("refresh".into(), Value::Null),
        ]
    );
    host.sync_processes(&[]);
    drain(&mut host, |host| {
        host.cell(PROBE, "column", &process.process).is_none()
            && field(host, "Observed processes") == Some("0")
    });
    host.send_to(
        PROBE,
        &Event::DeviceSelected {
            item: "device".into(),
        },
    )
    .unwrap();
    drain(&mut host, |host| {
        serde_json::to_string(host.item(PROBE, "device").unwrap())
            .unwrap()
            .contains("DeviceSelected acknowledged")
    });
    host.send_to(
        PROBE,
        &Event::Panel {
            item: "panel".into(),
            placements: vec![],
        },
    )
    .unwrap();
    drain(&mut host, |host| {
        field(host, "Last panel event") == Some("panel: 0 active placements")
    });
    assert!(host.item(PROBE, "surface").is_none());
    host.set_workspace_options(
        PROBE,
        &["add_to_page".into(), "add_canvas_page".into()].into(),
    );
    assert!(host.item(PROBE, "second").is_none());
    host.set_pages(&[(PROBE, "surface")]);
    let mount = host.mount_of(PROBE, "surface").unwrap().clone();
    host.page_input(
        &mount,
        Input::CanvasResize {
            canvas: "surface".into(),
            width: 100,
            height: 100,
        },
    );
    let pixel = |frame: &Bitmap| -> Option<[u8; 4]> {
        frame
            .bytes()
            .get((20 * 100 + 50) * 4..(20 * 100 + 51) * 4)?
            .try_into()
            .ok()
    };
    drain(&mut host, |host| {
        host.canvas_frame(&mount, "surface").and_then(pixel) == Some([9, 37, 51, 255])
    });
    host.page_input(
        &mount,
        Input::Activate {
            canvas: "surface".into(),
            point: Some(Point { x: 5040, y: 2020 }),
        },
    );
    drain(&mut host, |host| {
        host.canvas_frame(&mount, "surface").and_then(pixel) == Some([100, 231, 151, 255])
    });
    host.set_workspace_options(PROBE, &["add_to_page".into()].into());
    assert!(host.item(PROBE, "surface").is_none());
    assert!(host.canvas_frame(&mount, "surface").is_none());
    host.set_pages(&[(PROBE, "surface")]);
    assert!(host.mount_of(PROBE, "surface").is_none());
    action(&mut host, "override", Value::Null);
    drain(&mut host, |host| {
        host.override_of("core/status/summary")
            .is_some_and(|(owner, item)| owner == PROBE && item.as_deref() == Some("status"))
    });
    action(&mut host, "override", Value::Null);
    action(&mut host, "echo", json!("probe-row"));
    drain(&mut host, |host| {
        field(host, "Last action target") == Some("probe-row")
    });
    assert!(host.override_of("core/status/summary").is_none());
    action(&mut host, "hide-status", Value::Null);
    drain(&mut host, |host| {
        host.override_of("core/status/summary") == Some(&(PROBE.into(), None))
    });
    action(&mut host, "hide-status", Value::Null);
    drain(&mut host, |host| {
        host.override_of("core/status/summary").is_none()
    });
    assert!(
        host.notices
            .iter()
            .any(|notice| notice.message == "Echo: probe-row")
    );
    host.notices.clear();
    for denied in all.iter().copied() {
        let mut grants = all.clone();
        grants.remove(&denied);
        attach(&mut host, module, manifest.clone(), grants);
        host.set_workspace_options(
            PROBE,
            &["add_to_page".into(), "add_canvas_page".into()].into(),
        );
        host.send_to(
            PROBE,
            &Event::Settings {
                settings: [("add_to_page".into(), json!(true))].into(),
            },
        )
        .unwrap();
        assert_eq!(
            host.search_command("sparkle").unwrap().is_none(),
            denied == Capability::SearchCommands
        );
        action(&mut host, "panel", Value::Null);
        action(&mut host, "card-add", Value::Null);
        action(&mut host, "override", Value::Null);
        action(&mut host, "refresh", Value::Null);
        // Echo updates the report even when the notification itself is denied.
        action(&mut host, "echo", json!("probe-row"));
        let effects = drain(&mut host, |host| {
            if denied == Capability::Notifications {
                assert!(
                    host.notices.is_empty(),
                    "an ungranted notification was shown"
                );
            }
            field(host, "Last action target") == Some("probe-row")
                && (denied == Capability::Notifications
                    || host
                        .notices
                        .iter()
                        .any(|notice| notice.message == "Echo: probe-row"))
        });
        for (id, placement) in PLACEMENTS {
            assert_eq!(
                host.item(PROBE, id).is_none(),
                denied == Capability::for_placement(placement)
                    || (id == "panel" && denied == Capability::AppControl),
                "grant {denied:?}, item {id}"
            );
        }
        if denied == Capability::ServiceBridge {
            action(&mut host, "service", Value::Null);
            drain(&mut host, |host| {
                field(host, "Service checks")
                    == Some("service-bridge not granted; host clock available")
            });
            assert_eq!(field(&host, "Effective permissions"), Some("16"));
        }
        // Without its grant nothing is asked: a later action is answered and the reader heard nothing more.
        let before = asked.lock().unwrap().len();
        action(&mut host, "read-history", Value::Null);
        if denied == Capability::History {
            action(&mut host, "echo", json!("sparkline"));
            drain(&mut host, |host| {
                field(host, "Last action target") == Some("sparkline")
            });
            assert_eq!(field(&host, "Recorded history"), Some("not read"));
            assert_eq!(asked.lock().unwrap().len(), before);
        } else {
            drain(&mut host, |host| {
                field(host, "Recorded history")
                    == Some("1 measurements, 2 of 3 points recorded, 1 gaps")
            });
        }
        assert_eq!(
            effects
                .iter()
                .any(|effect| matches!(effect, Effect::Command { name, .. } if name == "refresh")),
            denied != Capability::AppControl
        );
        assert_eq!(
            host.override_of("core/status/summary").is_none(),
            matches!(denied, Capability::AppControl | Capability::Status)
        );
        assert_eq!(
            host.send_to(
                PROBE,
                &Event::Select {
                    view: "apps".into(),
                    process: None
                }
            )
            .is_err(),
            denied == Capability::InspectorTab
        );
        assert_eq!(
            host.send_to(
                PROBE,
                &Event::DeviceSelected {
                    item: "device".into()
                }
            )
            .is_err(),
            denied == Capability::DeviceCard
        );
        assert_eq!(
            host.send_to(
                PROBE,
                &Event::Panel {
                    item: "panel".into(),
                    placements: vec![]
                }
            )
            .is_err(),
            denied == Capability::SidePanel
        );
        assert_eq!(
            host.send_to(
                PROBE,
                &Event::Processes {
                    reset: true,
                    added: vec![],
                    removed: vec![]
                }
            )
            .is_err(),
            denied == Capability::ProcessData
        );
        host.set_pages(&[(PROBE, "surface")]);
        assert_eq!(
            host.mount_of(PROBE, "surface").is_none(),
            matches!(
                denied,
                Capability::Workspace | Capability::Canvas | Capability::HostedPage
            )
        );
        host.notices.clear();
    }
    host.stop(PROBE);
    host.stop(PEER);
    assert!(host.running.is_empty() && host.pages().count() == 0 && host.overrides.is_empty());
}
