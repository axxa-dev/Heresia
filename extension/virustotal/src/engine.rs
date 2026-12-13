mod view;

use crate::{model::*, wire};
use heresia_api::{
    api::{Capability, Event, MAX_CELLS, Operation, ProcessInfo, ProcessRef, Severity},
    service_bus::Delivery,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const TICK: u64 = 500;
const HASH_PER_MINUTE: usize = 256;
const MAX_UPLOADS: usize = 8;
const DISPATCH_MARGIN: u64 = 2 * TICK;
const LOOKUP_BUDGET_KEY: &str = "request-budget";
const CONFLICT: &str = "storage revision conflict";
const HOST_QUOTA: &str = "host service quota exhausted";
const HOST_TIMEOUT: &str = "host service request timed out";
const MAX_HASH_RETRIES: u8 = 2;
/// Sleep while nothing is queued, running or waiting to be drawn: a quiet plugin must not
/// wake the interface twice a second.
const IDLE_TICK: u64 = 15_000;
/// Delay before a changed column is drawn, so a burst of changes becomes one frame.
const CELL_DELAY: u64 = 100;

#[derive(Clone)]
struct Process {
    info: ProcessInfo,
    hash: Option<Result<wire::Hash, ()>>,
}

#[derive(Clone)]
enum NetTask {
    Lookup { sha: String, manual: Option<String> },
    GetUploadUrl(ProcessRef),
    Upload(ProcessRef),
    Poll(ProcessRef),
}

impl NetTask {
    fn sha(&self) -> Option<&str> {
        match self {
            Self::Lookup { sha, .. } => Some(sha),
            _ => None,
        }
    }
    fn process(&self) -> Option<&ProcessRef> {
        match self {
            Self::Lookup { .. } => None,
            Self::GetUploadUrl(p) | Self::Upload(p) | Self::Poll(p) => Some(p),
        }
    }
}

enum UploadPhase {
    Hashing,
    NeedsUrl,
    Ready(String),
    Analysis(String),
}

struct Upload {
    name: String,
    hash: Option<wire::Hash>,
    phase: UploadPhase,
    accepted: u64,
    next: u64,
    busy: bool,
    sending: Option<u64>,
    stage: String,
    engines: Option<(u64, u64)>,
}

#[derive(Default)]
struct BudgetPatch {
    leases: Vec<(String, u64)>,
    cooldown: u64,
}

impl BudgetPatch {
    fn merge(&mut self, other: Self) {
        self.cooldown = self.cooldown.max(other.cooldown);
        for release in other.leases {
            if self.leases.len() < 8 {
                self.leases.push(release);
            }
        }
    }
    fn is_empty(&self) -> bool {
        self.cooldown == 0 && self.leases.is_empty()
    }
}

struct ReportWrite {
    sha: String,
    record: Record,
}

enum Store {
    List,
    Load(usize),
    Claim(NetTask),
    Claimed {
        task: NetTask,
        lease: Option<u64>,
        at: u64,
        budget: Budget,
    },
    Patch(BudgetPatch),
    Patched {
        patch: BudgetPatch,
        budget: Budget,
    },
    LoadReport {
        write: ReportWrite,
        page: usize,
        victim: Option<String>,
    },
    Saved {
        write: ReportWrite,
        page: usize,
        records: Records,
    },
}

struct ActiveRequest {
    task: NetTask,
    lease: Option<u64>,
}

#[derive(Default)]
pub struct Guest {
    started: bool,
    grants: BTreeSet<Capability>,
    keyed: bool,
    fill: bool,
    id: u64,
    now: Option<u64>,
    clock: Option<u64>,
    clock_refused: bool,
    processes: BTreeMap<ProcessRef, Process>,
    selected: Option<ProcessInfo>,
    /// Rows on screen in on-screen order, from the host's latest `process-demand`.
    demand: Vec<ProcessRef>,
    demanded: BTreeSet<ProcessRef>,
    demand_selected: Option<ProcessRef>,
    /// Length of the pending clock sleep, to tell a short tick from a long quiet one.
    clock_delay: u64,
    hash_retries: BTreeMap<ProcessRef, u8>,
    hashes: VecDeque<ProcessRef>,
    hash: Option<(u64, ProcessRef)>,
    hash_attempts: VecDeque<u64>,
    hash_wait: u64,
    manual: VecDeque<ProcessRef>,
    failed: BTreeSet<String>,
    uploads: BTreeMap<ProcessRef, Upload>,
    requests: BTreeMap<u64, ActiveRequest>,
    deferred: Option<NetTask>,
    cache: Cache,
    pages: Option<VecDeque<usize>>,
    budget_patch: BudgetPatch,
    // A successful local put is a valid CAS base for follow-up patches.
    committed_budget: Option<(Budget, u64)>,
    writes: VecDeque<ReportWrite>,
    storage: Option<(u64, Store)>,
    storage_wait: u64,
    network_wait: u64,
    rendered_minute: Option<u64>,
    cell_draft: Option<view::CellDraft>,
    dirty: bool,
    inspect_dirty: bool,
    upload_dirty: bool,
}

type Out = Vec<Operation>;

pub enum Emission {
    Operation(Operation),
    CellsFrame(Vec<u8>),
}

impl Guest {
    pub fn on(&mut self, event: Event, emit: &mut dyn FnMut(Emission)) {
        let mut out = Vec::new();
        let mut tick = false;
        match event {
            Event::Permissions {
                active, granted, ..
            } => {
                if !active {
                    *self = Self::default();
                    return;
                }
                self.grants = granted;
            }
            Event::Start { settings, .. } | Event::Settings { settings } => {
                self.started = true;
                let keyed = settings
                    .get("api_key")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let fill = settings
                    .get("fill_column")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if self.keyed && !keyed {
                    if !self.uploads.is_empty() {
                        notify(
                            &mut out,
                            "API key cleared; pending uploads were cancelled.",
                            Severity::Info,
                        );
                    }
                    for (id, request) in std::mem::take(&mut self.requests) {
                        out.push(wire::cancel(id));
                        self.release_lease(&request.task, request.lease);
                    }
                    self.uploads.clear();
                    self.deferred = None;
                    self.manual.clear();
                    self.upload_dirty = true;
                }
                if self.fill != fill || self.keyed != keyed {
                    self.failed.clear();
                }
                self.keyed = keyed;
                self.fill = fill;
                self.dirty = true;
                self.inspect_dirty = true;
            }
            Event::Processes {
                reset,
                added,
                removed,
            } => {
                self.inventory(reset, added, removed, &mut out);
            }
            Event::ProcessDemand { visible, selected } => {
                self.demanded = visible.iter().cloned().collect();
                self.demand = visible;
                self.demand_selected = selected;
                self.demand_changed();
            }
            Event::Select { process, .. } => {
                self.selected = process;
                self.inspect_dirty = true;
                self.demand_changed();
            }
            Event::Action { action, target } if matches!(action.as_str(), "lookup" | "upload") => {
                if let Ok(info) = serde_json::from_value::<ProcessInfo>(target) {
                    self.action(&action, info, &mut out);
                }
            }
            Event::Service {
                delivery: Delivery::Reply { id, result },
            } => {
                tick = self.reply(id, result, &mut out);
            }
            Event::Stop => {
                *self = Self::default();
                return;
            }
            _ => {}
        }
        if !self.started {
            return;
        }
        // A quiet plugin sleeps long, so its last time sample may be old. When an event
        // created work that depends on the time, take a fresh sample before acting on it;
        // its reply resumes the work at once. Events that create none leave the sleep alone.
        if !tick
            && self.now.is_some()
            && self.clock_delay > TICK
            && self.wanted_delay() <= TICK
            && let Some(id) = self.clock.take()
        {
            out.push(wire::cancel(id));
            self.clock = self.call(&mut out, "time", "now", json!({}));
            self.clock_delay = 0;
            for op in out {
                emit(Emission::Operation(op));
            }
            return;
        }
        let mut cells = None;
        if let Some(now) = self.now {
            if tick {
                self.advance_uploads(now, &mut out);
                let minute = now / 60_000;
                if self.rendered_minute.replace(minute) != Some(minute) {
                    self.dirty = true;
                    self.inspect_dirty = true;
                }
            }
            self.dispatch_hash(now, &mut out);
            self.dispatch_storage(now, &mut out);
            if self.upload_dirty {
                self.upload_dirty = false;
                self.render_uploads(&mut out);
            }
            if self.inspect_dirty {
                self.inspect_dirty = false;
                self.render_details(now, &mut out);
            }
            cells = self.prepare_cells(now, tick);
        }
        self.arm_clock(&mut out);
        for op in out {
            emit(Emission::Operation(op));
        }
        if let Some(frame) = cells {
            emit(Emission::CellsFrame(frame));
        }
    }

    fn call(&mut self, out: &mut Out, service: &str, method: &str, payload: Value) -> Option<u64> {
        self.id = self.id.checked_add(1)?;
        out.push(wire::call(self.id, service, method, payload));
        Some(self.id)
    }

    fn arm_clock(&mut self, out: &mut Out) {
        if self.clock_refused {
            return;
        }
        if self.now.is_none() {
            if self.clock.is_none() {
                self.clock = self.call(out, "time", "now", json!({}));
            }
            return;
        }
        let delay = self.wanted_delay();
        match self.clock {
            None => {
                self.clock = self.call(out, "time", "sleep", json!({"ms": delay}));
                self.clock_delay = delay;
            }
            // Work appeared while a long quiet sleep was pending: replace it with a short one.
            Some(id) if delay < self.clock_delay => {
                out.push(wire::cancel(id));
                self.clock = self.call(out, "time", "sleep", json!({"ms": delay}));
                self.clock_delay = delay;
            }
            Some(_) => {}
        }
    }

    /// Ticks only as often as there is time-dependent work.
    fn wanted_delay(&self) -> u64 {
        if self.cell_draft.is_some() {
            1
        } else if self.dirty && self.grants.contains(&Capability::ProcessColumn) {
            CELL_DELAY
        } else if self.busy() {
            TICK
        } else {
            IDLE_TICK
        }
    }

    fn busy(&self) -> bool {
        self.hash.is_some()
            || !self.hashes.is_empty()
            || self.storage.is_some()
            || !self.writes.is_empty()
            || !self.budget_patch.is_empty()
            || !self.requests.is_empty()
            || !self.uploads.is_empty()
            || !self.manual.is_empty()
            || self.deferred.is_some()
            || self.upload_dirty
            || self.inspect_dirty
            || (self.grants.contains(&Capability::Storage)
                && self.pages.as_ref().is_none_or(|pages| !pages.is_empty()))
            || self.lookup_pending()
    }

    /// Whether an automatic lookup is waiting for a request slot.
    fn lookup_pending(&self) -> bool {
        let now = self.now.unwrap_or(0);
        self.keyed
            && self.fill
            && self.online_granted()
            && self
                .selected
                .iter()
                .map(|info| &info.process)
                .chain(&self.demand)
                .filter_map(|process| self.processes.get(process))
                .any(|row| {
                    row.hash
                        .as_ref()
                        .and_then(|hash| hash.as_ref().ok())
                        .is_some_and(|hash| self.automatic(&hash.sha256, now))
                })
    }

    /// Rows this plugin works on: those on screen, the selected one and rows with an explicit
    /// request pending. Every other row stays an inventory entry and costs nothing.
    fn needs(&self, process: &ProcessRef) -> bool {
        self.demanded.contains(process)
            || self.demand_selected.as_ref() == Some(process)
            || self
                .selected
                .as_ref()
                .is_some_and(|info| &info.process == process)
            || self.manual.contains(process)
            || self.uploads.contains_key(process)
    }

    /// The rows that get a cell, on-screen order first.
    fn cell_rows(&self) -> Vec<ProcessRef> {
        let mut seen = BTreeSet::new();
        self.demand
            .iter()
            .chain(&self.demand_selected)
            .chain(self.selected.iter().map(|info| &info.process))
            .chain(&self.manual)
            .chain(self.uploads.keys())
            .filter(|process| {
                self.processes.contains_key(*process) && seen.insert((*process).clone())
            })
            .cloned()
            .collect()
    }

    /// What is on screen or selected changed: hash only what is needed now, redraw the column.
    fn demand_changed(&mut self) {
        let queue = std::mem::take(&mut self.hashes);
        self.hashes = queue
            .into_iter()
            .filter(|process| self.needs(process))
            .collect();
        let queued: BTreeSet<ProcessRef> = self.hashes.iter().cloned().collect();
        for process in self.cell_rows() {
            let waiting = self
                .processes
                .get(&process)
                .is_some_and(|row| row.info.executable.is_some() && row.hash.is_none());
            let running = self
                .hash
                .as_ref()
                .is_some_and(|(_, running)| running == &process);
            if waiting && !running && !queued.contains(&process) {
                self.hashes.push_back(process);
            }
        }
        self.dirty = true;
    }

    fn inventory(
        &mut self,
        reset: bool,
        added: Vec<ProcessInfo>,
        removed: Vec<ProcessRef>,
        out: &mut Out,
    ) {
        // Only rows somebody looks at can change what is drawn or what the details show.
        let mut touched = reset;
        let mut inspected = reset;
        if reset {
            self.processes.clear();
            self.cell_draft = None;
            self.hashes.clear();
            self.hash_retries.clear();
            if let Some((id, _)) = self.hash.take() {
                out.push(wire::cancel(id));
            }
        }
        for process in removed {
            touched |= self.needs(&process);
            inspected |= self.is_selected(&process);
            self.processes.remove(&process);
            self.manual.retain(|item| item != &process);
            self.hash_retries.remove(&process);
        }
        self.hashes
            .retain(|process| self.processes.contains_key(process));
        for info in added {
            let key = info.process.clone();
            let old = self.processes.get(&key);
            if old.is_some_and(|row| row.info == info)
                || (old.is_none() && self.processes.len() >= MAX_CELLS)
            {
                continue;
            }
            let needed = self.needs(&key);
            touched |= needed;
            inspected |= self.is_selected(&key);
            if let Some((id, process)) = &self.hash
                && process == &key
            {
                out.push(wire::cancel(*id));
                self.hash = None;
            }
            if old.is_some() {
                self.hashes.retain(|queued| queued != &key);
            }
            if info.executable.is_some() && needed {
                self.hashes.push_back(key.clone());
            }
            self.processes.insert(
                key,
                Process {
                    hash: info.executable.is_none().then_some(Err(())),
                    info,
                },
            );
        }
        self.dirty |= touched;
        self.inspect_dirty |= inspected;
    }

    fn is_selected(&self, process: &ProcessRef) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|info| &info.process == process)
    }

    fn action(&mut self, action: &str, info: ProcessInfo, out: &mut Out) {
        let process = info.process;
        if !self.keyed {
            notify(
                out,
                if action == "upload" {
                    "Add a VirusTotal API key in Settings → Extensions to upload files."
                } else {
                    "Add a VirusTotal API key in Settings → Extensions for online results."
                },
                Severity::Warning,
            );
            return;
        }
        if !self.online_granted() || !self.hash_granted() {
            notify(
                out,
                "Review the extension’s executable, network and private storage permissions first.",
                Severity::Warning,
            );
            return;
        }
        if info.executable.is_none() || !self.processes.contains_key(&process) {
            notify(
                out,
                if action == "upload" {
                    "Cannot upload: the executable cannot be read."
                } else {
                    "Cannot hash: the process has no accessible executable."
                },
                Severity::Warning,
            );
            return;
        }
        if action == "lookup" {
            if self.manual.len() < 8 && !self.manual.contains(&process) {
                self.manual.push_back(process.clone());
                self.prioritize_hash(&process);
            }
        } else {
            let Some(now) = self.now else {
                notify(
                    out,
                    "The extension is starting. Confirm the upload again in a moment.",
                    Severity::Warning,
                );
                return;
            };
            let name = display_name(&info.name);
            if self.uploads.contains_key(&process) {
                notify(
                    out,
                    format!("{name} is already being analysed."),
                    Severity::Info,
                );
                return;
            }
            if self.uploads.len() >= MAX_UPLOADS {
                notify(
                    out,
                    "Wait for another VirusTotal upload to finish.",
                    Severity::Warning,
                );
                return;
            }
            self.uploads.insert(
                process.clone(),
                Upload {
                    name,
                    hash: None,
                    phase: UploadPhase::Hashing,
                    accepted: now,
                    next: now,
                    busy: false,
                    sending: None,
                    stage: "checking executable".into(),
                    engines: None,
                },
            );
            self.prioritize_hash(&process);
            self.changed_upload();
        }
    }

    fn prioritize_hash(&mut self, process: &ProcessRef) {
        if self.hash.as_ref().is_some_and(|(_, id)| id == process) {
            return;
        }
        if let Some(row) = self.processes.get_mut(process) {
            row.hash = None;
        }
        self.hashes.retain(|queued| queued != process);
        self.hashes.push_front(process.clone());
    }

    fn hash_granted(&self) -> bool {
        [Capability::ExecutableRead, Capability::ProcessData]
            .iter()
            .all(|cap| self.grants.contains(cap))
    }

    fn online_granted(&self) -> bool {
        [Capability::Storage, Capability::Network]
            .iter()
            .all(|cap| self.grants.contains(cap))
    }

    fn dispatch_hash(&mut self, now: u64, out: &mut Out) {
        if !self.hash_granted() || now < self.hash_wait {
            return;
        }
        // A digest nobody waits for any more must not hold up the rows that are on screen.
        if let Some((id, process)) = &self.hash
            && !self.needs(process)
            && self.hashes.iter().any(|queued| self.needs(queued))
        {
            out.push(wire::cancel(*id));
            self.hash = None;
        }
        if self.hash.is_some() {
            return;
        }
        while self
            .hash_attempts
            .front()
            .is_some_and(|at| now.saturating_sub(*at) >= 60_000)
        {
            self.hash_attempts.pop_front();
        }
        if self.hash_attempts.len() >= HASH_PER_MINUTE {
            return;
        }
        let hashing_upload = self
            .uploads
            .values()
            .any(|upload| matches!(upload.phase, UploadPhase::Hashing));
        loop {
            let selected = self.selected.as_ref().map(|info| &info.process);
            let index = selected
                .and_then(|picked| self.hashes.iter().position(|p| p == picked))
                .filter(|_| !hashing_upload)
                .unwrap_or(0);
            let Some(process) = self.hashes.remove(index) else {
                return;
            };
            if !self.needs(&process)
                || self
                    .processes
                    .get(&process)
                    .is_none_or(|row| row.info.executable.is_none() || row.hash.is_some())
            {
                continue;
            }
            if let Some(id) = self.call(out, "files", "sha256", json!(process)) {
                self.hash = Some((id, process));
                self.hash_attempts.push_back(now);
            }
            return;
        }
    }

    fn reply(&mut self, id: u64, result: Result<Value, String>, out: &mut Out) -> bool {
        if self.clock == Some(id) {
            self.clock = None;
            if let Some(clock) = result
                .ok()
                .and_then(|value| serde_json::from_value::<wire::Clock>(value).ok())
            {
                self.now = Some(
                    self.now
                        .map_or(clock.unix_ms, |prior| prior.max(clock.unix_ms)),
                );
                return true;
            }
            self.clock_refused = true;
            return false;
        }
        let now = self.now.unwrap_or(0);
        if self.hash.as_ref().is_some_and(|(ticket, _)| *ticket == id) {
            if let Some((_, process)) = self.hash.take() {
                self.hash_reply(now, &process, result, out);
            }
        } else if self
            .storage
            .as_ref()
            .is_some_and(|(ticket, _)| *ticket == id)
        {
            if let Some((_, pending)) = self.storage.take() {
                self.store_reply(now, pending, result, out);
            }
        } else if let Some(active) = self.requests.remove(&id) {
            self.net_reply(now, active, result, out);
        }
        false
    }

    fn hash_reply(
        &mut self,
        now: u64,
        process: &ProcessRef,
        result: Result<Value, String>,
        out: &mut Out,
    ) {
        let error = result.as_ref().err().map(String::as_str);
        if error == Some(HOST_QUOTA) {
            self.hash_wait = now.saturating_add(1_000);
            self.hashes.push_front(process.clone());
            return;
        }
        // A slow, low-priority hash that outlives its deadline is not a verdict on the file.
        if error == Some(HOST_TIMEOUT) && self.needs(process) {
            let tries = self.hash_retries.entry(process.clone()).or_default();
            if *tries < MAX_HASH_RETRIES {
                *tries += 1;
                self.hash_wait = now.saturating_add(5_000);
                self.hashes.push_back(process.clone());
                return;
            }
        }
        self.hash_retries.remove(process);
        let hash = result.ok().and_then(wire::Hash::decode);
        let relevant = self.needs(process);
        let inspected = self.is_selected(process) || self.uploads.contains_key(process);
        if let Some(row) = self.processes.get_mut(process) {
            row.hash = Some(hash.clone().ok_or(()));
        }
        self.dirty |= relevant;
        self.inspect_dirty |= inspected;
        if !self
            .uploads
            .get(process)
            .is_some_and(|upload| matches!(upload.phase, UploadPhase::Hashing))
        {
            return;
        }
        let Some(hash) = hash else {
            self.finish_upload(
                process,
                "Cannot upload: the executable cannot be read.",
                Severity::Warning,
                out,
            );
            return;
        };
        if hash.size > MAX_UPLOAD {
            self.finish_upload(
                process,
                "Cannot upload this file (200 MiB maximum).",
                Severity::Warning,
                out,
            );
            return;
        }
        if self.uploads.iter().any(|(id, upload)| {
            id != process
                && upload
                    .hash
                    .as_ref()
                    .is_some_and(|old| old.sha256 == hash.sha256)
        }) {
            let name = &self.uploads[process].name;
            self.finish_upload(
                process,
                format!("{name} is already being analysed."),
                Severity::Info,
                out,
            );
            return;
        }
        if let Some(upload) = self.uploads.get_mut(process) {
            upload.phase = if hash.size > DIRECT_UPLOAD {
                UploadPhase::NeedsUrl
            } else {
                UploadPhase::Ready(wire::FILES.into())
            };
            upload.hash = Some(hash);
            upload.stage = "waiting for a request slot".into();
            notify(
                out,
                format!("Uploading {} to VirusTotal…", upload.name),
                Severity::Info,
            );
        }
        self.changed_upload();
    }

    fn automatic(&self, sha: &str, now: u64) -> bool {
        !self.failed.contains(sha)
            && self.cache.get(sha).is_none_or(|record| !record.fresh(now))
            && !self.writes.iter().any(|record| record.sha == sha)
            && !self
                .requests
                .values()
                .any(|call| call.task.sha() == Some(sha))
    }

    fn take_network(&mut self, now: u64, out: &mut Out) -> Option<NetTask> {
        if !self.keyed || !self.online_granted() || self.requests.len() >= 2 {
            return None;
        }
        if self.network_wait > now {
            if self.manual.pop_front().is_some() {
                budget_notice(out, self.network_wait - now);
            }
            return None;
        }
        if let Some(task) = self.deferred.take() {
            return Some(task);
        }
        for (id, upload) in &mut self.uploads {
            if upload.busy || upload.next > now {
                continue;
            }
            let job = match upload.phase {
                UploadPhase::Hashing => continue,
                UploadPhase::NeedsUrl => NetTask::GetUploadUrl(id.clone()),
                UploadPhase::Ready(_) => NetTask::Upload(id.clone()),
                UploadPhase::Analysis(_) => NetTask::Poll(id.clone()),
            };
            upload.busy = true;
            return Some(job);
        }
        while let Some(process) = self.manual.front().cloned() {
            let Some(row) = self.processes.get(&process) else {
                self.manual.pop_front();
                continue;
            };
            match row.hash.as_ref() {
                None => break,
                Some(Err(())) => {
                    self.manual.pop_front();
                    notify(
                        out,
                        "Cannot hash: the executable cannot be read or is larger than 512 MiB.",
                        Severity::Warning,
                    );
                }
                Some(Ok(hash)) => {
                    self.manual.pop_front();
                    return Some(NetTask::Lookup {
                        sha: hash.sha256.clone(),
                        manual: Some(display_name(&row.info.name)),
                    });
                }
            }
        }
        if !self.fill {
            return None;
        }
        let selected = self
            .selected
            .as_ref()
            .and_then(|info| self.processes.get(&info.process));
        let sha = selected
            .into_iter()
            .chain(
                self.demand
                    .iter()
                    .filter_map(|process| self.processes.get(process)),
            )
            .find_map(|row| {
                let sha = &row.hash.as_ref()?.as_ref().ok()?.sha256;
                self.automatic(sha, now).then(|| sha.clone())
            })?;
        Some(NetTask::Lookup { sha, manual: None })
    }

    fn dispatch_storage(&mut self, now: u64, out: &mut Out) {
        if self.storage.is_some()
            || now < self.storage_wait
            || !self.grants.contains(&Capability::Storage)
        {
            return;
        }
        if self.pages.is_none() {
            self.store(out, "list", json!({}), Store::List);
        } else if let Some(page) = self.pages.as_mut().and_then(VecDeque::pop_front) {
            self.store(out, "get", json!({"key":page_key(page)}), Store::Load(page));
        } else if !self.budget_patch.is_empty() {
            let patch = std::mem::take(&mut self.budget_patch);
            if let Some((budget, revision)) = self.committed_budget.take() {
                self.patch_budget(budget, revision, patch, out);
            } else {
                self.store(
                    out,
                    "get",
                    json!({"key":LOOKUP_BUDGET_KEY}),
                    Store::Patch(patch),
                );
            }
        } else if let Some(task) = self.take_network(now, out) {
            // Claims always refresh: another profile may have changed the cooldown or leases.
            self.committed_budget = None;
            self.store(
                out,
                "get",
                json!({"key":LOOKUP_BUDGET_KEY}),
                Store::Claim(task),
            );
        } else if let Some(write) = self.writes.pop_front() {
            let (page, victim) = self.cache.slot(&write.sha, now);
            self.store(
                out,
                "get",
                json!({"key":page_key(page)}),
                Store::LoadReport {
                    write,
                    page,
                    victim,
                },
            );
        }
    }

    fn store(&mut self, out: &mut Out, method: &str, payload: Value, stage: Store) {
        self.storage = self
            .call(out, "storage", method, payload)
            .map(|id| (id, stage));
    }

    fn patch_budget(
        &mut self,
        mut budget: Budget,
        revision: u64,
        patch: BudgetPatch,
        out: &mut Out,
    ) {
        for (sha, lease) in &patch.leases {
            budget.release(sha, *lease);
        }
        budget.cooldown = budget.cooldown.max(patch.cooldown);
        self.store(
            out,
            "put",
            json!({"key":LOOKUP_BUDGET_KEY,"expect":revision,"value":budget}),
            Store::Patched { patch, budget },
        );
    }

    fn store_reply(
        &mut self,
        now: u64,
        pending: Store,
        result: Result<Value, String>,
        out: &mut Out,
    ) {
        let conflicted = result
            .as_ref()
            .err()
            .is_some_and(|reason| reason == CONFLICT);
        let throttled = result
            .as_ref()
            .err()
            .is_some_and(|reason| reason == HOST_QUOTA);
        if conflicted || throttled {
            self.storage_wait = now.saturating_add(TICK);
        }
        let stored = |result: Result<Value, String>| -> Option<wire::Stored> {
            serde_json::from_value(result.ok()?).ok()
        };
        match pending {
            Store::List => {
                if throttled {
                    return;
                }
                let pages = result
                    .ok()
                    .and_then(|value| serde_json::from_value::<wire::Keys>(value).ok());
                self.pages = Some(
                    pages
                        .into_iter()
                        .flat_map(|keys| keys.keys)
                        .filter_map(|key| parse_page(&key))
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect(),
                );
            }
            Store::Load(page) => {
                if throttled {
                    if let Some(pages) = &mut self.pages {
                        pages.push_front(page);
                    }
                } else if let Some(value) = stored(result) {
                    self.cache.replace(page, decode_page(value.value));
                    self.dirty = true;
                    self.inspect_dirty = true;
                }
            }
            Store::Claim(task) => {
                if throttled {
                    self.deferred = Some(task);
                    return;
                }
                let Some((budget, revision)) = stored(result)
                    .and_then(|value| Some((Budget::decode(value.value)?, value.revision)))
                else {
                    self.storage_wait = now.saturating_add(5_000);
                    self.network_failure(task, "the request budget could not be read", out);
                    return;
                };
                if !self.net_available(now, &task) {
                    self.release_task(&task);
                    return;
                }
                match budget.claim(now, task.sha()) {
                    Err(eligible) => self.wait_for_budget(now, task, eligible, out),
                    Ok((mut budget, lease)) => {
                        // The clock is sampled asynchronously. Hold the next shared slot
                        // long enough to cover this request's bounded dispatch delay.
                        budget.next_request = budget.next_request.saturating_add(DISPATCH_MARGIN);
                        self.store(
                            out,
                            "put",
                            json!({"key":LOOKUP_BUDGET_KEY,"expect":revision,"value":budget}),
                            Store::Claimed {
                                task,
                                lease,
                                at: now,
                                budget,
                            },
                        );
                    }
                }
            }
            Store::Claimed {
                task,
                lease,
                at,
                budget,
            } => {
                if conflicted || throttled {
                    self.deferred = Some(task);
                } else if let Some(revision) = wire::put_revision(&result) {
                    self.committed_budget = Some((budget, revision));
                    self.network_wait = at.saturating_add(INTERVAL + DISPATCH_MARGIN);
                    if now.saturating_sub(at) > TICK || !self.net_available(now, &task) {
                        self.release_lease(&task, lease);
                        self.release_task(&task);
                        if self.net_available(now, &task) {
                            self.deferred = Some(task);
                        }
                    } else {
                        self.send_network(now, task, lease, out);
                    }
                } else {
                    self.network_failure(task, "the request budget could not be saved", out);
                }
            }
            Store::Patch(patch) => {
                if let Some((budget, revision)) = stored(result)
                    .and_then(|value| Some((Budget::decode(value.value)?, value.revision)))
                {
                    self.patch_budget(budget, revision, patch, out);
                } else {
                    self.storage_wait = now.saturating_add(5_000);
                    self.budget_patch.merge(patch);
                }
            }
            Store::Patched { patch, budget } => {
                if let Some(revision) = wire::put_revision(&result) {
                    self.committed_budget = Some((budget, revision));
                } else {
                    if !conflicted && !throttled {
                        self.storage_wait = now.saturating_add(5_000);
                    }
                    self.budget_patch.merge(patch);
                }
            }
            Store::LoadReport {
                write,
                page,
                victim,
            } => {
                let Some(value) = stored(result) else {
                    if throttled {
                        self.writes.push_front(write);
                    }
                    return;
                };
                let mut records = decode_page(value.value);
                if let Some(victim) = victim {
                    records.remove(&victim);
                }
                if !records.contains_key(&write.sha) && records.len() >= PAGE_CAPACITY {
                    // Another profile took the free slot after our snapshot. Refresh and choose again.
                    self.cache.replace(page, records);
                    self.writes.push_front(write);
                    return;
                }
                if records
                    .get(&write.sha)
                    .is_some_and(|old| old.fetched > write.record.fetched)
                {
                    self.cache.replace(page, records);
                    return;
                }
                records.insert(write.sha.clone(), write.record);
                self.store(
                    out,
                    "put",
                    json!({"key":page_key(page),"expect":value.revision,"value":records}),
                    Store::Saved {
                        write,
                        page,
                        records,
                    },
                );
            }
            Store::Saved {
                write,
                page,
                records,
            } => {
                if wire::put_revision(&result).is_some() {
                    self.cache.replace(page, records);
                    self.dirty = true;
                    self.inspect_dirty = true;
                } else if conflicted || throttled {
                    self.writes.push_front(write);
                }
            }
        }
    }

    fn net_available(&self, now: u64, task: &NetTask) -> bool {
        self.keyed
            && self.online_granted()
            && match task {
                NetTask::Lookup { manual, .. } => manual.is_some() || self.fill,
                NetTask::GetUploadUrl(id) | NetTask::Upload(id) => {
                    self.uploads.get(id).is_some_and(|upload| {
                        now < upload.accepted.saturating_add(CONFIRMATION_WINDOW)
                    })
                }
                NetTask::Poll(id) => self
                    .uploads
                    .get(id)
                    .is_some_and(|upload| now < upload.accepted.saturating_add(UPLOAD_DEADLINE)),
            }
    }

    fn wait_for_budget(&mut self, now: u64, task: NetTask, eligible: u64, out: &mut Out) {
        self.network_wait = self.network_wait.max(eligible);
        if let Some(id) = task.process()
            && let Some(upload) = self.uploads.get_mut(id)
        {
            upload.next = eligible;
            upload.busy = false;
            upload.stage = format!(
                "{} · next request in {}s",
                if matches!(upload.phase, UploadPhase::Analysis(_)) {
                    "analysing"
                } else {
                    "waiting to upload"
                },
                eligible.saturating_sub(now).div_ceil(1000)
            );
            self.changed_upload();
        } else if matches!(
            task,
            NetTask::Lookup {
                manual: Some(_),
                ..
            }
        ) {
            budget_notice(out, eligible.saturating_sub(now));
        }
    }

    fn send_network(&mut self, now: u64, task: NetTask, lease: Option<u64>, out: &mut Out) {
        let payload = match &task {
            NetTask::Lookup { sha, .. } => Some(wire::http(
                "GET",
                &format!("{}/{sha}", wire::FILES),
                Value::Null,
            )),
            NetTask::GetUploadUrl(_) => Some(wire::http("GET", wire::UPLOAD_URL, Value::Null)),
            NetTask::Upload(id) => self.uploads.get_mut(id).and_then(|upload| {
                let UploadPhase::Ready(url) = &upload.phase else {
                    return None;
                };
                upload.sending = Some(now);
                upload.stage = format!("uploading {}", format_size(upload.hash.as_ref()?.size));
                Some(wire::http("POST", url, wire::executable(id, &upload.name)))
            }),
            NetTask::Poll(id) => self.uploads.get(id).and_then(|upload| match &upload.phase {
                UploadPhase::Analysis(analysis) => Some(wire::http(
                    "GET",
                    &wire::analysis_url(analysis)?,
                    Value::Null,
                )),
                _ => None,
            }),
        };
        if let Some(payload) = payload
            && let Some(id) = self.call(out, "http", "request", payload)
        {
            if task.process().is_some() {
                self.changed_upload();
            }
            self.requests.insert(id, ActiveRequest { task, lease });
        } else {
            self.release_lease(&task, lease);
            self.release_task(&task);
        }
    }

    fn net_reply(
        &mut self,
        now: u64,
        active: ActiveRequest,
        result: Result<Value, String>,
        out: &mut Out,
    ) {
        self.release_lease(&active.task, active.lease);
        let reply = match result {
            Ok(value) => wire::Reply::decode(value),
            Err(_) => None,
        };
        let Some(reply) = reply else {
            self.network_failure(active.task, "VirusTotal could not be reached", out);
            return;
        };
        if reply.status == 429 {
            let delay = retry_after(reply.retry_after(), now);
            let deadline = now.saturating_add(delay);
            self.budget_patch.cooldown = self.budget_patch.cooldown.max(deadline);
            self.network_wait = self.network_wait.max(deadline);
            if let NetTask::Upload(id) = active.task {
                self.finish_upload(
                    &id,
                    format!(
                        "VirusTotal request budget: try again in {} s, then confirm a new upload.",
                        delay.div_ceil(1000)
                    ),
                    Severity::Warning,
                    out,
                );
            } else {
                self.wait_for_budget(now, active.task, deadline, out);
            }
            return;
        }
        match active.task {
            NetTask::Lookup { sha, manual } => {
                let report = match reply.status {
                    200 => lookup_report(&reply.body, &sha).map(Some),
                    404 => Some(None),
                    _ => None,
                };
                if let Some(analysis) = report {
                    self.failed.remove(&sha);
                    self.save_report(
                        sha,
                        Record {
                            fetched: now,
                            analysis,
                        },
                    );
                    if let Some(name) = manual {
                        rating(out, &name, analysis, false);
                    }
                } else {
                    self.mark_failed(sha);
                    if manual.is_some() {
                        notify(out, "VirusTotal could not be reached.", Severity::Error);
                    }
                }
                self.dirty = true;
                self.inspect_dirty = true;
            }
            task if reply.status != 200 => {
                let message = match reply.status {
                    401 | 403 => "the API key was rejected".into(),
                    413 => "the file is too large for VirusTotal".into(),
                    status => format!("VirusTotal answered HTTP {status}"),
                };
                self.network_failure(task, &message, out);
            }
            NetTask::GetUploadUrl(id) => {
                if let Some(url) = wire::signed_url(&reply.body)
                    && let Some(upload) = self.uploads.get_mut(&id)
                {
                    upload.phase = UploadPhase::Ready(url);
                    upload.busy = false;
                    upload.next = now.saturating_add(INTERVAL);
                    self.changed_upload();
                } else {
                    self.network_failure(
                        NetTask::GetUploadUrl(id),
                        "VirusTotal returned an upload address outside the reviewed origins",
                        out,
                    );
                }
            }
            NetTask::Upload(id) => {
                if let Some(analysis) = wire::analysis_id(&reply.body)
                    && let Some(upload) = self.uploads.get_mut(&id)
                {
                    upload.phase = UploadPhase::Analysis(analysis);
                    upload.busy = false;
                    upload.sending = None;
                    upload.next = now.saturating_add(INTERVAL);
                    upload.stage = "uploaded · queued for analysis".into();
                    notify(
                        out,
                        format!(
                            "{} uploaded. VirusTotal is analysing it; this usually takes a few minutes.",
                            upload.name
                        ),
                        Severity::Info,
                    );
                    self.changed_upload();
                } else if let Some(upload) = self.uploads.get(&id) {
                    self.finish_upload(
                        &id,
                        format!("{}: unexpected upload reply from VirusTotal.", upload.name),
                        Severity::Error,
                        out,
                    );
                }
            }
            NetTask::Poll(id) => {
                let progress = wire::analysis_progress(&reply.body, now);
                if let Some(upload) = self.uploads.get_mut(&id) {
                    upload.busy = false;
                    upload.next = now.saturating_add(INTERVAL);
                    if let Some(progress) = progress {
                        upload.engines = progress.engines;
                        upload.stage = match (progress.queued, progress.engines) {
                            (true, _) => "queued for analysis at VirusTotal".into(),
                            (_, Some((done, total))) => {
                                format!("analysing · {done}/{total} engines")
                            }
                            _ => "analysing".into(),
                        };
                        if let Some(report) = progress.completed
                            && let Some(hash) = upload.hash.as_ref()
                        {
                            let name = upload.name.clone();
                            let sha = hash.sha256.clone();
                            self.save_report(
                                sha,
                                Record {
                                    fetched: now,
                                    analysis: Some(report),
                                },
                            );
                            rating(out, &name, Some(report), true);
                            self.uploads.remove(&id);
                        }
                    }
                    self.changed_upload();
                }
            }
        }
    }

    fn save_report(&mut self, sha: String, record: Record) {
        if self.writes.len() < 32 {
            self.writes.push_back(ReportWrite { sha, record });
        }
    }

    fn network_failure(&mut self, task: NetTask, reason: &str, out: &mut Out) {
        if let Some(id) = task.process()
            && let Some(upload) = self.uploads.get(id)
        {
            let phase = if matches!(task, NetTask::Poll(_)) {
                "analysis check"
            } else {
                "upload"
            };
            self.finish_upload(
                id,
                format!("{}: {phase} failed: {reason}.", upload.name),
                Severity::Error,
                out,
            );
        } else if let NetTask::Lookup { sha, manual } = task {
            self.mark_failed(sha);
            if manual.is_some() {
                notify(out, "VirusTotal could not be reached.", Severity::Error);
            }
            self.dirty = true;
            self.inspect_dirty = true;
        }
    }

    fn mark_failed(&mut self, sha: String) {
        if self.failed.len() >= MAX_CELLS {
            self.failed.pop_first();
        }
        self.failed.insert(sha);
    }

    fn release_lease(&mut self, task: &NetTask, lease: Option<u64>) {
        if let (Some(sha), Some(lease)) = (task.sha(), lease)
            && self.budget_patch.leases.len() < 8
        {
            self.budget_patch.leases.push((sha.into(), lease));
        }
    }

    fn release_task(&mut self, task: &NetTask) {
        if let Some(id) = task.process()
            && let Some(upload) = self.uploads.get_mut(id)
        {
            upload.busy = false;
        }
    }

    fn advance_uploads(&mut self, now: u64, out: &mut Out) {
        let mut ended = Vec::new();
        for (id, upload) in &mut self.uploads {
            if now >= upload.accepted.saturating_add(UPLOAD_DEADLINE) {
                ended.push((id.clone(), format!("{}: VirusTotal did not finish analysing within 15 minutes; look it up later.", upload.name)));
            } else if !matches!(upload.phase, UploadPhase::Analysis(_))
                && upload.sending.is_none()
                && now >= upload.accepted.saturating_add(CONFIRMATION_WINDOW)
            {
                ended.push((
                    id.clone(),
                    format!(
                        "{}: upload confirmation expired. Confirm a new upload to try again.",
                        upload.name
                    ),
                ));
            } else if let (Some(since), Some(hash)) = (upload.sending, upload.hash.as_ref()) {
                let stage = format!(
                    "uploading {} · {}s",
                    format_size(hash.size),
                    now.saturating_sub(since) / 1000
                );
                if upload.stage != stage {
                    upload.stage = stage;
                    self.upload_dirty = true;
                    self.inspect_dirty = true;
                }
            } else if !upload.busy && !matches!(upload.phase, UploadPhase::Hashing) {
                let next = upload.next.max(self.network_wait);
                if next > now {
                    let label = if matches!(upload.phase, UploadPhase::Analysis(_)) {
                        "analysing"
                    } else {
                        "waiting to upload"
                    };
                    let stage =
                        format!("{label} · next request in {}s", (next - now).div_ceil(1000));
                    if upload.stage != stage {
                        upload.stage = stage;
                        self.upload_dirty = true;
                        self.inspect_dirty = true;
                    }
                }
            }
        }
        for (id, message) in ended {
            let calls: Vec<_> = self
                .requests
                .iter()
                .filter(|(_, call)| call.task.process() == Some(&id))
                .map(|(&id, _)| id)
                .collect();
            for call in calls {
                self.requests.remove(&call);
                out.push(wire::cancel(call));
            }
            self.finish_upload(&id, message, Severity::Warning, out);
        }
    }

    fn changed_upload(&mut self) {
        self.upload_dirty = true;
        self.inspect_dirty = true;
        self.dirty = true;
    }

    fn finish_upload(
        &mut self,
        id: &ProcessRef,
        message: impl Into<String>,
        severity: Severity,
        out: &mut Out,
    ) {
        self.uploads.remove(id);
        notify(out, message, severity);
        self.changed_upload();
    }
}

