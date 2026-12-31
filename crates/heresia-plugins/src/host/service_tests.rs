#![cfg(unix)]

use super::{
    DEMAND_INTERVAL, Host, Notice,
    hash_cache::{Digests, Pacing},
    http, services, storage,
};
use crate::service::Service;
use heresia_api::{
    api::{
        ApplicationInfo, Capability, Event, Lifetime, Manifest, ProcessInfo, ProcessRef, Reach,
        Severity,
    },
    service_bus::{Delivery, HOST_PROVIDER, ROUTE_DENIED, Request, Route},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use ureq::{
    SendBody,
    http::{HeaderMap, HeaderValue, Request as HttpRequest},
};

const ID: &str = "host-service-fixture";
const PROGRAM: &str = "fixture";
const KEY: &str = "credential";
const SAMPLE: &str = "made-up-credential-for-local-test";
const ALLOWED: &str = "https://api.example.test";
const FIXTURE: &str = r#"
api_version = 2
id = "host-service-fixture"
name = "Service fixture"
version = "1.0.0"
capabilities = ["network", "process-data", "executable-read", "storage", "history"]
[service]
kind = "wasm"
file = "fixture.wasm"
abi = 1
[network]
origins = ["https://api.example.test"]
[[imports]]
provider = "heresia"
service = "http"
version = 1
methods = ["request"]
[[imports]]
provider = "heresia"
service = "files"
version = 1
methods = ["sha256"]
[[imports]]
provider = "heresia"
service = "storage"
version = 1
methods = ["get", "put", "delete", "list"]
[[imports]]
provider = "heresia"
service = "time"
version = 1
methods = ["now", "sleep"]
[[imports]]
provider = "heresia"
service = "history"
version = 1
methods = ["read"]
[[actions]]
id = "approved"
label = "Approved"
confirm = "Review this process action"
executable = "upload"
[[actions]]
id = "hash-only"
label = "Hash only"
confirm = "Use the digest?"
executable = "hash"
[[actions]]
id = "not-approved"
label = "Ordinary action"
[[settings]]
key = "credential"
label = "Secret"
kind = { type = "text", secret = true }
[[settings]]
key = "ordinary"
label = "Ordinary"
kind = { type = "text" }
"#;

#[derive(Clone, Copy)]
enum ResponseKind {
    Ordinary,
    ReflectBody,
    ReflectHeader,
    Large(usize),
    Binary,
    WaitForCancel,
}

#[derive(Debug)]
struct Observed {
    credential: Option<String>,
    path: String,
    body_prefix: Vec<u8>,
    content_type: Option<String>,
}

/// An in-memory loopback at the HTTP transport boundary, including redirects and reflection.
struct Loopback {
    mode: ResponseKind,
    calls: Mutex<Vec<Observed>>,
    cancelled: AtomicUsize,
}

impl Loopback {
    fn new(mode: ResponseKind) -> Arc<Self> {
        Arc::new(Self {
            mode,
            calls: Mutex::new(Vec::new()),
            cancelled: AtomicUsize::new(0),
        })
    }
}

impl http::Transport for Loopback {
    fn request(
        &self,
        request: HttpRequest<SendBody<'_>>,
        control: &services::Control,
    ) -> services::Outcome<http::Response> {
        control.check()?;
        let (parts, body) = request.into_parts();
        let credential = parts.headers.get("x-credential").map(|v| {
            assert!(v.is_sensitive());
            v.to_str().unwrap().to_owned()
        });
        let content_type = parts
            .headers
            .get("content-type")
            .map(|v| v.to_str().unwrap().to_owned());
        let mut body_prefix = Vec::new();
        body.into_reader()
            .take(4096)
            .read_to_end(&mut body_prefix)
            .unwrap();
        self.calls.lock().unwrap().push(Observed {
            credential: credential.clone(),
            path: parts.uri.path().into(),
            content_type,
            body_prefix,
        });
        let mut headers = HeaderMap::new();
        headers.insert("retry-after", HeaderValue::from_static("12"));
        headers.insert(
            "location",
            HeaderValue::from_static("https://elsewhere.example.test/"),
        );
        headers.insert("set-cookie", HeaderValue::from_static("never-forward-this"));
        let body = match self.mode {
            ResponseKind::Ordinary => b"loopback response".to_vec(),
            ResponseKind::ReflectBody => credential.unwrap().into_bytes(),
            ResponseKind::ReflectHeader => {
                headers.insert(
                    "content-type",
                    HeaderValue::from_str(credential.as_deref().unwrap()).unwrap(),
                );
                Vec::new()
            }
            ResponseKind::Large(size) => vec![0; size],
            ResponseKind::Binary => vec![0xff],
            ResponseKind::WaitForCancel => loop {
                if let Err(error) = control.check() {
                    self.cancelled.fetch_add(1, Ordering::SeqCst);
                    return Err(error);
                }
                std::thread::sleep(Duration::from_millis(2));
            },
        };
        Ok(http::Response {
            status: 307,
            headers,
            body,
        })
    }
}

struct Harness {
    host: Host,
    _folder: tempfile::TempDir,
    frames: PathBuf,
}

impl Harness {
    fn new(transport: Arc<Loopback>) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let frames = folder.path().join("frames");
        let mut host = Host::default();
        host.broker.jobs.transport = transport;
        host.broker.jobs.digests = Arc::new(Digests::new(Pacing::unthrottled()));
        host.broker.jobs.storage_root = Some(folder.path().join("data"));
        host.set_secret_reader(|plugin, key| {
            (plugin == ID && key == KEY).then(|| SAMPLE.to_owned())
        });
        let mut harness = Self {
            host,
            _folder: folder,
            frames,
        };
        harness.attach(None);
        harness
    }

    fn attach(&mut self, denied: Option<Capability>) {
        self.attach_program(denied, PROGRAM);
    }

    fn attach_program(&mut self, denied: Option<Capability>, program: &str) {
        let manifest = Manifest::parse(FIXTURE).unwrap();
        let grants: BTreeSet<_> = manifest
            .capabilities
            .iter()
            .copied()
            .filter(|cap| Some(*cap) != denied)
            .collect();
        // Record the application's real queue output without an interpreter or credential store.
        let service = Service::spawn_with_os_args(
            Path::new("/bin/sh"),
            &[
                "-c".into(),
                "exec /bin/cat >> \"$1\"".into(),
                "fixture".into(),
                self.frames.clone().into(),
            ],
            None,
            Some(&grants),
        )
        .unwrap();
        self.host.attach(manifest, program.into(), grants, service);
    }

    fn route(&mut self, request: Request) {
        let generation = self.host.running[ID].generation;
        self.host.route_service(ID.into(), generation, request);
    }

    fn call(&mut self, id: u64, service: &str, member: &str, payload: Value) {
        self.route(Request::Call {
            id,
            payload,
            route: Route {
                provider: HOST_PROVIDER.into(),
                service: service.into(),
                version: 1,
                member: member.into(),
            },
        });
    }

    fn frames(&self) -> Vec<Event> {
        read_frames(&self.frames)
    }

    fn reply(&mut self, id: u64) -> Result<Value, String> {
        eventually(|| {
            self.host.poll();
            self.frames().into_iter().find_map(|frame| match frame {
                Event::Service {
                    delivery: Delivery::Reply { id: reply, result },
                } if reply == id => Some(result),
                _ => None,
            })
        })
    }
}

