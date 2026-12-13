use super::{Extensions, PackageChange, Snapshot, Trigger, Update, Wake};
use crate::{
    plugin_cli::{Command, entry},
    plugin_host::PluginState,
    plugin_ipc,
};
use heresia_api::api::Placement;
use serde_json::{Value, json};
use std::{path::Path, sync::mpsc};

type Reply = plugin_ipc::Activation;

pub(super) struct Control {
    requests: mpsc::Receiver<plugin_ipc::Request>,
    activations: mpsc::Receiver<Reply>,
    _socket: plugin_ipc::Owner,
    catalog: Option<plugin_ipc::Request>,
    package: Option<Reply>,
    startup: Option<(String, String, Option<u64>, Reply)>,
    activation: Option<(u64, Reply)>,
    last_activation: u64,
}

impl Control {
    pub(super) fn start(path: &Path, wake: Wake) -> Result<Self, String> {
        let (socket, requests, activations) = plugin_ipc::Owner::start(path, wake)?;
        Ok(Self {
            requests,
            activations,
            _socket: socket,
            catalog: None,
            package: None,
            startup: None,
            activation: None,
            last_activation: 0,
        })
    }

    pub(super) fn activated(&mut self, ticket: u64, raised: bool) {
        if let Some((_, reply)) = self.activation.take_if(|(pending, _)| *pending == ticket) {
            let _ = reply.try_send(if raised {
                Ok(json!({"status": "raised"}))
            } else {
                Err("the window is not ready yet".into())
            });
        }
    }

    pub(super) fn package(&mut self, result: &Result<PackageChange, String>) {
        if let Some(reply) = self.package.take() {
            let result = match result {
                Ok(PackageChange::Installed(id)) => {
                    Ok(json!({"id": id, "status": "needs-approval", "grants": []}))
                }
                Ok(PackageChange::Uninstalled { id, recovery }) => {
                    Ok(json!({"id": id, "status": "removed", "recovery_directory": recovery}))
                }
                Ok(PackageChange::Review(_)) => Err("a new review is required".into()),
                Err(error) => Err(error.clone()),
            };
            let _ = reply.try_send(result);
        }
    }
}

impl Extensions {
    pub(super) fn poll_cli(
        &mut self,
        snapshot: &Snapshot,
        discovered: bool,
        out: &mut Vec<Update>,
    ) {
        if let Ok(reply) = self.cli.activations.try_recv() {
            self.cli.last_activation = self.cli.last_activation.wrapping_add(1);
            self.cli.activation = Some((self.cli.last_activation, reply));
            out.push(Update::Activate(self.cli.last_activation));
        }
        if let Some((id, revision, ticket, reply)) = self.cli.startup.take() {
            let current = self.runtime.lifecycle_ticket(&id);
            if self.settings.loading(&id)
                || (ticket.is_none() || current == ticket)
                    && self.runtime.state(&id) == PluginState::Starting
            {
                self.cli.startup = Some((id, revision, current.or(ticket), reply));
            } else {
                let value = if ticket.is_some() && current.is_some() && current != ticket {
                    Err("plugin start was superseded; inspect owner state".into())
                } else {
                    self.runtime
                        .package(&id)
                        .filter(|package| package.digest == revision)
                        .map(|package| {
                            entry(
                                package,
                                self.approvals.get(&id),
                                Some(self.runtime.state(&id)),
                            )
                        })
                        .ok_or_else(|| "plugin revision changed while starting".into())
                };
                let _ = reply.try_send(value);
            }
        }
        if !self.runtime.discovering()
            && let Some((command, reply)) = self.cli.catalog.take()
        {
            let id = command.edit_id().map(str::to_owned);
            let start = matches!(
                command,
                Command::ApprovePlugin { .. }
                    | Command::Grant { .. }
                    | Command::EnablePlugin { .. }
            );
            let value = if discovered {
                self.command(command, snapshot, out)
            } else {
                Err("plugin catalog worker is unavailable".into())
            };
            if start
                && value.is_ok()
                && let Some(id) = id
                && (self.settings.loading(&id) || self.runtime.state(&id) == PluginState::Starting)
                && let Some(package) = self.runtime.package(&id)
            {
                let ticket = self.runtime.lifecycle_ticket(&id);
                self.cli.startup = Some((id, package.digest.clone(), ticket, reply));
            } else {
                let _ = reply.try_send(value);
            }
        }
        for _ in 0..8 {
            let Ok((command, reply)) = self.cli.requests.try_recv() else {
                break;
            };
            let pending = match command {
                Command::PluginRemove { plugin, yes } => {
                    if yes {
                        self.runtime.uninstall(&plugin, None).map(|()| {
                            self.settings.cancel_start(&plugin);
                            self.cancel_action_for(&plugin);
                            &mut self.cli.package
                        })
                    } else {
                        Err(
                            "use --yes to archive this plugin and remove its private storage"
                                .into(),
                        )
                    }
                }
                Command::PluginInstall {
                    source,
                    accept,
                    accept_outside_store_risk,
                    review_in_app: false,
                } => {
                    if source.is_absolute() && accept.is_some() && accept_outside_store_risk {
                        self.runtime
                            .install(source, accept)
                            .map(|()| &mut self.cli.package)
                    } else {
                        Err("review the package and use --accept-outside-store-risk before installing".into())
                    }
                }
                other if other.edit_id().is_some() || matches!(other, Command::Plugins) => {
                    let result = if self.cli.catalog.is_some()
                        || (other.edit_id().is_some() && self.cli.startup.is_some())
                    {
                        Err("owner is busy".into())
                    } else {
                        self.runtime.discover()
                    };
                    match result {
                        Ok(()) => self.cli.catalog = Some((other, reply)),
                        Err(error) => {
                            let _ = reply.try_send(Err(error));
                        }
                    }
                    continue;
                }
                other => {
                    let _ = reply.try_send(self.command(other, snapshot, out));
                    continue;
                }
            };
            match pending {
                Ok(slot) => *slot = Some(reply),
                Err(error) => {
                    let _ = reply.try_send(Err(error));
                }
            }
        }
    }

