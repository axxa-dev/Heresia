//! Versioned desktop preferences, never credentials or collected process data.
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// Explicit rendering API; no implicit software fallback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Renderer {
    #[cfg_attr(not(target_os = "macos"), default)]
    #[cfg_attr(target_os = "macos", value(skip))]
    Vulkan,
    #[value(name = "opengl")]
    #[cfg_attr(target_os = "macos", value(skip))]
    OpenGl,
    #[cfg_attr(target_os = "macos", default)]
    #[cfg_attr(not(target_os = "macos"), value(skip))]
    Metal,
    Software,
}

impl Renderer {
    #[cfg(not(target_os = "macos"))]
    pub const CHOICES: &'static [Self] = &[Self::Vulkan, Self::OpenGl, Self::Software];
    #[cfg(target_os = "macos")]
    pub const CHOICES: &'static [Self] = &[Self::Metal, Self::Software];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Vulkan => "Vulkan",
            Self::OpenGl => "OpenGL",
            Self::Metal => "Metal",
            Self::Software => "Software",
        }
    }

    /// The word `--renderer` takes for this renderer, for a launch that hands its own renderer on
    /// to a program it starts.
    pub const fn argument(self) -> &'static str {
        match self {
            Self::Vulkan => "vulkan",
            Self::OpenGl => "opengl",
            Self::Metal => "metal",
            Self::Software => "software",
        }
    }
}

/// Placement shared by the independently movable shell bars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarPosition {
    #[default]
    Top,
    Bottom,
    Hidden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusField {
    Summary,
    Refresh,
    Plugins,
    Message,
    Renderer,
}