fn eventually<T>(mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        if let Some(result) = check() {
            return result;
        }
        assert!(Instant::now() < deadline, "service did not complete");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn get(url: &str) -> Value {
    json!({"method": "GET", "url": url, "body": null})
}

fn with_secret() -> Value {
    json!({"method": "GET", "url": format!("{ALLOWED}/reports"), "headers": {"x-credential": {"secret": KEY}}})
}

#[test]
fn authorized_https_replies_without_following_or_exposing_other_headers() {
    let transport = Loopback::new(ResponseKind::Ordinary);
    let mut host = Harness::new(transport.clone());
    host.call(1, "http", "request", with_secret());
    assert_eq!(
        host.reply(1).unwrap(),
        json!({"status": 307, "body": "loopback response", "headers": {
            "retry-after": "12", "location": "https://elsewhere.example.test/"
        }})
    );
    let calls = transport.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].path, "/reports");
    assert_eq!(calls[0].credential.as_deref(), Some(SAMPLE));
}

#[test]
fn origin_header_and_method_refusals_never_reach_transport() {
    let transport = Loopback::new(ResponseKind::Ordinary);
    let mut host = Harness::new(transport.clone());
    let values = [
        get("https://api.example.test.evil.test/"),
        get("https://api.example.test:8443/"),
        get("https://@api.example.test/"),
        get("http://api.example.test/"),
        json!({"method": "DELETE", "url": ALLOWED}),
        json!({"method": "GET", "url": ALLOWED, "headers": {"Host": "redirect.test"}}),
        json!({"method": "GET", "url": ALLOWED, "headers": {"x-good": "ab\r\nX-Forged: yes"}}),
        json!({"method": "GET", "url": ALLOWED, "headers": {"x-good": "a".repeat(1025)}}),
        json!({"method": "GET", "url": ALLOWED, "headers": (0..17).map(|i| (format!("x-{i}"), "v")).collect::<std::collections::BTreeMap<_, _>>() }),
    ];
    for (index, value) in values.into_iter().enumerate() {
        host.call(index as u64, "http", "request", value);
        assert_eq!(host.reply(index as u64).unwrap_err(), services::REFUSED);
    }
    assert!(transport.calls.lock().unwrap().is_empty());
}

#[test]
fn missing_empty_or_nonsecret_binding_does_not_reach_transport() {
    let transport = Loopback::new(ResponseKind::Ordinary);
    let mut host = Harness::new(transport.clone());
    host.host.set_secret_reader(|_, _| None);
    host.call(1, "http", "request", with_secret());
    let denied = host.reply(1).unwrap_err();
    host.host.set_secret_reader(|_, _| Some(String::new()));
    host.call(2, "http", "request", with_secret());
    assert_eq!(host.reply(2).unwrap_err(), denied);
    host.host
        .set_secret_reader(|_, _| panic!("undeclared credential was accessed"));
    host.call(3, "http", "request", json!({"method": "GET", "url": ALLOWED, "headers": {"x-credential": {"secret": "ordinary"}}}));
    assert_eq!(host.reply(3).unwrap_err(), denied);
    assert!(transport.calls.lock().unwrap().is_empty());
}

#[test]
fn reflected_credentials_never_enter_the_guest_reply() {
    for kind in [ResponseKind::ReflectBody, ResponseKind::ReflectHeader] {
        let transport = Loopback::new(kind);
        let mut host = Harness::new(transport.clone());
        host.call(1, "http", "request", with_secret());
        assert_eq!(host.reply(1).unwrap_err(), "invalid HTTPS response");
        assert!(!fs::read_to_string(&host.frames).unwrap().contains(SAMPLE));
        assert_eq!(
            transport.calls.lock().unwrap()[0].credential.as_deref(),
            Some(SAMPLE)
        );
    }
}

#[test]
fn start_and_settings_deliver_only_credential_presence() {
    let mut host = Harness::new(Loopback::new(ResponseKind::Ordinary));
    host.host
        .send_to(
            ID,
            &Event::Start {
                api: 2,
                host_version: "fixture".into(),
                settings: [(KEY.into(), json!(true))].into(),
                elements: Vec::new(),
                commands: Vec::new(),
            },
        )
        .unwrap();
    for settings in [[(KEY.into(), json!(SAMPLE))].into(), Default::default()] {
        host.host
            .send_to(ID, &Event::Settings { settings })
            .unwrap();
    }
    let frames = eventually(|| {
        let frames = host.frames();
        (frames.len() == 4).then_some(frames)
    });
    assert!(matches!(&frames[1], Event::Start { settings, .. } if settings[KEY] == true));
    assert!(
        frames[2..]
            .iter()
            .all(|event| matches!(event, Event::Settings { settings } if settings[KEY] == false))
    );
    assert!(!fs::read_to_string(&host.frames).unwrap().contains(SAMPLE));
}

#[test]
fn largest_utf8_reply_survives_the_real_json_transport() {
    const LIMIT: usize = 2 * 1024 * 1024;
    let mut host = Harness::new(Loopback::new(ResponseKind::Large(LIMIT)));
    host.call(1, "http", "request", get(ALLOWED));
    let result = host.reply(1).unwrap();
    // These bytes need six JSON bytes each, not just room for ordinary printable text.
    assert_eq!(result["body"].as_str().unwrap().as_bytes(), vec![0; LIMIT]);
}

#[test]
fn rejects_oversized_or_non_utf8_replies() {
    for (kind, refusal) in [
        (
            ResponseKind::Large(2 * 1024 * 1024 + 1),
            services::TOO_LARGE,
        ),
        (ResponseKind::Binary, "invalid HTTPS response"),
    ] {
        let mut host = Harness::new(Loopback::new(kind));
        host.call(1, "http", "request", get(ALLOWED));
        assert_eq!(host.reply(1).unwrap_err(), refusal);
    }
}

