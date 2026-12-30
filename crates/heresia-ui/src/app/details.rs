use super::*;
use crate::locale::t;
use heresia_core::{DetailKind, ProcessDetails};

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
            Self::Overview => t!("Overview"),
            Self::Modules => t!("Modules"),
            Self::Threads => t!("Threads"),
            Self::Handles => t!("Handles"),
            Self::Plugin => t!("Plugin"),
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
pub(crate) struct State {
    pub tab: Tab,
    pub query: Option<(ProcessKey, DetailKind)>,
    pub result: Option<Result<ProcessDetails, String>>,
    pub general: Option<(ProcessKey, heresia_core::ProcessGeneral)>,
    pub copy_requested: Option<ProcessKey>,
    pub clipboard: Option<String>,
    /// `plugin:<id>/<item>` of the selected plugin tab.
    pub plugin_tab: Option<String>,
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
        }
    }
}

impl Workbench {
    /// Whose recent readings are kept: everyone while a column of the process list draws its values as a
    /// graph, else only the process whose Properties are open, whichever tab they show.
    pub(crate) fn history_kept(&self) -> heresia_core::history::Keep {
        use heresia_core::history::Keep;
        if self.process_graphs_shown() {
            Keep::Everyone
        } else {
            Keep::Only(self.selected.filter(|_| {
                self.config.last_workspace == Workspace::Processes
                    && self.config.show_details
                    && !self.inspector_suppressed
            }))
        }
    }

    /// Whether a visible column of the process list draws its values as a graph.
    pub(crate) fn process_graphs_shown(&self) -> bool {
        self.config.process_graph_columns.iter().any(|&metric| {
            self.config
                .process_column_visible(crate::config::process_metric_column(metric))
        })
    }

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
            // The panel's graphs start with the sample in hand.
            let keep = self.history_kept();
            self.recent.record(&self.snapshot, keep);
        }
        if changed || refresh {
            self.details.query = None;
            self.details.result = None;
        }
        if refresh {
            self.details.general = None;
            self.status = t!("Reading process properties…").into();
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
                t!("Could not read the command line. Retry when the metadata worker is available.")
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
                self.status = t!("The process has no accessible command line.").into();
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
                .ok_or_else(|| t!("The example process is no longer available.").to_owned());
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
                    self.details.result =
                        Some(Err(t!("The details worker is unavailable.").into()));
                }
            }
        } else {
            self.details.query = Some((key, kind));
            self.details.result = Some(Err(
                t!("Process details are unavailable in this session.").into()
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