impl StatusField {
    pub const ALL: [Self; 5] = [
        Self::Summary,
        Self::Refresh,
        Self::Plugins,
        Self::Message,
        Self::Renderer,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Summary => "Process count and selection",
            Self::Refresh => "Refresh status",
            Self::Plugins => "Plugin segments",
            Self::Message => "Application messages",
            Self::Renderer => "Graphics renderer",
        }
    }

    pub fn host_id(self) -> Option<&'static str> {
        match self {
            Self::Summary => Some("core/status/summary"),
            Self::Refresh => Some("core/status/refresh"),
            Self::Plugins => None,
            Self::Message => Some("core/status/message"),
            Self::Renderer => Some("core/status/renderer"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TabPosition {
    #[default]
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolbarPosition {
    #[default]
    Top,
    Bottom,
}

/// Where the Settings, Minimize, Maximize and Close discs of the header sit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowButtons {
    /// In the header row, after the plain icon buttons (the original placement).
    #[default]
    AlwaysShown,
    /// Hidden until the pointer approaches, or the keyboard opens, the actions button.
    OnApproach,
}

/// The edge of the screen at which a notification that reaches outside the window is announced
/// while the window is not in front.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticePlace {
    Top,
    #[default]
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Workspace {
    Processes,
    Resources,
    Inspect,
    Plugins,
    Services,
    /// A workspace contributed by a plugin; which one is `Config::plugin_view`.
    #[serde(rename = "plugin")]
    PluginView,
    Containers,
}
impl Workspace {
    /// Every workspace in default tab order; tabs a saved layout lacks are appended in this order.
    pub const ALL: [Self; 7] = [
        Self::Resources,
        Self::Processes,
        Self::Inspect,
        Self::Plugins,
        Self::Services,
        Self::PluginView,
        Self::Containers,
    ];
}

const LEGACY_PROCESS_COLUMNS: usize = 14;
pub const THREADS_COLUMN: usize = LEGACY_PROCESS_COLUMNS;
/// The retired State column keeps its numeric slot so saved widths and order still load.
pub const RETIRED_STATE_COLUMN: usize = 5;
/// Retains the location of contributed columns in saved layouts, never a visible column.
pub const PLUGIN_COLUMN_ANCHOR: usize = 7;
pub const PROCESS_COLUMNS: usize = LEGACY_PROCESS_COLUMNS + 1;
pub const DEFAULT_COLUMN_ORDER: [usize; PROCESS_COLUMNS] =
    [0, 1, 3, 2, 8, 9, THREADS_COLUMN, 4, 13, 5, 6, 7, 10, 11, 12];
pub const DEFAULT_HIDDEN_COLUMNS: [usize; 3] = [10, 11, 12];

pub const PROCESS_COLUMN_LABELS: [&str; PROCESS_COLUMNS] = [
    "Name",
    "PID",
    "CPU %",
    "Memory",
    "I/O · interval",
    "", // Retired State slot.
    "Publisher",
    "", // Alignment anchor for contributed columns; never displayed.
    "GPU %",
    "GPU memory",
    "Read · interval",
    "Write · interval",
    "Parent PID",
    "Uptime",
    "Threads",
];

/// Stable host element id of a process column, e.g. `core/column/cpu`.
pub fn process_column_element(column: usize) -> String {
    let slug: String = PROCESS_COLUMN_LABELS[column]
        .split(" · ")
        .next()
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    format!("core/column/{}", slug.trim_matches('-').replace("--", "-"))
}

pub const fn is_core_process_column(column: usize) -> bool {
    column < PROCESS_COLUMNS && !matches!(column, RETIRED_STATE_COLUMN | PLUGIN_COLUMN_ANCHOR)
}

fn deserialize_columns<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<[usize; PROCESS_COLUMNS], D::Error> {
    let mut columns = Vec::<usize>::deserialize(deserializer)?;
    if columns.len() == 8 {
        let mut sorted = columns.clone();
        sorted.sort_unstable();
        if sorted != (0..8).collect::<Vec<_>>() {
            return Err(serde::de::Error::custom(
                "Invalid legacy process column layout",
            ));
        }
        columns.extend(8..LEGACY_PROCESS_COLUMNS);
    }
    if columns.len() == LEGACY_PROCESS_COLUMNS
        && let Some(memory) = columns.iter().position(|&column| column == 3)
    {
        columns.insert(memory + 1, THREADS_COLUMN);
    }
    columns
        .try_into()
        .map_err(|_| serde::de::Error::custom("Invalid process column count"))
}

fn serialize_columns<S: serde::Serializer>(
    columns: &[usize; PROCESS_COLUMNS],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    // Keep unchanged layouts readable by the previous release.
    if columns.windows(2).any(|pair| pair == [3, THREADS_COLUMN]) {
        serializer.collect_seq(columns.iter().copied().filter(|&id| id != THREADS_COLUMN))
    } else {
        columns.serialize(serializer)
    }
}

fn deserialize_column_widths<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<[u16; PROCESS_COLUMNS], D::Error> {
    let mut widths = Vec::<u16>::deserialize(deserializer)?;
    if widths.len() == LEGACY_PROCESS_COLUMNS {
        widths.push(0);
    }
    widths
        .try_into()
        .map_err(|_| serde::de::Error::custom("Invalid process column width count"))
}

fn serialize_column_widths<S: serde::Serializer>(
    widths: &[u16; PROCESS_COLUMNS],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if widths[THREADS_COLUMN] == 0 {
        widths[..LEGACY_PROCESS_COLUMNS].serialize(serializer)
    } else {
        widths.serialize(serializer)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessMetric {
    Cpu,
    Memory,
    Gpu,
    GpuMemory,
    Threads,
    Io,
}

impl ProcessMetric {
    pub const ALL: [Self; 6] = [
        Self::Cpu,
        Self::Memory,
        Self::Gpu,
        Self::GpuMemory,
        Self::Threads,
        Self::Io,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Gpu => "GPU",
            Self::GpuMemory => "GPU memory",
            Self::Threads => "Threads",
            Self::Io => "I/O",
        }
    }
}

const DEFAULT_PROCESS_METRICS: [ProcessMetric; 3] = [
    ProcessMetric::Cpu,
    ProcessMetric::Memory,
    ProcessMetric::Gpu,
];

fn default_process_metrics(metrics: &[ProcessMetric]) -> bool {
    metrics == DEFAULT_PROCESS_METRICS
}

/// One installed plugin's persisted state. Secret settings are never stored here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginConfig {
    pub enabled: bool,
    /// Digest of the package reviewed by the user; a changed package needs new approval.
    pub digest: String,
    /// None means permissions have not been reviewed; legacy records need explicit approval.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub granted_capabilities: Option<std::collections::BTreeSet<heresia_api::api::Capability>>,
    /// Workspace toggles chosen in native Settings for this reviewed package.
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub workspace_options: std::collections::BTreeSet<String>,
    pub settings: std::collections::BTreeMap<String, toml::Value>,
}

/// What occupies each edge of one view. Values are `core/devices` or `plugin:<id>/<item>`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SidePanels {
    pub left: Option<String>,
    pub right: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProcessRowOrder {
    pub tree: Vec<heresia_core::ProcessKey>,
    pub flat: Vec<heresia_core::ProcessKey>,
}

impl ProcessRowOrder {
    pub fn get(&self, tree: bool) -> &Vec<heresia_core::ProcessKey> {
        if tree { &self.tree } else { &self.flat }
    }

    pub fn get_mut(&mut self, tree: bool) -> &mut Vec<heresia_core::ProcessKey> {
        if tree { &mut self.tree } else { &mut self.flat }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowDensity {
    Compact,
    #[default]
    Standard,
    Spacious,
}

impl RowDensity {
    pub fn height(self) -> f32 {
        match self {
            Self::Compact => 34.,
            Self::Standard => 46.,
            Self::Spacious => 56.,
        }
    }
}

/// The pages whose rows have a size of their own (`Config::page_scales`).
pub const SCALED_PAGES: [Workspace; 3] = [
    Workspace::Processes,
    Workspace::Services,
    Workspace::Containers,
];
/// The smallest and largest size of one page's rows, pictures and text.
pub const PAGE_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.75..=2.0;

/// Where the Properties panel lives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InspectorPlacement {
    /// A floating, modal-style overlay in the middle of the window.
    #[default]
    Centered,
    /// A side panel attached to the right edge of the window.
    Docked,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InventoryColumns {
    pub order: [usize; 4],
    pub hidden: [bool; 4],
    pub widths: [u16; 4],
}

impl Default for InventoryColumns {
    fn default() -> Self {
        Self {
            order: [0, 1, 2, 3],
            hidden: [false; 4],
            widths: [0; 4],
        }
    }
}

impl InventoryColumns {
    pub fn move_column(&mut self, from: usize, to: usize) {
        let source = self
            .order
            .iter()
            .position(|&column| column == from)
            .unwrap();
        let target = self.order.iter().position(|&column| column == to).unwrap();
        if source < target {
            self.order[source..=target].rotate_left(1);
        } else if source > target {
            self.order[target..=source].rotate_right(1);
        }
    }

    pub fn can_hide_column(&self) -> bool {
        self.hidden
            .iter()
            .filter(|&&hidden| !hidden)
            .nth(1)
            .is_some()
    }

    pub fn set_column_visible(&mut self, column: usize, visible: bool) {
        if visible || self.can_hide_column() {
            self.hidden[column] = !visible;
        }
    }

    fn is_valid(&self) -> bool {
        let mut order = self.order;
        order.sort_unstable();
        order == [0, 1, 2, 3]
            && self.hidden.iter().any(|&hidden| !hidden)
            && self
                .widths
                .iter()
                .all(|&width| width == 0 || (54..=1600).contains(&width))
    }
}

/// Settings for the native Containers workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContainersConfig {
    /// A local socket or named pipe. Empty discovers local Docker and Podman engines.
    pub endpoint: String,
}

/// Absolute slots in the complete order, including hidden native entries and offline contributions.
pub type ContributionSlots = BTreeMap<String, usize>;
pub const MAX_CONTRIBUTION_SLOTS: usize = 256;

fn valid_slots(slots: &ContributionSlots, native: usize) -> bool {
    let mut occupied = BTreeSet::new();
    slots.len() <= MAX_CONTRIBUTION_SLOTS
        && slots.iter().all(|(reference, &index)| {
            index < native + slots.len()
                && occupied.insert(index)
                && crate::plugin_host::parse_reference(reference).is_some_and(|(plugin, item)| {
                    heresia_api::api::valid_id(plugin) && heresia_api::api::valid_id(item)
                })
        })
}

/// Persistent user preferences, including opaque process identities used only for layout.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub version: u32,
    pub renderer: Renderer,
    pub language: heresia_api::language::Language,
    pub interval_ms: u64,
    pub dark: bool,
    pub reduce_motion: bool,
    pub typing_opens_search: bool,
    /// Whether crash capture runs: the window starts `heresia-diag`, which writes a minidump to the diagnostics folder when
    /// the window crashes or hangs (Linux). Never sent anywhere. Off by default.
    pub crash_capture: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub update_automatically: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub restart_after_update: bool,
    /// Legacy input. Dark appearance now always uses pure black.
    #[serde(skip_serializing)]
    pub amoled: bool,
    pub show_details: bool,
    pub inspector_width: u16,
    #[serde(skip_serializing_if = "is_default_placement")]
    pub inspector_placement: InspectorPlacement,
    /// Selecting a process row opens Properties; otherwise only Enter, a double click or the
    /// menu does. The key keeps the name it had when the panel was called Quick View, so saved
    /// profiles still apply.
    #[serde(skip_serializing_if = "is_false")]
    pub quick_view_on_select: bool,
    /// Entry ids of the process right-click menu, in the user's order. Unknown ids are
    /// ignored and entries not listed follow in their default order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub process_menu_order: Vec<String>,
    /// Entry ids the user hid from the process right-click menu.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub process_menu_hidden: Vec<String>,
    /// Entry ids of the application group right-click menu, in the user's order. Unknown ids
    /// are ignored and entries not listed follow in their default order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub app_menu_order: Vec<String>,
    /// Entry ids the user hid from the application group right-click menu.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub app_menu_hidden: Vec<String>,
    /// The owner's decisions about which services belong to which application, keyed by
    /// application identity, manager and unit. A confirmed link adds the service's processes
    /// to the application; a dismissed one is not suggested again. Choices about a unit that
    /// no longer exists are ignored and can be removed in Settings.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub service_links: Vec<heresia_core::ServiceLink>,
    pub hardware_panel_width: u16,
    pub hardware_panel_open: Option<bool>,
    pub title_position: BarPosition,
    pub status_position: BarPosition,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub hidden_status_fields: BTreeSet<StatusField>,
    /// Extension status items the user hid from the status bar, as `plugin/item`. Hiding only stops the display;
    /// the extension's Status bar permission is managed under Settings → Permissions.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub hidden_status_items: BTreeSet<String>,
    pub toolbar_position: ToolbarPosition,
    /// Main navigation and window controls; top by default.
    pub header_position: ToolbarPosition,
    /// Whether the Settings and window discs are always in the header or appear on approach.
    #[serde(skip_serializing_if = "is_default_window_buttons")]
    pub window_buttons: WindowButtons,
    /// Where a notification that reaches outside the window is announced; the bottom when absent.
    #[serde(skip_serializing_if = "is_default_notice_place")]
    pub notice_place: NoticePlace,
    #[serde(
        deserialize_with = "deserialize_columns",
        serialize_with = "serialize_columns"
    )]
    pub column_order: [usize; PROCESS_COLUMNS],
    #[serde(
        deserialize_with = "deserialize_column_widths",
        serialize_with = "serialize_column_widths"
    )]
    pub column_widths: [u16; PROCESS_COLUMNS],
    /// Marks the one-time migration from the original fourteen-column defaults.
    #[serde(default)]
    pub column_layout_version: u32,
    pub hidden_columns: Vec<usize>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin_column_visibility: BTreeMap<String, bool>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin_column_slots: ContributionSlots,
    #[serde(skip_serializing_if = "default_inventory_columns")]
    pub services_columns: InventoryColumns,
    #[serde(skip_serializing_if = "default_inventory_columns")]
    pub containers_columns: InventoryColumns,
    pub containers: ContainersConfig,
    pub process_row_order: ProcessRowOrder,
    /// One or more shortcuts per command; an empty value unbinds it.
    pub keybinds: crate::keybinds::Overrides,
    /// Whether the commands that work without the window in front are also registered with the
    /// desktop, so they act while another window has focus. Off by default.
    #[serde(skip_serializing_if = "is_false")]
    pub bindings_outside: bool,
    pub performance: heresia_core::performance::Preferences,
    #[serde(skip_serializing_if = "default_process_metrics")]
    pub process_metrics: Vec<ProcessMetric>,
    // Read-only migration inputs; live graphs use `performance` exclusively.
    #[serde(skip_serializing)]
    pub quick_cpu: bool,
    #[serde(skip_serializing)]
    pub quick_memory: bool,
    #[serde(skip_serializing)]
    pub quick_io: bool,
    #[serde(skip_serializing)]
    pub quick_network: bool,
    pub tree_view: bool,
    pub last_workspace: Workspace,
    /// Installed plugins by id: enabled state, approved digest and saved non-secret settings.
    pub plugins: std::collections::BTreeMap<String, PluginConfig>,
    /// Side panels per view (`performance`, `apps`, `services`, `containers`, `plugin:<id>/<item>`).
    pub side_panels: std::collections::BTreeMap<String, SidePanels>,
    /// The plugin workspace shown when `last_workspace` is the plugin view.
    pub plugin_view: Option<String>,
    // Older layouts retain their settings-page entries for compatibility.
    pub tab_position: TabPosition,
    pub tab_order: Vec<Workspace>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin_tab_slots: ContributionSlots,
    pub tab_widths: std::collections::BTreeMap<Workspace, u16>,
    pub tab_gap: u8,
    pub hidden_tabs: Vec<Workspace>,
    pub scale: f32,
    /// The size of text relative to the default, used only while `scale_text_separately` is on;
    /// otherwise text follows `scale` with the rest of the interface.
    pub text_scale: f32,
    pub scale_text_separately: bool,
    pub row_density: RowDensity,
    /// The size of one page's rows, their pictures and their text (Apps, Services, Containers),
    /// under the interface and text scales, which apply on top of it. A page not listed is at 1.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub page_scales: std::collections::BTreeMap<Workspace, f32>,
    pub show_process_status_badges: bool,
    #[serde(skip_serializing)]
    pub compact: bool,
    pub show_io: bool,
    pub show_parent: bool,
    pub accent: [u8; 3],
}
impl Default for Config {
    fn default() -> Self {
        Self {
            version: 2,
            renderer: Renderer::default(),
            language: heresia_api::language::Language::ENGLISH,
            interval_ms: 1500,
            dark: true,
            reduce_motion: false,
            typing_opens_search: false,
            crash_capture: false,
            update_automatically: false,
            restart_after_update: false,
            amoled: true,
            show_details: true,
            inspector_width: 380,
            inspector_placement: InspectorPlacement::default(),
            quick_view_on_select: false,
            process_menu_order: Vec::new(),
            process_menu_hidden: Vec::new(),
            app_menu_order: Vec::new(),
            app_menu_hidden: Vec::new(),
            service_links: Vec::new(),
            hardware_panel_width: 280,
            hardware_panel_open: None,
            title_position: BarPosition::Bottom,
            status_position: BarPosition::Hidden,
            hidden_status_fields: BTreeSet::new(),
            hidden_status_items: BTreeSet::new(),
            toolbar_position: ToolbarPosition::Top,
            header_position: ToolbarPosition::Top,
            window_buttons: WindowButtons::AlwaysShown,
            notice_place: NoticePlace::Bottom,
            column_order: DEFAULT_COLUMN_ORDER,
            column_widths: [0; PROCESS_COLUMNS],
            column_layout_version: 1,
            hidden_columns: DEFAULT_HIDDEN_COLUMNS.to_vec(),
            plugin_column_visibility: BTreeMap::new(),
            plugin_column_slots: BTreeMap::new(),
            process_row_order: ProcessRowOrder::default(),
            services_columns: InventoryColumns::default(),
            containers_columns: InventoryColumns::default(),
            containers: ContainersConfig::default(),
            keybinds: std::collections::BTreeMap::new(),
            bindings_outside: false,
            performance: heresia_core::performance::Preferences::default(),
            process_metrics: DEFAULT_PROCESS_METRICS.to_vec(),
            quick_cpu: false,
            quick_memory: false,
            quick_io: false,
            quick_network: false,
            tree_view: true,
            last_workspace: Workspace::Processes,
            plugins: std::collections::BTreeMap::new(),
            side_panels: std::collections::BTreeMap::from([(
                "performance".to_owned(),
                SidePanels {
                    left: Some("core/devices".into()),
                    right: None,
                },
            )]),
            plugin_view: None,
            tab_position: TabPosition::Bottom,
            tab_order: Workspace::ALL.to_vec(),
            plugin_tab_slots: BTreeMap::new(),
            tab_widths: std::collections::BTreeMap::new(),
            tab_gap: 4,
            hidden_tabs: Vec::new(),
            scale: 1.0,
            text_scale: 1.0,
            scale_text_separately: false,
            row_density: RowDensity::Standard,
            page_scales: std::collections::BTreeMap::new(),
            show_process_status_badges: true,
            compact: false,
            show_io: true,
            show_parent: true,
            accent: [116, 197, 238],
        }
    }
}
fn is_default_placement(placement: &InspectorPlacement) -> bool {
    *placement == InspectorPlacement::default()
}
fn is_default_window_buttons(value: &WindowButtons) -> bool {
    *value == WindowButtons::default()
}
fn is_default_notice_place(value: &NoticePlace) -> bool {
    *value == NoticePlace::default()
}
fn is_false(value: &bool) -> bool {
    !*value
}
fn default_inventory_columns(columns: &InventoryColumns) -> bool {
    columns == &InventoryColumns::default()
}