fn this_process() -> ProcessInfo {
    process_row(std::process::id())
}

fn process_row(pid: u32) -> ProcessInfo {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let pid = Pid::from_u32(pid);
    let mut system = System::new().unwrap();
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing()
            .without_tasks()
            .with_exe(UpdateKind::Always),
    );
    let row = system.process(pid).unwrap();
    ProcessInfo {
        process: ProcessRef {
            pid: pid.as_u32(),
            start: row.start_time(),
        },
        name: "fixture".into(),
        executable: Some(row.exe().unwrap().to_str().unwrap().into()),
    }
}

fn executable_request(process: &ProcessRef) -> Value {
    json!({"method": "POST", "url": ALLOWED, "body": {
        "executable": process, "field": "file", "file_name": "fixture.bin"
    }})
}

#[test]
fn multipart_requires_fresh_single_use_confirmation_for_the_same_process() {
    let transport = Loopback::new(ResponseKind::Ordinary);
    let mut host = Harness::new(transport.clone());
    let row = this_process();
    let path = PathBuf::from(row.executable.as_deref().unwrap());
    let image = || Some((row.process.clone(), path.clone()));
    let target = serde_json::to_value(&row).unwrap();
    assert!(
        host.host
            .send_confirmed_action(ID, "not-approved".into(), target.clone(), image())
            .is_err()
    );
    assert!(
        host.host
            .send_confirmed_action(ID, "hash-only".into(), target.clone(), image())
            .is_err()
    );
    host.host
        .send_confirmed_action(ID, "hash-only".into(), target.clone(), None)
        .unwrap();
    assert!(
        host.host
            .send_confirmed_action(ID, "approved".into(), target.clone(), None)
            .is_err()
    );
    host.call(1, "http", "request", executable_request(&row.process));
    assert_eq!(host.reply(1).unwrap_err(), services::REFUSED);
    host.host
        .send_confirmed_action(ID, "approved".into(), target, image())
        .unwrap();
    let other = ProcessRef {
        pid: row.process.pid,
        start: row.process.start + 1,
    };
    host.call(2, "http", "request", executable_request(&other));
    assert_eq!(host.reply(2).unwrap_err(), services::REFUSED);
    // A later service event does not consume the authorization. A guest can get
    // an upload destination after confirmation and then use its one upload.
    host.call(3, "http", "request", get(ALLOWED));
    assert_eq!(host.reply(3).unwrap()["status"], 307);
    host.call(4, "http", "request", executable_request(&row.process));
    assert_eq!(host.reply(4).unwrap()["status"], 307);
    host.call(5, "http", "request", executable_request(&row.process));
    assert_eq!(host.reply(5).unwrap_err(), services::REFUSED);
    let calls = transport.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    let upload = &calls[1];
    assert!(
        upload
            .content_type
            .as_ref()
            .unwrap()
            .starts_with("multipart/form-data; boundary=")
    );
    let content = &upload.body_prefix;
    let boundary = content
        .windows(4)
        .position(|bytes| bytes == b"\r\n\r\n")
        .unwrap()
        + 4;
    assert!(
        std::str::from_utf8(&content[..boundary])
            .unwrap()
            .contains("name=\"file\"; filename=\"fixture.bin\"")
    );
    let mut expected = [0_u8; 16];
    fs::File::open(path)
        .unwrap()
        .read_exact(&mut expected)
        .unwrap();
    assert_eq!(&content[boundary..boundary + expected.len()], expected);
}

fn confirm_upload(host: &mut Host, row: &ProcessInfo) {
    let path = PathBuf::from(row.executable.as_deref().unwrap());
    host.send_confirmed_action(
        ID,
        "approved".into(),
        serde_json::to_value(row).unwrap(),
        Some((row.process.clone(), path)),
    )
    .unwrap();
}

#[test]
fn an_unused_upload_authorization_expires_at_the_two_minute_deadline() {
    let transport = Loopback::new(ResponseKind::Ordinary);
    let mut fixture = Harness::new(transport.clone());
    let row = this_process();
    let before = Instant::now();
    confirm_upload(&mut fixture.host, &row);
    let threshold = Duration::from_secs(120);
    let after = Instant::now();
    let authorization = fixture
        .host
        .running
        .get_mut(ID)
        .unwrap()
        .uploads
        .front_mut()
        .unwrap();
    assert!((before + threshold..=after + threshold).contains(&authorization.expires));
    authorization.expires = Instant::now();
    fixture.call(1, "http", "request", executable_request(&row.process));
    assert_eq!(fixture.reply(1).unwrap_err(), services::REFUSED);
    assert!(transport.calls.lock().unwrap().is_empty());
}

#[test]
fn stopping_or_revoking_grants_disposes_of_unused_upload_authorizations() {
    for revoked in [false, true] {
        let transport = Loopback::new(ResponseKind::Ordinary);
        let mut fixture = Harness::new(transport.clone());
        let row = this_process();
        confirm_upload(&mut fixture.host, &row);
        if revoked {
            fixture.host.retire_permissions(ID);
        } else {
            fixture.host.stop(ID);
        }
        fixture.attach(None);
        fixture.call(1, "http", "request", executable_request(&row.process));
        assert_eq!(fixture.reply(1).unwrap_err(), services::REFUSED);
        assert!(transport.calls.lock().unwrap().is_empty());
    }
}

#[test]
fn files_hash_only_executables_previously_delivered_to_this_grant() {
    let mut host = Harness::new(Loopback::new(ResponseKind::Ordinary));
    let row = this_process();
    let args = serde_json::to_value(&row.process).unwrap();
    host.call(1, "files", "sha256", args.clone());
    assert_eq!(host.reply(1).unwrap_err(), services::REFUSED);
    host.host.sync_processes(std::slice::from_ref(&row));
    host.call(2, "files", "sha256", args.clone());
    let bytes = fs::read(row.executable.as_ref().unwrap()).unwrap();
    assert_eq!(
        host.reply(2).unwrap(),
        json!({"sha256": hex::encode(Sha256::digest(&bytes)), "size": bytes.len()})
    );
    host.host.sync_processes(&[]);
    host.call(3, "files", "sha256", args);
    assert_eq!(host.reply(3).unwrap_err(), services::REFUSED);
}

