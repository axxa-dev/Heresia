use heresia_api::api::{ApplicationInfo, Capability, Event, ProcessInfo, ProcessRef};
use heresia_core::{ProcessKey, ProcessRow, Snapshot};
use heresia_plugins::host::Host;
use std::time::{Duration, Instant};

/// Transfers the latest authoritative inventory to permissioned workers. Window focus and
/// selection are presentation inputs; names, paths and current identities come from the snapshot.
#[derive(Default)]
pub struct Inventory {
    applications: Option<u64>,
    processes: Option<(Instant, u64)>,
    view: String,
    selection: Option<Option<ProcessKey>>,
}

impl Inventory {
    /// The next worker needs the initial view, selection and inventory even if nothing changed.
    pub fn worker_started(&mut self) {
        self.view.clear();
        self.selection = None;
        self.processes = None;
    }

    pub fn sync_applications(&mut self, host: &mut Host, snapshot: &Snapshot) {
        if self.applications != Some(snapshot.sequence)
            && host.has_grant(Capability::ApplicationTag)
        {
            self.applications = Some(snapshot.sequence);
            host.sync_applications(snapshot.applications.entries.iter().map(|app| {
                ApplicationInfo {
                    id: app.id.clone(),
                    name: app.name.clone(),
                }
            }));
        }
    }

    pub fn sync_processes(&mut self, host: &mut Host, snapshot: &Snapshot) {
        if snapshot.sequence != 0
            && host.has_grant(Capability::ProcessData)
            && self.processes.is_none_or(|(at, sequence)| {
                sequence != snapshot.sequence && at.elapsed() >= Duration::from_secs(1)
            })
        {
            self.processes = Some((Instant::now(), snapshot.sequence));
            let rows: Vec<_> = snapshot.processes.iter().map(process_info).collect();
            host.sync_processes(&rows);
        }
    }

    pub fn report_view(
        &mut self,
        host: &mut Host,
        snapshot: &Snapshot,
        workspace: &str,
        settings_open: bool,
        selected: Option<ProcessKey>,
    ) {
        let shown = if settings_open { "settings" } else { workspace };
        if shown != self.view {
            self.view = shown.into();
            host.broadcast(&Event::View { view: shown.into() });
        }
        if self.selection != Some(selected) {
            self.selection = Some(selected);
            let process = selected
                .and_then(|key| snapshot.processes.iter().find(|row| row.key == key))
                .map(process_info);
            host.broadcast(&Event::Select {
                view: workspace.into(),
                process,
            });
        }
    }
}

fn process_info(process: &ProcessRow) -> ProcessInfo {
    ProcessInfo {
        process: ProcessRef {
            pid: process.key.pid,
            start: process.key.start_time,
        },
        name: process.name.chars().take(256).collect(),
        executable: process
            .executable
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned()),
    }
}