pub(crate) struct SettingsLock(std::fs::File);

impl Drop for SettingsLock {
    fn drop(&mut self) {
        // Release explicitly: a concurrent process spawn can temporarily inherit
        // an open file description until exec, even when the descriptor is CLOEXEC.
        let _ = self.0.unlock();
    }
}

impl Config {
    pub fn inventory_columns(&self, workspace: Workspace) -> &InventoryColumns {
        match workspace {
            Workspace::Services => &self.services_columns,
            Workspace::Containers => &self.containers_columns,
            _ => unreachable!("only inventories provide this layout"),
        }
    }

    pub fn inventory_columns_mut(&mut self, workspace: Workspace) -> &mut InventoryColumns {
        match workspace {
            Workspace::Services => &mut self.services_columns,
            Workspace::Containers => &mut self.containers_columns,
            _ => unreachable!("only inventories provide this layout"),
        }
    }

    pub fn process_column_visible(&self, column: usize) -> bool {
        column != RETIRED_STATE_COLUMN
            && !self.hidden_columns.contains(&column)
            && (column != 4 || self.show_io)
    }

    pub fn set_process_column_visible(&mut self, column: usize, visible: bool) {
        if column == 0 || !is_core_process_column(column) {
            return;
        }
        self.hidden_columns.retain(|&hidden| hidden != column);
        if column == 4 {
            self.show_io = visible;
        } else if !visible {
            self.hidden_columns.push(column);
        }
    }

