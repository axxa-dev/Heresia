//! Plugin API v2: the whole contract between Heresia and a plugin, as plain data.
//!
//! A plugin is a package: a `heresia-plugin.toml` manifest plus a supervised service.
//! The service *pushes* operations (add, replace, hide or move UI elements, fill table
//! cells, run host commands) and *receives* events (start, settings, actions, selection,
//! process rows, where its panels are shown). The host owns rendering, focus, confirmation
//! of destructive commands and persistence; plugins supply data and identifiers only, never
//! executable UI code.
//!
//! The host's own UI is published in the same vocabulary: built-in elements have stable ids
//! (`core/devices`, `core/column/cpu`, `core/view/apps`, …) announced in the `start` event.
//! With the `app-control` capability a plugin may override, hide or relocate them, so the
//! application is composed of the same parts a plugin can contribute.
use crate::{
    layout::{ATTACHED_HEIGHT, ATTACHED_WIDTH, Attached, Attachment, PanelKind},
    service_bus, surface,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const API_VERSION: u32 = 2;
pub const MANIFEST_FILE: &str = "heresia-plugin.toml";
pub const EXECUTION_ABI_VERSION: u32 = 1;
pub const MAX_MANIFEST_BYTES: usize = 256 * 1024;
pub const MAX_ITEMS_PER_PLUGIN: usize = 64;
pub const MAX_NODES_PER_ITEM: usize = 4096;
pub const MAX_DEPTH: usize = 32;
pub const MAX_TABLE_ROWS: usize = 2048;
pub const MAX_TABLE_COLUMNS: usize = 16;
pub const MAX_TEXT: usize = 4096;
/// Upper bound on an author's reason for one permission.
pub const MAX_REASON_BYTES: usize = 240;
pub const MAX_CELLS: usize = 8192;
/// Upper bound on the rows listed by one `process-demand` event.
pub const MAX_DEMAND_ROWS: usize = 256;
/// Upper bound on one application inventory and one replacement tag set.
pub const MAX_APPLICATION_TAGS: usize = 128;
/// Maximum UTF-8 byte length of an application ID shared with a guest.
pub const MAX_APPLICATION_ID_BYTES: usize = 256;
pub const MAX_APPLICATION_TAG_BYTES: usize = 40;

// ---------------------------------------------------------------- manifest

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub api_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    /// OS names from `std::env::consts::OS`; absent means no platform restriction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platforms: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_heresia_version: Option<semver::Version>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub capabilities: Vec<Capability>,
    /// Why the author asks for a permission, in the author's own words. The host shows them as such beside its own
    /// description, which they never replace.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reasons: BTreeMap<Capability, String>,
    /// Also deliver `process-demand` events (the process rows the user can see now).
    /// Requires `process-data`; a plugin that does not set this never receives the event.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub process_demand: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<Network>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<service_bus::Import>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exports: Vec<service_bus::Export>,
    #[serde(default)]
    pub actions: Vec<Action>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search_commands: Vec<SearchCommand>,
    #[serde(default)]
    pub settings: Vec<Setting>,
    /// Workspace item IDs and their distinct, user-controlled Settings toggles.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub workspace_options: BTreeMap<String, String>,
    /// Items present from the moment the plugin is enabled, before its service replies.
    #[serde(default)]
    pub items: Vec<Item>,
    #[serde(deserialize_with = "deserialize_service")]
    pub service: Service,
}

/// Exact HTTPS origins reviewed by the user before granting network access.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    pub origins: Vec<String>,
}

impl Network {
    pub(crate) fn validate(&self) -> bool {
        (1..=8).contains(&self.origins.len())
            && self
                .origins
                .iter()
                .map(|origin| declared_origin(origin))
                .collect::<Option<BTreeSet<_>>>()
                .is_some_and(|unique| unique.len() == self.origins.len())
    }

    /// Whether a parsed request URL has an origin declared by the plugin.
    pub fn permits(&self, url: &url::Url) -> bool {
        let origin = url.origin().ascii_serialization();
        self.origins
            .iter()
            .any(|declared| declared_origin(declared).as_deref() == Some(origin.as_str()))
    }
}

fn declared_origin(input: &str) -> Option<String> {
    let authority = input.strip_prefix("https://")?;
    if authority.is_empty()
        || authority.len() > 260
        || !authority
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b':'))
    {
        return None;
    }
    let host = if let Some((host, port)) = authority.split_once(':') {
        if port.is_empty()
            || !port.bytes().all(|byte| byte.is_ascii_digit())
            || port.parse::<u16>().ok()? == 0
        {
            return None;
        }
        host
    } else {
        authority
    };
    if host.len() > 253
        || host.trim_end_matches('.').split('.').any(|label| {
            label.is_empty() || label.len() > 63 || label.starts_with('-') || label.ends_with('-')
        })
        || host.ends_with("..")
    {
        return None;
    }
    let url = url::Url::parse(input).ok()?;
    url.domain()?;
    Some(url.origin().ascii_serialization())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Service {
    /// Package-relative executable or runner on PATH. No shell is involved.
    Process { command: Vec<String> },
    /// Interpreted by the application's helper; no system imports.
    Wasm { abi: u32, file: String },
    /// Loaded only in the application's helper subprocess.
    NativeLibrary { abi: u32, file: String },
}

fn deserialize_service<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Service, D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct LegacyProcess {
        command: Vec<String>,
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Declaration {
        Explicit(Service),
        Legacy(LegacyProcess),
    }
    Ok(match Declaration::deserialize(input)? {
        Declaration::Explicit(service) => service,
        Declaration::Legacy(LegacyProcess { command }) => Service::Process { command },
    })
}

impl Service {
    fn validate(&self) -> Result<(), PluginError> {
        match self {
            Self::Process { command } => {
                if command.is_empty()
                    || command.len() > 32
                    || command
                        .iter()
                        .any(|arg| arg.is_empty() || arg.len() > 4096 || arg.contains('\0'))
                {
                    return Err("service.command must be 1-32 non-empty arguments".into());
                }
            }
            Self::Wasm { abi, file } | Self::NativeLibrary { abi, file } => {
                if *abi != EXECUTION_ABI_VERSION {
                    return Err("unsupported service execution ABI".into());
                }
                if file.len() > 4096
                    || file.split('/').any(|part| {
                        part.is_empty()
                            || matches!(part, "." | "..")
                            || part.contains(['\\', ':'])
                            || part.chars().any(char::is_control)
                    })
                {
                    return Err("service.file must be a package-relative file".into());
                }
            }
        }
        Ok(())
    }
}

/// What a plugin may do. Each placement needs its capability; `app-control` additionally
/// allows overriding/hiding/moving host elements and running host commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    Workspace,
    HostedPage,
    Canvas,
    SidePanel,
    /// Shows small windows of its own attached to the sides of the Heresia window.
    AttachedWindow,
    ProcessColumn,
    /// Receives active application groups and may display a label on each.
    ApplicationTag,
    ProcessMenu,
    InspectorTab,
    Status,
    SettingsSection,
    Notifications,
    DeviceCard,
    /// Reads the current process inventory and receives changes as they happen.
    ProcessData,
    /// Override/hide/move host elements and run host commands.
    AppControl,
    /// Exchange messages with other extensions through declared, authorized routes.
    ServiceBridge,
    /// Handle explicitly submitted, exact aliases in native Search.
    SearchCommands,
    /// Approved HTTPS requests to the package's declared exact origins.
    Network,
    /// Read executable contents of processes delivered by the host.
    ExecutableRead,
    /// Keep bounded private plugin data between runs.
    Storage,
    /// Read what was recorded of the devices' measurements over time.
    History,
}

impl Capability {
    pub fn for_placement(placement: Placement) -> Self {
        match placement {
            Placement::Workspace => Self::Workspace,
            Placement::SidePanel => Self::SidePanel,
            Placement::AttachedWindow => Self::AttachedWindow,
            Placement::ProcessColumn => Self::ProcessColumn,
            Placement::ProcessMenu => Self::ProcessMenu,
            Placement::InspectorTab => Self::InspectorTab,
            Placement::Status => Self::Status,
            Placement::SettingsSection => Self::SettingsSection,
            Placement::DeviceCard => Self::DeviceCard,
        }
    }