fn past(from_ms: u64, to_ms: u64, metrics: usize, points: u16) -> Value {
    let metrics: Vec<String> = (0..metrics)
        .map(|index| format!("device/{index}"))
        .collect();
    json!({"from_ms": from_ms, "to_ms": to_ms, "metrics": metrics, "points": points})
}

#[test]
fn recorded_measurements_are_read_only_with_the_grant_and_within_bounds() {
    const MONTH: u64 = 31 * 86_400_000;
    let mut host = Harness::new(Loopback::new(ResponseKind::Ordinary));
    // Nothing is recorded where the application installed no reader.
    host.call(1, "history", "read", past(0, 60_000, 1, 60));
    assert_eq!(host.reply(1).unwrap_err(), services::UNAVAILABLE);
    let asked = Arc::new(Mutex::new(Vec::new()));
    host.host.set_history_reader({
        let asked = Arc::clone(&asked);
        move |query| {
            asked.lock().unwrap().push(query.clone());
            Some(json!({"traces": query.metrics.len(), "points": query.points}))
        }
    });
    // The largest question there is reaches the reader as it was asked.
    host.call(2, "history", "read", past(5, 5 + MONTH, 16, 240));
    assert_eq!(host.reply(2).unwrap(), json!({"traces": 16, "points": 240}));
    let seen = asked.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!((seen[0].from_ms, seen[0].to_ms), (5, 5 + MONTH));
    assert_eq!(seen[0].metrics[15], "device/15");
    // What is outside the bounds never reaches it.
    let mut unknown = past(0, 60_000, 1, 60);
    unknown["processes"] = json!(true);
    let mut control = past(0, 60_000, 1, 60);
    control["metrics"] = json!(["cpu\nutilization"]);
    for (id, payload, error) in [
        (3, past(0, MONTH + 1, 1, 60), services::REFUSED),
        (4, past(60_000, 60_000, 1, 60), services::REFUSED),
        (5, past(60_000, 0, 1, 60), services::REFUSED),
        (6, past(0, 60_000, 0, 60), services::REFUSED),
        (7, past(0, 60_000, 1, 0), services::REFUSED),
        (8, past(0, 60_000, 17, 60), services::TOO_LARGE),
        (9, past(0, 60_000, 1, 241), services::TOO_LARGE),
        (10, unknown, services::REFUSED),
        (11, control, services::REFUSED),
    ] {
        host.call(id, "history", "read", payload);
        assert_eq!(host.reply(id).unwrap_err(), error, "call {id}");
    }
    assert_eq!(asked.lock().unwrap().len(), 1);
    // Thirty questions a minute, answered or not, then none.
    for id in 20..48 {
        host.call(id, "history", "read", past(0, 60_000, 1, 60));
        assert!(host.reply(id).is_ok(), "call {id}");
    }
    host.call(50, "history", "read", past(0, 60_000, 1, 60));
    assert_eq!(host.reply(50).unwrap_err(), "host service quota exhausted");
    // Without the grant the route is as if it did not exist.
    host.host.retire_permissions(ID);
    host.attach(Some(Capability::History));
    host.call(51, "history", "read", past(0, 60_000, 1, 60));
    assert_eq!(host.reply(51).unwrap_err(), ROUTE_DENIED);
    assert_eq!(asked.lock().unwrap().len(), 29);
}

#[test]
fn exhausted_concurrency_and_cancel_do_not_deliver_late_results() {
    let transport = Loopback::new(ResponseKind::WaitForCancel);
    let mut host = Harness::new(transport.clone());
    for id in 1..=3 {
        host.call(id, "http", "request", get(ALLOWED));
    }
    assert_eq!(host.reply(3).unwrap_err(), "host service quota exhausted");
    eventually(|| (transport.calls.lock().unwrap().len() == 2).then_some(()));
    host.route(Request::Cancel { id: 1 });
    host.route(Request::Cancel { id: 2 });
    eventually(|| {
        host.host.poll();
        (transport.cancelled.load(Ordering::SeqCst) == 2).then_some(())
    });
    assert!(host.frames().into_iter().all(|frame| !matches!(
        frame,
        Event::Service {
            delivery: Delivery::Reply { id: 1 | 2, .. }
        }
    )));
}

#[test]
fn rolling_network_quota_applies_after_successful_calls_have_returned() {
    let transport = Loopback::new(ResponseKind::Ordinary);
    let mut host = Harness::new(transport.clone());
    for id in 0..30 {
        host.call(id, "http", "request", get(ALLOWED));
        assert!(host.reply(id).is_ok());
    }
    host.call(31, "http", "request", get(ALLOWED));
    assert_eq!(host.reply(31).unwrap_err(), "host service quota exhausted");
    assert_eq!(transport.calls.lock().unwrap().len(), 30);
}

#[test]
fn revocation_stops_active_work_and_denies_new_calls() {
    let transport = Loopback::new(ResponseKind::WaitForCancel);
    let mut host = Harness::new(transport.clone());
    host.call(1, "http", "request", get(ALLOWED));
    eventually(|| (!transport.calls.lock().unwrap().is_empty()).then_some(()));
    host.host.retire_permissions(ID);
    host.attach(Some(Capability::Network));
    host.call(2, "http", "request", get(ALLOWED));
    assert_eq!(host.reply(2).unwrap_err(), ROUTE_DENIED);
    eventually(|| (transport.cancelled.load(Ordering::SeqCst) == 1).then_some(()));
    assert_eq!(transport.calls.lock().unwrap().len(), 1);
    assert!(host.frames().into_iter().all(|frame| !matches!(
        frame,
        Event::Service {
            delivery: Delivery::Reply { id: 1, .. }
        }
    )));
}

#[test]
fn storage_route_can_round_trip_a_full_size_value_and_remove_it() {
    let mut host = Harness::new(Loopback::new(ResponseKind::Ordinary));
    host.call(0, "storage", "delete", json!({"key": "..", "expect": 0}));
    assert_eq!(host.reply(0).unwrap(), json!({"revision": 0}));
    let full_value = "x".repeat(512 * 1024 - 2);
    // This key is valid even though joining it as a path component would be unsafe.
    host.call(
        1,
        "storage",
        "put",
        json!({"key": "..", "value": full_value}),
    );
    let revision = host.reply(1).unwrap()["revision"].as_u64().unwrap();
    assert!(revision > 0);
    // Plugin restart retains disk data, not an in-memory service object.
    host.attach(None);
    host.call(2, "storage", "get", json!({"key": ".."}));
    assert_eq!(
        host.reply(2).unwrap(),
        json!({"value": full_value, "revision": revision})
    );
    host.call(3, "storage", "list", json!({}));
    assert_eq!(host.reply(3).unwrap(), json!({"keys": [".."]}));
    host.call(
        4,
        "storage",
        "delete",
        json!({"key": "..", "expect": revision}),
    );
    assert_eq!(host.reply(4).unwrap(), json!({"revision": revision}));
    host.call(5, "storage", "get", json!({"key": ".."}));
    assert_eq!(
        host.reply(5).unwrap(),
        json!({"value": null, "revision": 0})
    );
    host.call(6, "storage", "delete", json!({"key": "..", "expect": 0}));
    assert_eq!(host.reply(6).unwrap(), json!({"revision": 0}));
}