    pub fn plugin_column_visible(&self, reference: &str) -> bool {
        self.plugin_column_visibility
            .get(reference)
            .copied()
            .unwrap_or_else(|| self.process_column_visible(PLUGIN_COLUMN_ANCHOR))
    }

    pub fn set_plugin_column_visible(&mut self, reference: &str, visible: bool) {
        if visible == self.process_column_visible(PLUGIN_COLUMN_ANCHOR) {
            self.plugin_column_visibility.remove(reference);
        } else if self.plugin_column_visibility.len() < 256 {
            self.plugin_column_visibility
                .insert(reference.to_owned(), visible);
        }
    }

    /// The size of one page's rows, pictures and text; see `page_scales`.
    pub fn page_scale(&self, page: Workspace) -> f32 {
        self.page_scales.get(&page).copied().unwrap_or(1.)
    }

    /// Navigation, providers and Performance have their own serialized transactions.
    pub fn same_preferences(&self, other: &Self) -> bool {
        self.renderer == other.renderer
            && self.language == other.language
            && self.interval_ms == other.interval_ms
            && self.dark == other.dark
            && self.reduce_motion == other.reduce_motion
            && self.typing_opens_search == other.typing_opens_search
            && self.crash_capture == other.crash_capture
            && self.update_automatically == other.update_automatically
            && self.restart_after_update == other.restart_after_update
            && self.show_details == other.show_details
            && self.inspector_width == other.inspector_width
            && self.hardware_panel_width == other.hardware_panel_width
            && self.hardware_panel_open == other.hardware_panel_open
            && self.title_position == other.title_position
            && self.status_position == other.status_position
            && self.hidden_status_fields == other.hidden_status_fields
            && self.hidden_status_items == other.hidden_status_items
            && self.toolbar_position == other.toolbar_position
            && self.header_position == other.header_position
            && self.window_buttons == other.window_buttons
            && self.notice_place == other.notice_place
            && self.column_order == other.column_order
            && self.column_widths == other.column_widths
            && self.hidden_columns == other.hidden_columns
            && self.plugin_column_visibility == other.plugin_column_visibility
            && self.plugin_column_slots == other.plugin_column_slots
            && self.services_columns == other.services_columns
            && self.containers_columns == other.containers_columns
            && self.process_menu_order == other.process_menu_order
            && self.process_menu_hidden == other.process_menu_hidden
            && self.app_menu_order == other.app_menu_order
            && self.app_menu_hidden == other.app_menu_hidden
            && self.containers == other.containers
            && self.process_metrics == other.process_metrics
            && self.process_row_order == other.process_row_order
            && self.keybinds == other.keybinds
            && self.bindings_outside == other.bindings_outside
            && self.tree_view == other.tree_view
            && self.tab_position == other.tab_position
            && self.tab_widths == other.tab_widths
            && self.tab_gap == other.tab_gap
            && self.hidden_tabs == other.hidden_tabs
            && self.scale == other.scale
            && self.text_scale == other.text_scale
            && self.scale_text_separately == other.scale_text_separately
            && self.row_density == other.row_density
            && self.page_scales == other.page_scales
            && self.show_process_status_badges == other.show_process_status_badges
            && self.show_io == other.show_io
            && self.show_parent == other.show_parent
            && self.accent == other.accent
            && self.plugins == other.plugins
            && self.side_panels == other.side_panels
            && self.plugin_view == other.plugin_view
            && self.service_links == other.service_links
    }

    pub fn save_preferences(&self, path: &Path) -> Result<(), String> {
        self.save_preferences_inner(path, false)
    }

    pub(crate) fn save_window_preferences(&self, path: &Path) -> Result<(), String> {
        self.save_preferences_inner(path, true)
    }

    fn save_preferences_inner(&self, path: &Path, keep_extensions: bool) -> Result<(), String> {
        let _lock = Self::lock(path)?;
        let current = Self::load(path)?;
        let mut next = self.clone();
        next.performance = current.performance;
        next.last_workspace = current.last_workspace;
        next.tab_order = current.tab_order;
        next.plugin_tab_slots = current.plugin_tab_slots;
        if keep_extensions {
            next.plugins = current.plugins;
        }
        next.write_locked(path)
    }
    pub(crate) fn save_navigation(
        path: &Path,
        workspace: Workspace,
        order: Vec<Workspace>,
        slots: ContributionSlots,
    ) -> Result<(), String> {
        let _lock = Self::lock(path)?;
        let mut config = Self::load(path)?;
        config.last_workspace = workspace;
        config.tab_order = order;
        config.plugin_tab_slots = slots;
        config.write_locked(path)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self =
            toml::from_str(text).map_err(|_| "Invalid settings document".to_owned())?;
        if !matches!(config.version, 1 | 2) {
            return Err("Unsupported settings version".into());
        }
        let document: toml::Value =
            toml::from_str(text).map_err(|_| "Invalid settings document")?;
        if document.get("row_density").is_none() && config.compact {
            config.row_density = RowDensity::Compact;
        }
        if document
            .get("column_order")
            .and_then(toml::Value::as_array)
            .is_some_and(|columns| columns.len() == 8)
        {
            for column in DEFAULT_HIDDEN_COLUMNS {
                if !config.hidden_columns.contains(&column) {
                    config.hidden_columns.push(column);
                }
            }
        }
        if document.get("performance").is_none() {
            for (enabled, id) in [
                (config.quick_cpu, "cpu/utilization"),
                (config.quick_memory, "memory/used"),
                (config.quick_io, "process-io/total"),
                (config.quick_network, "network-total/total"),
            ] {
                if enabled {
                    config.performance.quick_graphs.push(id.into());
                }
            }
        }
        config.performance.validate()?;
        config.version = 2;
        if !(250..=60_000).contains(&config.interval_ms) {
            return Err("Refresh must be between 250 and 60000 ms".into());
        }
        crate::keybinds::validate(&config.keybinds)?;
        if !config.scale.is_finite() || !(0.75..=2.5).contains(&config.scale) {
            return Err("UI scale must be between 0.75 and 2.5".into());
        }
        if !config.text_scale.is_finite() || !(0.75..=2.5).contains(&config.text_scale) {
            return Err("Text scale must be between 0.75 and 2.5".into());
        }
        if config.page_scales.iter().any(|(page, scale)| {
            !SCALED_PAGES.contains(page) || !scale.is_finite() || !PAGE_SCALE_RANGE.contains(scale)
        }) {
            return Err(
                "Page sizes must be between 0.75 and 2 for Apps, Services and Containers".into(),
            );
        }
        if config.plugins.len() > 256
            || config
                .plugins
                .keys()
                .any(|id| !heresia_api::api::valid_id(id))
            || config.side_panels.len() > 64
            || config.side_panels.iter().any(|(view, panels)| {
                !heresia_api::api::valid_view(view)
                    || [&panels.left, &panels.right]
                        .into_iter()
                        .flatten()
                        .any(|panel| panel.len() > 200)
            })
            || config.plugin_view.as_deref().is_some_and(|view| {
                !heresia_api::api::valid_view(view) || !view.starts_with("plugin:")
            })
            || config.hidden_status_items.len() > 256
            || config.hidden_status_items.iter().any(|key| {
                key.split_once('/').is_none_or(|(plugin, item)| {
                    !heresia_api::api::valid_id(plugin) || item.is_empty() || item.len() > 200
                })
            })
        {
            return Err("Invalid plugin preferences".into());
        }
        if config.service_links.len() > heresia_core::MAX_LINKS
            || config.service_links.iter().any(|link| !link.is_valid())
            || config
                .service_links
                .iter()
                .enumerate()
                .any(|(index, link)| {
                    config.service_links[..index].iter().any(|earlier| {
                        earlier.app == link.app
                            && earlier.manager == link.manager
                            && earlier.unit == link.unit
                    })
                })
        {
            return Err("Invalid service links".into());
        }
        let mut columns = config.column_order;
        columns.sort_unstable();
        if columns != std::array::from_fn(|index| index)
            || config
                .hidden_columns
                .iter()
                .any(|column| !(1..PROCESS_COLUMNS).contains(column))
            || config
                .hidden_columns
                .iter()
                .enumerate()
                .any(|(index, column)| config.hidden_columns[..index].contains(column))
            || !valid_slots(&config.plugin_column_slots, PROCESS_COLUMNS)
            || config.plugin_column_visibility.len() > 256
            || config.plugin_column_visibility.keys().any(|reference| {
                !crate::plugin_host::parse_reference(reference).is_some_and(|(plugin, item)| {
                    heresia_api::api::valid_id(plugin) && heresia_api::api::valid_id(item)
                })
            })
        {
            return Err("Invalid process column layout".into());
        }
        if !config.services_columns.is_valid() || !config.containers_columns.is_valid() {
            return Err("Invalid inventory column layout".into());
        }
        if config.process_metrics.len() > ProcessMetric::ALL.len()
            || config
                .process_metrics
                .iter()
                .enumerate()
                .any(|(i, metric)| config.process_metrics[..i].contains(metric))
        {
            return Err("Invalid Properties resource charts".into());
        }
        if config.column_layout_version > 1 {
            return Err("Unsupported process column layout version".into());
        }
        if config.column_layout_version == 0
            && config
                .column_order
                .into_iter()
                .filter(|&id| id != THREADS_COLUMN)
                .eq(0..LEGACY_PROCESS_COLUMNS)
            && config.hidden_columns == [10, 11, 12, 13]
        {
            config.column_order = DEFAULT_COLUMN_ORDER;
            config.hidden_columns = DEFAULT_HIDDEN_COLUMNS.to_vec();
        }
        config.column_layout_version = 1;
        for width in &mut config.column_widths {
            if *width != 0 {
                *width = (*width).clamp(54, 1600);
            }
        }
        config.inspector_width = config.inspector_width.clamp(250, 900);
        config.hardware_panel_width = config.hardware_panel_width.clamp(144, 800);
        config.tab_gap = config.tab_gap.min(24);
        for width in config.tab_widths.values_mut() {
            *width = (*width).clamp(70, 240);
        }
        if config.hidden_columns.contains(&4) {
            config.show_io = false;
            config.hidden_columns.retain(|&column| column != 4);
        }
        if !valid_slots(&config.plugin_tab_slots, Workspace::ALL.len()) {
            return Err("Invalid workspace tab positions".into());
        }
        if config
            .tab_order
            .iter()
            .enumerate()
            .any(|(index, tab)| config.tab_order[..index].contains(tab))
            || config.hidden_tabs.contains(&Workspace::Processes)
            || config
                .hidden_tabs
                .iter()
                .enumerate()
                .any(|(index, tab)| config.hidden_tabs[..index].contains(tab))
        {
            return Err("Invalid workspace layout; Processes must remain visible and each tab must appear once".into());
        }
        // New workspaces are appended without invalidating older saved layouts.
        for tab in Workspace::ALL {
            if !config.tab_order.contains(&tab) {
                config.tab_order.push(tab);
            }
        }
        if config.hidden_tabs.contains(&config.last_workspace)
            || (config.last_workspace == Workspace::PluginView && config.plugin_view.is_none())
        {
            config.last_workspace = Workspace::Processes;
        }
        Ok(config)
    }
    const MAX_DOCUMENT_BYTES: usize = 64 * 1024;

