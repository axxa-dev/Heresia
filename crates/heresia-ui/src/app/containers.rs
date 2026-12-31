use super::*;
use crate::locale::{t, tr};
pub(crate) use heresia_app::desktop::containers::{Action, Detail, ResultData, Task};
use heresia_core::containers::Container;
#[cfg(test)]
use heresia_core::containers::{self, Inventory};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Filter {
    #[default]
    All,
    Docker,
    Podman,
}

impl Filter {
    pub const ALL: [Self; 3] = [Self::All, Self::Docker, Self::Podman];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => t!("All"),
            Self::Docker => t!("Docker"),
            Self::Podman => t!("Podman"),
        }
    }

    pub fn matches(self, row: &Container) -> bool {
        self == Self::All || row.engine.kind == self.label()
    }
}

/// A tab of a container's Properties.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    #[default]
    Overview,
    Processes,
    Resources,
}

impl Tab {
    pub(crate) const ALL: [Self; 3] = [Self::Overview, Self::Processes, Self::Resources];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Overview => t!("Overview"),
            Self::Processes => t!("Processes"),
            Self::Resources => t!("Resources"),
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    pub filter: Filter,
    /// The tab the Properties of a container show.
    pub(crate) tab: Tab,
    pub(crate) grid: InventoryView,
    pub rows: Vec<Container>,
    pub connected: std::collections::BTreeSet<&'static str>,
    pub selected: Option<String>,
    pub detail: Option<Box<Detail>>,
    pub pending: Option<(Container, Action)>,
    pub busy: bool,
    pub truncated: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    last_inventory: Option<Instant>,
    detail_dirty: bool,
}

impl State {
    pub fn selected(&self) -> Option<&Container> {
        self.selected.as_deref().and_then(|id| {
            self.rows.iter().find(|row| {
                row.id == id && self.filter.matches(row) && self.grid.matches(&row.state)
            })
        })
    }

    pub fn select(&mut self, id: &str) {
        if self.selected.as_deref() != Some(id) {
            self.detail = None;
        }
        self.selected = Some(id.to_owned());
        self.detail_dirty = true;
    }

    pub fn refresh(&mut self) {
        self.last_inventory = None;
    }

    /// Read the selected container's details again, with the inventory.
    pub(crate) fn refresh_detail(&mut self) {
        self.refresh();
        self.detail_dirty = true;
    }
}

impl Workbench {
    /// The container whose Properties are open: the selected one, on the Containers page, while it passes the
    /// engine, state and search filters.
    pub(crate) fn container_subject(&self) -> Option<&Container> {
        if self.config.last_workspace != Workspace::Containers || self.settings_open {
            return None;
        }
        let query = self
            .search_query(&super::contextual_search::Scope::Containers)
            .trim()
            .to_lowercase();
        self.containers.selected().filter(|row| {
            [&*row.name, &*row.image, row.engine.kind, &*row.state]
                .into_iter()
                .any(|value| super::contextual_search::matches_text(value, &query))
        })
    }

    /// Dismiss a container's Properties: the selection goes with them, as it opened them.
    pub(crate) fn close_container_overlay(&mut self) {
        self.containers.selected = None;
        self.containers.detail = None;
    }

    /// Ask to run a lifecycle action on a container; the confirmation dialog does the rest.
    pub(crate) fn request_container_action(&mut self, id: &str, action: Action) {
        if self.demo || self.containers.busy {
            return;
        }
        if let Some(row) = self.containers.rows.iter().find(|row| row.id == id)
            && action.allowed(row)
        {
            self.containers.pending = Some((row.clone(), action));
        }
    }

    pub(crate) fn set_container_endpoint(&mut self, endpoint: String) {
        if self.config.containers.endpoint == endpoint {
            return;
        }
        self.config.containers.endpoint = endpoint;
        if !self.demo {
            let state = &mut self.containers;
            *state = State {
                filter: state.filter,
                grid: std::mem::take(&mut state.grid),
                busy: state.busy,
                ..State::default()
            };
        }
    }

    pub(crate) fn container_tick(&mut self, ui: &impl UiEffects) {
        if self.demo {
            if self.containers.detail_dirty {
                self.containers.detail = self
                    .containers
                    .selected()
                    .map(super::demo::container_detail);
                self.containers.detail_dirty = false;
            }
            return;
        }
        if self.drain_replies(
            |app| app.container_jobs.as_ref(),
            |app, reply| {
                if let Reply::Containers(reply) = reply {
                    app.accept_containers(reply);
                }
            },
            |app| {
                app.container_jobs = None;
                app.containers.busy = false;
            },
        ) {
            ui.request_repaint();
        }
        if self.settings_open
            || self.config.last_workspace != Workspace::Containers
            || self.containers.busy
            || self.containers.pending.is_some()
        {
            return;
        }
        if self.container_jobs.is_none() {
            self.containers
                .error
                .get_or_insert_with(|| t!("The local container worker is unavailable.").into());
            return;
        }
        let period = Duration::from_secs(3);
        if self
            .containers
            .last_inventory
            .is_none_or(|at| at.elapsed() >= period)
        {
            self.send_container(Task::Inventory(self.config.containers.endpoint.clone()));
        } else if self.containers.detail_dirty
            && let Some(row) = self.containers.selected().cloned()
            && self.send_container(Task::Detail(row))
        {
            self.containers.detail_dirty = false;
        }
        if !self.containers.busy
            && let Some(at) = self.containers.last_inventory
        {
            ui.request_repaint_after(period.saturating_sub(at.elapsed()));
        }
    }

