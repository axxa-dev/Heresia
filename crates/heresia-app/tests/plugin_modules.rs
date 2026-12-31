use heresia_api::api::{self, Event, Operation};
use heresia_plugins::service::Service;
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, Instant},
};

fn start_module(format: &str, path: &Path) -> Service {
    let worker = if format == "native-library" {
        env!("CARGO_BIN_EXE_heresia-native-host")
    } else {
        env!("CARGO_BIN_EXE_heresia-wasm-host")
    };
    let worker = Path::new(worker).canonicalize().unwrap();
    let mut service = if format == "native-library" {
        Service::spawn_isolated_package(
            path.parent().unwrap(),
            heresia_plugins::service::PackageEntry::NativeLibrary {
                worker: &worker,
                module: path,
            },
            None,
            None,
        )
    } else {
        Service::spawn_with_os_args(&worker, &[path.into()], path.parent(), None)
    }
    .unwrap();
    service
        .send(&Event::Start {
            api: api::API_VERSION,
            host_version: env!("CARGO_PKG_VERSION").into(),
            settings: BTreeMap::new(),
            elements: Vec::new(),
            commands: Vec::new(),
        })
        .unwrap();
    service
}

fn assert_notifies(mut service: Service, expected: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(operation) = service.try_operation() {
            match operation.unwrap() {
                Operation::Notify { message, .. } => assert_eq!(message, expected),
                other => panic!("expected notify, got {other:?}"),
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!(
        "worker did not return a notification ({:?})",
        service.state()
    );
}

#[test]
fn wasm_module_exchanges_events_in_supervised_child() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().canonicalize().unwrap().join("fixture.wasm");
    let payload = r#"{"op":"notify","message":"wasm fixture","severity":"success"}"#;
    let literal = payload.replace('"', "\\22");
    let wasm = wat::parse_str(format!(
        r#"(module
        (import "heresia_v1" "receive" (func $receive (param i32 i32) (result i32)))
        (import "heresia_v1" "send" (func $send (param i32 i32) (result i32)))
        (memory (export "memory") 9)
        (data (i32.const 524288) "{literal}")
        (func (export "heresia_plugin_main_v1") (result i32)
            i32.const 0 i32.const 524288 call $receive
            i32.const 0 i32.le_s if unreachable end
            i32.const 524288 i32.const {len} call $send))"#,
        len = payload.len(),
    ))
    .unwrap();
    std::fs::write(&path, wasm).unwrap();
    assert_notifies(start_module("wasm", &path), "wasm fixture");
}