    fn read_document(path: &Path) -> Result<Option<Vec<u8>>, String> {
        use std::io::Read;
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("Could not read settings; existing file was not changed".into()),
        };
        let mut bytes = Vec::new();
        file.take(Self::MAX_DOCUMENT_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Could not read settings; existing file was not changed")?;
        Ok(Some(bytes))
    }

    fn parse_document(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > Self::MAX_DOCUMENT_BYTES {
            return Err("Settings document is too large".into());
        }
        Self::parse(std::str::from_utf8(bytes).map_err(|_| "Invalid settings document")?)
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        Self::read_document(path)?
            .map_or_else(|| Ok(Self::default()), |bytes| Self::parse_document(&bytes))
    }

    /// Only the desktop owner may repair the settings it is about to use.
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        let Some(bytes) = Self::read_document(path)? else {
            return Ok(Self::default());
        };
        if let Ok(config) = Self::parse_document(&bytes) {
            return Ok(config);
        }
        let _lock = Self::lock(path)?;
        let Some(bytes) = Self::read_document(path)? else {
            return Ok(Self::default());
        };
        let error = match Self::parse_document(&bytes) {
            Ok(config) => return Ok(config),
            Err(error) => error,
        };
        let parsed = (bytes.len() <= Self::MAX_DOCUMENT_BYTES)
            .then(|| {
                std::str::from_utf8(&bytes)
                    .ok()?
                    .parse::<toml::Table>()
                    .ok()
            })
            .flatten();
        let config = if let Some(table) = parsed {
            // Do not reinterpret a file written by a newer program as corrupt.
            if table
                .get("version")
                .and_then(toml::Value::as_integer)
                .is_some_and(|version| !matches!(version, 1 | 2))
                || table
                    .get("column_layout_version")
                    .and_then(toml::Value::as_integer)
                    .is_some_and(|version| version > 1)
            {
                return Err(error);
            }
            Self::repair(table)
        } else {
            Self::default()
        };
        let preserve_error = "Could not preserve unusable settings; the original was not changed";
        if !std::fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file()) {
            return Err(preserve_error.into());
        }
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let name = path.file_name().ok_or(preserve_error)?;
        // Link before replacing so that even an interruption between the two operations
        // leaves a complete copy. Creating the link never replaces an earlier backup.
        for serial in 1..=256 {
            let mut backup = name.to_os_string();
            backup.push(format!(".unusable-{serial}"));
            match std::fs::hard_link(path, parent.join(backup)) {
                Ok(()) => {
                    sync_directory(parent).map_err(|_| preserve_error)?;
                    config.write_locked(path)?;
                    eprintln!(
                        "Unusable settings were preserved beside the settings file; valid settings were recovered."
                    );
                    return Ok(config);
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err(preserve_error.into()),
            }
        }
        Err(preserve_error.into())
    }

    fn repair(table: toml::Table) -> Self {
        // Bound repeated validation of an untrusted table. Keep compound values intact:
        // in particular, never combine pieces of an invalid extension grant or key binding.
        if table.len() > 128 {
            return Self::default();
        }
        let mut accepted = toml::Table::new();
        let mut config = Self::default();
        for (key, value) in table {
            accepted.insert(key.clone(), value);
            match toml::to_string(&accepted)
                .ok()
                .and_then(|text| Self::parse(&text).ok())
            {
                Some(valid) => config = valid,
                None => {
                    accepted.remove(&key);
                }
            }
        }
        config
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let _lock = Self::lock(path)?;
        let mut next = self.clone();
        if let Ok(current) = Self::load(path)
            && current.performance.revision > next.performance.revision
        {
            next.performance = current.performance;
        }
        next.write_locked(path)
    }

    pub(crate) fn lock(path: &Path) -> Result<SettingsLock, String> {
        let parent = path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent).map_err(|_| "Could not create settings directory")?;
        let lock_path = path.with_extension("settings-lock");
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)
            .map_err(|_| "Could not open settings lock")?;
        crate::file_lock::acquire(&file)
            .map_err(|_| "Another instance is updating settings; retry shortly")?;
        Ok(SettingsLock(file))
    }

    pub fn edit_plugins<T>(
        path: &Path,
        edit: impl FnOnce(&mut std::collections::BTreeMap<String, PluginConfig>) -> Result<T, String>,
    ) -> Result<T, String> {
        let _lock = Self::lock(path)?;
        let mut config = Self::load(path)?;
        let result = edit(&mut config.plugins)?;
        config.write_locked(path)?;
        Ok(result)
    }

    pub fn apply_performance(
        path: &Path,
        catalog: &heresia_core::performance::Catalog,
        commands: &[heresia_core::performance::Command],
        expected_revision: Option<u64>,
    ) -> Result<heresia_core::performance::Preferences, String> {
        if commands.len() > 512 {
            return Err("Too many Performance commands in one transaction".into());
        }
        let _lock = Self::lock(path)?;
        let mut config = Self::load(path)?;
        if expected_revision.is_some_and(|expected| expected != config.performance.revision) {
            return Err("Performance preferences changed; reload the current revision before applying commands".into());
        }
        let mut preferences = config.performance.clone();
        let mut changed = false;
        for command in commands {
            changed |= preferences.apply(catalog, command)?;
        }
        if changed {
            preferences.revision = preferences
                .revision
                .checked_add(1)
                .ok_or("Performance revision exhausted")?;
            config.performance = preferences.clone();
            if commands.iter().any(|command| {
                matches!(
                    command,
                    heresia_core::performance::Command::SelectDevice { .. }
                        | heresia_core::performance::Command::SelectMetric { .. }
                )
            }) {
                config.last_workspace = Workspace::Resources;
            }
            config.write_locked(path)?;
        }
        Ok(preferences)
    }

    fn write_locked(&self, path: &Path) -> Result<(), String> {
        use std::io::Write;
        let encoded = toml::to_string_pretty(self).map_err(|_| "Could not encode settings")?;
        if encoded.len() > Self::MAX_DOCUMENT_BYTES {
            return Err("Settings document is too large".into());
        }
        Self::parse(&encoded)?;
        let parent = path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent).map_err(|_| "Could not create settings directory")?;
        let mut file = tempfile::NamedTempFile::new_in(parent)
            .map_err(|_| "Could not create temporary settings file")?;
        file.write_all(encoded.as_bytes())
            .and_then(|()| file.as_file().sync_all())
            .map_err(|_| "Could not write settings")?;
        file.persist(path)
            .map_err(|_| "Could not replace settings; original remains intact")?;
        sync_directory(parent).map_err(|_| {
            "Settings were replaced, but directory persistence could not be confirmed".into()
        })
    }
}