fn display_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(128).collect();
    if name.trim().is_empty() {
        "Executable".into()
    } else {
        name
    }
}

fn notify(out: &mut Out, message: impl Into<String>, severity: Severity) {
    out.push(Operation::Notify {
        message: message.into(),
        severity,
        lifetime: heresia_api::api::Lifetime::Permanent,
        reach: heresia_api::api::Reach::Inside,
    });
}

fn budget_notice(out: &mut Out, ms: u64) {
    notify(
        out,
        format!(
            "VirusTotal request budget: try again in {} s.",
            ms.div_ceil(1_000).max(1)
        ),
        Severity::Warning,
    );
}

fn rating(out: &mut Out, name: &str, analysis: Option<Analysis>, uploaded: bool) {
    if let Some(analysis) = analysis {
        let (flagged, total, malicious) = analysis.counts();
        let completion = if uploaded {
            "analysis finished — "
        } else {
            ""
        };
        let severity = if malicious {
            Severity::Error
        } else if flagged > 0 {
            Severity::Warning
        } else {
            Severity::Success
        };
        notify(
            out,
            format!("{name}: {completion}{flagged} of {total} engines flagged it."),
            severity,
        );
    } else {
        notify(
            out,
            format!("{name}: VirusTotal has no report for this file (never uploaded there)."),
            Severity::Info,
        );
    }
}
