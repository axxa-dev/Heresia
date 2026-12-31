use super::{Package, Runtime};
use crate::{config::PluginConfig, secrets};
use heresia_api::api::Event;
use languages::title;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::mpsc::{Receiver, TryRecvError},
};

struct PendingLoad {
    revision: String,
    restart: bool,
    keys: Vec<String>,
    receiver: Receiver<secrets::Presence>,
}

pub enum SettingSource {
    Native,
    Extension,
}

/// Extension-side settings state. A worker starts only once its secret presence is known;
/// the plaintext is neither kept here nor sent in a guest event.
#[derive(Default)]
pub struct Settings {
    presence: BTreeMap<String, secrets::Presence>,
    loading: BTreeMap<String, PendingLoad>,
    saving: BTreeMap<(String, String), Receiver<Option<bool>>>,
    changed: BTreeSet<String>,
}

impl Settings {
    pub fn values(
        &self,
        package: &Package,
        saved: Option<&PluginConfig>,
    ) -> BTreeMap<String, Value> {
        let secrets = self.presence.get(&package.manifest.id);
        package
            .manifest
            .settings
            .iter()
            .map(|setting| {
                let value = if package.manifest.is_workspace_option(&setting.key) {
                    Value::Bool(saved.is_some_and(|record| {
                        package.reviewed(record) && record.workspace_options.contains(&setting.key)
                    }))
                } else if setting.is_secret() {
                    Value::Bool(
                        secrets
                            .and_then(|entries| entries.get(&setting.key))
                            .copied()
                            .unwrap_or(false),
                    )
                } else {
                    saved
                        .and_then(|saved| saved.settings.get(&setting.key))
                        .and_then(|value| serde_json::to_value(value).ok())
                        .filter(|value| setting.accepts(value))
                        .unwrap_or_else(|| setting.default.clone())
                };
                (setting.key.clone(), value)
            })
            .collect()
    }

    pub fn loading(&self, id: &str) -> bool {
        self.loading.contains_key(id)
    }

    pub fn cancel_start(&mut self, id: &str) {
        self.loading.remove(id);
    }

    pub fn start(
        &mut self,
        runtime: &mut Runtime,
        id: &str,
        approval: Option<&PluginConfig>,
        restart: bool,
    ) -> Result<(), String> {
        let approval = approval
            .filter(|saved| runtime.approved(id, Some(saved)))
            .ok_or("plugin is not enabled and approved")?;
        let package = runtime.package(id).ok_or("plugin not installed")?;
        let existing = self.presence.get(id);
        let missing: Vec<_> = package
            .manifest
            .settings
            .iter()
            .filter(|setting| {
                setting.is_secret() && existing.is_none_or(|keys| !keys.contains_key(&setting.key))
            })
            .map(|setting| setting.key.clone())
            .collect();
        if missing.is_empty() {
            return runtime.start(id, approval, restart);
        }
        if let Some(load) = self.loading.get_mut(id)
            && load.revision == package.digest
        {
            load.restart |= restart;
        } else {
            let receiver = secrets::load_presence(
                runtime.credential_account(id),
                missing.clone(),
                runtime.wake(),
            );
            self.loading.insert(
                id.into(),
                PendingLoad {
                    revision: package.digest.clone(),
                    restart,
                    keys: missing,
                    receiver,
                },
            );
        }
        Ok(())
    }