    /// Text authored by the host, not by the plugin asking for access.
    pub fn prompt(self) -> (&'static str, &'static str) {
        match self {
            Self::Workspace => ("Workspace", "Add a page to the main navigation."),
            Self::HostedPage => (
                "Page lifecycle",
                "Receive events for this extension's open pages and panels.",
            ),
            Self::Canvas => (
                "Hosted canvas",
                "Draw and receive local activation in this extension's own pages and panels.",
            ),
            Self::SidePanel => (
                "Side panels",
                "Add panels and receive their placement in the window.",
            ),
            Self::AttachedWindow => (
                "Attached windows",
                "Offer small windows attached to the sides of the Heresia window, and receive where they stand.",
            ),
            Self::ProcessColumn => ("Process columns", "Add columns and populate their cells."),
            Self::ApplicationTag => (
                "Application tags",
                "Read active application names and IDs and add labels beside their names.",
            ),
            Self::ProcessMenu => (
                "Process menu",
                "Add actions that receive the targeted process, including its executable path.",
            ),
            Self::InspectorTab => (
                "Process inspector",
                "Add an inspector tab and receive the selected process, including its executable path.",
            ),
            Self::Status => (
                "Status bar",
                "Add information and actions to the status bar.",
            ),
            Self::SettingsSection => ("Settings", "Add a section to this plugin's settings."),
            Self::Notifications => (
                "Notifications",
                "Show notifications in the window and, when asked for, on the desktop while the window is not in front.",
            ),
            Self::DeviceCard => (
                "Device cards",
                "Add a selectable card and its details to Performance.",
            ),
            Self::ProcessData => (
                "Process inventory",
                "Read the process count and changes to process IDs, names, start times and executable paths.",
            ),
            Self::AppControl => (
                "Control application",
                "Override built-in UI, change panel layouts and invoke host commands.",
            ),
            Self::ServiceBridge => (
                "Extension services",
                "Exchange messages only with named extensions on approved service routes.",
            ),
            Self::SearchCommands => (
                "Search commands",
                "Handle registered commands submitted in Search, without receiving other search text.",
            ),
            Self::Network => (
                "Network",
                "Send HTTPS requests to the origins this extension declares.",
            ),
            Self::ExecutableRead => (
                "Executable contents",
                "Read and hash executables of processes this extension receives.",
            ),
            Self::Storage => (
                "Private storage",
                "Keep this extension's own data between runs.",
            ),
            Self::History => (
                "Recorded history",
                "Read the recorded measurements of this computer's devices over time, not its processes.",
            ),
        }
    }
}

/// A named thing a button, menu entry or table row can trigger. The host sends it back as an
/// `action` event; a `confirm` text makes the host ask the user first, every time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm: Option<String>,
    /// A process-bound confirmation. Hashing never grants permission to transfer bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<ExecutableAction>,
    /// Shown in red and never the default button.
    #[serde(default)]
    pub destructive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutableAction {
    Hash,
    Upload,
}

/// A case-insensitive alias for a declared action, invoked only on explicit Search submission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchCommand {
    pub alias: String,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<SearchEffect>,
}

/// Bounded visual effects drawn by the host, never guest-supplied code or drawing data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SearchEffect {
    Sparkle,
}

/// A user-editable value. Secret text is stored in the OS credential store and represented
/// only by a presence boolean in `start` and `settings` events.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub key: String,
    pub label: String,
    pub kind: SettingKind,
    #[serde(default)]
    pub default: Value,
    #[serde(default)]
    pub help: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum SettingKind {
    Toggle,
    Text {
        #[serde(default)]
        secret: bool,
        #[serde(default = "default_text_limit")]
        max_length: u32,
    },
    Number {
        min: f64,
        max: f64,
    },
    Choice {
        options: Vec<String>,
    },
}
fn default_text_limit() -> u32 {
    256
}

impl Setting {
    pub fn is_secret(&self) -> bool {
        matches!(self.kind, SettingKind::Text { secret: true, .. })
    }

    pub fn accepts(&self, value: &Value) -> bool {
        match &self.kind {
            SettingKind::Toggle => value.is_boolean(),
            SettingKind::Text { max_length, .. } => value.as_str().is_some_and(|text| {
                text.chars().count() <= *max_length as usize && !text.chars().any(char::is_control)
            }),
            SettingKind::Number { min, max } => value
                .as_f64()
                .is_some_and(|n| n.is_finite() && n >= *min && n <= *max),
            SettingKind::Choice { options } => value
                .as_str()
                .is_some_and(|text| options.iter().any(|o| o == text)),
        }
    }
}

// ---------------------------------------------------------------- UI items

/// Where an item is shown. Host elements live in the same places.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Placement {
    /// A page with its own header tab, after the built-in ones.
    Workspace,
    /// A panel at the left or right edge of one or more views.
    SidePanel,
    /// A window of its own, at its own size, attached to a side of the Heresia window ([`crate::layout::Attached`]).
    AttachedWindow,
    /// A column in the process table; cells come from `set-cells`.
    ProcessColumn,
    /// Entries in the process context menu (buttons become menu entries).
    ProcessMenu,
    /// A tab in the process inspector, about the selected process.
    InspectorTab,
    /// A segment of the status bar.
    Status,
    /// A section under the plugin in Settings → Extensions.
    SettingsSection,
    /// A device card whose details are rendered in Performance when selected.
    DeviceCard,
}

/// Built-in views a side panel or command can name. Plugin workspaces are named
/// `plugin:<plugin-id>/<item-id>`.
pub const CORE_VIEWS: [&str; 4] = ["performance", "apps", "services", "containers"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub placement: Placement,
    pub title: String,
    #[serde(default)]
    pub elements: Vec<Node>,
    /// Side panels: where it is attached, `left` or `right`; the host refuses `overlay` for an extension's panel and
    /// reports where it actually shows the panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Attachment>,
    /// Side panels and status: views it applies to (`apps`, `plugin:x/y`); empty = all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<String>,
    /// Ordering among siblings at the same placement; lower first.
    #[serde(default)]
    pub order: i32,
    /// Process columns: preferred width in logical points. Attached windows: their width, which they need.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f32>,
    /// Attached windows: their height in logical points, which they need.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f32>,
    /// Attached windows: the side of the window they stand against when the person first shows them, and how far along
    /// it; from then on they are where the person left them. Without it, the start of the right side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attach: Option<Attached>,
}

/// UI tree node. Producers supply data and action ids; the host draws with native widgets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Node {
    Heading {
        text: String,
    },
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<Tone>,
        #[serde(default)]
        weak: bool,
        #[serde(default)]
        mono: bool,
    },
    Button {
        text: String,
        action: String,
        /// Opaque value echoed in the action event (row key, container id, …).
        #[serde(default, skip_serializing_if = "Value::is_null")]
        target: Value,
        #[serde(default = "enabled")]
        enabled: bool,
    },
    Progress {
        label: String,
        value: f64,
        total: f64,
    },
    /// Key/value grid.
    Fields {
        pairs: Vec<(String, String)>,
    },
    /// Small line graph (0..=max), drawn like the Performance device previews.
    Sparkline {
        label: String,
        #[serde(default)]
        detail: String,
        values: Vec<f32>,
        max: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tone: Option<Tone>,
        /// Clicking runs this action, e.g. to open a detail view.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<String>,
        #[serde(default, skip_serializing_if = "Value::is_null")]
        target: Value,
    },
    Table {
        columns: Vec<String>,
        rows: Vec<TableRow>,
        /// Action sent when a row is selected; its target is the row key.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        select: Option<String>,
        /// Key of the highlighted row.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selected: Option<String>,
    },
    Row {
        c: Vec<Node>,
    },
    Col {
        c: Vec<Node>,
    },
    Card {
        title: String,
        c: Vec<Node>,
    },
    Canvas {
        id: String,
        label: String,
        height: u16,
    },
    Rule,
    Spacer,
}

impl Item {
    /// The size of an attached window, when this is one and says both.
    pub fn attached_size(&self) -> Option<(f32, f32)> {
        (self.placement == Placement::AttachedWindow)
            .then(|| self.width.zip(self.height))
            .flatten()
    }

