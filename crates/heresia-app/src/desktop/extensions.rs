//! The native window reports presentation and user intent. Only the owner dispatches to guests.
use crate::plugin_host::{PluginState, Trigger, WindowUpdate};
use heresia_api::{api, surface};
use heresia_core::ProcessKey;
use heresia_plugins::host::{PageMount, WorkerView};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    sync::Arc,
};

#[derive(Serialize, Deserialize)]
pub enum Intent {
    Discover,
    Start {
        id: String,
        restart: bool,
    },
    Enable {
        id: String,
        revision: String,
        enabled: bool,
    },
    Review {
        id: String,
        revision: String,
        grants: BTreeSet<api::Capability>,
    },
    Setting {
        id: String,
        revision: String,
        key: String,
        value: Value,
    },
    Stage(OsString),
    AcceptInstall {
        ticket: u64,
        digest: String,
    },
    CancelInstall(u64),
    Uninstall {
        id: String,
        revision: String,
    },
    StoreLoad,
    StoreRefresh,
    StoreDownload {
        plugin: String,
        approval: String,
    },
    Action {
        generation: u64,
        trigger: Trigger,
    },
    Search(String),
    Answer {
        ticket: u64,
        accept: bool,
    },
    Device {
        plugin: String,
        generation: u64,
        item: String,
    },
    PageInput {
        mount: PageMount,
        input: surface::Input,
    },
    Present(Box<Observation>),
    ActivationAnswered {
        ticket: u64,
        raised: bool,
    },
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub workspace: String,
    pub settings_open: bool,
    pub selected: Option<ProcessKey>,
    /// The pages the window shows: the workspace page, then the panels beside it that the extensions drew on.
    pub pages: Vec<(String, String)>,
    pub visible: Vec<api::ProcessRef>,
    pub demand_selected: Option<api::ProcessRef>,
    pub panels: Vec<Panel>,
    /// Where the attached windows of the extensions stand, each of them that there is.
    pub attached: Vec<AttachedWindow>,
}

/// An attached window of an extension, and where it stands while it is shown.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct AttachedWindow {
    pub plugin: String,
    pub generation: u64,
    pub item: String,
    pub at: Option<heresia_api::layout::Attached>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Panel {
    pub plugin: String,
    pub generation: u64,
    pub item: String,
    pub placements: Vec<api::PanelPlacement>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageView {
    pub manifest: api::Manifest,
    pub digest: String,
    pub uninstallable: bool,
    pub reviewed: bool,
    pub enabled: bool,
    pub grants: BTreeSet<api::Capability>,
    pub state: PluginState,
    pub loading: bool,
    pub started_in_ms: Option<u64>,
    pub failure: Option<String>,
    pub values: BTreeMap<String, Value>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub packages: Vec<PackageView>,
    pub pending_reviews: Vec<crate::plugin_cli::pending::Pending>,
    pub problems: Vec<String>,
    pub discovering: bool,
    pub ready: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Confirmation {
    pub id: u64,
    pub trigger: Trigger,
    pub label: String,
    pub text: String,
    pub destructive: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Notice {
    pub source: String,
    pub generation: u64,
    pub plugin: String,
    pub message: String,
    pub severity: api::Severity,
    pub lifetime: api::Lifetime,
    pub reach: api::Reach,
}

#[derive(Serialize, Deserialize)]
pub enum Update {
    Catalog(Catalog),
    Worker {
        id: String,
        view: Option<Box<WorkerView>>,
    },
    Item {
        id: String,
        generation: u64,
        key: String,
        item: Option<Arc<api::Item>>,
    },
    Cells {
        id: String,
        generation: u64,
        column: String,
        rows: Option<Arc<[api::Cell]>>,
    },
    Overrides(BTreeMap<String, (String, Option<String>)>),
    Confirmation(Option<Confirmation>),
    SearchEffect(api::SearchEffect),
    Window(WindowUpdate),
    Notices(Vec<Notice>),
    Package(Result<crate::plugin_host::PackageChange, String>),
    Store(Result<crate::store_branch::Verified, String>),
    StoreDownloadError(String),
    Status(String),
    Activate(u64),
    ShowStoreEntry(String),
}
