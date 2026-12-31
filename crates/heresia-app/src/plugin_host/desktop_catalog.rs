//! The built-in desktop surface advertised by the extension host at start.
use super::{Runtime, SettingSource, Settings};
use crate::config::{
    PROCESS_COLUMN_LABELS, PluginConfig, StatusField, is_core_process_column,
    process_column_element,
};
use heresia_api::{
    api::{HostCommand, HostElement, Placement},
    layout::Attachment,
};
use heresia_core::{ProcessKey, Snapshot};
use heresia_plugins::host::Effect;
use serde_json::Value;
use std::collections::BTreeMap;

const NAVIGATE: &str = "navigate";
const SELECT_PROCESS: &str = "select-process";
const OPEN_SETTINGS: &str = "open-settings";
const REFRESH: &str = "refresh";
const SHOW_INSPECTOR: &str = "show-inspector";

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SettingsSection {
    /// How everything is set now, in words.
    #[default]
    Overview,
    Language,
    Appearance,
    Display,
    Tables,
    Navigation,
    Monitoring,
    Keyboard,
    Plugins,
    Permissions,
    About,
    Diagnostics,
}

impl SettingsSection {
    fn from_command(name: &str) -> Option<Self> {
        Some(match name {
            "overview" => Self::Overview,
            "language" => Self::Language,
            "appearance" => Self::Appearance,
            "display" => Self::Display,
            "tables" => Self::Tables,
            "navigation" => Self::Navigation,
            "monitoring" => Self::Monitoring,
            "keyboard" => Self::Keyboard,
            "plugins" | "extensions" => Self::Plugins,
            "permissions" => Self::Permissions,
            "diagnostics" => Self::Diagnostics,
            "about" => Self::About,
            _ => return None,
        })
    }
}

/// Presentation effects from an already admitted host command. Process identity
/// is resolved against the application's inventory, never against guest data.
#[derive(Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WindowUpdate {
    Navigate(String),
    SelectProcess(ProcessKey),
    OpenSettings(Option<SettingsSection>),
    Refresh,
    ShowInspector(Option<String>),
    Layout {
        view: String,
        side: Attachment,
        panel: Option<String>,
    },
    SettingRejected(String),
}

impl WindowUpdate {
    fn resolve(name: &str, args: &Value, snapshot: &Snapshot) -> Option<Self> {
        let text = |key| args.get(key).and_then(Value::as_str);
        Some(match name {
            NAVIGATE => Self::Navigate(text("view")?.into()),
            SELECT_PROCESS => {
                let key = ProcessKey {
                    pid: u32::try_from(args.get("pid")?.as_u64()?).ok()?,
                    start_time: args.get("start")?.as_u64()?,
                };
                if !snapshot.processes.iter().any(|row| row.key == key) {
                    return None;
                }
                Self::SelectProcess(key)
            }
            OPEN_SETTINGS => {
                Self::OpenSettings(text("section").and_then(SettingsSection::from_command))
            }
            REFRESH => Self::Refresh,
            SHOW_INSPECTOR => Self::ShowInspector(text("tab").map(str::to_owned)),
            _ => return None,
        })
    }
}

impl Runtime {
    /// Dispatch the admitted operations. The window gets only presentation updates;
    /// raw extension commands and native-only settings policy stay with the host.
    pub fn poll_window_updates(
        &mut self,
        settings: &mut Settings,
        approvals: &mut BTreeMap<String, PluginConfig>,
        snapshot: &Snapshot,
    ) -> Vec<WindowUpdate> {
        self.host
            .poll()
            .into_iter()
            .filter_map(|effect| match effect {
                Effect::SetSetting { plugin, key, value } => settings
                    .change(
                        self,
                        approvals,
                        &plugin,
                        key,
                        value,
                        SettingSource::Extension,
                    )
                    .err()
                    .map(|error| WindowUpdate::SettingRejected(error.into())),
                Effect::Layout { view, side, panel } => {
                    Some(WindowUpdate::Layout { view, side, panel })
                }
                Effect::Command { name, args, .. } => WindowUpdate::resolve(&name, &args, snapshot),
            })
            .collect()
    }
}