    /// Lists canvas IDs in the declaration order, including nested elements.
    pub fn canvas_ids(&self) -> impl Iterator<Item = &str> {
        fn collect<'a>(nodes: &'a [Node], ids: &mut Vec<&'a str>) {
            for node in nodes {
                match node {
                    Node::Canvas { id, .. } => ids.push(id),
                    Node::Card { c, .. } | Node::Row { c } | Node::Col { c } => collect(c, ids),
                    _ => {}
                }
            }
        }
        let mut ids = Vec::new();
        collect(&self.elements, &mut ids);
        ids.into_iter()
    }
}
fn enabled() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TableRow {
    pub key: String,
    pub cells: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
    /// Context-menu entries for this row: (label, action id). Target is the row key.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub menu: Vec<MenuEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MenuEntry {
    pub label: String,
    pub action: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tone {
    Good,
    Warn,
    Bad,
    Accent,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

/// How long a notification is kept: until the person removes it, or only while it is announced.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lifetime {
    /// Stays in the notification list until the person removes it.
    #[default]
    Permanent,
    /// Announced for a few seconds, then gone by itself and not kept.
    Temporary,
}

impl Lifetime {
    /// Lets serde leave the default off the wire.
    pub fn is_permanent(&self) -> bool {
        matches!(self, Self::Permanent)
    }
}

/// How far a notification reaches: the window only, or also the desktop while the window is not
/// in front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reach {
    /// Announced inside the window only: about something the person is doing there.
    #[default]
    Inside,
    /// Also announced outside the window, where the desktop allows it, while the window is not in
    /// front: about something that happens whether the person looks or not.
    Outside,
}

impl Reach {
    /// Lets serde leave the default off the wire.
    pub fn is_inside(&self) -> bool {
        matches!(self, Self::Inside)
    }
}

/// A process the host identifies by pid plus start time, so a reused pid never matches.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessRef {
    pub pid: u32,
    pub start: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cell {
    pub process: ProcessRef,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tone: Option<Tone>,
    /// Work in progress for this row: the host draws a spinner before `text`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub busy: bool,
}

/// A plain-text tag targeting the exact `id` from an `applications` event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationTag {
    pub application: String,
    pub text: String,
}

// ---------------------------------------------------------------- plugin → host

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Operation {
    /// Add or replace one of this plugin's items.
    Upsert {
        item: Item,
    },
    Remove {
        id: String,
    },
    /// Replace all cells of one of this plugin's process columns.
    SetCells {
        column: String,
        cells: Vec<Cell>,
    },
    /// Replace this worker generation's application tags; an empty list clears them.
    SetApplicationTags {
        tags: Vec<ApplicationTag>,
    },
    /// Request a count from the most recent process inventory sample.
    ReadProcessCount,
    /// Show a notification. It stays in the notification list until the person removes it,
    /// unless `lifetime` marks it temporary, and is announced inside the window only, unless
    /// `reach` asks for the desktop as well.
    Notify {
        message: String,
        #[serde(default)]
        severity: Severity,
        #[serde(default, skip_serializing_if = "Lifetime::is_permanent")]
        lifetime: Lifetime,
        #[serde(default, skip_serializing_if = "Reach::is_inside")]
        reach: Reach,
    },
    /// Store a setting value (for example a token the plugin obtained). Validated like user input.
    SetSetting {
        key: String,
        value: Value,
    },
    /// `app-control`: show `with` (one of this plugin's items) in place of a host element,
    /// or hide it when `with` is absent. `reset` restores the host element.
    Override {
        element: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        with: Option<String>,
        #[serde(default)]
        reset: bool,
    },
    /// `app-control`: place a side panel (host or own) at an edge of a view, or clear it.
    Layout {
        view: String,
        side: Attachment,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        panel: Option<String>,
    },
    /// `app-control`: run a host command from the `start` event's list.
    Command {
        name: String,
        #[serde(default)]
        args: Value,
    },
    CanvasFrame {
        frame: surface::Frame,
    },
    Service {
        request: service_bus::Request,
    },
}

impl Operation {
    /// A notification that stays in the list until the person removes it.
    pub fn notify(message: impl Into<String>, severity: Severity) -> Self {
        Self::Notify {
            message: message.into(),
            severity,
            lifetime: Lifetime::Permanent,
            reach: Reach::Inside,
        }
    }

    /// A notification announced briefly and then dropped, for results nobody needs to keep.
    pub fn notify_temporary(message: impl Into<String>, severity: Severity) -> Self {
        Self::Notify {
            message: message.into(),
            severity,
            lifetime: Lifetime::Temporary,
            reach: Reach::Inside,
        }
    }

    /// A notification that stays in the list and is also announced on the desktop while the
    /// window is not in front, for something the person should learn of without looking.
    pub fn notify_outside(message: impl Into<String>, severity: Severity) -> Self {
        Self::Notify {
            message: message.into(),
            severity,
            lifetime: Lifetime::Permanent,
            reach: Reach::Outside,
        }
    }

    /// The permissions this operation acts with, where it reaches further than the extension's own drawing, and what it
    /// reaches: what a person is told of an extension's doings. Text from the extension is not among it, only names.
    pub fn deed(&self) -> Option<(&'static [Capability], String)> {
        use service_bus::Request;
        let of = |with: &'static [Capability], what: &str| Some((with, what.to_owned()));
        match self {
            Self::Notify { .. } => of(&[Capability::Notifications], ""),
            Self::ReadProcessCount => of(&[Capability::ProcessData], "process count"),
            Self::Command { name, .. } => of(&[Capability::AppControl], name),
            Self::Override { element, .. } => of(&[Capability::AppControl], element),
            Self::Layout { .. } => of(&[Capability::AppControl], "layout"),
            Self::Service {
                request: Request::Call { route, .. },
            } => Some((
                service_bus::acts_with(route)?,
                format!("{}.{}.{}", route.provider, route.service, route.member),
            )),
            _ => None,
        }
    }

    /// Checks this operation against the generation's effective grants.
    pub fn allowed_by(&self, grants: &BTreeSet<Capability>) -> bool {
        let has = |capability| grants.contains(&capability);
        match self {
            Self::Upsert { item } => {
                has(Capability::for_placement(item.placement))
                    && (item.canvas_ids().next().is_none()
                        || (has(Capability::HostedPage) && has(Capability::Canvas)))
            }
            Self::SetCells { .. } => has(Capability::ProcessColumn),
            Self::SetApplicationTags { .. } => has(Capability::ApplicationTag),
            Self::ReadProcessCount => has(Capability::ProcessData),
            Self::Notify { .. } => has(Capability::Notifications),
            Self::CanvasFrame { .. } => has(Capability::Canvas),
            Self::Service { request } => request.permitted_by(has),
            Self::Override { .. } | Self::Layout { .. } | Self::Command { .. } => {
                has(Capability::AppControl)
            }
            // These affect only this generation's own state (and still undergo schema validation).
            Self::SetSetting { .. } | Self::Remove { .. } => true,
        }
    }
}

// ---------------------------------------------------------------- host → plugin

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Event {
    Start {
        api: u32,
        host_version: String,
        settings: BTreeMap<String, Value>,
        /// Host elements a plugin may override or lay out, with their placement.
        elements: Vec<HostElement>,
        commands: Vec<HostCommand>,
    },
    /// Authoritative permission snapshot for this generation. An empty grant
    /// set means stop permission-dependent work and discard cached access.
    Permissions {
        /// False for the terminal notification issued after the generation is detached.
        active: bool,
        granted: BTreeSet<Capability>,
        revoked: BTreeSet<Capability>,
    },
    /// A one-way operation was denied by ingress. Contains no request or provider data.
    OperationDenied,
    Settings {
        settings: BTreeMap<String, Value>,
    },
    Action {
        action: String,
        #[serde(default, skip_serializing_if = "Value::is_null")]
        target: Value,
    },
    /// The process the user selected in a view (inspector tabs follow it), or none.
    Select {
        view: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        process: Option<ProcessInfo>,
    },
    /// The view the user is on; workspaces may pause work while hidden.
    View {
        view: String,
    },
    /// Sent only to the generation with the corresponding mounted workspace.
    Page {
        page: String,
        mount: u64,
        input: surface::Input,
    },
    /// Only the owner receives an event when the user opens its device card.
    DeviceSelected {
        item: String,
    },
    /// Every view and edge where one of this plugin's side panels is shown now (empty = hidden).
    Panel {
        item: String,
        placements: Vec<PanelPlacement>,
    },
    /// Where one of this plugin's attached windows stands now. `None` while it is not shown: the person did not choose
    /// it, the desktop shows no attached windows, or the Heresia window fills the screen.
    AttachedWindow {
        item: String,
        at: Option<Attached>,
    },
    /// Process set changes, `process-data` only. `reset` starts a fresh set; the host
    /// splits large sets over several events so each stays within the frame limit.
    Processes {
        #[serde(default)]
        reset: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        added: Vec<ProcessInfo>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        removed: Vec<ProcessRef>,
    },
    /// The current active application groups, sent only with `application-tag`.
    Applications {
        applications: Vec<ApplicationInfo>,
    },
    /// The process rows the user can see now (plus the selected one), for plugins that set
    /// `process_demand` in their manifest and hold `process-data`. Sent only when the
    /// set changes, at most a few times per second. `visible` is bounded by
    /// [`MAX_DEMAND_ROWS`]; rows not listed here are not on screen, so detailed per-row
    /// work (hashing, lookups, cells) can wait for them. The inventory in `processes`
    /// stays complete either way.
    ProcessDemand {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        visible: Vec<ProcessRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selected: Option<ProcessRef>,
    },
    /// Reply to `read-process-count`, or no sample if collection has not started.
    ProcessCount {
        sample: Option<ProcessCount>,
    },
    Service {
        delivery: service_bus::Delivery,
    },
    Stop,
}