#[test]
fn canvas_worker_outputs_premultiplied_pixels_and_rerenders_on_resize() {
    use heresia_api::surface::{
        Input,
        raster::{self, Bitmap, Header},
    };
    use std::{
        io::Write,
        process::{Command, Stdio},
    };

    let draw = r#"{"op":"canvas-frame","frame":{"page":"plot","mount":1,"canvas":"ink","sequence":1,"shapes":[{"shape":"rect","from":{"x":0,"y":0},"to":{"x":10000,"y":10000},"rgba":[100,200,60,128]}]}}"#;
    let clear = r#"{"op":"canvas-frame","frame":{"page":"plot","mount":1,"canvas":"ink","sequence":2,"shapes":[]}}"#;
    let wasm = wat::parse_str(format!(
        r#"(module
        (import "heresia_v1" "receive" (func $receive (param i32 i32) (result i32)))
        (import "heresia_v1" "send" (func $send (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 4096) "{draw}")
        (data (i32.const 8192) "{clear}")
        (func $next
            i32.const 0 i32.const 4096 call $receive
            i32.const 0 i32.le_s if unreachable end)
        (func (export "heresia_plugin_main_v1") (result i32)
            call $next
            i32.const 4096 i32.const {draw_len} call $send
            if unreachable end
            call $next
            call $next
            i32.const 8192 i32.const {clear_len} call $send))"#,
        draw = draw.replace('"', "\\22"),
        clear = clear.replace('"', "\\22"),
        draw_len = draw.len(),
        clear_len = clear.len(),
    ))
    .unwrap();
    let root = tempfile::tempdir().unwrap();
    let module = root.path().canonicalize().unwrap().join("draw.wasm");
    std::fs::write(&module, wasm).unwrap();
    let mut worker = Command::new(env!("CARGO_BIN_EXE_heresia-wasm-canvas-host"))
        .arg(module)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = worker.stdin.take().unwrap();
    for event in [
        Input::Open,
        Input::CanvasResize {
            canvas: "ink".into(),
            width: 8,
            height: 4,
        },
        Input::CanvasResize {
            canvas: "ink".into(),
            width: 4,
            height: 8,
        },
    ] {
        serde_json::to_writer(
            &mut input,
            &Event::Page {
                page: "plot".into(),
                mount: 1,
                input: event,
            },
        )
        .unwrap();
        input.write_all(b"\n").unwrap();
    }
    drop(input);
    let output = worker.wait_with_output().unwrap();
    assert!(output.status.success());
    let mut bytes = output.stdout.as_slice();
    for (serial, viewport, pixel) in [
        (1, (8, 4), [50, 100, 30, 128]),
        (2, (4, 8), [50, 100, 30, 128]),
        (3, (4, 8), [0, 0, 0, 0]),
    ] {
        let (marker, rest) = bytes
            .split_first()
            .expect("expected raster, not a drawing operation");
        assert_eq!(*marker, raster::MARKER);
        bytes = rest;
        let header = Header::read(&mut bytes).unwrap();
        assert_eq!(
            (header.mount, header.serial, header.viewport),
            (1, serial, viewport)
        );
        let frame = Bitmap::read(header.layout().unwrap(), &mut bytes).unwrap();
        assert!(frame.bytes().chunks_exact(4).all(|bytes| bytes == pixel));
    }
    assert!(
        bytes.is_empty(),
        "guest drawing instructions must not leak into the owner transport"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn direct_wasm_workers_use_private_process_groups_and_are_reaped() {
    use heresia_api::api::Capability;
    let root = tempfile::tempdir().unwrap();
    let module = root.path().canonicalize().unwrap().join("lease.wasm");
    let payload = r#"{"op":"notify","message":"owner fixture","severity":"success"}"#;
    let literal = payload.replace('"', "\\22");
    std::fs::write(
        &module,
        wat::parse_str(format!(
            r#"(module
        (import "heresia_v1" "receive" (func $receive (param i32 i32) (result i32)))
        (import "heresia_v1" "send" (func $send (param i32 i32) (result i32)))
        (memory (export "memory") 9)
        (data (i32.const 524288) "{literal}")
        (func (export "heresia_plugin_main_v1") (result i32)
            i32.const 0 i32.const 524288 call $receive
            i32.const 0 i32.le_s if unreachable end
            i32.const 524288 i32.const {len} call $send drop
            i32.const 0 i32.const 524288 call $receive drop
            i32.const 0))"#,
            len = payload.len(),
        ))
        .unwrap(),
    )
    .unwrap();
    let grants = [Capability::Notifications].into_iter().collect();
    let worker = |program| {
        Service::spawn_with_os_args(
            Path::new(program),
            &[module.as_os_str().into()],
            module.parent(),
            Some(&grants),
        )
        .unwrap()
    };
    let mut normal = worker(env!("CARGO_BIN_EXE_heresia-wasm-host"));
    let mut canvas = worker(env!("CARGO_BIN_EXE_heresia-wasm-canvas-host"));
    for service in [&mut normal, &mut canvas] {
        service
            .send(&Event::Start {
                api: api::API_VERSION,
                host_version: "0.1.0".into(),
                settings: BTreeMap::new(),
                elements: Vec::new(),
                commands: Vec::new(),
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let message = loop {
            if let Some(message) = service.try_operation() {
                break message.unwrap();
            }
            assert!(Instant::now() < deadline, "worker did not answer");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(matches!(message, Operation::Notify { message, .. } if message == "owner fixture"));
    }
    let snapshot = heresia_core::Collector::new().unwrap().sample();
    let children: Vec<_> = snapshot
        .processes
        .iter()
        .filter(|row| {
            row.parent_pid == Some(std::process::id())
                && matches!(
                    row.name.as_str(),
                    "heresia-wasm-canvas-host" | "heresia-wasm-host"
                )
                && std::fs::read(format!("/proc/{}/cmdline", row.key.pid)).is_ok_and(|args| {
                    use std::os::unix::ffi::OsStrExt;
                    args.split(|&byte| byte == 0)
                        .any(|arg| arg == module.as_os_str().as_bytes())
                })
        })
        .collect();
    let names: std::collections::BTreeSet<_> =
        children.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(
        names,
        ["heresia-wasm-canvas-host", "heresia-wasm-host"]
            .into_iter()
            .collect()
    );
    for row in &children {
        let pid = libc::pid_t::try_from(row.key.pid).unwrap();
        // SAFETY: getpgid only reads the group of the observed child.
        assert_eq!(unsafe { libc::getpgid(pid) }, pid);
    }
    drop((normal, canvas));
    assert!(
        children
            .iter()
            .all(|row| heresia_core::ProcessKey::current(row.key.pid).ok() != Some(row.key))
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires Linux bubblewrap with nested user-namespace restrictions"]
fn native_library_exchanges_events_in_supervised_child() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    let temporary = root;
    let root = temporary.join("package");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(temporary.join("outside"), b"fixture").unwrap();
    std::fs::write(root.join("inside"), b"fixture").unwrap();
    let source = root.join("module.c");
    let path = root.join("fixture.so");
    std::fs::write(&source, r#"
#include "heresia_plugin_v1.h"
#include <stdlib.h>
#include <stdio.h>
#include <unistd.h>
#include <string.h>
HERESIA_PLUGIN_EXPORT int32_t heresia_plugin_main_v1(
    void *context, heresia_receive_v1 receive, heresia_send_v1 send) {
    static uint8_t input[HERESIA_MAX_FRAME_BYTES];
    const char *message = "native fixture";
    if (receive(context, input, sizeof input) <= 0 || !strstr((const char *)input, "\"start\""))
        message = "start missing";
    const char *home = getenv("HOME");
    if (home == NULL || strcmp(home, "/tmp/home") != 0)
        message = "host environment visible";
    else if (access("./inside", R_OK) != 0)
        message = "package data missing";
    else if (access("./inside", W_OK) == 0)
        message = "package data writable";
    else if (access(OUTSIDE, F_OK) == 0)
        message = "host data visible";
    char result[160];
    int len = snprintf(result, sizeof result, "{\"op\":\"notify\",\"message\":\"%s\",\"severity\":\"success\"}", message);
    return send(context, (const uint8_t *)result, len);
}
"#).unwrap();
    let header = Path::new(env!("CARGO_MANIFEST_DIR")).join("../heresia-plugin-runtime/include");
    let status = std::process::Command::new("cc")
        .args(["-std=c99", "-fPIC", "-shared", "-I"])
        .arg(header)
        .arg(format!(
            "-DOUTSIDE=\"{}\"",
            temporary.join("outside").display()
        ))
        .arg(source)
        .arg("-o")
        .arg(&path)
        .status()
        .unwrap();
    assert!(status.success());
    assert_notifies(start_module("native-library", &path), "native fixture");
}

#[cfg(target_os = "linux")]
#[test]
fn ordinary_wasm_worker_hashes_a_delivered_executable_and_receives_no_secret_text() {
    use heresia_api::{
        api::{Event, Manifest, ProcessInfo, ProcessRef},
        service_bus::{Delivery, Request, Route},
    };
    use heresia_plugins::host::Host;
    use sha2::{Digest, Sha256};

    fn wat_bytes(bytes: &[u8]) -> String {
        use std::fmt::Write;
        let mut text = String::with_capacity(3 * bytes.len());
        for byte in bytes {
            write!(text, "\\{byte:02x}").unwrap();
        }
        text
    }

    let manifest = Manifest::parse(
        r#"
api_version = 2
id = "module-fixture"
name = "Module fixture"
version = "1.0.0"
capabilities = ["process-data", "executable-read", "notifications"]
[service]
kind = "wasm"
abi = 1
file = "fixture.wasm"
[[imports]]
provider = "heresia"
service = "files"
version = 1
methods = ["sha256"]
[[settings]]
key = "credential-ready"
label = "Stored"
kind = { type = "text", secret = true }
[[settings]]
key = "credential-unset"
label = "Absent"
kind = { type = "text", secret = true }
"#,
    )
    .unwrap();
    // Executable hashing is paced to a few percent of one core, so the delivered image has to be
    // small: this test covers the guest/host protocol and secret handling, while the pacing and
    // the shared digest cache are tested next to their implementation.
    struct Image(std::process::Child);
    impl Drop for Image {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let image = Image(
        std::process::Command::new("/bin/sh")
            .args(["-c", "read held"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let exe = Path::new("/bin/sh").canonicalize().unwrap();
    let bytes = std::fs::read(&exe).unwrap();
    let key = heresia_core::ProcessKey::current(image.0.id()).unwrap();
    let process = ProcessRef {
        pid: key.pid,
        start: key.start_time,
    };
    let request = serde_json::to_vec(&Operation::Service {
        request: Request::Call {
            id: 1,
            route: Route {
                provider: "heresia".into(),
                service: "files".into(),
                version: 1,
                member: "sha256".into(),
            },
            payload: serde_json::to_value(&process).unwrap(),
        },
    })
    .unwrap();
    let expected_reply = serde_json::to_vec(&Event::Service {
        delivery: Delivery::Reply {
            id: 1,
            result: Ok(serde_json::json!({"sha256": hex::encode(Sha256::digest(&bytes)), "size": bytes.len()})),
        },
    }).unwrap();
    let start = |absent| Event::Start {
        api: api::API_VERSION,
        host_version: "fixture".into(),
        settings: [
            ("credential-ready".into(), serde_json::Value::Bool(true)),
            ("credential-unset".into(), absent),
        ]
        .into(),
        elements: Vec::new(),
        commands: Vec::new(),
    };
    let expected_start = serde_json::to_vec(&start(serde_json::Value::Bool(false))).unwrap();
    let notice = br#"{"op":"notify","message":"checked host reply and credential presence"}"#;
    let wasm = wat::parse_str(format!(
        r#"(module
        (import "heresia_v1" "receive" (func $receive (param i32 i32) (result i32)))
        (import "heresia_v1" "send" (func $send (param i32 i32) (result i32)))
        (memory (export "memory") 1)
        (data (i32.const 8192) "{startup}")
        (data (i32.const 16384) "{operation}")
        (data (i32.const 24576) "{answer}")
        (data (i32.const 32768) "{notice}")
        (func $assert_frame (param $expected i32) (param $size i32) (local $index i32)
            i32.const 0 i32.const 8192 call $receive
            local.get $size i32.ne if unreachable end
            (block $done (loop $next
                local.get $index local.get $size i32.ge_u br_if $done
                local.get $index i32.load8_u
                local.get $expected local.get $index i32.add i32.load8_u
                i32.ne if unreachable end
                local.get $index i32.const 1 i32.add local.set $index
                br $next)))
        (func (export "heresia_plugin_main_v1") (result i32)
            i32.const 0 i32.const 8192 call $receive drop
            i32.const 8192 i32.const {start_len} call $assert_frame
            i32.const 0 i32.const 8192 call $receive drop
            i32.const 16384 i32.const {operation_len} call $send drop
            i32.const 24576 i32.const {answer_len} call $assert_frame
            i32.const 32768 i32.const {notice_len} call $send drop
            i32.const 0 i32.const 8192 call $receive drop
            i32.const 0))"#,
        startup = wat_bytes(&expected_start),
        start_len = expected_start.len(),
        operation = wat_bytes(&request),
        operation_len = request.len(),
        answer = wat_bytes(&expected_reply),
        answer_len = expected_reply.len(),
        notice = wat_bytes(notice),
        notice_len = notice.len(),
    ))
    .unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let module = scratch.path().canonicalize().unwrap().join("fixture.wasm");
    std::fs::write(&module, wasm).unwrap();
    let grants = manifest.capabilities.iter().copied().collect();
    let service = Service::spawn_with_os_args(
        Path::new(env!("CARGO_BIN_EXE_heresia-wasm-host")),
        &[module.into_os_string()],
        None,
        Some(&grants),
    )
    .unwrap();
    let mut host = Host::default();
    host.attach(manifest, "fixture".into(), grants, service);
    host.send_to(
        "module-fixture",
        &start(serde_json::Value::String("not-a-real-credential".into())),
    )
    .unwrap();
    host.sync_processes(&[ProcessInfo {
        process,
        name: "running fixture".into(),
        executable: Some(exe.to_str().unwrap().into()),
    }]);
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        host.poll();
        if let Some(notice) = host.notices.pop_front() {
            assert_eq!(notice.message, "checked host reply and credential presence");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "worker failed the file or credential contract: {:?}",
            host.failures
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