pub(crate) fn sync_directory(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    std::fs::File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub fn default_path() -> Result<PathBuf, String> {
    crate::profile::default_path()
}

/// An explicit settings file selects its data directory as well.
pub fn profile_dir(path: &Path) -> PathBuf {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    match path.file_name() {
        Some(name) if name != "settings.toml" => {
            let mut name = name.to_os_string();
            name.push(".profile");
            parent.join(name)
        }
        _ => parent.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plugin_grants_are_persisted_separately_from_requested_capabilities() {
        let saved: Result<PluginConfig, _> = toml::from_str(
            "enabled = true\ndigest = 'approved'\ngranted_capabilities = ['workspace']",
        );
        assert!(saved.is_ok(), "{saved:?}");
    }

    #[test]
    fn different_settings_files_do_not_share_profile_directories() {
        let root = Path::new("profiles");
        assert_eq!(profile_dir(&root.join("settings.toml")), root);
        assert_eq!(
            profile_dir(&root.join("test.toml")),
            root.join("test.toml.profile")
        );
        assert_ne!(
            profile_dir(&root.join("a.toml")),
            profile_dir(&root.join("b.toml"))
        );
    }
    #[test]
    fn rejects_unbounded_refresh_and_future_schema() {
        assert!(Config::parse("version = 99").is_err());
        assert!(Config::parse("interval_ms = 0").is_err());
        assert!(Config::parse("scale = 9.0").is_err());
        assert!(Config::parse("renderer = 'invented'").is_err());
    }
    #[test]
    fn column_layout_rejects_missing_duplicate_and_hidden_identity() {
        for text in [
            "column_order = [0,1,2,3,4,5,6]",
            "column_order = [0,1,2,3,4,5,6,6]",
            "column_order = [0,1,2,3,4,5,6,8]",
            "hidden_columns = [0]",
            "hidden_columns = [2,2]",
        ] {
            assert!(Config::parse(text).is_err(), "{text}");
        }
        let config = Config::parse(
            "column_order = [2,0,1,3,4,5,6,7]\nhidden_columns = [4,6]\nquick_cpu = false",
        )
        .unwrap();
        assert!(!config.show_io);
        assert_eq!(config.hidden_columns, vec![6, 10, 11, 12]);
        let mut restored = Config::parse(&toml::to_string(&config).unwrap()).unwrap();
        assert_eq!(
            restored.column_order,
            [2, 0, 1, 3, THREADS_COLUMN, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]
        );
        assert!(!restored.quick_cpu);
        restored.show_io = true;
        let restored = Config::parse(&toml::to_string(&restored).unwrap()).unwrap();
        assert!(restored.show_io);
        assert!(!restored.hidden_columns.contains(&4));
    }
    #[test]
    fn previous_column_layout_gains_threads_without_changing_the_saved_columns() {
        let legacy = "column_layout_version = 1\n\
            column_order = [0,2,1,8,9,3,4,5,6,7,13,10,11,12]\n\
            column_widths = [200,99,0,0,0,0,0,0,0,0,0,0,0,0]\n\
            hidden_columns = [10,11,12]";
        let config = Config::parse(legacy).unwrap();
        assert!(
            config
                .column_order
                .windows(2)
                .any(|columns| columns == [3, 14]),
            "Threads belongs after Memory in a prior layout"
        );
        let serialized = toml::to_string(&config).unwrap();
        let old = legacy.parse::<toml::Table>().unwrap();
        let new = serialized.parse::<toml::Table>().unwrap();
        for key in ["column_order", "column_widths", "hidden_columns"] {
            assert_eq!(
                new[key], old[key],
                "{key} is still readable by the old build"
            );
        }
        let reopened = Config::parse(&serialized).unwrap();
        assert_eq!(config.column_order, reopened.column_order);
        assert_eq!(config.column_widths, reopened.column_widths);
    }
    #[test]
    fn old_default_columns_migrate_once_without_reordering_custom_layouts() {
        let legacy = "column_order=[0,1,2,3,4,5,6,7,8,9,10,11,12,13]\nhidden_columns=[10,11,12,13]";
        let migrated = Config::parse(legacy).unwrap();
        assert_eq!(migrated.column_order, DEFAULT_COLUMN_ORDER);
        assert_eq!(migrated.hidden_columns, DEFAULT_HIDDEN_COLUMNS);
        assert!(!migrated.hidden_columns.contains(&13));
        let mut deliberate = migrated;
        deliberate.column_order = std::array::from_fn(|index| index);
        deliberate.hidden_columns = vec![10, 11, 12, 13];
        let restored = Config::parse(&toml::to_string(&deliberate).unwrap()).unwrap();
        assert_eq!(restored.column_order, deliberate.column_order);
        assert_eq!(restored.hidden_columns, deliberate.hidden_columns);
        let customized = Config::parse(&legacy.replace("[0,1,2,3", "[0,2,1,3")).unwrap();
        assert_eq!(&customized.column_order[..4], &[0, 2, 1, 3]);
    }
    #[test]
    fn preference_save_preserves_independently_committed_layout_and_navigation() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        let mut stale = Config::default();
        stale.save(&path).unwrap();
        let mut latest = stale.clone();
        latest.last_workspace = Workspace::Services;
        latest.tab_order.swap(0, 1);
        latest.performance.revision = 3;
        latest
            .performance
            .quick_graphs
            .push("cpu/utilization".into());
        latest.save(&path).unwrap();
        stale.dark = false;
        stale.column_order.swap(2, 3);
        stale.hidden_columns.push(9);
        stale.save_preferences(&path).unwrap();
        let saved = Config::load(&path).unwrap();
        assert!(!saved.dark);
        assert_eq!(saved.column_order, stale.column_order);
        assert!(saved.hidden_columns.contains(&9));
        assert_eq!(saved.last_workspace, latest.last_workspace);
        assert_eq!(saved.tab_order, latest.tab_order);
        assert_eq!(saved.performance, latest.performance);
    }
    #[test]
    fn roundtrip_preserves_user_choices() {
        let config = Config {
            interval_ms: 750,
            dark: false,
            renderer: Renderer::OpenGl,
            ..Config::default()
        };
        let encoded = toml::to_string(&config).expect("serialize preferences");
        let decoded = Config::parse(&encoded).expect("valid preferences");
        assert_eq!(decoded.interval_ms, 750);
        assert!(!decoded.dark);
        assert_eq!(decoded.renderer, Renderer::OpenGl);
    }
    #[test]
    fn every_renderer_names_the_word_its_own_option_reads_back() {
        for renderer in Renderer::CHOICES {
            let read = <Renderer as clap::ValueEnum>::from_str(renderer.argument(), false);
            assert_eq!(read, Ok(*renderer));
        }
    }
    #[test]
    fn shell_preferences_roundtrip_and_legacy_dark() {
        let config = Config {
            tab_order: vec![
                Workspace::Plugins,
                Workspace::Processes,
                Workspace::Resources,
                Workspace::Inspect,
                Workspace::Services,
                Workspace::PluginView,
                Workspace::Containers,
            ],
            hidden_tabs: vec![Workspace::Inspect],
            title_position: BarPosition::Hidden,
            tab_position: TabPosition::Bottom,
            show_details: true,
            toolbar_position: ToolbarPosition::Bottom,
            ..Config::default()
        };
        let decoded = Config::parse(&toml::to_string(&config).unwrap()).unwrap();
        assert_eq!(decoded.tab_order, config.tab_order);
        assert_eq!(decoded.hidden_tabs, config.hidden_tabs);
        assert_eq!(decoded.title_position, BarPosition::Hidden);
        assert_eq!(decoded.tab_position, TabPosition::Bottom);
        assert!(decoded.show_details && decoded.amoled);
        assert_eq!(decoded.toolbar_position, ToolbarPosition::Bottom);
        assert!(!Config::parse("dark = false").unwrap().dark);
    }
    #[test]
    fn malformed_tab_layout_and_mandatory_processes() {
        for text in [
            "tab_order = ['processes', 'processes', 'inspect', 'plugins']",
            "hidden_tabs = ['processes']",
            "hidden_tabs = ['inspect', 'inspect']",
            "tab_position = 'hidden'",
            "tab_order = ['unknown']",
        ] {
            assert!(Config::parse(text).is_err(), "{text}");
        }
        let old = Config::parse("tab_order = ['resources', 'inspect', 'plugins']").unwrap();
        assert_eq!(
            old.tab_order,
            vec![
                Workspace::Resources,
                Workspace::Inspect,
                Workspace::Plugins,
                Workspace::Processes,
                Workspace::Services,
                Workspace::PluginView,
                Workspace::Containers,
            ]
        );
        assert_eq!(old.tab_order.len(), Workspace::ALL.len());
        assert!(old.hidden_tabs.is_empty());
    }
    #[test]
    fn a_fresh_profile_lists_performance_first_but_still_opens_on_apps() {
        let fresh = Config::default();
        assert_eq!(fresh.tab_order, Workspace::ALL);
        assert_eq!(
            fresh.tab_order[..2],
            [Workspace::Resources, Workspace::Processes]
        );
        assert_eq!(fresh.last_workspace, Workspace::Processes);
        // A profile without a saved order gets the same one, and the same page.
        let empty = Config::parse("").unwrap();
        assert_eq!(empty.tab_order, fresh.tab_order);
        assert_eq!(empty.last_workspace, Workspace::Processes);
        // A saved order stands, and the tabs it lacks follow in the default order.
        let saved = Config::parse("tab_order = ['processes', 'resources']").unwrap();
        assert_eq!(
            saved.tab_order[..2],
            [Workspace::Processes, Workspace::Resources]
        );
        let partial = Config::parse("tab_order = ['inspect']").unwrap();
        assert_eq!(
            partial.tab_order,
            vec![
                Workspace::Inspect,
                Workspace::Resources,
                Workspace::Processes,
                Workspace::Plugins,
                Workspace::Services,
                Workspace::PluginView,
                Workspace::Containers,
            ]
        );
    }
    #[test]
    fn atomic_save_roundtrip_and_invalid_save_preserves_file() {
        let directory = tempfile::tempdir().expect("temporary settings directory");
        let path = directory.path().join("settings.toml");
        let mut config = Config::default();
        config.save(&path).expect("initial save");
        config.interval_ms = 750;
        config.save(&path).expect("atomic replacement");
        assert_eq!(
            Config::load(&path).expect("saved settings").interval_ms,
            750
        );
        let before = std::fs::read(&path).expect("original file");
        config.interval_ms = 0;
        assert!(config.save(&path).is_err());
        assert_eq!(std::fs::read(&path).expect("retained file"), before);
        std::fs::write(&path, " ".repeat(65_537)).expect("oversized fixture");
        assert!(Config::load(&path).is_err());
    }
    #[test]
    fn page_sizes_apply_only_to_the_list_pages_within_their_range() {
        let config = Config::parse("[page_scales]\nprocesses = 1.25\ncontainers = 2.0\n").unwrap();
        assert_eq!(config.page_scale(Workspace::Processes), 1.25);
        assert_eq!(config.page_scale(Workspace::Containers), 2.0);
        assert_eq!(config.page_scale(Workspace::Services), 1.0);
        let saved = Config::parse(&toml::to_string(&config).unwrap()).unwrap();
        assert_eq!(saved.page_scales, config.page_scales);
        assert!(
            !toml::to_string(&Config::default())
                .unwrap()
                .contains("page_scales")
        );
        for invalid in [
            "[page_scales]\nresources = 1.25\n",
            "[page_scales]\nprocesses = 2.5\n",
            "[page_scales]\nservices = 0.5\n",
            "[page_scales]\nservices = nan\n",
        ] {
            assert!(Config::parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn settings_recovery_keeps_unreadable_content_and_refuses_newer_schema() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        let invalid = b"\xff\xfe";
        std::fs::write(&path, invalid).unwrap();
        assert!(Config::load(&path).is_err());
        assert!(Config::open(&path).unwrap().plugins.is_empty());
        assert!(Config::load(&path).is_ok());
        let backup = path.with_file_name("settings.toml.unusable-1");
        assert_eq!(std::fs::read(backup).unwrap(), invalid);

        let newer = "version = 99\ndark = false\n";
        std::fs::write(&path, newer).unwrap();
        assert!(Config::open(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
        assert!(!path.with_file_name("settings.toml.unusable-2").exists());
    }

    #[test]
    fn restored_section_defaults_to_apps_and_rejects_hidden_destinations() {
        assert_eq!(
            Config::parse("").unwrap().last_workspace,
            Workspace::Processes
        );
        assert_eq!(
            Config::parse("last_workspace = 'resources'")
                .unwrap()
                .last_workspace,
            Workspace::Resources
        );
        assert_eq!(
            Config::parse("last_workspace = 'resources'\nhidden_tabs = ['resources']")
                .unwrap()
                .last_workspace,
            Workspace::Processes
        );
        for (name, workspace) in [
            ("inspect", Workspace::Inspect),
            ("plugins", Workspace::Plugins),
        ] {
            assert_eq!(
                Config::parse(&format!("last_workspace = '{name}'"))
                    .unwrap()
                    .last_workspace,
                workspace
            );
            assert_eq!(
                Config::parse(&format!(
                    "last_workspace = '{name}'\nhidden_tabs = ['{name}']"
                ))
                .unwrap()
                .last_workspace,
                Workspace::Processes
            );
        }
    }

    #[test]
    fn container_endpoint_is_saved_independently_of_plugin_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        let existing = "last_workspace = 'containers'\n[plugins.containers.settings]\nendpoint = '/tmp/plugin.sock'";
        let current = Config::parse(existing).unwrap();
        assert!(current.containers.endpoint.is_empty());
        current.save(&path).unwrap();

        let next = Config::parse(&format!(
            "{existing}\n[containers]\nendpoint = '/tmp/engine.sock'"
        ))
        .unwrap();
        assert!(!next.same_preferences(&current));
        next.save_preferences(&path).unwrap();

        let saved = Config::load(&path).unwrap();
        assert_eq!(saved.last_workspace, Workspace::Containers);
        assert_eq!(saved.containers.endpoint, "/tmp/engine.sock");
        assert_eq!(
            saved.plugins["containers"].settings["endpoint"].as_str(),
            Some("/tmp/plugin.sock")
        );
    }

    #[test]
    fn plugin_preferences_preserve_the_default_side_panel_and_validate_references() {
        let saved = Config::parse("").unwrap();
        assert!(saved.plugins.is_empty());
        assert_eq!(
            saved.side_panels["performance"].left.as_deref(),
            Some("core/devices")
        );
        assert!(Config::parse("plugin_view = 'apps'").is_err());
        assert!(Config::parse("[side_panels.nowhere]\nleft = 'core/devices'").is_err());
    }
    #[test]
    fn legacy_graph_flags_migrate_to_one_performance_contract() {
        let config = Config::parse(
            "version=1\nquick_cpu=true\nquick_memory=true\nquick_io=true\nquick_network=true",
        )
        .unwrap();
        assert_eq!(config.version, 2);
        assert_eq!(
            config.performance.quick_graphs,
            [
                "cpu/utilization",
                "memory/used",
                "process-io/total",
                "network-total/total"
            ]
        );
        let encoded = toml::to_string(&config).unwrap();
        let document: toml::Value = toml::from_str(&encoded).unwrap();
        assert!(document.get("quick_cpu").is_none());
        assert_eq!(
            Config::parse(&encoded).unwrap().performance,
            config.performance
        );
        assert!(Config::parse("[performance]\nversion=99").is_err());
    }

    #[test]
    fn performance_api_persists_atomically_and_rejects_stale_revisions() {
        use heresia_core::performance::{ByteUnit, Command, build_catalog};
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.toml");
        let initial = Config {
            dark: false,
            interval_ms: 750,
            last_workspace: Workspace::Services,
            ..Default::default()
        };
        initial.save(&path).unwrap();
        let catalog = build_catalog(&heresia_core::Snapshot {
            sequence: 1,
            ..Default::default()
        });
        let commands = [
            Command::MoveDevice {
                device: "memory".into(),
                before: Some("cpu".into()),
            },
            Command::SetVisible {
                device: "cpu".into(),
                visible: false,
            },
            Command::SetQuickGraph {
                metric: "memory/used".into(),
                enabled: true,
            },
            Command::SetByteUnit {
                unit: ByteUnit::MiB,
            },
        ];
        let saved = Config::apply_performance(&path, &catalog, &commands, Some(0)).unwrap();
        assert_eq!(saved.revision, 1);
        let loaded = Config::load(&path).unwrap();
        assert_eq!(loaded.performance, saved);
        assert!(!loaded.dark);
        assert_eq!(loaded.interval_ms, 750);
        assert_eq!(loaded.last_workspace, Workspace::Services);
        let before = std::fs::read(&path).unwrap();
        assert!(
            Config::apply_performance(&path, &catalog, &[Command::ShowAllDevices], Some(0))
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(
            Config::apply_performance(
                &path,
                &catalog,
                &[
                    Command::ShowAllDevices,
                    Command::SetQuickGraph {
                        metric: "missing".into(),
                        enabled: true
                    },
                ],
                Some(1)
            )
            .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
        initial.save(&path).unwrap();
        assert_eq!(
            Config::load(&path).unwrap().performance,
            saved,
            "a stale appearance save must preserve committed Performance preferences"
        );
    }

    const ONE_LINK: &str = "[[service_links]]\napp = 'io.example.App'\nmanager = 'system'\nunit = 'example.service'\nstate = 'confirmed'\n";

    #[test]
    fn service_links_round_trip_default_to_confirmed_and_stay_out_of_an_empty_document() {
        use heresia_core::LinkState;
        let text = format!(
            "{ONE_LINK}\n[[service_links]]\napp = 'io.example.App'\nmanager = 'user'\nunit = 'example.service'\nstate = 'dismissed'\n\n[[service_links]]\napp = 'other'\nmanager = 'system'\nunit = 'other.service'\n"
        );
        let config = Config::parse(&text).unwrap();
        assert_eq!(config.service_links.len(), 3);
        assert_eq!(config.service_links[0].state, LinkState::Confirmed);
        assert_eq!(config.service_links[1].state, LinkState::Dismissed);
        assert_eq!(
            config.service_links[2].state,
            LinkState::Confirmed,
            "a link without a state is a confirmation"
        );
        let decoded = Config::parse(&toml::to_string_pretty(&config).unwrap()).unwrap();
        assert_eq!(decoded.service_links, config.service_links);
        assert!(config.same_preferences(&decoded));
        let mut fewer = config.clone();
        fewer.service_links.pop();
        assert!(
            !config.same_preferences(&fewer),
            "a changed link must reach the autosave"
        );
        assert!(
            !toml::to_string(&Config::default())
                .unwrap()
                .contains("service_links")
        );
    }

    #[test]
    fn service_links_reject_unbounded_duplicate_or_malformed_entries() {
        for bad in [
            "[[service_links]]\napp = ''\nmanager = 'system'\nunit = 'a.service'",
            "[[service_links]]\napp = 'a'\nmanager = 'system'\nunit = 'a;b.service'",
            "[[service_links]]\napp = 'a'\nmanager = 'nowhere'\nunit = 'a.service'",
            "[[service_links]]\napp = 'a'\nmanager = 'system'\nunit = 'a.service'\nextra = 1",
            "[[service_links]]\napp = 'a'\nmanager = 'system'\nunit = 'a.service'\nstate = 'maybe'",
        ] {
            assert!(Config::parse(bad).is_err(), "{bad}");
        }
        let duplicate = format!("{ONE_LINK}\n{ONE_LINK}");
        assert!(Config::parse(&duplicate).is_err());
        let many: String = (0..=heresia_core::MAX_LINKS)
            .map(|index| {
                format!(
                    "[[service_links]]\napp = 'app{index}'\nmanager = 'system'\nunit = 'a.service'\n"
                )
            })
            .collect();
        assert!(
            Config::parse(&many).is_err(),
            "the document is bounded, not trusted"
        );
    }

    #[test]
    fn service_links_survive_the_preference_save_that_the_autosave_uses() {
        use heresia_core::{LinkState, ServiceId, ServiceScope, set_link};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.toml");
        let mut config = Config::default();
        config.save(&path).unwrap();
        let service = ServiceId {
            scope: ServiceScope::System,
            name: "example.service".into(),
        };
        assert!(set_link(
            &mut config.service_links,
            "io.example.App",
            &service,
            LinkState::Confirmed
        ));
        config.save_preferences(&path).unwrap();
        let reloaded = Config::load(&path).unwrap();
        assert_eq!(reloaded.service_links, config.service_links);
    }
    #[cfg(unix)]
    #[test]
    fn settings_lock_releases_even_if_file_description_has_a_duplicate() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.toml");
        let guard = Config::lock(&path).unwrap();
        let inherited = guard.0.try_clone().unwrap();
        assert!(Config::lock(&path).is_err());
        drop(guard);
        let next =
            Config::lock(&path).expect("explicit unlock releases the shared file description");
        drop(inherited);
        drop(next);
    }
}
