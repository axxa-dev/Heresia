//! Toolkit-independent host state, placement, plugin events and user actions.
use super::*;
use crate::locale::t;
use crate::plugin_host;
pub(crate) use crate::plugin_host::Trigger;
use crate::plugin_host::WindowUpdate;
#[cfg(test)]
use crate::plugin_host::{PendingConfirm, PluginState, SettingSource};
#[cfg(test)]
use heresia_api::api::Event;
use heresia_api::{
    api::{Placement, SearchEffect},
    layout::{Attached, Attachment, Side},
};
use heresia_app::desktop::extensions::Intent;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(PartialEq)]
pub(crate) struct PluginColumn {
    pub plugin: String,
    pub item: String,
    pub title: String,
    pub width: f32,
}

impl PluginColumn {
    pub(crate) fn reference(&self) -> String {
        plugin_host::reference(&self.plugin, &self.item)
    }
}

#[derive(Default)]
pub(crate) struct State {
    #[cfg(test)]
    started: bool,
    #[cfg(test)]
    initial_catalog: bool,
    #[cfg(test)]
    pub confirm: Option<PendingConfirm>,
    #[cfg(test)]
    confirm_search_effect: Option<SearchEffect>,
    pub search_effect: Option<(SearchEffect, Instant)>,
    #[cfg(test)]
    pub(super) settings: plugin_host::Settings,
    #[cfg(test)]
    inventory: plugin_host::Inventory,
    #[cfg(test)]
    panels_sent: BTreeMap<(String, String), Vec<heresia_api::api::PanelPlacement>>,
    #[cfg(test)]
    attached_sent: BTreeMap<(String, String), Option<Attached>>,
}

/// Built-in views by their API names.
pub(crate) fn view_name(workspace: Workspace, plugin_view: Option<&str>) -> String {
    match workspace {
        Workspace::Resources => "performance".into(),
        Workspace::Services => "services".into(),
        Workspace::Containers => "containers".into(),
        Workspace::PluginView => plugin_view.unwrap_or("apps").into(),
        Workspace::Processes | Workspace::Inspect | Workspace::Plugins => "apps".into(),
        Workspace::Device => "performance".into(),
        // The other half of the same page.
        Workspace::Installed => "apps".into(),
    }
}