/// A grouped application's opaque identity and display name, without process data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApplicationInfo {
    pub id: String,
    pub name: String,
}

/// Aggregate data from one process inventory sample, independent of delivery batches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessCount {
    pub sequence: u64,
    pub total: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessInfo {
    pub process: ProcessRef,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPlacement {
    pub view: String,
    pub side: Attachment,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostElement {
    pub id: String,
    pub placement: Placement,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostCommand {
    pub name: String,
    pub description: String,
}

// ---------------------------------------------------------------- validation

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("invalid manifest: {0}")]
    InvalidManifest(String),
    #[error("unsupported api_version {0}")]
    UnsupportedApi(u32),
    #[error("plugin does not support platform {0}")]
    UnsupportedPlatform(String),
    #[error("plugin requires Heresia {required} or newer; host is {host}")]
    HostVersion {
        required: semver::Version,
        host: semver::Version,
    },
    #[error("invalid host version: {0}")]
    InvalidHostVersion(#[from] semver::Error),
}

impl From<String> for PluginError {
    fn from(value: String) -> Self {
        Self::InvalidManifest(value)
    }
}

impl From<&str> for PluginError {
    fn from(value: &str) -> Self {
        Self::InvalidManifest(value.into())
    }
}

pub fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && !value.starts_with('.')
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn text_ok(value: &str, max: usize) -> bool {
    value.len() <= max
        && !value
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
}

fn label_ok(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, PluginError> {
        if text.len() > MAX_MANIFEST_BYTES {
            return Err("manifest too large".into());
        }
        let manifest: Self = toml::from_str(text)
            .map_err(|error| PluginError::InvalidManifest(error.to_string()))?;
        manifest.validate()?;
        Ok(manifest)
    }

    pub fn validate(&self) -> Result<(), PluginError> {
        if self.api_version != API_VERSION {
            return Err(PluginError::UnsupportedApi(self.api_version));
        }
        if !valid_id(&self.id)
            || self.id.eq_ignore_ascii_case(service_bus::HOST_PROVIDER)
            || !label_ok(&self.name)
            || !text_ok(&self.description, 1024)
        {
            return Err("invalid id, name or description".into());
        }
        let version_ok = self.version.split('.').count() == 3
            && self.version.split('.').all(|part| {
                !part.is_empty() && part.len() <= 9 && part.bytes().all(|b| b.is_ascii_digit())
            });
        if !version_ok {
            return Err("version must be major.minor.patch".into());
        }
        if self.platforms.as_ref().is_some_and(|platforms| {
            platforms.is_empty()
                || platforms.len() > 32
                || platforms.iter().any(|platform| {
                    platform.is_empty()
                        || platform.len() > 32
                        || !platform
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                })
        }) {
            return Err("platforms must be a non-empty list of OS names".into());
        }
        self.service.validate()?;
        if self.allows(Capability::Network) != self.network.is_some()
            || self
                .network
                .as_ref()
                .is_some_and(|network| !network.validate())
        {
            return Err("network requires one to eight distinct exact HTTPS origins".into());
        }
        service_bus::validate(self)?;
        unique(self.actions.iter().map(|a| a.id.as_str()), "action")?;
        for action in &self.actions {
            if let Some(operation) = action.executable {
                let (service, method) = match operation {
                    ExecutableAction::Hash => ("files", "sha256"),
                    ExecutableAction::Upload => ("http", "request"),
                };
                if action.confirm.is_none()
                    || !self.allows(Capability::ProcessData)
                    || !self.allows(Capability::ExecutableRead)
                    || !self.imports.iter().any(|import| {
                        import.provider == service_bus::HOST_PROVIDER
                            && import.service == service
                            && import.version == 1
                            && import.methods.iter().any(|name| name == method)
                    })
                {
                    return Err("executable actions require confirmation, process access and their host method".into());
                }
            }
            if !valid_id(&action.id)
                || !label_ok(&action.label)
                || action.confirm.as_deref().is_some_and(|c| !label_ok(c))
            {
                return Err(format!("invalid action {:?}", action.id).into());
            }
        }
        if self.reasons.iter().any(|(capability, reason)| {
            !self.allows(*capability) || !label_ok(reason) || reason.len() > MAX_REASON_BYTES
        }) {
            return Err("a reason is one line for a requested capability".into());
        }
        if self.process_demand && !self.allows(Capability::ProcessData) {
            return Err("process_demand requires the process-data capability".into());
        }
        if !self.search_commands.is_empty() && !self.allows(Capability::SearchCommands) {
            return Err("search commands require the search-commands capability".into());
        }
        if self.search_commands.len() > 32 {
            return Err("too many search commands".into());
        }
        let mut aliases = std::collections::BTreeSet::new();
        for command in &self.search_commands {
            let alias = command.alias.as_bytes();
            if alias.len() > 32
                || !alias.first().is_some_and(u8::is_ascii_alphanumeric)
                || !alias
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                || !aliases.insert(command.alias.to_ascii_lowercase())
            {
                return Err("invalid or duplicate search command alias".into());
            }
            let action = self
                .action(&command.action)
                .ok_or("unregistered search command action")?;
            if action.destructive && action.confirm.is_none() {
                return Err("destructive search commands require confirmation".into());
            }
        }
        unique(self.settings.iter().map(|s| s.key.as_str()), "setting")?;
        for setting in &self.settings {
            let kind_ok = match &setting.kind {
                SettingKind::Choice { options } => {
                    !options.is_empty()
                        && options.len() <= 64
                        && options.iter().all(|o| label_ok(o))
                }
                SettingKind::Number { min, max } => {
                    min.is_finite() && max.is_finite() && min <= max
                }
                SettingKind::Text { max_length, .. } => *max_length > 0 && *max_length <= 65536,
                SettingKind::Toggle => true,
            };
            let default_ok = setting.default.is_null()
                || if setting.is_secret() {
                    setting.default.as_str() == Some("")
                } else {
                    setting.accepts(&setting.default)
                };
            if !valid_id(&setting.key)
                || !label_ok(&setting.label)
                || !text_ok(&setting.help, 1024)
                || !kind_ok
                || !default_ok
            {
                return Err(format!("invalid setting {:?}", setting.key).into());
            }
        }
        if self.workspace_options.len() > MAX_ITEMS_PER_PLUGIN
            || (!self.workspace_options.is_empty() && !self.allows(Capability::Workspace))
        {
            return Err("invalid workspace options".into());
        }
        unique(
            self.workspace_options.values().map(String::as_str),
            "workspace toggle",
        )?;
        for (page, option) in &self.workspace_options {
            if !valid_id(page)
                || !self.settings.iter().any(|setting| {
                    setting.key == *option
                        && matches!(setting.kind, SettingKind::Toggle)
                        && setting.default != Value::Bool(true)
                })
            {
                return Err("workspace options must reference distinct default-off toggles".into());
            }
        }
        if self.items.len() > MAX_ITEMS_PER_PLUGIN {
            return Err("too many items".into());
        }
        unique(self.items.iter().map(|i| i.id.as_str()), "item")?;
        for item in &self.items {
            self.check_item(item)?;
        }
        Ok(())
    }

    /// Host compatibility is separate from syntax and the exact API-version contract.
    pub fn check_compatibility(
        &self,
        platform: &str,
        host_version: &str,
    ) -> Result<(), PluginError> {
        if self
            .platforms
            .as_ref()
            .is_some_and(|platforms| !platforms.iter().any(|supported| supported == platform))
        {
            return Err(PluginError::UnsupportedPlatform(platform.into()));
        }
        if let Some(required) = &self.min_heresia_version {
            let host = semver::Version::parse(host_version)?;
            if host.cmp_precedence(required).is_lt() {
                return Err(PluginError::HostVersion {
                    required: required.clone(),
                    host,
                });
            }
        }
        Ok(())
    }

    pub fn allows(&self, capability: Capability) -> bool {
        self.capabilities.contains(&capability)
    }

    pub fn is_workspace_option(&self, key: &str) -> bool {
        self.workspace_options.values().any(|option| option == key)
    }

    pub fn action(&self, id: &str) -> Option<&Action> {
        self.actions.iter().find(|action| action.id == id)
    }

    /// Structure, bounds, capability and action references of one item.
    pub fn check_item(&self, item: &Item) -> Result<(), String> {
        if item.side.is_some_and(|side| {
            item.placement == Placement::SidePanel
                && !PanelKind::Extension.attachments().contains(&side)
        }) {
            return Err(PANEL_ATTACHMENT.into());
        }
        if !valid_id(&item.id) || !label_ok(&item.title) {
            return Err("invalid item id or title".into());
        }
        if !self.allows(Capability::for_placement(item.placement)) {
            return Err(format!(
                "item {:?} needs the {:?} capability",
                item.id,
                Capability::for_placement(item.placement)
            ));
        }
        if item.views.len() > 32 || item.views.iter().any(|view| !valid_view(view)) {
            return Err("invalid views".into());
        }
        if item.placement == Placement::AttachedWindow {
            check_attached(item)?;
        } else if item.height.is_some() || item.attach.is_some() {
            return Err("only an attached window has a height and a side it is attached to".into());
        }
        if item.width.is_some_and(|w| !(40.0..=600.0).contains(&w)) {
            return Err("column width must be 40-600".into());
        }
        let mut count = 0;
        for node in &item.elements {
            self.check_node(node, 1, &mut count)?;
        }
        let mut ids = std::collections::BTreeSet::new();
        for id in item.canvas_ids() {
            if !matches!(
                item.placement,
                Placement::Workspace | Placement::SidePanel | Placement::AttachedWindow
            ) || !self.allows(Capability::HostedPage)
                || !self.allows(Capability::Canvas)
                || !ids.insert(id)
                || ids.len() > surface::MAX_CANVASES
            {
                return Err(
                    "canvas requires a workspace, a side panel or an attached window with unique, bounded canvas IDs"
                        .into(),
                );
            }
        }
        Ok(())
    }

    fn check_action(&self, action: &str) -> Result<(), String> {
        if self.action(action).is_none() {
            return Err(format!("unregistered action {action:?}"));
        }
        Ok(())
    }

    fn check_node(&self, node: &Node, depth: usize, count: &mut usize) -> Result<(), String> {
        *count += 1;
        if depth > MAX_DEPTH || *count > MAX_NODES_PER_ITEM {
            return Err("item tree too large or deep".into());
        }
        let ok = |text: &str| {
            if text_ok(text, MAX_TEXT) {
                Ok(())
            } else {
                Err("text too long or has control characters".to_owned())
            }
        };
        match node {
            Node::Heading { text } | Node::Text { text, .. } => ok(text),
            Node::Button { text, action, .. } => {
                ok(text)?;
                self.check_action(action)
            }
            Node::Progress {
                label,
                value,
                total,
            } => {
                ok(label)?;
                if !(value.is_finite()
                    && total.is_finite()
                    && *total > 0.0
                    && (0.0..=*total).contains(value))
                {
                    return Err("progress needs 0 <= value <= total, total > 0".into());
                }
                Ok(())
            }
            Node::Fields { pairs } => {
                if pairs.len() > 256 {
                    return Err("too many fields".into());
                }
                pairs
                    .iter()
                    .try_for_each(|(k, v)| ok(k).and_then(|()| ok(v)))
            }
            Node::Sparkline {
                label,
                detail,
                values,
                max,
                action,
                ..
            } => {
                ok(label)?;
                ok(detail)?;
                if values.len() > 512
                    || !max.is_finite()
                    || *max <= 0.0
                    || values.iter().any(|v| !v.is_finite())
                {
                    return Err("sparkline needs <= 512 finite values and max > 0".into());
                }
                action
                    .as_deref()
                    .map_or(Ok(()), |action| self.check_action(action))
            }
            Node::Table {
                columns,
                rows,
                select,
                ..
            } => {
                if columns.is_empty()
                    || columns.len() > MAX_TABLE_COLUMNS
                    || rows.len() > MAX_TABLE_ROWS
                {
                    return Err("table needs 1-16 columns and at most 2048 rows".into());
                }
                columns.iter().try_for_each(|c| ok(c))?;
                if let Some(select) = select {
                    self.check_action(select)?;
                }
                for row in rows {
                    if row.cells.len() != columns.len()
                        || row.key.is_empty()
                        || row.key.len() > 256
                        || row.menu.len() > 32
                    {
                        return Err("table row shape".into());
                    }
                    row.cells.iter().try_for_each(|c| ok(c))?;
                    for entry in &row.menu {
                        if !label_ok(&entry.label) {
                            return Err("menu label".into());
                        }
                        self.check_action(&entry.action)?;
                    }
                }
                *count += rows.len();
                Ok(())
            }
            Node::Card { title, c } => {
                ok(title)?;
                c.iter()
                    .try_for_each(|child| self.check_node(child, depth + 1, count))
            }
            Node::Canvas { id, label, height } => {
                if !valid_id(id) || !label_ok(label) || !(48..=1600).contains(height) {
                    return Err("invalid canvas id, accessible label or height".into());
                }
                Ok(())
            }
            Node::Row { c } | Node::Col { c } => c
                .iter()
                .try_for_each(|child| self.check_node(child, depth + 1, count)),
            Node::Rule | Node::Spacer => Ok(()),
        }
    }

    /// Checks an operation against this manifest. `app-control` gates host-wide effects.
    pub fn check_operation(&self, operation: &Operation) -> Result<(), String> {
        match operation {
            Operation::Upsert { item } => self.check_item(item),
            Operation::CanvasFrame { frame } => (self.allows(Capability::HostedPage)
                && self.allows(Capability::Canvas)
                && frame.valid())
            .then_some(())
            .ok_or_else(|| "invalid or undeclared canvas frame".into()),
            Operation::Remove { id } => valid_id(id)
                .then_some(())
                .ok_or_else(|| "invalid id".into()),
            Operation::SetCells { column, cells } => {
                if !valid_id(column)
                    || cells.len() > MAX_CELLS
                    || cells.iter().any(|cell| !text_ok(&cell.text, 64))
                {
                    return Err("invalid cells".into());
                }
                Ok(())
            }
            Operation::SetApplicationTags { tags } => {
                if !self.allows(Capability::ApplicationTag) {
                    return Err("needs the application-tag capability".into());
                }
                let mut ids = BTreeSet::new();
                if tags.len() > MAX_APPLICATION_TAGS
                    || tags.iter().any(|tag| {
                        tag.application.is_empty()
                            || tag.application.len() > MAX_APPLICATION_ID_BYTES
                            || !ids.insert(tag.application.as_str())
                            || tag.text.len() > MAX_APPLICATION_TAG_BYTES
                            || !label_ok(&tag.text)
                            || tag.text.contains(['\u{2028}', '\u{2029}'])
                    })
                {
                    return Err("invalid application tags".into());
                }
                Ok(())
            }
            Operation::ReadProcessCount => self
                .allows(Capability::ProcessData)
                .then_some(())
                .ok_or_else(|| "needs the process-data capability".into()),
            Operation::Notify { message, .. } => {
                if !self.allows(Capability::Notifications) {
                    return Err("needs the notifications capability".into());
                }
                text_ok(message, 1024)
                    .then_some(())
                    .ok_or_else(|| "invalid message".into())
            }
            Operation::SetSetting { key, value } => {
                if self.is_workspace_option(key) {
                    return Err(
                        "only the native Settings control changes a workspace option".into(),
                    );
                }
                let setting = self
                    .settings
                    .iter()
                    .find(|s| &s.key == key)
                    .ok_or("unknown setting")?;
                setting
                    .accepts(value)
                    .then_some(())
                    .ok_or_else(|| "invalid setting value".into())
            }
            Operation::Override { element, with, .. } => {
                self.require_control()?;
                if element.len() > 128 || with.as_deref().is_some_and(|w| !valid_id(w)) {
                    return Err("invalid override".into());
                }
                Ok(())
            }
            Operation::Layout {
                view, panel, side, ..
            } => {
                self.require_control()?;
                if !valid_view(view) || panel.as_deref().is_some_and(|p| p.len() > 200) {
                    return Err("invalid layout".into());
                }
                if !PanelKind::Extension.attachments().contains(side) {
                    return Err(PANEL_ATTACHMENT.into());
                }
                Ok(())
            }
            Operation::Command { name, .. } => {
                self.require_control()?;
                valid_id(name)
                    .then_some(())
                    .ok_or_else(|| "invalid command".into())
            }
            Operation::Service { request } => request
                .declared_by(self)
                .then_some(())
                .ok_or_else(|| service_bus::ROUTE_DENIED.into()),
        }
    }

    fn require_control(&self) -> Result<(), String> {
        self.allows(Capability::AppControl)
            .then_some(())
            .ok_or_else(|| "needs the app-control capability".into())
    }
}

/// An attached window has a size of its own within what one can be, belongs to the window and not to a view, and stands
/// at a place that can be kept.
fn check_attached(item: &Item) -> Result<(), String> {
    let within = |size: Option<f32>, range: std::ops::RangeInclusive<f32>| {
        size.is_some_and(|size| range.contains(&size))
    };
    if !within(item.width, ATTACHED_WIDTH) || !within(item.height, ATTACHED_HEIGHT) {
        return Err("an attached window is 120-480 by 60-480 points and says both".into());
    }
    if item.side.is_some() || !item.views.is_empty() {
        return Err("an attached window belongs to the window, not to a view or its edge".into());
    }
    if item.attach.is_some_and(|at| !at.valid()) {
        return Err("invalid offset of an attached window".into());
    }
    Ok(())
}

/// What the host answers when an extension's panel is attached over the middle of the window.
const PANEL_ATTACHMENT: &str = "an extension's panel is attached to the left or the right";

pub fn valid_view(view: &str) -> bool {
    CORE_VIEWS.contains(&view)
        || view
            .strip_prefix("plugin:")
            .and_then(|rest| rest.split_once('/'))
            .is_some_and(|(plugin, item)| valid_id(plugin) && valid_id(item))
}

fn unique<'a>(ids: impl Iterator<Item = &'a str>, what: &str) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(format!("duplicate {what} id {id:?}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"
api_version = 2
id = "demo.containers"
name = "Demo"
version = "1.2.3"
capabilities = ["workspace", "side-panel", "app-control"]

[[actions]]
id = "stop"
label = "Stop"
confirm = "Stop this container?"
destructive = true

[[settings]]
key = "token"
label = "Token"
kind = { type = "text", secret = true }

[[items]]
id = "main"
placement = "workspace"
title = "Containers"
elements = [{ k = "button", text = "Stop", action = "stop", target = "abc" }]

[service]
command = ["./bin/demo", "--serve"]
"#;

    #[test]
    fn an_attached_window_says_its_size_and_belongs_to_no_view() {
        use crate::layout::Side;
        let manifest = Manifest::parse(
            &MANIFEST.replace("\"side-panel\"", "\"side-panel\", \"attached-window\""),
        )
        .unwrap();
        let meter = Item {
            id: "meter".into(),
            placement: Placement::AttachedWindow,
            title: "Meter".into(),
            elements: vec![],
            side: None,
            views: vec![],
            order: 0,
            width: Some(120.),
            height: Some(120.),
            attach: Some(Attached {
                side: Side::Bottom,
                offset: 40.,
            }),
        };
        assert_eq!(manifest.check_item(&meter), Ok(()));
        assert_eq!(meter.attached_size(), Some((120., 120.)));
        // Written and read back it is the same, with the words of the reference.
        let written = serde_json::to_value(&meter).unwrap();
        assert_eq!(written["placement"], "attached-window");
        assert_eq!(written["attach"]["side"], "bottom");
        assert_eq!(serde_json::from_value::<Item>(written).unwrap(), meter);
        let refused = |change: fn(&mut Item)| {
            let mut item = meter.clone();
            change(&mut item);
            manifest.check_item(&item).is_err()
        };
        assert!(refused(|item| item.height = None), "it has no height");
        assert!(refused(|item| item.width = Some(119.)));
        assert!(refused(|item| item.height = Some(481.)));
        assert!(refused(|item| item.width = Some(f32::NAN)));
        assert!(refused(|item| item.views = vec!["apps".into()]));
        assert!(refused(|item| item.side = Some(Attachment::Left)));
        assert!(refused(|item| item.attach = Some(Attached {
            side: Side::Top,
            offset: -1.,
        })));
        // What is not one has neither a height nor a side of the window.
        assert!(refused(|item| item.placement = Placement::SidePanel));
        // It needs the capability of its own.
        let without = Manifest::parse(MANIFEST).unwrap();
        assert!(without.check_item(&meter).is_err());
    }

    #[test]
    fn hosted_canvas_is_admitted_only_on_a_workspace_or_side_panel_with_both_grants_declared() {
        let legacy = Manifest::parse(MANIFEST).unwrap();
        let page = serde_json::from_value::<Item>(serde_json::json!({
            "id":"plot", "title":"Plot", "placement":"workspace", "elements":[
              {"k":"card","title":"Samples","c":[
                {"k":"canvas","id":"graph","label":"Live graph","height":220}
              ]}
            ]
        }))
        .unwrap();
        assert!(legacy.check_item(&page).is_err());
        let opted_in = Manifest::parse(&MANIFEST.replace(
            "\"workspace\", \"side-panel\"",
            "\"workspace\", \"hosted-page\", \"canvas\", \"side-panel\"",
        ))
        .unwrap();
        assert!(opted_in.check_item(&page).is_ok());
        // A side panel can hold one too, and the same grants allow it; no other place does.
        assert!(
            opted_in
                .check_item(&Item {
                    placement: Placement::SidePanel,
                    ..page.clone()
                })
                .is_ok()
        );
        let everywhere = Manifest::parse(&MANIFEST.replace(
            "\"workspace\", \"side-panel\"",
            "\"workspace\", \"hosted-page\", \"canvas\", \"side-panel\", \"process-column\", \"inspector-tab\", \"status\"",
        ))
        .unwrap();
        for placement in [
            Placement::ProcessColumn,
            Placement::InspectorTab,
            Placement::Status,
        ] {
            let error = everywhere
                .check_item(&Item {
                    placement,
                    ..page.clone()
                })
                .unwrap_err();
            assert!(error.contains("canvas requires"), "{placement:?}: {error}");
        }
        assert!(
            legacy
                .check_item(&Item {
                    placement: Placement::SidePanel,
                    ..page.clone()
                })
                .is_err(),
            "without both grants a panel cannot hold one"
        );
        let mut duplicate = page.clone();
        duplicate.elements.extend(page.elements);
        assert!(opted_in.check_item(&duplicate).is_err());
    }

    #[test]
    fn execution_is_explicit_without_breaking_existing_process_packages() {
        let legacy = Manifest::parse(MANIFEST).unwrap();
        let process =
            Manifest::parse(&MANIFEST.replace("[service]", "[service]\nkind = 'process'")).unwrap();
        assert_eq!(legacy.service, process.service);
        for (declaration, expected) in [
            (
                "kind = 'wasm'\nabi = 1\nfile = 'bin/plugin.wasm'",
                Service::Wasm {
                    abi: 1,
                    file: "bin/plugin.wasm".into(),
                },
            ),
            (
                "kind = 'native-library'\nabi = 1\nfile = 'plugin.so'",
                Service::NativeLibrary {
                    abi: 1,
                    file: "plugin.so".into(),
                },
            ),
        ] {
            let old = "command = [\"./bin/demo\", \"--serve\"]";
            let text = MANIFEST.replace(old, declaration);
            assert_eq!(Manifest::parse(&text).unwrap().service, expected);
            assert!(Manifest::parse(&text.replace("abi = 1", "abi = 2")).is_err());
            assert!(Manifest::parse(&format!("{text}\n{old}")).is_err());
        }
        for file in [
            "../plugin.wasm",
            "/plugin.wasm",
            "sub/../p.wasm",
            "C:/p.wasm",
            "a\\b.wasm",
            "bin//p.wasm",
        ] {
            let text = MANIFEST.replace(
                "command = [\"./bin/demo\", \"--serve\"]",
                &format!("kind = 'wasm'\nabi = 1\nfile = '{file}'"),
            );
            assert!(Manifest::parse(&text).is_err(), "{file}");
        }
    }

    #[test]
    fn manifests_parse_and_enforce_capabilities_and_actions() {
        let manifest = Manifest::parse(MANIFEST).unwrap();
        assert!(manifest.settings[0].is_secret());
        let mut item = manifest.items[0].clone();
        item.placement = Placement::ProcessColumn;
        assert!(
            manifest
                .check_item(&item)
                .unwrap_err()
                .contains("capability")
        );
        item.placement = Placement::Workspace;
        item.elements = vec![Node::Button {
            text: "x".into(),
            action: "missing".into(),
            target: Value::Null,
            enabled: true,
        }];
        assert!(
            manifest
                .check_item(&item)
                .unwrap_err()
                .contains("unregistered")
        );
        assert!(Manifest::parse(&MANIFEST.replace("1.2.3", "1.2")).is_err());
        assert!(Manifest::parse(&MANIFEST.replace("api_version = 2", "api_version = 1")).is_err());
        assert!(
            Manifest::parse(&MANIFEST.replace("[service]", "shell = true\n[service]")).is_err()
        );
    }

    #[test]
    fn compatibility_fields_parse_without_changing_api_version() {
        let text =
            format!("platforms = ['linux', 'windows']\nmin_heresia_version = '1.2.3'\n{MANIFEST}");
        let parsed = Manifest::parse(&text);
        assert!(parsed.is_ok(), "{parsed:?}");
    }

    #[test]
    fn compatibility_rejects_unsupported_hosts_and_accepts_absent_fields() {
        let mut manifest = Manifest::parse(MANIFEST).unwrap();
        assert!(manifest.check_compatibility("linux", "0.1.0").is_ok());
        manifest.platforms = Some(vec!["windows".into()]);
        assert!(matches!(
            manifest.check_compatibility("linux", "0.1.0"),
            Err(PluginError::UnsupportedPlatform(_))
        ));
        manifest.platforms = Some(vec!["linux".into()]);
        manifest.min_heresia_version = Some("1.2.3".parse().unwrap());
        assert!(matches!(
            manifest.check_compatibility("linux", "1.2.2"),
            Err(PluginError::HostVersion { .. })
        ));
        assert!(manifest.check_compatibility("linux", "1.2.3").is_ok());
        assert!(manifest.check_compatibility("linux", "1.2.4").is_ok());
        assert!(
            manifest
                .check_compatibility("linux", "1.2.3-beta.1")
                .is_err()
        );
        manifest.min_heresia_version = Some("1.2.3+vendor.1".parse().unwrap());
        assert!(manifest.check_compatibility("linux", "1.2.3").is_ok());
        assert!(
            manifest
                .check_compatibility("linux", "1.2.3+other.2")
                .is_ok()
        );
        assert!(Manifest::parse(&format!("min_heresia_version = 'bad'\n{MANIFEST}")).is_err());
        assert!(matches!(
            Manifest::parse(&MANIFEST.replace("api_version = 2", "api_version = 3")),
            Err(PluginError::UnsupportedApi(3))
        ));
    }

    #[test]
    fn host_wide_operations_need_app_control() {
        let mut manifest = Manifest::parse(MANIFEST).unwrap();
        let hide = Operation::Override {
            element: "core/devices".into(),
            with: None,
            reset: false,
        };
        assert!(manifest.check_operation(&hide).is_ok());
        let layout = Operation::Layout {
            view: "apps".into(),
            side: Attachment::Left,
            panel: Some("core/devices".into()),
        };
        assert!(manifest.check_operation(&layout).is_ok());
        assert!(
            manifest
                .check_operation(&Operation::Layout {
                    view: "nowhere".into(),
                    side: Attachment::Left,
                    panel: None
                })
                .is_err()
        );
        manifest
            .capabilities
            .retain(|c| *c != Capability::AppControl);
        assert!(manifest.check_operation(&hide).is_err());
        assert!(
            manifest
                .check_operation(&Operation::Command {
                    name: "navigate".into(),
                    args: Value::Null
                })
                .is_err()
        );
    }

    #[test]
    fn application_tags_are_single_line_bounded_and_need_their_own_grant() {
        let kind = serde_json::json!({
            "op": "set-application-tags",
            "tags": [{"application": "com.example.Editor.desktop", "text": "test"}],
        });
        let decode = |value| serde_json::from_value::<Operation>(value).unwrap();
        let op = decode(kind.clone());
        let capability: Capability = serde_json::from_str("\"application-tag\"").unwrap();
        let legacy = Manifest::parse(MANIFEST).unwrap();
        let permitted = Manifest::parse(&MANIFEST.replace(
            "\"workspace\", \"side-panel\"",
            "\"workspace\", \"side-panel\", \"application-tag\"",
        ))
        .unwrap();
        assert!(!op.allowed_by(&BTreeSet::from([Capability::ProcessData])));
        assert!(op.allowed_by(&BTreeSet::from([capability])));
        assert!(legacy.check_operation(&op).is_err());
        assert!(permitted.check_operation(&op).is_ok());
        assert!(
            permitted
                .check_operation(&decode(serde_json::json!({
                    "op": "set-application-tags", "tags": [],
                })))
                .is_ok()
        );
        for bad_text in [" ", "tag\ncontinued", &"x".repeat(41)] {
            let mut value = kind.clone();
            value["tags"][0]["text"] = serde_json::json!(bad_text);
            assert!(permitted.check_operation(&decode(value)).is_err());
        }
        let duplicate = serde_json::json!({
            "op": "set-application-tags",
            "tags": [kind["tags"][0], kind["tags"][0]],
        });
        assert!(permitted.check_operation(&decode(duplicate)).is_err());
    }

    #[test]
    fn wire_forms_round_trip() {
        let op: Operation = serde_json::from_str(r#"{"op":"set-cells","column":"rep","cells":[{"process":{"pid":1,"start":2},"text":"0/70","tone":"good"}]}"#).unwrap();
        assert!(
            matches!(op, Operation::SetCells { ref cells, .. } if cells[0].tone == Some(Tone::Good))
        );
        let event = Event::Panel {
            item: "graphs".into(),
            placements: vec![PanelPlacement {
                view: "apps".into(),
                side: Attachment::Right,
            }],
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(
            text,
            r#"{"event":"panel","item":"graphs","placements":[{"view":"apps","side":"right"}]}"#
        );
        assert!(
            serde_json::from_str::<Operation>(
                r#"{"op":"upsert","item":{"id":"a","placement":"status","title":"t","script":"x"}}"#
            )
            .is_err()
        );
    }

    #[test]
    fn a_deed_names_the_permission_and_what_it_reached() {
        let call = |provider: &str, service: &str, member: &str| {
            Operation::Service {
                request: service_bus::Request::Call {
                    id: 1,
                    route: service_bus::Route {
                        provider: provider.into(),
                        service: service.into(),
                        version: 1,
                        member: member.into(),
                    },
                    payload: Value::Null,
                },
            }
            .deed()
        };
        assert_eq!(
            call("heresia", "http", "request"),
            Some((&[Capability::Network][..], "heresia.http.request".into()))
        );
        assert_eq!(
            call("other", "data", "get"),
            Some((&[Capability::ServiceBridge][..], "other.data.get".into()))
        );
        assert_eq!(
            call("heresia", "files", "sha256"),
            Some((
                &[Capability::ProcessData, Capability::ExecutableRead][..],
                "heresia.files.sha256".into()
            )),
            "every permission it needs"
        );
        // The clock needs none, so there is no permission to tell it beside.
        assert_eq!(call("heresia", "time", "now"), None);
        assert_eq!(Operation::Remove { id: "x".into() }.deed(), None);
    }

    #[test]
    fn a_reason_is_one_line_for_a_permission_that_is_asked_for() {
        let with = |reasons: &str| Manifest::parse(&format!("{MANIFEST}\n[reasons]\n{reasons}"));
        let told = with("side-panel = \"Shows the answer beside the process.\"").unwrap();
        assert_eq!(
            told.reasons[&Capability::SidePanel],
            "Shows the answer beside the process."
        );
        assert!(Manifest::parse(MANIFEST).unwrap().reasons.is_empty());
        for refused in [
            "network = \"Not asked for.\"".to_owned(),
            "side-panel = \" \"".to_owned(),
            "side-panel = \"two\\nlines\"".to_owned(),
            format!("side-panel = \"{}\"", "x".repeat(MAX_REASON_BYTES + 1)),
            "root = \"No such permission.\"".to_owned(),
        ] {
            assert!(with(&refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn process_demand_is_an_opt_in_that_needs_process_data() {
        let base = MANIFEST.replace(
            r#"capabilities = ["workspace", "side-panel", "app-control"]"#,
            r#"capabilities = ["process-data", "workspace"]"#,
        );
        assert!(!Manifest::parse(&base).unwrap().process_demand);
        let opted_in = format!("process_demand = true\n{base}");
        assert!(Manifest::parse(&opted_in).unwrap().process_demand);
        assert!(
            Manifest::parse(&format!("process_demand = true\n{MANIFEST}"))
                .unwrap_err()
                .to_string()
                .contains("process-data")
        );
        // The default stays absent from the serialized form, so existing packages are unchanged.
        let value = serde_json::to_value(Manifest::parse(&base).unwrap()).unwrap();
        assert!(value.get("process_demand").is_none(), "{value}");
        let value = serde_json::to_value(Manifest::parse(&opted_in).unwrap()).unwrap();
        assert_eq!(value["process_demand"], true);
    }

    #[test]
    fn process_demand_wire_form_is_bounded_and_round_trips() {
        let event = Event::ProcessDemand {
            visible: vec![ProcessRef { pid: 7, start: 9 }],
            selected: Some(ProcessRef { pid: 3, start: 4 }),
        };
        let text = serde_json::to_string(&event).unwrap();
        assert_eq!(
            text,
            r#"{"event":"process-demand","visible":[{"pid":7,"start":9}],"selected":{"pid":3,"start":4}}"#
        );
        assert_eq!(serde_json::from_str::<Event>(&text).unwrap(), event);
        let empty = serde_json::to_string(&Event::ProcessDemand {
            visible: Vec::new(),
            selected: None,
        })
        .unwrap();
        assert_eq!(empty, r#"{"event":"process-demand"}"#);
        let largest = Event::ProcessDemand {
            visible: (0..MAX_DEMAND_ROWS as u32)
                .map(|pid| ProcessRef {
                    pid: u32::MAX - pid,
                    start: u64::MAX,
                })
                .collect(),
            selected: Some(ProcessRef {
                pid: u32::MAX,
                start: u64::MAX,
            }),
        };
        assert!(serde_json::to_vec(&largest).unwrap().len() < crate::MAX_FRAME_BYTES / 16);
        // An older guest decodes against its own enum and must be able to ignore the new tag.
        assert!(
            serde_json::from_str::<Event>(r#"{"event":"process-demand","extra":1}"#).is_err(),
            "unknown fields stay rejected"
        );
    }

    #[test]
    fn a_notification_is_permanent_unless_its_sender_marks_it_temporary() {
        let decode = |text: &str| serde_json::from_str::<Operation>(text).unwrap();
        // Frames written before the field existed keep their meaning.
        assert_eq!(
            decode(r#"{"op":"notify","message":"Saved","severity":"success"}"#),
            Operation::notify("Saved", Severity::Success)
        );
        assert_eq!(
            decode(r#"{"op":"notify","message":"Hi"}"#),
            Operation::notify("Hi", Severity::Info)
        );
        assert_eq!(
            decode(r#"{"op":"notify","message":"Hi","severity":"error","lifetime":"temporary"}"#),
            Operation::notify_temporary("Hi", Severity::Error)
        );
        // Only the two kinds exist, spelled as every other enum of the wire.
        for bad in ["forever", "Permanent", "", "temp"] {
            let frame = format!(r#"{{"op":"notify","message":"Hi","lifetime":"{bad}"}}"#);
            assert!(serde_json::from_str::<Operation>(&frame).is_err(), "{bad}");
        }
        for bad in ["null", "7", "true"] {
            let frame = format!(r#"{{"op":"notify","message":"Hi","lifetime":{bad}}}"#);
            assert!(serde_json::from_str::<Operation>(&frame).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_default_lifetime_stays_off_the_wire_and_both_kinds_round_trip() {
        let wire = |operation: &Operation| serde_json::to_string(operation).unwrap();
        assert_eq!(
            wire(&Operation::notify("Saved", Severity::Success)),
            r#"{"op":"notify","message":"Saved","severity":"success"}"#
        );
        assert_eq!(
            wire(&Operation::notify_temporary("Saved", Severity::Success)),
            r#"{"op":"notify","message":"Saved","severity":"success","lifetime":"temporary"}"#
        );
        for operation in [
            Operation::notify("a", Severity::Error),
            Operation::notify_temporary("b", Severity::Info),
        ] {
            let decoded = serde_json::from_str::<Operation>(&wire(&operation)).unwrap();
            assert_eq!(decoded, operation);
        }
        // Spelling the default out is accepted and normalizes away.
        let explicit = serde_json::from_str::<Operation>(
            r#"{"op":"notify","message":"x","lifetime":"permanent"}"#,
        )
        .unwrap();
        assert_eq!(
            wire(&explicit),
            r#"{"op":"notify","message":"x","severity":"info"}"#
        );
    }

    #[test]
    fn a_notification_stays_inside_the_window_unless_its_sender_asks_for_the_desktop() {
        let decode = |text: &str| serde_json::from_str::<Operation>(text).unwrap();
        let wire = |operation: &Operation| serde_json::to_string(operation).unwrap();
        // The default stays off the wire, so a frame without the field means what it always did.
        assert_eq!(
            decode(r#"{"op":"notify","message":"Hi","reach":"inside"}"#),
            Operation::notify("Hi", Severity::Info)
        );
        assert_eq!(
            wire(&Operation::notify_outside("Hot", Severity::Warning)),
            r#"{"op":"notify","message":"Hot","severity":"warning","reach":"outside"}"#
        );
        // Reach and lifetime are independent: a brief word may reach the desktop too.
        let brief =
            decode(r#"{"op":"notify","message":"Done","lifetime":"temporary","reach":"outside"}"#);
        assert_eq!(
            brief,
            Operation::Notify {
                message: "Done".into(),
                severity: Severity::Info,
                lifetime: Lifetime::Temporary,
                reach: Reach::Outside,
            }
        );
        assert_eq!(decode(&wire(&brief)), brief);
        for bad in ["desktop", "Outside", "", "system"] {
            let frame = format!(r#"{{"op":"notify","message":"Hi","reach":"{bad}"}}"#);
            assert!(serde_json::from_str::<Operation>(&frame).is_err(), "{bad}");
        }
        for bad in ["null", "1", "true"] {
            let frame = format!(r#"{{"op":"notify","message":"Hi","reach":{bad}}}"#);
            assert!(serde_json::from_str::<Operation>(&frame).is_err(), "{bad}");
        }
    }

    #[test]
    fn lifetime_and_reach_change_neither_what_a_notification_needs_nor_how_long_it_may_be() {
        let legacy = Manifest::parse(MANIFEST).unwrap();
        let permitted = Manifest::parse(&MANIFEST.replace(
            "\"workspace\", \"side-panel\"",
            "\"workspace\", \"side-panel\", \"notifications\"",
        ))
        .unwrap();
        let every = |message: &str| {
            [
                Operation::notify(message, Severity::Info),
                Operation::notify_temporary(message, Severity::Info),
                Operation::notify_outside(message, Severity::Info),
            ]
        };
        for operation in every("Saved") {
            assert!(!operation.allowed_by(&BTreeSet::from([Capability::ProcessData])));
            assert!(operation.allowed_by(&BTreeSet::from([Capability::Notifications])));
            assert!(legacy.check_operation(&operation).is_err());
            assert!(permitted.check_operation(&operation).is_ok());
        }
        let longest = "x".repeat(1024);
        for operation in every(&longest) {
            assert!(permitted.check_operation(&operation).is_ok());
        }
        let too_long = "x".repeat(1025);
        for text in ["bell\u{7}", too_long.as_str()] {
            for operation in every(text) {
                assert!(permitted.check_operation(&operation).is_err(), "{text:?}");
            }
        }
    }
}
