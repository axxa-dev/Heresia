use super::*;
use crate::config::ProcessMetric;
use heresia_core::{DetailKind, ProcessDetails, ProcessRow, performance::Sample};

/// The tabs of a process's Properties panel. `Overview` carries everything about the process
/// itself; the others read one heavy listing each, only while they are open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Overview,
    Modules,
    Threads,
    Handles,
    /// A tab contributed by a plugin; which one is `State::plugin_tab`.
    Plugin,
}
impl Tab {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Modules => "Modules",
            Self::Threads => "Threads",
            Self::Handles => "Handles",
            Self::Plugin => "Plugin",
        }
    }
    fn kind(self) -> Option<DetailKind> {
        match self {
            Self::Overview => Some(DetailKind::General),
            Self::Modules => Some(DetailKind::Modules),
            Self::Threads => Some(DetailKind::Threads),
            Self::Handles => Some(DetailKind::Handles),
            _ => None,
        }
    }
}

/// What the Properties panel shows: a process, a service or a container.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Subject {
    Process { key: ProcessKey },
    Service { id: heresia_core::ServiceId },
    Container { id: String },
}
#[derive(Clone, Copy)]
struct QuickSample {
    time_millis: u64,
    values: [Option<f64>; ProcessMetric::ALL.len()],
}

impl QuickSample {
    fn measure(snapshot: &Snapshot, row: &ProcessRow) -> Self {
        Self {
            time_millis: snapshot.unix_millis,
            values: [
                snapshot.cpu_ready.then_some(f64::from(row.cpu_percent)),
                row.memory_bytes.map(|bytes| bytes as f64),
                row.gpu.percent.map(f64::from),
                row.gpu.memory_bytes.map(|bytes| bytes as f64),
                row.thread_count.map(f64::from),
                snapshot
                    .process_interval_millis()
                    .filter(|&interval| interval != 0)
                    .zip(row.read_bytes.zip(row.write_bytes))
                    .map(|(interval, (read, write))| {
                        read.saturating_add(write) as f64 * 1000. / interval as f64
                    }),
            ],
        }
    }
}

struct QuickHistory {
    key: ProcessKey,
    sequence: u64,
    source_time: u64,
    samples: VecDeque<QuickSample>,
}

pub(crate) struct State {
    pub tab: Tab,
    pub query: Option<(ProcessKey, DetailKind)>,
    pub result: Option<Result<ProcessDetails, String>>,
    pub general: Option<(ProcessKey, heresia_core::ProcessGeneral)>,
    pub copy_requested: Option<ProcessKey>,
    pub clipboard: Option<String>,
    /// `plugin:<id>/<item>` of the selected plugin tab.
    pub plugin_tab: Option<String>,
    quick: Option<QuickHistory>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            tab: Tab::Overview,
            query: None,
            result: None,
            general: None,
            copy_requested: None,
            clipboard: None,
            plugin_tab: None,
            quick: None,
        }
    }
}

impl State {
    /// Keep the shown process's recent readings for the Overview graphs. Only the panel's
    /// process is kept, whichever tab is open, so the graphs survive switching tabs.
    pub(crate) fn record_resources(&mut self, snapshot: &Snapshot, key: Option<ProcessKey>) {
        let Some(key) = key else {
            self.quick = None;
            return;
        };
        if self
            .quick
            .as_ref()
            .is_some_and(|history| history.key == key && history.sequence == snapshot.sequence)
        {
            return;
        }
        let Some(row) = snapshot.processes.iter().find(|row| row.key == key) else {
            self.quick = None;
            return;
        };
        const MAX_SAMPLES: usize = 60;
        let history = self.quick.get_or_insert_with(|| QuickHistory {
            key,
            sequence: snapshot.sequence,
            source_time: snapshot.unix_millis,
            samples: VecDeque::with_capacity(MAX_SAMPLES),
        });
        if history.key != key || history.source_time > snapshot.unix_millis {
            history.samples.clear();
        }
        history.key = key;
        history.sequence = snapshot.sequence;
        history.source_time = snapshot.unix_millis;
        if history.samples.len() == MAX_SAMPLES {
            history.samples.pop_front();
        }
        let mut sample = QuickSample::measure(snapshot, row);
        if let Some(previous) = history.samples.back() {
            sample.time_millis = sample
                .time_millis
                .max(previous.time_millis.saturating_add(1));
        }
        history.samples.push_back(sample);
    }