impl Workbench {
    pub(crate) fn plugin_settings_values(&self, id: &str) -> BTreeMap<String, Value> {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            return self
                .plugins
                .package(id)
                .map(|package| {
                    self.plugin_ui
                        .settings
                        .values(package, self.config.plugins.get(id))
                })
                .unwrap_or_default();
        }
        self.owner_settings(id)
    }

    #[cfg(test)]
    pub(crate) fn approved(&self, id: &str) -> bool {
        self.plugins.approved(id, self.config.plugins.get(id))
    }

    pub(crate) fn plugin_start_pending(&self, id: &str) -> bool {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            return self.plugin_ui.settings.loading(id)
                || self.plugins.state(id) == PluginState::Starting;
        }
        self.plugin_loading(id)
    }

    #[cfg(test)]
    pub(crate) fn start_plugin(&mut self, id: &str) {
        if let Err(error) = self.request_plugin_start(id, false) {
            self.plugins.fail(id, error);
        }
    }

    pub(crate) fn request_plugin_start(&mut self, id: &str, restart: bool) -> Result<(), String> {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            let approval = self
                .config
                .plugins
                .get(id)
                .filter(|_| !self.plugin_permission_save_pending(id));
            return self
                .plugin_ui
                .settings
                .start(&mut self.plugins, id, approval, restart);
        }
        self.send_extension(Intent::Start {
            id: id.into(),
            restart,
        })
    }

    #[cfg(test)]
    pub(crate) fn plugin_lifecycle_updates(&mut self) -> plugin_host::Updates {
        let settings = &self.plugin_ui.settings;
        let updates = self.plugins.poll(&self.config.plugins, |package, saved| {
            settings.values(package, Some(saved))
        });
        if !updates.started.is_empty() {
            self.plugin_ui.inventory.worker_started();
            self.plugin_ui
                .panels_sent
                .retain(|(plugin, _), _| !updates.started.contains(plugin));
        }
        updates
    }

    #[cfg(test)]
    pub(crate) fn forget_plugin_start(&mut self, id: &str) {
        self.plugin_ui.settings.cancel_start(id);
    }

    pub(crate) fn set_plugin_enabled(&mut self, id: &str, revision: &str, enabled: bool) {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            if enabled {
                if let Some((package, saved)) = self
                    .plugins
                    .package(id)
                    .zip(self.config.plugins.get_mut(id))
                    && package.digest == revision
                    && package.reviewed(saved)
                {
                    saved.enabled = true;
                    self.start_plugin(id);
                }
            } else {
                self.config.plugins.entry(id.into()).or_default().enabled = false;
                self.forget_plugin_start(id);
                self.plugins.stop(id, false);
                self.plugins.clear_failure(id);
                self.leave_plugin_workspace(id);
            }
            return;
        }
        if let Err(error) = self.send_extension(Intent::Enable {
            id: id.into(),
            revision: revision.into(),
            enabled,
        }) {
            self.status = error;
        }
    }

    pub(crate) fn leave_plugin_workspace(&mut self, id: &str) {
        if self.config.last_workspace == Workspace::PluginView
            && self
                .config
                .plugin_view
                .as_deref()
                .and_then(plugin_host::parse_reference)
                .is_some_and(|(plugin, _)| plugin == id)
        {
            self.config.last_workspace = Workspace::Processes;
            self.pending_workspace = Some(Workspace::Processes);
        }
    }

    fn selected_plugin_workspace(&self) -> Option<&heresia_api::api::Item> {
        let (plugin, item) = self
            .config
            .plugin_view
            .as_deref()
            .filter(|_| self.config.last_workspace == Workspace::PluginView)
            .and_then(plugin_host::parse_reference)?;
        self.extension_view()
            .item(plugin, item)
            .filter(|item| item.placement == Placement::Workspace)
    }

    fn leave_missing_plugin_workspace(&mut self, ctx: &impl UiEffects) {
        if self.config.last_workspace != Workspace::PluginView
            || self.selected_plugin_workspace().is_some()
        {
            return;
        }
        if self.settings_open {
            self.config.last_workspace = Workspace::Processes;
            self.pending_workspace = Some(Workspace::Processes);
            self.persist_workspace(ctx);
        } else {
            self.switch_workspace(ctx, Workspace::Processes);
        }
    }

    #[cfg(test)]
    pub(crate) fn start_initial_catalog(&mut self) {
        if !std::mem::take(&mut self.plugin_ui.initial_catalog) {
            return;
        }
        let ids: Vec<_> = self
            .config
            .plugins
            .iter()
            .filter(|(_, saved)| saved.enabled)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            if self.approved(&id) {
                self.start_plugin(&id);
            } else if self.plugins.package(&id).is_some() {
                self.plugins.fail(
                    &id,
                    "package or capability grant changed; re-approval required".into(),
                );
            }
        }
    }

    /// Dispatch admitted operations and sync current workbench state to live services.
    pub(crate) fn plugin_frame(&mut self, ctx: &impl UiEffects) {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            self.fixture_plugin_frame(ctx);
            return;
        }
        if self.config.last_workspace == Workspace::PluginView
            && !self
                .config
                .plugin_view
                .as_deref()
                .and_then(plugin_host::parse_reference)
                .is_some_and(|(owner, item)| {
                    !self.extensions_catalog_ready()
                        || self.plugin_discovering()
                        || self.plugin_start_pending(owner)
                        || self.extension_view().workspace_opted_in(owner, item)
                })
        {
            self.leave_missing_plugin_workspace(ctx);
        }
        self.publish_demand(ctx);
        self.present_to_owner();
        self.notification_clock(ctx);
    }

    #[cfg(test)]
    fn fixture_plugin_frame(&mut self, ctx: &impl UiEffects) {
        if !self.plugin_ui.started {
            self.plugin_ui.started = true;
            match self.plugins.discover() {
                Ok(()) => self.plugin_ui.initial_catalog = true,
                Err(error) => self.plugin_permissions.package_message = Some(Err(error)),
            }
        }
        self.receive_secrets();
        self.plugins.enforce_approvals(&self.config.plugins);
        if self.config.last_workspace == Workspace::PluginView
            && !self
                .config
                .plugin_view
                .as_deref()
                .and_then(plugin_host::parse_reference)
                .is_some_and(|(owner, item)| {
                    self.plugins.discovering()
                        || self.plugin_start_pending(owner)
                        || self.plugins.host.workspace_opted_in(owner, item)
                })
        {
            self.leave_missing_plugin_workspace(ctx);
        }
        // What is on screen decides what the sampler reads and what extensions are told; it
        // is published before the host delivers events so this frame's poll carries it.
        self.publish_demand(ctx);
        self.plugin_ui
            .inventory
            .sync_applications(&mut self.plugins.host, &self.snapshot);
        let had_plugin_workspace = self.selected_plugin_workspace().is_some();
        for update in self.plugins.poll_window_updates(
            &mut self.plugin_ui.settings,
            &mut self.config.plugins,
            &self.snapshot,
        ) {
            self.apply_plugin_update(ctx, update);
        }
        // A worker's first answer is what its start time is measured to.
        self.plugins.observe_answers();
        if self.plugins.host.workers().len() == 0 {
            self.notification_clock(ctx);
            return;
        }
        if had_plugin_workspace {
            self.leave_missing_plugin_workspace(ctx);
        }
        self.sync_extension_page();
        for notice in self.plugins.host.notices.drain(..) {
            self.notifications.post(
                notifications::Source::Extension {
                    id: notice.source,
                    generation: notice.generation,
                    label: notice.plugin,
                },
                notice.message,
                notice.severity,
                notice.lifetime,
                notice.reach,
                notice.at,
            );
        }
        self.notification_clock(ctx);
        self.plugin_ui
            .inventory
            .sync_processes(&mut self.plugins.host, &self.snapshot);
        let workspace = view_name(
            self.config.last_workspace,
            self.config.plugin_view.as_deref(),
        );
        self.plugin_ui.inventory.report_view(
            &mut self.plugins.host,
            &self.snapshot,
            &workspace,
            self.settings_open,
            self.selected,
        );
        self.report_panels();
    }

    #[cfg(test)]
    fn receive_secrets(&mut self) {
        let awaiting_save = &self.plugin_permissions.awaiting_save;
        if let Some(error) =
            self.plugin_ui
                .settings
                .poll(&mut self.plugins, &self.config.plugins, |id| {
                    awaiting_save.contains(id)
                })
        {
            self.status = error.into();
        }
    }

    /// Tells each plugin where its side panels are shown, when that changes.
    #[cfg(test)]
    fn report_panels(&mut self) {
        let mut shown: BTreeMap<(String, String), Vec<heresia_api::api::PanelPlacement>> =
            BTreeMap::new();
        // Resolved placements, so a panel that replaces Devices learns where it really is.
        let views: Vec<String> = self.config.side_panels.keys().cloned().collect();
        for view in views {
            for side in [Attachment::Left, Attachment::Right] {
                if let Some(panel) = self.side_panel_at(&view, side)
                    && let Some((plugin, item)) = plugin_host::parse_reference(&panel)
                {
                    shown
                        .entry((plugin.to_owned(), item.to_owned()))
                        .or_default()
                        .push(heresia_api::api::PanelPlacement {
                            view: view.clone(),
                            side,
                        });
                }
            }
        }
        let standing = self.beside.stands();
        for (reference, _, at) in self.attached_choices() {
            let Some((plugin, item)) = plugin_host::parse_reference(&reference) else {
                continue;
            };
            let at = at.filter(|_| standing);
            let key = (plugin.to_owned(), item.to_owned());
            if self.plugin_ui.attached_sent.get(&key) != Some(&at) {
                let told = Event::AttachedWindow {
                    item: item.into(),
                    at,
                };
                let _ = self.plugins.host.send_to(plugin, &told);
                self.plugin_ui.attached_sent.insert(key, at);
            }
        }
        for (plugin, item) in self
            .plugins
            .host
            .items(Placement::SidePanel)
            .iter()
            .map(|(p, i)| (p.to_string(), i.id.clone()))
            .collect::<Vec<_>>()
        {
            let now = shown
                .remove(&(plugin.clone(), item.clone()))
                .unwrap_or_default();
            let key = (plugin.clone(), item.clone());
            if self.plugin_ui.panels_sent.get(&key) != Some(&now) {
                let _ = self.plugins.host.send_to(
                    &plugin,
                    &Event::Panel {
                        item,
                        placements: now.clone(),
                    },
                );
                self.plugin_ui.panels_sent.insert(key, now);
            }
        }
    }

    pub(super) fn apply_plugin_update(&mut self, ctx: &impl UiEffects, update: WindowUpdate) {
        match update {
            WindowUpdate::SettingRejected(error) => self.status = error,
            WindowUpdate::Layout { view, side, panel } => {
                let panels = self.config.side_panels.entry(view).or_default();
                match side {
                    Attachment::Left => panels.left = panel,
                    Attachment::Right => panels.right = panel,
                    // An extension's panel is never over the middle: the manifest check refuses it.
                    Attachment::Overlay => {}
                }
            }
            WindowUpdate::Navigate(view) => self.navigate_view(ctx, &view),
            WindowUpdate::SelectProcess(key) => self.selected = Some(key),
            WindowUpdate::OpenSettings(section) => {
                self.open_settings(ctx);
                if let Some(section) = section {
                    self.settings_section = section;
                }
            }
            WindowUpdate::Refresh => self.request_manual_refresh(),
            WindowUpdate::ShowInspector(tab) => {
                if self.selected.is_some() {
                    self.config.show_details = true;
                    self.inspector_suppressed = false;
                    if let Some(tab) = tab {
                        self.details.plugin_tab = Some(tab);
                        self.details.tab = details::Tab::Plugin;
                    }
                }
            }
        }
    }

    pub(crate) fn sync_extension_page(&mut self) {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            let pages = self.shown_pages();
            let pages: Vec<_> = pages
                .iter()
                .map(|(plugin, item)| (plugin.as_str(), item.as_str()))
                .collect();
            self.plugins.host.set_pages(&pages);
            return;
        }
        self.present_to_owner();
    }

    /// Opens a view by API name: core views or `plugin:<id>/<item>` workspaces.
    pub(crate) fn navigate_view(&mut self, ctx: &impl UiEffects, view: &str) {
        let workspace = match view {
            "performance" => Workspace::Resources,
            "apps" => Workspace::Processes,
            "installed" => Workspace::Installed,
            "services" => Workspace::Services,
            "containers" => Workspace::Containers,
            other => {
                let exists = plugin_host::parse_reference(other)
                    .and_then(|(plugin, item)| self.extension_view().item(plugin, item))
                    .is_some_and(|item| item.placement == Placement::Workspace);
                if !exists {
                    return;
                }
                self.config.plugin_view = Some(other.to_owned());
                Workspace::PluginView
            }
        };
        self.switch_workspace(ctx, workspace);
    }

    /// Runs an action now, or asks first when the plugin registered a confirmation.
    pub(crate) fn trigger_plugin_action(&mut self, trigger: Trigger) {
        if let Err(error) = self.request_plugin_action(trigger) {
            self.status = error;
        }
    }

    /// The editor alone calls this on Enter. A plugin receives its declared action, not the query.
    pub(crate) fn submit_plugin_search(&mut self, input: &str) -> bool {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            return self.fixture_search(input);
        }
        self.owner_search(input)
    }

    #[cfg(test)]
    fn fixture_search(&mut self, input: &str) -> bool {
        let (trigger, effect) = match self.plugins.host.search_command(input) {
            Ok(Some((plugin, command))) => (
                Trigger {
                    plugin: plugin.into(),
                    action: command.action.clone(),
                    target: Value::Null,
                },
                command.effect,
            ),
            Ok(None) => return false,
            Err(reason) => {
                self.status = reason.into();
                return true;
            }
        };
        match self.request_plugin_action(trigger) {
            Ok(None) => self.start_search_effect(effect),
            Ok(Some(_)) => self.plugin_ui.confirm_search_effect = effect,
            Err(reason) => self.status = reason,
        }
        true
    }

    pub(super) fn start_search_effect(&mut self, effect: Option<SearchEffect>) {
        if let Some(effect) = effect {
            self.plugin_ui.search_effect = Some((effect, Instant::now()));
        }
    }

    pub(crate) fn request_plugin_action(
        &mut self,
        trigger: Trigger,
    ) -> Result<Option<u64>, String> {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            return plugin_host::request_action(
                &mut self.plugins.host,
                &self.snapshot,
                &mut self.plugin_ui.confirm,
                trigger,
            );
        }
        let generation = self
            .extension_view()
            .generation(&trigger.plugin)
            .ok_or("plugin action not available")?;
        self.send_extension(Intent::Action {
            generation,
            trigger,
        })?;
        Ok(None)
    }

    pub(crate) fn plugin_confirm_open(&self) -> bool {
        self.plugin_confirmation().is_some()
    }

    pub(crate) fn answer_plugin_confirmation(
        &mut self,
        id: u64,
        confirmed: bool,
    ) -> Result<(), String> {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            let matched = self
                .plugin_ui
                .confirm
                .as_ref()
                .is_some_and(|pending| pending.id == id);
            let result = plugin_host::answer_action(
                &mut self.plugins.host,
                &self.snapshot,
                &mut self.plugin_ui.confirm,
                id,
                confirmed,
            );
            if matched {
                let effect = self.plugin_ui.confirm_search_effect.take();
                if confirmed && result.is_ok() {
                    self.start_search_effect(effect);
                }
            }
            return result;
        }
        self.send_extension(Intent::Answer {
            ticket: id,
            accept: confirmed,
        })
    }

    pub(crate) fn resolve_plugin_confirmation(&mut self, confirmed: bool) {
        if let Some(id) = self.plugin_confirmation().map(|pending| pending.id)
            && let Err(reason) = self.answer_plugin_confirmation(id, confirmed)
        {
            self.status = reason;
        }
    }

    pub(crate) fn plugin_columns(&self) -> Vec<PluginColumn> {
        self.extension_view()
            .items(Placement::ProcessColumn)
            .into_iter()
            .map(|(plugin, item)| PluginColumn {
                plugin: plugin.into(),
                item: item.id.clone(),
                title: item.title.clone(),
                width: item.width.unwrap_or(110.0),
            })
            .collect()
    }

    /// Workspace tabs contributed by plugins, as (reference, title).
    pub(crate) fn plugin_workspaces(&self) -> Vec<(String, String)> {
        self.extension_view()
            .items(Placement::Workspace)
            .into_iter()
            .map(|(plugin, item)| (plugin_host::reference(plugin, &item.id), item.title.clone()))
            .collect()
    }

    /// The panel at one edge of a view: `core/devices`, a plugin item, or nothing.
    /// A plugin may replace or hide `core/devices` everywhere through `override`.
    pub(crate) fn side_panel_at(&self, view: &str, side: Attachment) -> Option<String> {
        let panels = self.config.side_panels.get(view)?;
        let panel = match side {
            Attachment::Left => panels.left.clone(),
            Attachment::Right => panels.right.clone(),
            Attachment::Overlay => None,
        }?;
        if panel == "core/devices" {
            return match self.extension_view().override_of("core/devices") {
                Some((_, None)) => None,
                Some((plugin, Some(item))) => Some(plugin_host::reference(plugin, item)),
                None => Some(panel),
            };
        }
        let (plugin, item) = plugin_host::parse_reference(&panel)?;
        self.extension_view()
            .item(plugin, item)
            .filter(|item| item.placement == Placement::SidePanel)
            .map(|_| panel)
    }

    pub(crate) fn set_side_panel(&mut self, view: &str, side: Attachment, panel: Option<String>) {
        let panels = self.config.side_panels.entry(view.to_owned()).or_default();
        match side {
            Attachment::Left => panels.left = panel,
            Attachment::Right => panels.right = panel,
            Attachment::Overlay => {}
        }
    }

    /// Choices for a side-panel slot: host Devices plus every plugin side panel.
    pub(crate) fn side_panel_choices(&self) -> Vec<(String, String)> {
        let mut choices = vec![("core/devices".to_owned(), t!("Devices").to_owned())];
        for (plugin, item) in self.extension_view().items(Placement::SidePanel) {
            choices.push((plugin_host::reference(plugin, &item.id), item.title.clone()));
        }
        choices
    }

    /// The windows extensions offer to attach to this one: each by its reference and its title, and where the person
    /// left it, if they chose to see it.
    pub(crate) fn attached_choices(&self) -> Vec<(String, String, Option<Attached>)> {
        let kept = &self.config.attached_windows;
        self.extension_view()
            .items(Placement::AttachedWindow)
            .into_iter()
            .map(|(plugin, item)| {
                let reference = plugin_host::reference(plugin, &item.id);
                let at = kept.get(&reference).copied();
                (reference, item.title.clone(), at)
            })
            .collect()
    }

    /// The windows of extensions that are shown: those the person chose, of extensions that are there now.
    pub(crate) fn attached_items(&self) -> Vec<(String, heresia_api::api::Item, Attached)> {
        let kept = &self.config.attached_windows;
        self.extension_view()
            .items(Placement::AttachedWindow)
            .into_iter()
            .filter_map(|(plugin, item)| {
                let at = kept.get(&plugin_host::reference(plugin, &item.id))?;
                Some((plugin.to_owned(), item.clone(), *at))
            })
            .collect()
    }

    /// Show the window `reference` of an extension attached like this, or no more.
    pub(crate) fn set_attached_item(&mut self, reference: &str, at: Option<Attached>) {
        match at.filter(|at| at.valid()) {
            Some(at) => {
                self.config.attached_windows.insert(reference.into(), at);
            }
            None => {
                self.config.attached_windows.remove(reference);
            }
        }
    }

    /// Where the window `reference` first stands: where its extension asks for, else at the start of the right side.
    pub(crate) fn first_attachment(&self, reference: &str) -> Attached {
        plugin_host::parse_reference(reference)
            .and_then(|(plugin, item)| self.extension_view().item(plugin, item)?.attach)
            .unwrap_or(Attached {
                side: Side::Right,
                offset: 0.,
            })
    }

    /// Inspector tabs contributed by plugins, as (reference, title).
    pub(crate) fn plugin_inspector_tabs(&self) -> Vec<(String, String)> {
        self.extension_view()
            .items(Placement::InspectorTab)
            .into_iter()
            .map(|(plugin, item)| (plugin_host::reference(plugin, &item.id), item.title.clone()))
            .collect()
    }

    pub(crate) fn change_plugin_setting(
        &mut self,
        ctx: &impl UiEffects,
        id: &str,
        key: String,
        value: Value,
    ) {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            let had_page = self.selected_plugin_workspace().is_some();
            match self.plugin_ui.settings.change(
                &mut self.plugins,
                &mut self.config.plugins,
                id,
                key,
                value,
                SettingSource::Native,
            ) {
                Ok(true) if had_page => self.leave_missing_plugin_workspace(ctx),
                Ok(_) => {}
                Err(error) => self.status = error.into(),
            }
            return;
        }
        let _ = ctx;
        if let Some(package) = self.plugin_package(id)
            && let Err(error) = self.send_extension(Intent::Setting {
                id: id.into(),
                revision: package.digest.into(),
                key,
                value,
            })
        {
            self.status = error;
        }
    }
}
