use super::*;
use crate::locale::t;

impl Workbench {
    pub(crate) fn switch_workspace(&mut self, ctx: &impl UiEffects, workspace: Workspace) {
        if workspace != Workspace::Resources && self.edit_devices {
            self.finish_performance_edit(ctx);
        }
        self.close_settings(ctx);
        ctx.request_repaint();
        self.process_menu = None;
        self.app_menu = None;
        self.service_state.menu = None;
        ctx.close_popups();
        let from = self.config.last_workspace;
        if workspace == Workspace::Resources && from != Workspace::Resources {
            // The hardware selector is the Performance page's own: it is open every time the page is opened.
            self.device_sidebar = Some(true);
        } else if workspace != Workspace::Resources && from == Workspace::Resources {
            // Beside another page it is an extra, open there only if it was left open there.
            self.device_sidebar = self.config.hardware_panel_open;
        }
        match workspace {
            Workspace::Installed => self.installed.last = true,
            Workspace::Processes => self.installed.last = false,
            _ => {}
        }
        if self.config.last_workspace != workspace || workspace == Workspace::PluginView {
            self.config.last_workspace = workspace;
            self.debug_trail
                .record(crate::diagnostics::trail::Event::WorkspaceChanged(
                    workspace,
                ));
            self.pending_workspace = Some(workspace);
            self.persist_workspace(ctx);
        }
    }

    pub(crate) fn open_settings(&mut self, ctx: &impl UiEffects) {
        ctx.request_repaint();
        self.process_menu = None;
        ctx.close_popups();
        self.settings_open = true;
    }

    pub(crate) fn close_settings(&mut self, ctx: &impl UiEffects) {
        self.settings_open = false;
        self.distribution.selected_entry = None;
        self.recording_shortcut = None;
        self.process_menu = None;
        ctx.close_popups();
        ctx.request_repaint();
        ctx.clear_scale_edit();
    }

    pub(crate) fn move_workspace_tab(
        &mut self,
        ctx: &impl UiEffects,
        source: &layout::Id<Workspace>,
        target: &layout::Id<Workspace>,
    ) {
        let live = self
            .plugin_workspaces()
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        if !layout::move_to(
            &mut self.config.tab_order,
            &mut self.config.plugin_tab_slots,
            None,
            live,
            source,
            target,
        ) {
            return;
        }
        self.pending_workspace = Some(self.config.last_workspace);
        self.persist_workspace(ctx);
    }

    pub(crate) fn persist_workspace(&mut self, ctx: &impl UiEffects) {
        let Some(workspace) = self.pending_workspace else {
            return;
        };
        if self.demo {
            return;
        }
        let request = Request::SaveNavigation(
            workspace,
            self.config.tab_order.clone(),
            self.config.plugin_tab_slots.clone(),
            self.config_path.clone(),
        );
        let Some(client) = &self.settings_jobs else {
            self.pending_workspace = None;
            self.status =
                t!("Could not save workspace settings: settings worker unavailable.").into();
            return;
        };
        match client.sender.try_send(request) {
            Ok(()) => {
                self.pending_workspace = None;
                self.workspace_saves += 1;
            }
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                self.pending_workspace = None;
                self.status =
                    t!("Could not save workspace settings: settings worker unavailable.").into();
            }
        }
    }
}