#[test]
fn storage_only_follows_the_reviewed_program_and_its_store_successor() {
    let mut host = Harness::new(Loopback::new(ResponseKind::Ordinary));
    let successor = "reviewed-store-successor";
    let unrelated = "other-reviewed-program";
    let root = host._folder.path().join("data");
    host.call(1, "storage", "put", json!({"key": "record", "value": 42}));
    let revision = host.reply(1).unwrap()["revision"].clone();

    host.attach_program(None, unrelated);
    host.call(2, "storage", "get", json!({"key": "record"}));
    assert_eq!(host.reply(2).unwrap_err(), "private storage unavailable");
    assert!(storage::prepare_update(&root, ID, unrelated, successor).is_err());

    storage::prepare_update(&root, ID, PROGRAM, successor).unwrap();
    host.attach(None);
    host.call(3, "storage", "get", json!({"key": "record"}));
    let expected = json!({"value": 42, "revision": revision});
    assert_eq!(host.reply(3).unwrap(), expected);
    host.attach_program(None, successor);
    host.call(4, "storage", "get", json!({"key": "record"}));
    assert_eq!(host.reply(4).unwrap(), expected);
    host.attach(None);
    host.call(5, "storage", "get", json!({"key": "record"}));
    assert_eq!(host.reply(5).unwrap_err(), "private storage unavailable");
}

#[test]
fn storage_rejected_writes_leave_prior_values_and_quota_intact() {
    let root = tempfile::tempdir().unwrap();
    let full = json!("a".repeat(512 * 1024 - 2));
    let control = || services::Control::new(Instant::now());
    let put = |key: String, value: Value| {
        storage::run(
            root.path(),
            ID,
            PROGRAM,
            storage::Request::Put(key, value, None),
            &control(),
        )
    };
    let get = |key: &str| {
        storage::run(
            root.path(),
            ID,
            PROGRAM,
            storage::Request::Get(key.into()),
            &control(),
        )
    };
    for index in 0..16 {
        put(format!("record-{index}"), full.clone()).unwrap();
    }
    assert_eq!(
        put("one-more".into(), Value::Null).unwrap_err(),
        services::TOO_LARGE
    );
    assert_eq!(
        put("record-0".into(), json!("b".repeat(512 * 1024 - 1))).unwrap_err(),
        services::TOO_LARGE
    );
    assert_eq!(get("record-0").unwrap()["value"], full);
    assert_eq!(
        put("../escapes".into(), Value::Null).unwrap_err(),
        services::REFUSED
    );
    assert_eq!(
        get("one-more").unwrap(),
        json!({"value": null, "revision": 0})
    );
    storage::remove(root.path(), ID).unwrap();
    assert_eq!(
        get("record-0").unwrap(),
        json!({"value": null, "revision": 0})
    );
}

#[test]
fn storage_rejects_a_new_key_at_capacity_but_can_atomically_replace_a_value() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(ID).join("storage");
    fs::create_dir_all(&path).unwrap();
    for index in 0_u64..256 {
        let contents = [(index + 1).to_be_bytes().as_slice(), b"null"].concat();
        fs::write(path.join(format!("value-{index}.record")), contents).unwrap();
    }
    fs::write(path.join(".revision"), 256_u64.to_be_bytes()).unwrap();
    storage::bind_migrated(root.path(), ID, Some(PROGRAM)).unwrap();
    let apply = |request| {
        storage::run(
            root.path(),
            ID,
            PROGRAM,
            request,
            &services::Control::new(Instant::now()),
        )
    };
    assert_eq!(
        apply(storage::Request::Put("overflow".into(), json!(1), None)).unwrap_err(),
        services::TOO_LARGE
    );
    assert_eq!(
        apply(storage::Request::Put("0".into(), json!(2), None)).unwrap(),
        json!({"revision": 257})
    );
    assert_eq!(
        apply(storage::Request::Get("0".into())).unwrap(),
        json!({"value": 2, "revision": 257})
    );
    assert_eq!(
        apply(storage::Request::List).unwrap()["keys"]
            .as_array()
            .unwrap()
            .len(),
        256
    );
    // Different plugin ids do not share data, even though the storage root is the same.
    assert_eq!(
        storage::run(
            root.path(),
            "other-extension",
            PROGRAM,
            storage::Request::Get("0".into()),
            &services::Control::new(Instant::now())
        )
        .unwrap(),
        json!({"value": null, "revision": 0})
    );
}

#[test]
fn disk_readers_never_observe_a_partial_storage_replacement() {
    use std::sync::{Barrier, atomic::AtomicBool};
    let root = tempfile::tempdir().unwrap();
    let put = |value| {
        storage::run(
            root.path(),
            ID,
            PROGRAM,
            storage::Request::Put("record".into(), value, None),
            &services::Control::new(Instant::now()),
        )
    };
    let initial = json!("a".repeat(512 * 1024 - 2));
    let replacement = json!("b".repeat(512 * 1024 - 2));
    put(initial.clone()).unwrap();
    let expected = [
        serde_json::to_vec(&initial).unwrap(),
        serde_json::to_vec(&replacement).unwrap(),
    ];
    let path = root.path().join(ID).join("storage/value-record.record");
    let start = Barrier::new(2);
    let finished = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            start.wait();
            loop {
                let current = fs::read(&path).unwrap();
                assert!(
                    expected
                        .iter()
                        .any(|value| current.get(8..) == Some(value.as_slice())),
                    "storage value was torn during replacement"
                );
                if finished.load(Ordering::Acquire) {
                    break;
                }
                std::thread::yield_now();
            }
        });
        start.wait();
        let result = (0..8).try_for_each(|n| {
            put(if n % 2 == 0 {
                replacement.clone()
            } else {
                initial.clone()
            })
            .map(|_| ())
        });
        finished.store(true, Ordering::Release);
        result.unwrap();
        reader.join().unwrap();
    });
}

