use crate::{
    engine::Guest,
    model::{DAY, INTERVAL, Record},
    wire,
};
use heresia_api::{
    api::{Event, Manifest, Node, Operation, ProcessInfo, ProcessRef, Severity},
    service_bus::{Delivery, Request},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const START: u64 = 10 * DAY;
const SLOT: u64 = INTERVAL + 1_000;

struct Host {
    guest: Guest,
    now: u64,
    revision: u64,
    values: BTreeMap<String, (u64, Value)>,
    timer: Option<u64>,
    size: u64,
    http: VecDeque<(u64, Value)>,
    ui: Vec<Operation>,
    conflict: bool,
    budget_reads: usize,
    /// Every `files.sha256` call, in order.
    hashed: Vec<ProcessRef>,
    /// Errors to answer the next hash calls with, before succeeding.
    hash_errors: VecDeque<String>,
    /// Keep hash calls unanswered so a test can move on while one is running.
    hold_hashes: bool,
    held: Vec<(u64, ProcessRef)>,
    /// Length of every clock sleep the guest asked for, and every call it cancelled.
    sleeps: Vec<u64>,
    cancelled: Vec<u64>,
}

impl Host {
    fn new(size: u64) -> Self {
        Self {
            guest: Guest::default(),
            now: START,
            revision: 1,
            values: BTreeMap::new(),
            timer: None,
            size,
            http: VecDeque::new(),
            ui: Vec::new(),
            conflict: false,
            budget_reads: 0,
            hashed: Vec::new(),
            hash_errors: VecDeque::new(),
            hold_hashes: false,
            held: Vec::new(),
            sleeps: Vec::new(),
            cancelled: Vec::new(),
        }
    }

    fn start(&mut self, key: Value, fill: bool) {
        let manifest = Manifest::parse(include_str!("../heresia-plugin.toml")).unwrap();
        self.event(Event::Permissions {
            active: true,
            granted: manifest.capabilities.into_iter().collect(),
            revoked: Default::default(),
        });
        self.event(Event::Start {
            api: 2,
            host_version: "fixture".into(),
            settings: settings(key, fill),
            elements: vec![],
            commands: vec![],
        });
        self.event(Event::Processes {
            reset: true,
            added: vec![process()],
            removed: vec![],
        });
        self.event(Event::Select {
            view: "apps".into(),
            process: Some(process()),
        });
        self.demand(vec![process().process], Some(process().process));
    }

    fn demand(&mut self, visible: Vec<ProcessRef>, selected: Option<ProcessRef>) {
        self.event(Event::ProcessDemand { visible, selected });
    }

    fn action(&mut self, id: &str) {
        self.event(Event::Action {
            action: id.into(),
            target: serde_json::to_value(process()).unwrap(),
        });
    }

    fn tick(&mut self, add: u64) {
        self.now += add;
        let id = self.timer.take().expect("guest armed a clock sleep");
        self.event(reply(id, Ok(json!({"unix_ms": self.now}))));
    }

    fn answer(&mut self, id: u64, status: u16, header: &str, body: Value) {
        self.event(reply(
            id,
            Ok(json!({"status":status,"headers":{"retry-after":header},"body":body.to_string()})),
        ));
    }

    fn event(&mut self, first: Event) {
        let mut queue = VecDeque::from([first]);
        for _ in 0..512 {
            let Some(event) = queue.pop_front() else {
                return;
            };
            let mut ops = Vec::new();
            self.guest.on(event, &mut |op| ops.push(op));
            for op in ops {
                let op = match op {
                    crate::engine::Emission::Operation(op) => op,
                    crate::engine::Emission::CellsFrame(frame) => {
                        serde_json::from_slice(&frame).unwrap()
                    }
                };
                let (id, route, payload) = match op {
                    Operation::Service {
                        request: Request::Call { id, route, payload },
                    } => (id, route, payload),
                    Operation::Service {
                        request: Request::Cancel { id },
                    } => {
                        self.cancelled.push(id);
                        self.http.retain(|(request, _)| *request != id);
                        self.held.retain(|(held, _)| *held != id);
                        if self.timer == Some(id) {
                            self.timer = None;
                        }
                        continue;
                    }
                    other => {
                        self.ui.push(other);
                        continue;
                    }
                };
                assert_eq!((&*route.provider, route.version), ("heresia", 1));
                let answer = match (&*route.service, &*route.member) {
                    ("time", "now") => Ok(json!({"unix_ms": self.now})),
                    ("time", "sleep") => {
                        assert!(self.timer.replace(id).is_none());
                        let ms = payload["ms"].as_u64().unwrap();
                        assert!((1..=3_600_000).contains(&ms));
                        self.sleeps.push(ms);
                        continue;
                    }
                    ("files", "sha256") => {
                        let process: ProcessRef = serde_json::from_value(payload).unwrap();
                        self.hashed.push(process.clone());
                        if self.hold_hashes {
                            self.held.push((id, process));
                            continue;
                        }
                        match self.hash_errors.pop_front() {
                            Some(reason) => Err(reason),
                            None => Ok(json!({"sha256":SHA,"size": self.size})),
                        }
                    }
                    ("storage", "list") => {
                        Ok(json!({"keys":self.values.keys().collect::<Vec<_>>()}))
                    }
                    ("storage", "get") => {
                        let key = payload["key"].as_str().unwrap();
                        if key == "request-budget" {
                            self.budget_reads += 1;
                        }
                        let (revision, value) = self.values.get(key).cloned().unwrap_or_default();
                        Ok(json!({"value":value,"revision":revision}))
                    }
                    ("storage", "put") => {
                        let key = payload["key"].as_str().unwrap();
                        let expected = payload["expect"].as_u64().unwrap();
                        let previous = self.values.get(key).map_or(0, |(rev, _)| *rev);
                        if key == "request-budget" && std::mem::take(&mut self.conflict) {
                            self.revision += 1;
                            self.values.insert(key.into(), (self.revision, json!({
                                "day":START/DAY,"used":500,"next_request":self.now+INTERVAL,"cooldown":0,"leases":{}
                            })));
                            Err("storage revision conflict".into())
                        } else if expected != previous {
                            Err("storage revision conflict".into())
                        } else {
                            self.revision += 1;
                            self.values
                                .insert(key.into(), (self.revision, payload["value"].clone()));
                            Ok(json!({"revision":self.revision}))
                        }
                    }
                    ("http", "request") => {
                        assert_eq!(payload["headers"]["x-apikey"], json!({"secret":"api_key"}));
                        assert!(
                            self.values
                                .get("request-budget")
                                .is_some_and(|(_, v)| v["used"].as_u64().unwrap() > 0)
                        );
                        self.http.push_back((id, payload));
                        continue;
                    }
                    other => panic!("unexpected service: {other:?}"),
                };
                queue.push_back(reply(id, answer));
            }
        }
        panic!("guest did not settle after bounded local events");
    }

    fn last_cells(&self) -> &[heresia_api::api::Cell] {
        self.ui
            .iter()
            .rev()
            .find_map(|op| match op {
                Operation::SetCells { cells, .. } => Some(cells.as_slice()),
                _ => None,
            })
            .unwrap()
    }

    fn toast(&self, fragment: &str, severity: Severity) -> bool {
        self.ui.iter().any(|op| matches!(op, Operation::Notify {message, severity: actual, ..} if *actual == severity && message.contains(fragment)))
    }
}

fn settings(key: Value, fill: bool) -> BTreeMap<String, Value> {
    [("api_key".into(), key), ("fill_column".into(), json!(fill))].into()
}

fn reply(id: u64, result: Result<Value, String>) -> Event {
    Event::Service {
        delivery: Delivery::Reply { id, result },
    }
}

fn process() -> ProcessInfo {
    ProcessInfo {
        process: ProcessRef { pid: 77, start: 42 },
        name: "fixture".into(),
        executable: Some("fixture-program".into()),
    }
}

fn found() -> Value {
    json!({"data":{"id":SHA,"attributes":{"last_analysis_date":1,"last_analysis_stats":{"malicious":1,"undetected":69}}}})
}

#[test]
fn startup_is_offline_and_existing_reputation_renders_without_a_key() {
    let mut host = Host::new(50);
    let report = Record {
        fetched: START - 500,
        analysis: crate::model::lookup_report(&found().to_string(), SHA),
    };
    host.values
        .insert("cache-00".into(), (1, json!({ SHA: report })));
    host.start(json!(false), true);
    host.tick(500);
    assert_eq!(host.last_cells()[0].text, "1/70");
    assert!(host.http.is_empty());
    let details = host
        .ui
        .iter()
        .rev()
        .find_map(|op| match op {
            Operation::Upsert { item } if item.id == "details" => Some(item),
            _ => None,
        })
        .unwrap();
    assert!(details.elements.iter().any(|node| matches!(node, Node::Fields {pairs} if pairs.iter().any(|(k,v)| k == "SHA-256" && v == SHA))));
    host.event(Event::Settings {
        settings: settings(json!(true), false),
    });
    host.tick(500);
    assert!(host.http.is_empty());
}

#[test]
fn revoking_permissions_stops_requests_and_requires_new_consent() {
    let mut host = Host::new(50);
    host.start(json!(true), false);
    host.event(Event::Permissions {
        active: false,
        granted: Default::default(),
        revoked: Default::default(),
    });
    host.action("lookup");
    host.action("upload");
    assert!(host.http.is_empty());
}

#[test]
fn configured_credentials_alone_do_not_turn_on_network_or_leak() {
    let mut host = Host::new(12);
    host.start(json!(true), false);
    host.tick(500);
    assert!(host.http.is_empty());
    host.action("lookup");
    let (id, request) = host.http.pop_front().unwrap();
    assert_eq!(request["url"], format!("{}/{SHA}", wire::FILES));
    assert!(request["body"].is_null());
    host.answer(id, 200, "", found());
    host.tick(500);
    assert!(host.toast("1 of 70 engines flagged it", Severity::Error));
    assert_eq!(host.last_cells()[0].text, "1/70");
    host.event(Event::Settings {
        settings: settings(json!("synthetic-credential"), true),
    });
    host.action("lookup");
    assert!(host.toast("Add a VirusTotal API key", Severity::Warning));
    assert!(
        !serde_json::to_string(&host.ui)
            .unwrap()
            .contains("synthetic-credential")
    );
    assert!(host.http.is_empty());
}

#[test]
fn revision_conflict_rechecks_shared_budget_before_sending() {
    let mut host = Host::new(12);
    host.conflict = true;
    host.start(json!(true), false);
    host.action("lookup");
    assert!(host.http.is_empty());
    host.tick(500);
    assert!(host.http.is_empty());
    assert!(host.toast("VirusTotal request budget", Severity::Warning));
    assert_eq!(host.values["request-budget"].1["used"], 500);
}

#[test]
fn the_committed_budget_revision_releases_a_lease_without_an_extra_read() {
    let mut host = Host::new(12);
    host.start(json!(true), false);
    host.action("lookup");
    let (id, _) = host.http.pop_front().unwrap();
    let claimed = host.values["request-budget"].0;
    assert_eq!(host.budget_reads, 1);
    assert!(host.values["request-budget"].1["leases"][SHA].is_u64());

    host.answer(id, 200, "", found());
    assert_eq!(host.budget_reads, 1);
    let (released, budget) = &host.values["request-budget"];
    assert!(*released > claimed);
    assert_eq!(budget["leases"], json!({}));
}

#[test]
fn a_conflicting_budget_patch_rereads_and_preserves_the_other_profiles_write() {
    let mut host = Host::new(12);
    host.start(json!(true), false);
    host.action("lookup");
    let (id, _) = host.http.pop_front().unwrap();
    host.revision += 1;
    let (revision, value) = host.values.get_mut("request-budget").unwrap();
    *revision = host.revision;
    value["used"] = json!(2);

    host.answer(id, 200, "", found());
    assert_eq!(
        host.budget_reads, 1,
        "the first release uses the put revision"
    );
    assert!(host.values["request-budget"].1["leases"][SHA].is_u64());
    host.tick(500);
    assert_eq!(
        host.budget_reads, 2,
        "a conflict must refresh the shared state"
    );
    let budget = &host.values["request-budget"].1;
    assert_eq!(budget["used"], 2);
    assert_eq!(budget["leases"], json!({}));
}

#[test]
fn large_upload_requests_signed_url_with_confirmed_body_then_polls_and_caches() {
    let mut host = Host::new(40 * 1024 * 1024);
    host.start(json!(true), false);
    host.action("upload");
    let (url_id, lookup) = host.http.pop_front().unwrap();
    assert_eq!(lookup["url"], wire::UPLOAD_URL);
    assert!(lookup["body"].is_null());
    let destination = "https://bigfiles.virustotal.com/_ah/upload/mock";
    host.answer(url_id, 200, "", json!({"data":destination}));
    host.tick(SLOT - 1);
    assert!(host.http.is_empty());
    host.tick(1);
    let (upload_id, upload) = host.http.pop_front().unwrap();
    assert_eq!(upload["url"], destination);
    assert_eq!(
        upload["body"]["executable"],
        serde_json::to_value(process().process).unwrap()
    );
    host.answer(upload_id, 200, "", json!({"data":{"id":"analysis-1"}}));
    host.tick(SLOT);
    let (poll, request) = host.http.pop_front().unwrap();
    assert!(
        request["url"]
            .as_str()
            .unwrap()
            .ends_with("/analyses/analysis-1")
    );
    host.answer(poll, 200, "", json!({"data":{"attributes":{"status":"queued","results":{"mock":{}},"stats":{"undetected":70}}}}));
    assert!(host.ui.iter().any(|op| matches!(op, Operation::Upsert { item } if item.id == "uploads"
        && item.elements.iter().any(|node| matches!(node, Node::Progress { value, total, .. } if *value == 1.0 && *total == 70.0)))));
    host.tick(SLOT);
    let (poll, _) = host.http.pop_front().unwrap();
    host.answer(
        poll,
        200,
        "",
        json!({"data":{"attributes":{"status":"completed","stats":{"undetected":70}}}}),
    );
    host.tick(500);
    assert_eq!(host.last_cells()[0].text, "0/70");
    assert_eq!(host.values["request-budget"].1["used"], 4);
    assert!(host.toast("analysis finished", Severity::Success));
}

#[test]
fn rate_limited_file_transfer_is_not_repeated_without_fresh_consent() {
    let mut host = Host::new(16);
    host.start(json!(true), false);
    host.action("upload");
    let (id, request) = host.http.pop_front().unwrap();
    assert_eq!(request["method"], "POST");
    host.answer(id, 429, "40", Value::Null);
    host.tick(60_000);
    assert!(host.http.is_empty());
    assert!(host.toast("confirm a new upload", Severity::Warning));
}

fn inventory(range: std::ops::RangeInclusive<u32>) -> Vec<ProcessInfo> {
    range
        .map(|pid| ProcessInfo {
            process: ProcessRef { pid, start: 1000 },
            name: format!("p{pid}"),
            executable: Some(format!("/usr/bin/p{pid}")),
        })
        .collect()
}

fn refs(range: std::ops::RangeInclusive<u32>) -> Vec<ProcessRef> {
    range.map(|pid| ProcessRef { pid, start: 1000 }).collect()
}

fn column_frames(host: &Host) -> usize {
    host.ui
        .iter()
        .filter(|op| matches!(op, Operation::SetCells { .. }))
        .count()
}

fn cell_pids(host: &Host) -> BTreeSet<u32> {
    host.last_cells()
        .iter()
        .map(|cell| cell.process.pid)
        .collect()
}

#[test]
fn a_column_frame_covers_only_the_rows_on_screen_and_commits_once_after_incremental_preparation() {
    let mut host = Host::new(0);
    host.start(json!(false), false);
    host.tick(500);
    let settled = host.last_cells().to_vec();
    assert_eq!(settled.len(), 1, "only the selected row has a cell");
    for first in (1..=8192_u32).step_by(192) {
        host.event(Event::Processes {
            reset: false,
            added: inventory(first..=(first + 191).min(8192)),
            removed: Vec::new(),
        });
    }
    // Nothing on screen changed: nothing is hashed or redrawn, however large the inventory.
    host.tick(500);
    assert_eq!(host.last_cells(), settled);
    assert_eq!(host.hashed, [process().process]);
    // 256 rows on screen plus the selected one need two turns and are committed together.
    let frames = column_frames(&host);
    host.demand(refs(1..=256), Some(process().process));
    assert_eq!(
        column_frames(&host),
        frames + 1,
        "one complete frame, never a partial one"
    );
    let rows = host.last_cells();
    assert_eq!(rows.len(), 257);
    assert_eq!(rows[0].process.pid, 1);
    assert_eq!(rows[255].process.pid, 256);
    assert_eq!(rows[256].process, process().process);
    assert!(host.http.is_empty());
}

#[test]
fn only_rows_on_screen_or_selected_are_hashed_and_drawn() {
    let mut host = Host::new(10);
    host.start(json!(false), false);
    host.event(Event::Processes {
        reset: false,
        added: inventory(1..=1000),
        removed: Vec::new(),
    });
    assert_eq!(
        host.hashed,
        [process().process],
        "an inventory alone hashes nothing"
    );
    host.demand(refs(1..=3), Some(process().process));
    host.tick(500);
    assert_eq!(host.hashed.len(), 4);
    assert_eq!(&host.hashed[1..], refs(1..=3));
    assert_eq!(cell_pids(&host), BTreeSet::from([1, 2, 3, 77]));
    host.demand(refs(500..=502), None);
    host.tick(500);
    assert_eq!(
        &host.hashed[4..],
        refs(500..=502),
        "rows that left the screen are not repeated"
    );
    assert_eq!(cell_pids(&host), BTreeSet::from([500, 501, 502, 77]));
    host.event(Event::Select {
        view: "apps".into(),
        process: None,
    });
    host.demand(Vec::new(), None);
    host.tick(500);
    assert!(
        host.last_cells().is_empty(),
        "nothing on screen, nothing selected"
    );
    assert_eq!(host.hashed.len(), 7);
}

#[test]
fn a_hash_for_a_row_that_left_the_screen_is_cancelled_for_one_that_is_on_it() {
    let mut host = Host::new(10);
    host.start(json!(false), false);
    host.event(Event::Processes {
        reset: false,
        added: inventory(1..=100),
        removed: Vec::new(),
    });
    host.hold_hashes = true;
    host.demand(refs(1..=2), None);
    assert_eq!(host.held.len(), 1, "one hash at a time");
    let (first, row) = host.held[0].clone();
    assert_eq!(row.pid, 1);
    host.demand(refs(10..=11), None);
    assert!(host.cancelled.contains(&first));
    assert_eq!(host.held.len(), 1);
    assert_eq!(host.held[0].1.pid, 10);
    assert!(host.hashed.iter().all(|process| process.pid != 2));
}

#[test]
fn a_hash_that_times_out_stays_pending_and_is_retried() {
    let mut host = Host::new(10);
    host.start(json!(false), false);
    host.event(Event::Processes {
        reset: false,
        added: inventory(1..=3),
        removed: Vec::new(),
    });
    host.hash_errors
        .push_back("host service request timed out".into());
    host.demand(refs(1..=1), None);
    host.tick(500);
    let cell = |host: &Host| {
        host.last_cells()
            .iter()
            .find(|cell| cell.process.pid == 1)
            .unwrap()
            .clone()
    };
    let pending = cell(&host);
    assert!(
        pending.busy && pending.text.is_empty(),
        "pending, not an error: {pending:?}"
    );
    host.tick(5_000);
    host.tick(500);
    assert!(!cell(&host).busy);
    assert_eq!(
        host.hashed
            .iter()
            .filter(|process| process.pid == 1)
            .count(),
        2
    );
}

#[test]
fn a_quiet_plugin_sleeps_long_and_takes_a_fresh_clock_before_new_work() {
    let mut host = Host::new(10);
    host.start(json!(false), false);
    host.tick(500);
    host.tick(500);
    assert_eq!(
        host.sleeps.last(),
        Some(&15_000),
        "nothing is queued, so sleep long"
    );
    let (sleeps, cancelled) = (host.sleeps.len(), host.cancelled.len());
    // Churn in rows nobody looks at neither wakes the plugin nor replaces its sleep.
    host.event(Event::Processes {
        reset: false,
        added: inventory(1..=50),
        removed: Vec::new(),
    });
    assert_eq!(host.sleeps.len(), sleeps);
    assert_eq!(host.cancelled.len(), cancelled);
    // News that creates work cancels the long sleep and samples the clock before acting.
    host.now += 9_000;
    host.demand(refs(1..=2), None);
    assert!(
        host.cancelled.len() > cancelled,
        "the long sleep was cancelled"
    );
    assert!(host.sleeps.last().is_some_and(|ms| *ms <= 500));
    assert_eq!(
        cell_pids(&host),
        BTreeSet::from([1, 2, 77]),
        "drawn without waiting for a tick"
    );
}

#[test]
fn inventory_churn_in_rows_nobody_sees_draws_nothing() {
    let mut host = Host::new(10);
    host.start(json!(false), false);
    host.event(Event::Processes {
        reset: false,
        added: inventory(1..=100),
        removed: Vec::new(),
    });
    host.demand(refs(1..=3), None);
    host.tick(500);
    host.tick(500);
    let (frames, operations) = (column_frames(&host), host.ui.len());
    host.event(Event::Processes {
        reset: false,
        added: inventory(200..=260),
        removed: refs(50..=60),
    });
    host.tick(500);
    host.tick(500);
    assert_eq!(column_frames(&host), frames);
    assert_eq!(
        host.ui.len(),
        operations,
        "neither the column nor the details were touched"
    );
    // A change to a row that is on screen draws it.
    let renamed = ProcessInfo {
        name: "renamed".into(),
        ..inventory(2..=2).remove(0)
    };
    host.event(Event::Processes {
        reset: false,
        added: vec![renamed],
        removed: Vec::new(),
    });
    host.tick(500);
    // The changed row is hashed again (the host answers from its cache) and drawn each time.
    assert!(column_frames(&host) > frames);
}
