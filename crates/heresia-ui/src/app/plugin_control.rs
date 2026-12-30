use super::{UiEffects, Workbench};
use crate::locale::t;
use crate::plugin_host::{InstallPrompt, PackageChange};
use heresia_api::api::Capability;
use heresia_app::desktop::extensions::Intent;
use std::collections::BTreeSet;
use std::path::PathBuf;

pub(crate) enum PackageManagement {
    Source,
    Busy {
        removing: bool,
    },
    Install(InstallPrompt),
    Manifest(String),
    Uninstall {
        id: String,
        revision: String,
        title: String,
    },
}

/// The permissions of one package as the open card shows them. Each switch is saved as it changes.
pub(crate) struct PermissionReview {
    pub id: String,
    pub revision: String,
    pub grants: BTreeSet<Capability>,
    /// What the owner was last asked to save and has not reported back yet.
    sent: Option<BTreeSet<Capability>>,
}

#[derive(Default)]
pub(crate) struct State {
    pub review: Option<PermissionReview>,
    pub management: Option<PackageManagement>,
    pub package_message: Option<Result<String, String>>,
    #[cfg(test)]
    pub(super) awaiting_save: BTreeSet<String>,
}

impl Workbench {
    pub(crate) fn install_plugin_package(&mut self, source: PathBuf) {
        if matches!(
            self.plugin_permissions.management,
            Some(PackageManagement::Busy { .. })
        ) {
            return;
        }
        let result = self.send_extension(Intent::Stage(source.into_os_string()));
        self.package_submission(result);
    }

    pub(crate) fn accept_plugin_install(&mut self, ticket: u64, digest: &str) {
        if matches!(self.plugin_permissions.management.as_ref(),
            Some(PackageManagement::Install(prompt))
                if prompt.ticket == ticket && prompt.document.digest == digest)
        {
            let result = self.send_extension(Intent::AcceptInstall {
                ticket,
                digest: digest.into(),
            });
            self.package_submission(result);
        }
    }

    pub(crate) fn cancel_package_management(&mut self) {
        if let Some(PackageManagement::Install(prompt)) = self.plugin_permissions.management.take()
        {
            let _ = self.send_extension(Intent::CancelInstall(prompt.ticket));
        }
    }

    pub(crate) fn cancel_plugin_install(&mut self, ticket: u64) {
        if matches!(self.plugin_permissions.management.as_ref(),
            Some(PackageManagement::Install(prompt)) if prompt.ticket == ticket)
        {
            self.cancel_package_management();
        }
    }

    fn package_submission(&mut self, result: Result<(), String>) {
        match result {
            Ok(()) => self.package_busy(false),
            Err(error) => {
                self.cancel_package_management();
                self.plugin_permissions.package_message = Some(Err(error));
            }
        }
    }

    fn package_busy(&mut self, removing: bool) {
        self.plugin_permissions.package_message = None;
        self.plugin_permissions.management = Some(PackageManagement::Busy { removing });
    }

    pub(crate) fn uninstall_plugin_package(
        &mut self,
        id: &str,
        revision: Option<&str>,
    ) -> Result<(), String> {
        let revision = revision.ok_or(t!("Review this package before uninstalling it."))?;
        self.send_extension(Intent::Uninstall {
            id: id.into(),
            revision: revision.into(),
        })?;
        self.package_busy(true);
        Ok(())
    }

    pub(crate) fn package_change(
        &mut self,
        result: Result<PackageChange, String>,
        ui: &impl UiEffects,
    ) {
        self.plugin_permissions.management = None;
        self.plugin_permissions.package_message = match result {
            Ok(PackageChange::Review(prompt)) => {
                self.plugin_permissions.management = Some(PackageManagement::Install(prompt));
                None
            }
            Ok(PackageChange::Installed(id)) => Some(Ok(t!(
                "Installed {id}. Review its requested access in Settings > Permissions before enabling it.",
                id = id
            ))),
            Ok(PackageChange::Uninstalled { id, recovery }) => {
                self.plugin_removed(&id, ui);
                Some(Ok(t!(
                    "Uninstalled {id}. Package saved in the plugin folder under {recovery}.",
                    id = id,
                    recovery = recovery
                )))
            }
            Err(error) => Some(Err(error)),
        };
    }

