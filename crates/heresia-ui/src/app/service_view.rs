use super::*;
use heresia_core::{ServiceAction, ServiceId, ServiceRow, ServiceScope};

/// Stopping, restarting or disabling can interrupt the machine; starting is reversible.
fn needs_confirmation(action: ServiceAction) -> bool {
    matches!(
        action,
        ServiceAction::Stop | ServiceAction::Restart | ServiceAction::Disable
    )
}

/// The tabs of a service's Properties panel.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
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
            Self::Overview => "Overview",
            Self::Processes => "Processes",
            Self::Resources => "Resources",
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    scope: ServiceScope,
    pub(crate) result: Option<Result<Vec<ServiceRow>, String>>,
    pub(crate) pending: Option<ServiceScope>,
    refreshed: Option<Instant>,
    pub(crate) search: String,
    /// The selected row, by name within the current scope.
    pub(crate) selected: Option<String>,
    /// The Properties panel is open for the selected row.
    pub(crate) open: bool,
    pub(crate) tab: Tab,
    /// The row menu: its service and where the pointer was.
    pub(crate) menu: Option<(ServiceId, [f32; 2])>,
    /// Scroll the list to this row; the number tells repeated requests apart.
    pub(crate) reveal: Option<(String, u64)>,
    reveals: u64,
    pub(crate) collapsed: bool,
    pub(crate) grid: InventoryView,
    pub(crate) confirm: Option<(ServiceId, ServiceAction)>,
}

impl State {
    pub(crate) fn confirming(&self) -> bool {
        self.confirm.is_some()
    }
    pub(crate) fn scope(&self) -> ServiceScope {
        self.scope
    }
    pub(crate) fn set_scope(&mut self, scope: ServiceScope) {
        if self.scope != scope {
            self.scope = scope;
            self.result = None;
            self.refreshed = None;
            self.selected = None;
            self.open = false;
            self.menu = None;
            self.collapsed = false;
        }
    }
    pub(crate) fn refresh(&mut self) {
        self.refreshed = None;
    }
    pub(crate) fn unavailable(&mut self) {
        self.pending = None;
        self.refreshed = Some(Instant::now());
        self.result = Some(Err(
            "Service worker is unavailable. Restart the application to reconnect.".into(),
        ));
    }
    pub(crate) fn accept(&mut self, scope: ServiceScope, result: Result<Vec<ServiceRow>, String>) {
        self.pending = None;
        if self.scope == scope {
            self.result = Some(result);
            self.refreshed = Some(Instant::now());
        }
    }

    /// The listed row of a service in the current scope.
    pub(crate) fn row(&self, id: &ServiceId) -> Option<&ServiceRow> {
        if id.scope != self.scope {
            return None;
        }
        self.result
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .find(|row| row.name == id.name)
    }
}

impl Workbench {
    /// Apply an action to one service through the service manager, asking first where it can
    /// interrupt the machine. Used by the Services list and by the menus of processes and
    /// applications that run services.
    pub(crate) fn control_service(&mut self, id: ServiceId, action: ServiceAction) {
        if self.demo {
            return;
        }
        if needs_confirmation(action) {
            self.service_state.confirm = Some((id, action));
        } else {
            self.send(Request::ControlService {
                scope: id.scope,
                name: id.name,
                action,
            });
        }
    }

    pub(crate) fn resolve_service_confirmation(&mut self, confirmed: bool) {
        if let Some((id, action)) = self.service_state.confirm.take()
            && confirmed
        {
            self.send(Request::ControlService {
                scope: id.scope,
                name: id.name,
                action,
            });
        }
    }

    /// A click on a service row: it selects and opens Properties.
    pub(crate) fn select_service(&mut self, name: String) {
        self.service_state.selected = Some(name);
        self.service_state.open = true;
        self.service_state.menu = None;
    }

    /// Open the row menu of a service where the pointer was.
    pub(crate) fn open_service_menu(&mut self, id: ServiceId, position: [f32; 2]) {
        self.process_menu = None;
        self.service_state.menu = Some((id, position));
    }

    /// Show a service: the Services workspace with the service selected, scrolled into view,
    /// and its Properties panel open.
    pub(crate) fn open_service(&mut self, ctx: &impl UiEffects, id: ServiceId) {
        self.process_menu = None;
        if self.config.last_workspace != Workspace::Services || self.settings_open {
            self.switch_workspace(ctx, Workspace::Services);
        }
        self.service_state.set_scope(id.scope);
        self.service_state.menu = None;
        self.service_state.open = true;
        self.service_state.reveals += 1;
        self.service_state.reveal = Some((id.name.clone(), self.service_state.reveals));
        self.service_state.selected = Some(id.name);
        ctx.request_repaint();
    }

    /// Close the panel. The row stays selected.
    pub(crate) fn close_service_overlay(&mut self) {
        self.service_state.open = false;
    }

    pub(crate) fn service_tick(&mut self, ui: &impl UiEffects) {
        if self.demo {
            if self.service_state.refreshed.is_none() {
                let scope = self.service_state.scope();
                self.service_state.accept(scope, Ok(demo::services(scope)));
                ui.request_repaint();
            }
            return;
        }
        if self.jobs.is_none() && self.service_state.result.is_none() {
            self.service_state.unavailable();
        }
        if self.service_state.pending.is_none()
            && self
                .service_state
                .refreshed
                .is_none_or(|time| time.elapsed() >= Duration::from_secs(5))
            && let Some(client) = &self.jobs
        {
            let scope = self.service_state.scope;
            match client.sender.try_send(Request::Services(scope)) {
                Ok(()) => self.service_state.pending = Some(scope),
                Err(std::sync::mpsc::TrySendError::Full(_)) => {
                    ui.request_repaint_after(Duration::from_millis(50))
                }
                Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                    self.service_state.unavailable()
                }
            }
        }
        ui.request_repaint_after(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_manager_rejects_previous_scope_result() {
        let mut state = State {
            scope: ServiceScope::User,
            pending: Some(ServiceScope::System),
            ..State::default()
        };
        state.accept(ServiceScope::System, Ok(vec![]));
        assert!(state.pending.is_none());
        assert!(state.result.is_none());
        assert!(state.refreshed.is_none());
        state.accept(ServiceScope::User, Err("Unavailable".into()));
        assert!(matches!(state.result, Some(Err(_))));
        assert!(state.refreshed.is_some());
    }
}