    fn command(
        &mut self,
        command: Command,
        snapshot: &Snapshot,
        out: &mut Vec<Update>,
    ) -> Result<Value, String> {
        if let Some(id) = command.edit_id() {
            let package = self
                .runtime
                .package(id)
                .ok_or("plugin is not installed or loadable")?
                .clone();
            let mut next = self.approvals.get(id).cloned().unwrap_or_default();
            command.edit_record(&package, &mut next)?;
            let revised = self.approvals.get(id) != Some(&next)
                && matches!(
                    command,
                    Command::ApprovePlugin { .. } | Command::Grant { .. }
                );
            let enabled = next.enabled;
            self.save_record(id, next)?;
            if matches!(command, Command::DisablePlugin { .. }) {
                self.retire(id, false);
                self.runtime.clear_failure(id);
            } else if revised {
                self.retire(id, true);
            }
            if matches!(command, Command::Set { .. }) {
                if self.runtime.host.generation(id).is_some() {
                    self.settings
                        .publish(&mut self.runtime, id, self.approvals.get(id))?;
                }
            } else if enabled {
                self.start_enabled(id);
            }
            return Ok(entry(
                &package,
                self.approvals.get(id),
                Some(self.runtime.state(id)),
            ));
        }
        match command {
            Command::Plugins => Ok(self.runtime.cli_listing(&self.approvals)),
            Command::OpenLink { link } => {
                let id = crate::store::extensions::link_id(&link)?;
                out.push(Update::ShowStoreEntry(id.to_owned()));
                Ok(json!({"status": "requested", "id": id}))
            }
            Command::RestartPlugin { plugin } => {
                self.start_plugin(&plugin, true)?;
                Ok(json!({"status": "starting"}))
            }
            Command::Run { plugin, action } => {
                let confirmation = self.request_action(
                    snapshot,
                    Trigger {
                        plugin,
                        action,
                        target: Value::Null,
                    },
                )?;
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
                    &self.runtime.host,
                    snapshot,
                    &plugin,
                    &action,
                    &path,
                )?;
                let confirmation = self.request_action(
                    snapshot,
                    Trigger {
                        plugin,
                        action,
                        target,
                    },
                )?;
                Ok(json!({"status": "awaiting-confirmation", "confirmation": confirmation}))
            }
            Command::CancelAction { plugin, action } => {
                let ticket = self
                    .confirmation
                    .as_ref()
                    .filter(|pending| {
                        pending.trigger.plugin == plugin && pending.trigger.action == action
                    })
                    .map(|pending| pending.id)
                    .ok_or("no matching action is pending confirmation")?;
                self.answer(snapshot, ticket, false, out)?;
                Ok(json!({"status": "cancelled"}))
            }
            Command::Status => Ok(json!({
                "running": self.runtime.host.workers().map(|(id, _, _)| id).collect::<Vec<_>>(),
                "responded": self.runtime.host.workers().filter_map(|(id, _, responded)| responded.then_some(id)).collect::<Vec<_>>(),
                "confirmation": self.confirmation.as_ref().map(|pending| json!({"id": pending.id, "plugin": pending.trigger.plugin,
                    "action": pending.trigger.action, "label": pending.label, "prompt": pending.text, "destructive": pending.destructive})),
            })),
            Command::Answer { id, accept, refuse } => {
                if accept == refuse {
                    return Err("choose either accept or refuse".into());
                }
                self.answer(snapshot, id, accept, out)?;
                Ok(json!({"status": if accept { "accepted" } else { "refused" }}))
            }
            Command::Page { plugin, page } => {
                let item = self
                    .runtime
                    .host
                    .item(&plugin, &page)
                    .filter(|item| item.placement == Placement::Workspace)
                    .ok_or("plugin workspace is unavailable")?;
                Ok(json!({"page":item}))
            }
            _ => Err("not a live plugin owner command".into()),
        }
    }
}