#[test]
fn storage_revision_updates_are_exclusive_across_independent_hosts_and_survive_delete() {
    let root = tempfile::tempdir().unwrap();
    let mut first = Harness::new(Loopback::new(ResponseKind::Ordinary));
    let mut second = Harness::new(Loopback::new(ResponseKind::Ordinary));
    for host in [&mut first, &mut second] {
        host.host.broker.jobs.storage_root = Some(root.path().to_owned());
        host.call(1, "storage", "get", json!({"key": "budget"}));
        assert_eq!(
            host.reply(1).unwrap(),
            json!({"value": null, "revision": 0})
        );
    }
    first.call(
        2,
        "storage",
        "put",
        json!({"key":"budget","expect":0,"value":1}),
    );
    second.call(
        2,
        "storage",
        "put",
        json!({"key":"budget","expect":0,"value":2}),
    );
    let a = first.reply(2);
    let b = second.reply(2);
    let written = match (a, b) {
        (Ok(revision), Err(conflict)) | (Err(conflict), Ok(revision)) => {
            assert_eq!(conflict, storage::CONFLICT);
            revision
        }
        unexpected => panic!("expected one exclusive storage write, got {unexpected:?}"),
    };
    let revision = written["revision"].as_u64().unwrap();
    assert!(revision > 0);
    first.call(3, "storage", "get", json!({"key":"budget"}));
    let old = first.reply(3).unwrap();
    assert_eq!(old["revision"], revision);
    assert!(matches!(old["value"].as_u64(), Some(1 | 2)));
    second.call(3, "storage", "delete", json!({"key":"budget","expect":0}));
    assert_eq!(second.reply(3).unwrap_err(), storage::CONFLICT);
    second.call(
        4,
        "storage",
        "delete",
        json!({"key":"budget","expect":revision}),
    );
    assert_eq!(second.reply(4).unwrap(), json!({"revision": revision}));
    first.call(
        4,
        "storage",
        "put",
        json!({"key":"budget","expect":0,"value":null}),
    );
    let replaced = first.reply(4).unwrap()["revision"].as_u64().unwrap();
    assert!(replaced > revision);
    first.call(5, "storage", "get", json!({"key":"budget"}));
    let written_null = first.reply(5).unwrap();
    assert!(written_null["value"].is_null());
    assert_eq!(written_null["revision"], replaced);
}

#[test]
fn time_calls_validate_bounds_dispatch_timers_and_release_cancelled_slots() {
    let mut host = Harness::new(Loopback::new(ResponseKind::Ordinary));
    host.call(1, "time", "now", json!({}));
    assert!(host.reply(1).unwrap()["unix_ms"].as_u64().unwrap() > 0);
    for (id, ms) in [(2, 0), (3, 3_600_001)] {
        host.call(id, "time", "sleep", json!({"ms":ms}));
        assert_eq!(host.reply(id).unwrap_err(), services::REFUSED);
    }
    for id in 4..12 {
        host.call(id, "time", "sleep", json!({"ms":3_600_000}));
    }
    host.call(12, "time", "sleep", json!({"ms":1}));
    assert_eq!(host.reply(12).unwrap_err(), "host timer quota exhausted");
    host.route(Request::Cancel { id: 4 });
    let start = Instant::now();
    host.call(4, "time", "sleep", json!({"ms":15}));
    assert!(host.reply(4).is_ok());
    assert!(start.elapsed() >= Duration::from_millis(15));
}

#[test]
fn retirement_discards_old_timers_but_the_replacement_needs_no_bridge_grant() {
    let mut host = Harness::new(Loopback::new(ResponseKind::Ordinary));
    host.call(1, "time", "sleep", json!({"ms":30}));
    host.host.retire_permissions(ID);
    host.attach(None);
    host.call(2, "time", "sleep", json!({"ms":1}));
    assert!(host.reply(2).unwrap()["unix_ms"].as_u64().is_some());
    std::thread::sleep(Duration::from_millis(45));
    host.host.poll();
    assert!(!host.frames().iter().any(|event| matches!(
        event,
        Event::Service {
            delivery: Delivery::Reply { id: 1, .. }
        }
    )));
}

fn read_frames(path: &Path) -> Vec<Event> {
    fs::read(path)
        .unwrap_or_default()
        .split_inclusive(|&byte| byte == b'\n')
        .filter(|frame| frame.ends_with(b"\n"))
        .filter_map(|frame| serde_json::from_slice(frame).ok())
        .collect()
}