    fn accept_containers(&mut self, reply: ResultData) {
        let state = &mut self.containers;
        state.busy = false;
        match reply {
            ResultData::Inventory { endpoint, result } => {
                if endpoint != self.config.containers.endpoint {
                    return;
                }
                state.last_inventory = Some(Instant::now());
                match result {
                    Ok(inventory) => {
                        state.rows = inventory.rows;
                        state.truncated = inventory.truncated;
                        state.connected = inventory.connected;
                        state.error = None;
                        if state.selected().is_some() {
                            state.detail_dirty = true;
                        } else {
                            state.selected = None;
                            state.detail = None;
                        }
                    }
                    Err(error) => {
                        state.rows.clear();
                        state.connected.clear();
                        state.detail = None;
                        state.selected = None;
                        state.error = Some(container_error(&error).into());
                    }
                }
            }
            ResultData::Detail(id, detail) => {
                if state.selected.as_deref() == Some(&id) {
                    state.detail = Some(detail);
                }
            }
            ResultData::Control(action, result) => {
                let succeeded = result.is_ok();
                state.notice = Some(match result {
                    Ok(()) => t!("{action} request completed.", action = tr(action.label())),
                    Err(error) => container_error(&error).into(),
                });
                state.refresh();
                self.report_control(crate::diagnostics::trail::Event::ContainerControlFinished(
                    succeeded,
                ));
            }
        }
    }

    fn send_container(&mut self, task: Task) -> bool {
        if self
            .container_jobs
            .as_ref()
            .is_some_and(|client| client.sender.try_send(Request::Containers(task)).is_ok())
        {
            self.containers.busy = true;
            true
        } else {
            self.containers.notice =
                Some(t!("The local container worker is unavailable. Refresh to retry.").into());
            false
        }
    }

    pub(crate) fn confirm_container(&mut self, approve: bool) {
        if let Some((row, action)) = self.containers.pending.take()
            && approve
            && !self.demo
            && self.containers.rows.iter().any(|current| {
                current.id == row.id && current.engine == row.engine && action.allowed(current)
            })
        {
            self.send_container(Task::Control(row, action));
        }
    }
}

pub(crate) fn container_error(error: &str) -> &'static str {
    match error {
        "local_engine_unavailable" => t!("No local Docker or Podman engine is reachable."),
        "engine_http_401" | "engine_http_403" => {
            t!("The engine denied access. No permissions were changed.")
        }
        "engine_http_404" => t!("The container no longer exists."),
        "unsupported_engine_api" => {
            t!("The local engine does not provide a supported Docker-compatible API.")
        }
        "control_outcome_unknown" => {
            t!("The engine did not confirm the operation. Refresh to check its current state.")
        }
        _ => t!("The local engine could not complete the request."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{TryRecvError, sync_channel};

    fn workbench() -> Workbench {
        Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services::default(),
            None,
        )
    }

    fn listed_container() -> Container {
        Container {
            id: "a".repeat(64),
            name: "fixture".into(),
            image: "fixture-image".into(),
            state: "running".into(),
            status: "Up".into(),
            engine: containers::Engine {
                kind: "Docker",
                endpoint: "/tmp/fixture.sock".into(),
            },
        }
    }

    #[test]
    fn confirmation_requires_the_exact_listed_container_and_engine() {
        let mut app = workbench();
        let listed = listed_container();
        app.containers.rows.push(listed.clone());
        let (sender, requests) = sync_channel(1);
        let (_complete, replies) = sync_channel(1);
        app.container_jobs = Some(crate::jobs::Client { sender, replies });
        let mut wrong_engine = listed.clone();
        wrong_engine.engine.endpoint = "/tmp/other.sock".into();

        for unlisted in [
            Container {
                id: "abc".into(),
                ..listed.clone()
            },
            Container {
                id: "b".repeat(64),
                ..listed.clone()
            },
            wrong_engine,
        ] {
            app.containers.pending = Some((unlisted, Action::Stop));
            app.confirm_container(true);
            assert!(matches!(requests.try_recv(), Err(TryRecvError::Empty)));
        }

        app.containers.pending = Some((listed.clone(), Action::Stop));
        app.confirm_container(true);
        assert!(matches!(
            requests.try_recv(),
            Ok(Request::Containers(Task::Control(row, Action::Stop))) if row == listed
        ));
    }

    #[test]
    fn changing_socket_discards_pending_control_and_late_inventory() {
        let mut app = workbench();
        let listed = listed_container();
        app.containers.rows.push(listed.clone());
        app.containers.pending = Some((listed.clone(), Action::Stop));
        app.containers.busy = true;
        let previous = app.config.containers.endpoint.clone();

        app.set_container_endpoint("/tmp/new-engine.sock".into());
        assert!(app.containers.pending.is_none());
        assert!(app.containers.rows.is_empty());
        assert!(app.containers.busy);

        app.accept_containers(ResultData::Inventory {
            endpoint: previous,
            result: Ok(Inventory {
                rows: vec![listed],
                ..Inventory::default()
            }),
        });
        assert!(app.containers.rows.is_empty());
        assert!(app.containers.last_inventory.is_none());
        assert!(!app.containers.busy);
    }
}