    /// Apply a setting; only a native Settings control can choose pages.
    /// Returns whether the change was to a workspace option.
    pub fn change(
        &mut self,
        runtime: &mut Runtime,
        approvals: &mut BTreeMap<String, PluginConfig>,
        id: &str,
        key: String,
        value: Value,
        source: SettingSource,
    ) -> Result<bool, &'static str> {
        let invalid = title!("That value is not valid for this setting.");
        let package = runtime.package(id).ok_or(invalid)?;
        let setting = package
            .manifest
            .settings
            .iter()
            .find(|setting| setting.key == key && setting.accepts(&value))
            .ok_or(invalid)?;
        let workspace = package.manifest.is_workspace_option(&key);
        if workspace {
            if !matches!(source, SettingSource::Native) {
                return Err(title!(
                    "Only the native Settings control changes a workspace option."
                ));
            }
            let saved = approvals
                .get_mut(id)
                .filter(|saved| package.reviewed(saved))
                .ok_or(title!("Review this package before choosing its pages."))?;
            if value == Value::Bool(true) {
                saved.workspace_options.insert(key);
            } else {
                saved.workspace_options.remove(&key);
            }
            runtime
                .host
                .set_workspace_options(id, &saved.workspace_options);
        } else if setting.is_secret() {
            let identity = (id.to_owned(), key);
            if self.saving.contains_key(&identity) {
                return Err(title!(
                    "A keyring update for this setting is already pending."
                ));
            }
            if let Value::String(value) = value {
                let receiver = secrets::store(
                    &runtime.credential_account(id),
                    &identity.1,
                    value,
                    runtime.wake(),
                );
                self.saving.insert(identity, receiver);
            }
            return Ok(false);
        } else {
            let value =
                toml::Value::try_from(&value).map_err(|_| title!("Setting cannot be saved."))?;
            approvals
                .entry(id.to_owned())
                .or_default()
                .settings
                .insert(key, value);
        }
        self.changed.insert(id.into());
        let _ = self.publish(runtime, id, approvals.get(id));
        Ok(workspace)
    }

    pub(crate) fn take_changed(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.changed)
    }

    pub fn publish(
        &self,
        runtime: &mut Runtime,
        plugin: &str,
        saved: Option<&PluginConfig>,
    ) -> Result<(), String> {
        let settings = runtime
            .package(plugin)
            .map(|package| self.values(package, saved))
            .unwrap_or_default();
        runtime.host.send_to(plugin, &Event::Settings { settings })
    }

    /// Resume only the same reviewed revision and emit presence changes, never secret text.
    #[must_use]
    pub fn poll(
        &mut self,
        runtime: &mut Runtime,
        approvals: &BTreeMap<String, PluginConfig>,
        waiting_for_review_save: impl Fn(&str) -> bool,
    ) -> Option<&'static str> {
        let mut error = None;
        let mut changed = BTreeSet::new();
        for ((plugin, key), receiver) in std::mem::take(&mut self.saving) {
            match receiver.try_recv() {
                Ok(Some(stored)) => {
                    self.presence
                        .entry(plugin.clone())
                        .or_default()
                        .insert(key, stored);
                    changed.insert(plugin);
                }
                Err(TryRecvError::Empty) => {
                    self.saving.insert((plugin, key), receiver);
                }
                Ok(None) | Err(TryRecvError::Disconnected) => {
                    error = Some(title!("Could not update the secret in the system keyring."));
                }
            }
        }
        for (plugin, load) in std::mem::take(&mut self.loading) {
            let presence = match load.receiver.try_recv() {
                Ok(presence) => presence,
                Err(TryRecvError::Empty) => {
                    self.loading.insert(plugin, load);
                    continue;
                }
                Err(TryRecvError::Disconnected) => {
                    load.keys.into_iter().map(|key| (key, false)).collect()
                }
            };
            if runtime
                .package(&plugin)
                .is_none_or(|package| package.digest != load.revision)
            {
                continue;
            }
            let known = self.presence.entry(plugin.clone()).or_default();
            for (key, stored) in presence {
                known.entry(key).or_insert(stored);
            }
            let approval = approvals
                .get(&plugin)
                .filter(|_| !waiting_for_review_save(&plugin));
            if let Err(error) = self.start(runtime, &plugin, approval, load.restart) {
                runtime.fail(&plugin, error);
            }
            changed.remove(&plugin);
        }
        for plugin in changed {
            let _ = self.publish(runtime, &plugin, approvals.get(&plugin));
        }
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin_host::Launch;
    use heresia_api::api::{Capability, Manifest};

    #[test]
    fn page_option_requires_the_native_control_and_the_reviewed_revision() {
        let id = "settings-probe";
        let key = "show_page";
        let manifest = Manifest::parse(
            r#"
api_version = 2
id = "settings-probe"
name = "Settings probe"
version = "1.0.0"
capabilities = ["workspace"]
[workspace_options]
page = "show_page"
[[settings]]
key = "show_page"
label = "Show page"
kind = { type = "toggle" }
default = false
[[items]]
id = "page"
placement = "workspace"
title = "Page"
[service]
command = ["unused"]
"#,
        )
        .unwrap();
        let mut runtime = Runtime::default();
        runtime.set_fixture_packages(vec![Package {
            manifest,
            directory: None,
            digest: "current".into(),
            launch: Launch::Fixture("unused".into()),
        }]);
        let mut approvals = BTreeMap::from([(
            id.into(),
            PluginConfig {
                digest: "previous".into(),
                granted_capabilities: Some([Capability::Workspace].into()),
                ..Default::default()
            },
        )]);
        let mut settings = Settings::default();
        let change = |settings: &mut Settings, runtime: &mut Runtime, approvals: &mut _, source| {
            settings.change(
                runtime,
                approvals,
                id,
                key.into(),
                Value::Bool(true),
                source,
            )
        };
        assert!(
            change(
                &mut settings,
                &mut runtime,
                &mut approvals,
                SettingSource::Native
            )
            .is_err()
        );
        assert!(approvals[id].workspace_options.is_empty());
        approvals.get_mut(id).unwrap().digest = "current".into();
        assert!(
            change(
                &mut settings,
                &mut runtime,
                &mut approvals,
                SettingSource::Extension
            )
            .is_err()
        );
        assert!(approvals[id].workspace_options.is_empty());
        assert!(
            change(
                &mut settings,
                &mut runtime,
                &mut approvals,
                SettingSource::Native
            )
            .unwrap()
        );
        assert!(approvals[id].workspace_options.contains(key));
    }
}