struct Child(std::process::Child);

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn sleeper() -> Child {
    use std::{io::Read, process::Stdio};

    // Sampling immediately after spawn can still report the parent's executable.
    // Both shell builtins run in the same process, which stays blocked until we close stdin.
    let mut child = Child(
        std::process::Command::new("sh")
            .args(["-c", "printf ready; read -r done"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut ready = [0; 5];
    child
        .0
        .stdout
        .take()
        .unwrap()
        .read_exact(&mut ready)
        .unwrap();
    assert_eq!(&ready, b"ready");
    child
}

#[test]
fn processes_running_one_image_cost_one_hash() {
    let mut host = Harness::new(Loopback::new(ResponseKind::Ordinary));
    let (first, second) = (sleeper(), sleeper());
    let rows = [process_row(first.0.id()), process_row(second.0.id())];
    assert_ne!(rows[0].process, rows[1].process);
    assert_eq!(rows[0].executable, rows[1].executable);
    let image = fs::read(rows[0].executable.as_ref().unwrap()).unwrap();
    host.host.sync_processes(&rows);
    for (id, row) in [(1, &rows[0]), (2, &rows[1])] {
        host.call(
            id,
            "files",
            "sha256",
            serde_json::to_value(&row.process).unwrap(),
        );
        assert_eq!(
            host.reply(id).unwrap(),
            json!({"sha256": hex::encode(Sha256::digest(&image)), "size": image.len()})
        );
    }
    let (hits, hashed) = host.host.broker.jobs.digests.stats();
    assert_eq!(
        (hits, hashed),
        (1, image.len() as u64),
        "the second process was answered from the first one's digest"
    );
}

fn recorder(host: &mut Host, frames: &Path, id: &str, demand: bool, grant: Option<Capability>) {
    let manifest = Manifest::parse(&format!(
        "api_version = 2\nid = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\n{}\
         capabilities = [\"process-data\"]\n[service]\nkind = \"wasm\"\nfile = \"x.wasm\"\nabi = 1\n",
        if demand { "process_demand = true\n" } else { "" }
    ))
    .unwrap();
    let grants: BTreeSet<_> = grant.into_iter().collect();
    let service = Service::spawn_with_os_args(
        Path::new("/bin/sh"),
        &[
            "-c".into(),
            "exec /bin/cat >> \"$1\"".into(),
            "fixture".into(),
            frames.into(),
        ],
        None,
        Some(&grants),
    )
    .unwrap();
    host.attach(manifest, "fixture".into(), grants, service);
}

fn start(host: &mut Host, id: &str) {
    host.send_to(
        id,
        &Event::Start {
            api: heresia_api::api::API_VERSION,
            host_version: "0.1.0".into(),
            settings: Default::default(),
            elements: Vec::new(),
            commands: Vec::new(),
        },
    )
    .unwrap();
}

fn demands(frames: &Path) -> Vec<(Vec<ProcessRef>, Option<ProcessRef>)> {
    read_frames(frames)
        .into_iter()
        .filter_map(|event| match event {
            Event::ProcessDemand { visible, selected } => Some((visible, selected)),
            _ => None,
        })
        .collect()
}

#[test]
fn process_demand_reaches_only_started_opted_in_plugins_that_hold_process_data() {
    let folder = tempfile::tempdir().unwrap();
    let path = |name: &str| folder.path().join(name);
    let mut host = Host::default();
    recorder(
        &mut host,
        &path("wants"),
        "wants",
        true,
        Some(Capability::ProcessData),
    );
    recorder(&mut host, &path("denied"), "denied", true, None);
    recorder(
        &mut host,
        &path("silent"),
        "silent",
        false,
        Some(Capability::ProcessData),
    );
    let rows = [
        ProcessRef { pid: 10, start: 1 },
        ProcessRef { pid: 11, start: 2 },
    ];
    host.set_demand(rows.clone(), None);
    host.poll();
    assert_eq!(
        host.demand_due(),
        None,
        "nothing is sent before the start event"
    );
    for id in ["wants", "denied", "silent"] {
        start(&mut host, id);
    }
    assert_eq!(host.demand_due(), Some(Duration::ZERO));
    host.poll();
    eventually(|| (demands(&path("wants")) == [(rows.to_vec(), None)]).then_some(()));
    assert_eq!(host.demand_due(), None);

    // Changes are coalesced to one event per interval and unchanged demand is not news.
    let selected = Some(rows[1].clone());
    assert!(host.set_demand(rows[..1].to_vec(), None));
    assert!(host.set_demand(rows.clone(), selected.clone()));
    assert!(!host.set_demand(rows.clone(), selected.clone()));
    assert!(
        host.demand_due()
            .is_some_and(|wait| !wait.is_zero() && wait <= DEMAND_INTERVAL)
    );
    host.poll();
    assert_eq!(demands(&path("wants")).len(), 1);
    std::thread::sleep(DEMAND_INTERVAL);
    host.poll();
    eventually(|| (demands(&path("wants")).len() == 2).then_some(()));
    assert_eq!(
        demands(&path("wants"))[1],
        (rows.to_vec(), selected.clone())
    );
    for other in ["denied", "silent"] {
        assert!(demands(&path(other)).is_empty(), "{other} was not entitled");
    }

    // The generic routes cannot be used to hand the host-owned events to anyone else.
    let demand = Event::ProcessDemand {
        visible: rows.to_vec(),
        selected: None,
    };
    let forged_reply = Event::Service {
        delivery: Delivery::Reply {
            id: 9,
            result: Ok(json!({})),
        },
    };
    for event in [&demand, &forged_reply] {
        host.broadcast(event);
        assert!(host.send_to("silent", event).is_err());
        assert!(host.send_to("wants", event).is_err());
    }
    std::thread::sleep(Duration::from_millis(60));
    for id in ["wants", "denied", "silent"] {
        assert!(
            read_frames(&path(id))
                .iter()
                .all(|event| !matches!(event, Event::Service { .. })),
            "{id} received a service delivery that did not come from the broker"
        );
    }
    assert_eq!(
        demands(&path("wants")).len(),
        2,
        "broadcast did not re-send demand"
    );

    // A replacement generation starts from the current demand, not from nothing.
    host.stop("wants");
    recorder(
        &mut host,
        &path("again"),
        "wants",
        true,
        Some(Capability::ProcessData),
    );
    start(&mut host, "wants");
    host.poll();
    eventually(|| (demands(&path("again")) == [(rows.to_vec(), selected.clone())]).then_some(()));
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(
        demands(&path("wants")).len(),
        2,
        "the old generation heard nothing more"
    );
}

#[test]
fn application_tag_updates_are_scoped_to_the_sender_and_active_application_ids() {
    let folder = tempfile::tempdir().unwrap();
    let mut host = Host::default();
    let frames = |id: &str| folder.path().join(id);
    for (id, permitted, text) in [
        ("first", true, "Édité"),
        ("second", true, "Custom"),
        ("denied", false, "Denied"),
    ] {
        let manifest = Manifest::parse(&format!(
            "api_version = 2\nid = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\n\
             capabilities = [\"application-tag\", \"notifications\"]\n\
             [service]\nkind = \"wasm\"\nfile = \"x.wasm\"\nabi = 1\n"
        ))
        .unwrap();
        let mut grants = BTreeSet::from([Capability::Notifications]);
        if permitted {
            grants.insert(Capability::ApplicationTag);
        }
        let service = Service::spawn_with_os_args(
            Path::new("/bin/sh"),
            &[
                "-c".into(),
                r#"while IFS= read -r line; do
                    printf '%s\n' "$line" >> "$1"
                    case "$line" in
                        *'"view":"apply"'*) printf '%s\n' "$2";;
                        *'"view":"clear"'*) printf '%s\n' '{"op":"set-application-tags","tags":[]}';;
                        *) continue;;
                    esac
                    printf '%s\n' '{"op":"notify","message":"handled"}'
                done"#.into(),
                "fixture".into(),
                frames(id).into(),
                json!({"op":"set-application-tags","tags":[
                    {"application":"fixture.desktop","text":text},
                    {"application":"unknown.desktop","text":"Not active"}
                ]}).to_string().into(),
            ],
            None,
            Some(&grants),
        ).unwrap();
        host.attach(manifest, "fixture".into(), grants, service);
    }
    let app = ApplicationInfo {
        id: "fixture.desktop".into(),
        name: "Fixture".into(),
    };
    host.sync_applications([app]);
    host.poll();
    for id in ["first", "second", "denied"] {
        start(&mut host, id);
    }
    host.poll();

    let view = |name: &str| Event::View { view: name.into() };
    host.broadcast(&view("apply"));
    eventually(|| {
        host.poll();
        (host.notices.len() == 3).then_some(())
    });
    for id in ["first", "second", "denied"] {
        let events = read_frames(&frames(id));
        assert!(matches!(events[0], Event::Permissions { active: true, .. }));
        assert!(matches!(events[1], Event::Start { .. }));
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Event::Applications { .. }))
                .count(),
            usize::from(id != "denied"),
        );
    }
    let tags = |host: &Host| {
        host.application_tags("fixture.desktop")
            .map(|(text, author)| (text.to_owned(), author.to_owned()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        tags(&host),
        [
            ("Édité".into(), "first".into()),
            ("Custom".into(), "second".into())
        ]
    );
    assert_eq!(host.application_tags("unknown.desktop").count(), 0);

    host.send_to("first", &view("clear")).unwrap();
    eventually(|| {
        host.poll();
        (host.notices.len() == 4).then_some(())
    });
    assert_eq!(tags(&host), [("Custom".into(), "second".into())]);
    host.stop("second");
    assert!(tags(&host).is_empty());
}

#[test]
fn only_announced_elements_can_appear_in_the_window_override_projection() {
    use heresia_api::api::{HostElement, Placement};
    let manifest = Manifest::parse(
        "api_version = 2\nid = \"fixture\"\nname = \"Fixture\"\nversion = \"1.0.0\"\n\
         capabilities = [\"app-control\"]\n[service]\ncommand = [\"unused\"]\n",
    )
    .unwrap();
    let grants = BTreeSet::from([Capability::AppControl]);
    let service = Service::spawn_with_os_args(
        Path::new("/bin/sh"),
        &[
            "-c".into(),
            r#"while IFS= read -r line; do
                case "$line" in
                    *'"event":"start"'*) printf '%s\n' "$1" "$2";;
                esac
            done"#
                .into(),
            "fixture".into(),
            json!({"op":"override","element":"core/not-announced"})
                .to_string()
                .into(),
            json!({"op":"override","element":"core/devices"})
                .to_string()
                .into(),
        ],
        None,
        Some(&grants),
    )
    .unwrap();
    let mut host = Host::default();
    host.attach(manifest, "reviewed".into(), grants, service);
    host.send_to(
        "fixture",
        &Event::Start {
            api: heresia_api::api::API_VERSION,
            host_version: "0.1.0".into(),
            settings: Default::default(),
            commands: Vec::new(),
            elements: vec![HostElement {
                id: "core/devices".into(),
                label: "Devices".into(),
                placement: Placement::SidePanel,
            }],
        },
    )
    .unwrap();
    eventually(|| {
        host.poll();
        host.override_of("core/devices").map(|_| ())
    });
    assert_eq!(
        host.take_presentation().unwrap().overrides,
        [("core/devices".into(), ("fixture".into(), None))].into()
    );
}