const HOST_COMMANDS: [(&str, &str); 5] = [
    (
        NAVIGATE,
        "Switch to a view: {\"view\": \"apps\" | \"performance\" | \"services\" | \"plugin:<id>/<item>\"}",
    ),
    (
        SELECT_PROCESS,
        "Select a process: {\"pid\": u32, \"start\": u64}",
    ),
    (
        OPEN_SETTINGS,
        "Open Settings at a section: {\"section\": \"extensions\" | \"plugins\" | \"appearance\" | …}",
    ),
    (REFRESH, "Refresh the process snapshot now"),
    (
        SHOW_INSPECTOR,
        "Open the inspector for the selected process: {\"tab\": \"plugin:<id>/<item>\"}",
    ),
];

pub(super) fn commands() -> Vec<HostCommand> {
    HOST_COMMANDS
        .into_iter()
        .map(|(name, description)| HostCommand {
            name: name.into(),
            description: description.into(),
        })
        .collect()
}

pub(super) fn elements() -> Vec<HostElement> {
    let mut elements: Vec<_> = [
        ("core/devices", Placement::SidePanel, "Devices"),
        ("core/view/performance", Placement::Workspace, "Performance"),
        ("core/view/apps", Placement::Workspace, "Apps"),
        ("core/view/services", Placement::Workspace, "Services"),
    ]
    .into_iter()
    .map(|(id, placement, label)| HostElement {
        id: id.into(),
        placement,
        label: label.into(),
    })
    .collect();
    elements.extend(StatusField::ALL.into_iter().filter_map(|field| {
        Some(HostElement {
            id: field.host_id()?.into(),
            placement: Placement::Status,
            label: field.label().into(),
        })
    }));
    elements.extend(
        PROCESS_COLUMN_LABELS
            .into_iter()
            .enumerate()
            .skip(1)
            .filter(|&(column, _)| is_core_process_column(column))
            .map(|(column, label)| HostElement {
                id: process_column_element(column),
                placement: Placement::ProcessColumn,
                label: label.into(),
            }),
    );
    elements
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn open_settings_preserves_its_section_names_and_unknown_section_behavior() {
        let snapshot = Snapshot::default();
        for (section, expected) in [
            ("extensions", Some(SettingsSection::Plugins)),
            ("plugins", Some(SettingsSection::Plugins)),
            ("diagnostics", Some(SettingsSection::Diagnostics)),
            ("nothing", None),
        ] {
            assert_eq!(
                WindowUpdate::resolve("open-settings", &json!({"section": section}), &snapshot),
                Some(WindowUpdate::OpenSettings(expected))
            );
        }
    }

    #[test]
    fn select_process_resolves_only_the_current_inventory_identity() {
        let key = ProcessKey {
            pid: 73,
            start_time: 11,
        };
        let snapshot = Snapshot {
            processes: vec![heresia_core::ProcessRow {
                key,
                parent_pid: None,
                name: "fixture".into(),
                cpu_percent: 0.0,
                memory_bytes: None,
                thread_count: None,
                read_bytes: None,
                write_bytes: None,
                status: "Running".into(),
                executable: None,
                context: Default::default(),
                gpu: Default::default(),
                service: None,
            }],
            ..Snapshot::default()
        };
        let select = |args| WindowUpdate::resolve("select-process", &args, &snapshot);
        assert_eq!(
            select(json!({"pid": 73, "start": 11})),
            Some(WindowUpdate::SelectProcess(key))
        );
        assert_eq!(select(json!({"pid": 73, "start": 10})), None);
        assert_eq!(
            select(json!({"pid": u64::from(u32::MAX) + 74, "start": 11})),
            None
        );
        assert_eq!(select(json!({"pid": 73})), None);
    }
}