    pub(crate) fn quick_history(&self, key: ProcessKey, metric: ProcessMetric) -> Vec<Sample> {
        self.quick
            .as_ref()
            .filter(|history| history.key == key)
            .into_iter()
            .flat_map(|history| &history.samples)
            .map(|sample| Sample {
                time_millis: sample.time_millis,
                value: sample.values[metric as usize],
            })
            .collect()
    }

    pub(crate) fn quick_value(
        snapshot: &Snapshot,
        row: &ProcessRow,
        metric: ProcessMetric,
    ) -> Option<f64> {
        QuickSample::measure(snapshot, row).values[metric as usize]
    }
}

impl Workbench {
    /// Dismiss the panel. The row stays selected.
    pub(crate) fn close_inspector(&mut self) {
        self.inspector_suppressed = true;
    }

    /// The subject whose Properties panel is open. It belongs to the list it was opened
    /// from: the process list, the service list or the container list.
    pub(crate) fn subject(&self) -> Option<Subject> {
        if let Some(row) = self.container_subject() {
            return Some(Subject::Container { id: row.id.clone() });
        }
        if self.config.last_workspace == Workspace::Services
            && !self.settings_open
            && self.service_state.open
            && let Some(name) = &self.service_state.selected
        {
            return Some(Subject::Service {
                id: heresia_core::ServiceId {
                    scope: self.service_state.scope(),
                    name: name.clone(),
                },
            });
        }
        self.selected
            .filter(|_| {
                self.config.last_workspace == Workspace::Processes
                    && !self.settings_open
                    && self.config.show_details
                    && !self.inspector_suppressed
            })
            .map(|key| Subject::Process { key })
    }

    /// Dismiss the open panel, whichever subject it shows.
    pub(crate) fn close_overlay(&mut self) {
        match self.subject() {
            Some(Subject::Service { .. }) => self.close_service_overlay(),
            Some(Subject::Container { .. }) => self.close_container_overlay(),
            _ => self.close_inspector(),
        }
    }

    /// The tab a process opens on: the one in use while the panel is already open (it follows
    /// the selection), else the Overview.
    pub(crate) fn opening_tab(&self) -> Tab {
        if matches!(self.subject(), Some(Subject::Process { .. })) {
            self.details.tab
        } else {
            Tab::Overview
        }
    }