#[test]
fn notices_carry_the_lifetime_and_reach_their_sender_chose_and_an_unknown_one_is_refused() {
    let manifest = Manifest::parse(
        "api_version = 2\nid = \"fixture\"\nname = \"Fixture\"\nversion = \"1.0.0\"\n\
         capabilities = [\"notifications\"]\n[service]\ncommand = [\"unused\"]\n",
    )
    .unwrap();
    let grants = BTreeSet::from([Capability::Notifications]);
    let service = Service::spawn_with_os_args(
        Path::new("/bin/sh"),
        &[
            "-c".into(),
            r#"while IFS= read -r line; do
                case "$line" in
                    *'"event":"start"'*) printf '%s\n' "$@";;
                esac
            done"#
                .into(),
            "fixture".into(),
            r#"{"op":"notify","message":"plain"}"#.into(),
            r#"{"op":"notify","message":"brief","severity":"success","lifetime":"temporary"}"#
                .into(),
            r#"{"op":"notify","message":"spelled out","lifetime":"permanent"}"#.into(),
            r#"{"op":"notify","message":"refused","lifetime":"forever"}"#.into(),
            r#"{"op":"notify","message":"abroad","severity":"warning","reach":"outside"}"#.into(),
            r#"{"op":"notify","message":"nowhere","reach":"everywhere"}"#.into(),
            r#"{"op":"notify","message":"last"}"#.into(),
        ],
        None,
        Some(&grants),
    )
    .unwrap();
    let mut host = Host::default();
    host.attach(manifest, "reviewed".into(), grants, service);
    start(&mut host, "fixture");
    eventually(|| {
        host.poll();
        (host.notices.len() == 5).then_some(())
    });
    // Those refused are not deeds; those done are told with the view of the worker.
    let deed = host.deeds("fixture").unwrap()[&Capability::Notifications].clone();
    assert_eq!(deed.times, 5);
    assert!(deed.last > 0);
    let shown = host.take_presentation().unwrap();
    assert_eq!(
        shown.workers["fixture"].deeds[&Capability::Notifications],
        deed
    );
    let seen: Vec<_> = host
        .notices
        .iter()
        .map(|notice| {
            (
                notice.message.as_str(),
                notice.severity,
                notice.lifetime,
                notice.reach,
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("plain", Severity::Info, Lifetime::Permanent, Reach::Inside),
            (
                "brief",
                Severity::Success,
                Lifetime::Temporary,
                Reach::Inside
            ),
            (
                "spelled out",
                Severity::Info,
                Lifetime::Permanent,
                Reach::Inside
            ),
            (
                "abroad",
                Severity::Warning,
                Lifetime::Permanent,
                Reach::Outside
            ),
            ("last", Severity::Info, Lifetime::Permanent, Reach::Inside),
        ]
    );
}

#[test]
fn only_a_temporary_notice_goes_stale_while_it_waits_for_the_window() {
    let mut host = Host::default();
    let old = Instant::now()
        .checked_sub(Duration::from_secs(60))
        .expect("the monotonic clock has run for a minute");
    for (message, lifetime, at) in [
        ("stale", Lifetime::Temporary, old),
        ("kept", Lifetime::Permanent, old),
        ("fresh", Lifetime::Temporary, Instant::now()),
    ] {
        host.notices.push_back(Notice {
            source: "fixture".into(),
            generation: 1,
            plugin: "Fixture".into(),
            message: message.into(),
            severity: Severity::Info,
            lifetime,
            reach: Reach::Inside,
            at,
        });
    }
    host.poll();
    let waiting: Vec<_> = host
        .notices
        .iter()
        .map(|notice| notice.message.as_str())
        .collect();
    assert_eq!(waiting, ["kept", "fresh"]);
}