    pub(crate) fn poll_package_change(&mut self, ui: &impl UiEffects) {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            let updates = self.plugin_lifecycle_updates();
            if updates.discovered {
                self.start_initial_catalog();
            }
            if let Some(result) = updates.package {
                self.package_change(result, ui);
            }
            return;
        }
        self.poll_extensions(ui);
    }

    pub(crate) fn refresh_plugins(&mut self) {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            if let Err(error) = self.plugins.discover() {
                self.plugin_permissions.package_message = Some(Err(error));
            }
            return;
        }
        if let Err(error) = self.send_extension(Intent::Discover) {
            self.plugin_permissions.package_message = Some(Err(error));
        }
    }

    pub(crate) fn plugin_removed(&mut self, id: &str, ui: &impl UiEffects) {
        if self
            .plugin_permissions
            .review
            .as_ref()
            .is_some_and(|review| review.id == id)
        {
            self.plugin_permissions.review = None;
        }
        self.leave_plugin_workspace(id);
        self.persist_workspace(ui);
    }

    pub(crate) fn open_permission_review(&mut self, id: &str) {
        let Some(package) = self.plugin_package(id) else {
            return;
        };
        self.plugin_permissions.review = Some(PermissionReview {
            id: id.into(),
            revision: package.digest.into(),
            grants: package.grants,
            sent: None,
        });
    }

    pub(crate) fn plugin_permission_save_pending(&self, id: &str) -> bool {
        #[cfg(test)]
        if self.extensions.client.is_none() {
            return self.plugin_permissions.awaiting_save.contains(id);
        }
        let _ = id;
        false
    }

    /// One switch of the open review: the grant is saved at once, bound to the package the card shows.
    pub(crate) fn set_plugin_permission(
        &mut self,
        id: &str,
        revision: &str,
        capability: Capability,
        allowed: bool,
        ui: &impl UiEffects,
    ) {
        let Some(review) = self
            .plugin_permissions
            .review
            .as_mut()
            .filter(|review| review.id == id && review.revision == revision)
        else {
            return;
        };
        let changed = if allowed {
            review.grants.insert(capability)
        } else {
            review.grants.remove(&capability)
        };
        if changed {
            self.apply_plugin_permission_review(ui);
        }
    }

    /// Every permission of the open review is taken back at once, bound to the package the card shows.
    pub(crate) fn withdraw_plugin_permissions(
        &mut self,
        id: &str,
        revision: &str,
        ui: &impl UiEffects,
    ) {
        if let Some(review) = (self.plugin_permissions.review.as_mut())
            .filter(|review| review.id == id && review.revision == revision)
            && !review.grants.is_empty()
        {
            review.grants.clear();
            self.apply_plugin_permission_review(ui);
        }
    }

    /// Saves the open review as it stands. The card stays open: what it shows is what was asked for,
    /// until the owner reports the saved grants or refuses them.
    pub(crate) fn apply_plugin_permission_review(&mut self, ui: &impl UiEffects) {
        let Some(review) = self.plugin_permissions.review.as_ref() else {
            return;
        };
        let (id, revision, grants) = (
            review.id.clone(),
            review.revision.clone(),
            review.grants.clone(),
        );
        #[cfg(test)]
        if self.extensions.client.is_none() {
            if let Err(error) = self.plugins.apply_permission_review(
                &id,
                revision,
                grants,
                &mut self.config.plugins,
            ) {
                self.plugins.fail(&id, error);
                self.restore_permission_review();
                return;
            }
            self.forget_plugin_start(&id);
            self.plugin_permissions.awaiting_save.insert(id.clone());
            self.activate_saved_plugin_reviews();
            if self.plugin_permission_save_pending(&id) {
                self.save_preferences(ui, true);
            }
            return;
        }
        let _ = ui;
        let sent = grants.clone();
        match self.send_extension(Intent::Review {
            id,
            revision,
            grants,
        }) {
            Ok(()) => {
                if let Some(review) = self.plugin_permissions.review.as_mut() {
                    review.sent = Some(sent);
                }
            }
            Err(error) => self.permission_review_refused(error),
        }
    }

    /// The owner's catalog changed: an open review shows the saved grants again once the owner has
    /// answered the last switch, so a change made elsewhere (the command line) is not hidden either.
    pub(crate) fn permission_review_reported(&mut self) {
        let Some(review) = self.plugin_permissions.review.as_ref() else {
            return;
        };
        let Some(package) = self.plugin_package(&review.id) else {
            self.plugin_permissions.review = None;
            return;
        };
        if package.digest != review.revision {
            return;
        }
        let saved = package.grants;
        if let Some(review) = self.plugin_permissions.review.as_mut()
            && review.sent.as_ref().is_none_or(|sent| *sent == saved)
        {
            review.sent = None;
            review.grants = saved;
        }
    }

    /// Whether a switch of the open review is still waiting for the owner's answer.
    pub(crate) fn permission_review_waiting(&self) -> bool {
        self.plugin_permissions
            .review
            .as_ref()
            .is_some_and(|review| review.sent.is_some())
    }

    /// A switch was not saved: the card returns to the saved grants and the failure is announced,
    /// because the status bar is behind Settings.
    pub(crate) fn permission_review_refused(&mut self, error: String) {
        self.restore_permission_review();
        self.notify_application(
            t!("Permissions could not be saved."),
            heresia_api::api::Severity::Error,
            heresia_api::api::Lifetime::Permanent,
        );
        self.status = error;
    }

    fn restore_permission_review(&mut self) {
        let Some(review) = self.plugin_permissions.review.as_ref() else {
            return;
        };
        let saved = self
            .plugin_package(&review.id)
            .filter(|package| package.digest == review.revision)
            .map(|package| package.grants);
        match (self.plugin_permissions.review.as_mut(), saved) {
            (Some(review), Some(saved)) => {
                review.sent = None;
                review.grants = saved;
            }
            _ => self.plugin_permissions.review = None,
        }
    }

    #[cfg(test)]
    pub(crate) fn activate_saved_plugin_reviews(&mut self) {
        let saved: Vec<_> = self
            .plugin_permissions
            .awaiting_save
            .iter()
            .filter(|id| self.plugin_approval_saved(id))
            .cloned()
            .collect();
        for id in saved {
            self.plugin_permissions.awaiting_save.remove(&id);
            if self.approved(&id) {
                self.start_plugin(&id);
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
impl Workbench {
    pub(crate) fn plugin_cli(
        &mut self,
        command: crate::plugin_cli::Command,
        ui: &impl UiEffects,
    ) -> Result<serde_json::Value, String> {
        use crate::plugin_cli::{Command, entry};
        use heresia_api::api::Placement;
        use serde_json::{Value, json};
        if let Some(id) = command.edit_id() {
            if self.settings_saving {
                return Err("settings save in progress; retry shortly".into());
            }
            let package = self
                .plugins
                .package(id)
                .ok_or("plugin is not installed or loadable")?
                .clone();
            let mut next = self.config.plugins.get(id).cloned().unwrap_or_default();
            command.edit_record(&package, &mut next)?;
            let changed = self.config.plugins.get(id) != Some(&next);
            crate::config::Config::edit_plugins(&self.config_path, |saved| {
                saved.insert(id.into(), next.clone());
                Ok(())
            })?;
            let setting_change = matches!(command, Command::Set { .. });
            let disabled = matches!(command, Command::DisablePlugin { .. });
            let revised = changed
                && matches!(
                    command,
                    Command::Grant { .. } | Command::ApprovePlugin { .. }
                );
            if disabled || revised {
                self.plugins.stop(id, revised);
                self.forget_plugin_start(id);
                self.plugin_permissions.awaiting_save.remove(id);
                if self
                    .plugin_ui
                    .confirm
                    .as_ref()
                    .is_some_and(|pending| pending.trigger.plugin == id)
                {
                    self.resolve_plugin_confirmation(false);
                }
            }
            let enabled = next.enabled;
            self.record_plugin_cli_save(id, next);
            if setting_change {
                if self.plugins.host.generation(id).is_some() {
                    self.plugin_ui.settings.publish(
                        &mut self.plugins,
                        id,
                        self.config.plugins.get(id),
                    )?;
                }
            } else if enabled {
                self.start_plugin(id);
            }
            if disabled {
                self.leave_plugin_workspace(id);
                self.plugins.clear_failure(id);
            }
            return Ok(entry(
                &package,
                self.config.plugins.get(id),
                Some(self.plugins.state(id)),
            ));
        }
        match command {
            Command::Plugins => Ok(self.plugins.cli_listing(&self.config.plugins)),
            Command::RestartPlugin { plugin } => {
                if !self.approved(&plugin) {
                    return Err("plugin is not enabled and approved".into());
                }
                if let Err(error) = self.request_plugin_start(&plugin, true) {
                    self.plugins.fail(&plugin, error.clone());
                    return Err(error);
                }
                Ok(json!({"status": "starting"}))
            }
            Command::Run { plugin, action } => {
                let confirmation = self.request_plugin_action(super::plugin_view::Trigger {
                    plugin,
                    action,
                    target: Value::Null,
                })?;
                ui.request_repaint();
                Ok(
                    json!({"status": if confirmation.is_some() { "awaiting-confirmation" } else { "delivered" }, "confirmation": confirmation}),
                )
            }
            Command::RunFile {
                plugin,
                action,
                path,
            } => {
                let target = crate::plugin_cli::file_target(
                    &self.plugins.host,
                    &self.snapshot,
                    &plugin,
                    &action,
                    &path,
                )?;
                let confirmation = self.request_plugin_action(super::plugin_view::Trigger {
                    plugin,
                    action,
                    target,
                })?;
                ui.request_repaint();
                Ok(json!({"status": "awaiting-confirmation", "confirmation": confirmation}))
            }
            Command::CancelAction { plugin, action } => {
                if !self.plugin_ui.confirm.as_ref().is_some_and(|pending| {
                    pending.trigger.plugin == plugin && pending.trigger.action == action
                }) {
                    return Err("no matching action is pending confirmation".into());
                }
                self.resolve_plugin_confirmation(false);
                ui.request_repaint();
                Ok(json!({"status": "cancelled"}))
            }
            Command::Status => Ok(json!({
                "running": self.plugins.host.workers().map(|(id, _, _)| id).collect::<Vec<_>>(),
                "responded": self.plugins.host.workers()
                    .filter_map(|(id, _, responded)| responded.then_some(id)).collect::<Vec<_>>(),
                "confirmation": self.plugin_ui.confirm.as_ref().map(|pending| json!({
                    "id": pending.id, "plugin": pending.trigger.plugin, "action": pending.trigger.action,
                    "label": pending.label, "prompt": pending.text, "destructive": pending.destructive,
                })),
            })),
            Command::Answer { id, accept, refuse } => {
                if accept == refuse {
                    return Err("choose either accept or refuse".into());
                }
                self.answer_plugin_confirmation(id, accept)?;
                ui.request_repaint();
                Ok(json!({"status": if accept { "accepted" } else { "refused" }}))
            }
            Command::Page { plugin, page } => {
                let item = self
                    .plugins
                    .host
                    .item(&plugin, &page)
                    .filter(|item| item.placement == Placement::Workspace)
                    .ok_or("plugin workspace is unavailable")?;
                Ok(json!({"page": item}))
            }
            _ => Err("not a live plugin owner command".into()),
        }
    }
}