    /// A click on a process row. It selects; it opens Properties only when the user asked
    /// for that, when the panel is already open (then it follows the selection), or on a
    /// second click in quick succession.
    pub(crate) fn select_process_row(
        &mut self,
        ctx: &impl UiEffects,
        key: ProcessKey,
        second_click: bool,
    ) {
        self.selected_app = None;
        let open =
            self.config.show_details && !self.inspector_suppressed && self.selected.is_some();
        if second_click || open || self.config.quick_view_on_select {
            self.open_inspector(ctx, key, self.opening_tab(), false);
        } else {
            self.selected = Some(key);
            self.inspector_suppressed = true;
            ctx.request_repaint();
        }
    }
    pub(crate) fn open_inspector(
        &mut self,
        ctx: &impl UiEffects,
        key: ProcessKey,
        tab: Tab,
        refresh: bool,
    ) {
        let changed = self.selected != Some(key)
            || self.details.tab != tab
            || !self.config.show_details
            || self.inspector_suppressed;
        self.selected = Some(key);
        self.config.show_details = true;
        self.inspector_suppressed = false;
        self.details.tab = tab;
        if self.config.last_workspace == Workspace::Processes {
            self.details.record_resources(&self.snapshot, Some(key));
        }
        if changed || refresh {
            self.details.query = None;
            self.details.result = None;
        }
        if refresh {
            self.details.general = None;
            self.status = "Reading process properties…".into();
        }
        ctx.request_repaint();
    }
    pub(crate) fn copy_process_command_line(&mut self, ui: &impl UiEffects, key: ProcessKey) {
        if self.demo {
            return;
        }
        if let Some(text) = self
            .details
            .general
            .as_ref()
            .filter(|(known, _)| *known == key)
            .and_then(|(_, info)| info.command_line.as_ref())
            .filter(|text| !text.is_empty())
        {
            ui.copy_text(text.clone());
            return;
        }
        if self.details.copy_requested.is_some() {
            return;
        }
        let accepted = self.detail_jobs.as_ref().is_some_and(|client| {
            client
                .sender
                .try_send(Request::ProcessDetails(key, DetailKind::General))
                .is_ok()
        });
        if accepted {
            self.details.copy_requested = Some(key);
        } else {
            self.status =
                "Could not read the command line. Retry when the metadata worker is available."
                    .into();
        }
    }

    pub(crate) fn accept_process_details(
        &mut self,
        key: ProcessKey,
        kind: DetailKind,
        result: Result<ProcessDetails, String>,
    ) {
        let general = result.as_ref().ok().and_then(|info| info.general.as_ref());
        if kind == DetailKind::General && self.details.copy_requested == Some(key) {
            self.details.copy_requested = None;
            self.details.clipboard = general
                .and_then(|info| info.command_line.as_ref())
                .filter(|text| !text.is_empty())
                .cloned();
            if self.details.clipboard.is_none() {
                self.status = "The process has no accessible command line.".into();
            }
        }
        if self.selected == Some(key) && self.details.query == Some((key, kind)) {
            if let Some(general) = general {
                self.details.general = Some((key, general.clone()));
            }
            self.details.result = Some(result);
        }
    }

    pub(crate) fn process_detail_tick(&mut self, ui: &impl UiEffects, key: ProcessKey) {
        let Some(kind) = self.details.tab.kind() else {
            return;
        };
        if self.details.query == Some((key, kind)) {
            return;
        }
        if self.demo {
            self.details.query = Some((key, kind));
            let result = self
                .snapshot
                .processes
                .iter()
                .find(|row| row.key == key)
                .map(|row| demo::process_detail(row, kind))
                .ok_or_else(|| "The example process is no longer available.".to_owned());
            self.accept_process_details(key, kind, result);
            ui.request_repaint();
            return;
        }
        if let Some(client) = &self.detail_jobs {
            match client.sender.try_send(Request::ProcessDetails(key, kind)) {
                Ok(()) => {
                    self.details.query = Some((key, kind));
                    self.details.result = None;
                }
                Err(std::sync::mpsc::TrySendError::Full(_)) => {
                    ui.request_repaint_after(Duration::from_millis(50));
                }
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                    self.details.query = Some((key, kind));
                    self.details.result = Some(Err("The details worker is unavailable.".into()));
                }
            }
        } else {
            self.details.query = Some((key, kind));
            self.details.result = Some(Err(
                "Process details are unavailable in this session.".into()
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::view::process_uptime;

    #[test]
    fn uptime_uses_sample_clock_and_rejects_unknown_or_future_start() {
        assert_eq!(
            process_uptime(100, 90_161_000).as_deref(),
            Some("1d 01:01:01")
        );
        assert_eq!(process_uptime(100, 100_000).as_deref(), Some("0d 00:00:00"));
        assert_eq!(process_uptime(0, 100_000), None);
        assert_eq!(process_uptime(101, 100_000), None);
    }
}
