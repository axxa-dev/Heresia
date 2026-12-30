//! What is installed on this device, whether it runs or not: where it came from, what it takes up, and what may be done with
//! it. Read only when somebody looks at it; every size that was not read is absent, never zero.
use languages::title;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[cfg(any(target_os = "android", test))]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) mod android;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod windows;

#[cfg(target_os = "android")]
pub use android::{Phone, ask_phone};

/// Where an application came from, as far as the system says.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Came with the device or is kept by its system: a package of the distribution, a part of the phone.
    System,
    /// Installed by a store or another program, by the name a person knows it by.
    Store(String),
    /// Flatpak, with the name of its remote where it is known.
    Flatpak(Option<String>),
    AppImage,
    /// Put there by an installer of its own, whoever ran it.
    Installer,
    /// Put there by the person: an APK, an entry in their own applications folder.
    Person,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum InstalledAction {
    Open,
    /// The system's own page about the application.
    Info,
    /// Takes away what it can make again, and nothing else.
    ClearCache,
    /// Copies the package files to the person's downloads.
    SavePackage,
    Disable,
    Enable,
    Uninstall,
}

impl InstalledAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => title!("Open"),
            Self::Info => title!("App info"),
            Self::ClearCache => title!("Clear cache"),
            Self::SavePackage => title!("Save APK"),
            Self::Disable => title!("Disable"),
            Self::Enable => title!("Enable"),
            Self::Uninstall => title!("Uninstall"),
        }
    }

    /// Whether it takes something away, so that the person is asked about this exact application first.
    pub fn asks(self) -> bool {
        matches!(self, Self::ClearCache | Self::Disable | Self::Uninstall)
    }
}

/// What kind of application it says it is.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Accessibility,
    Audio,
    Development,
    Games,
    Images,
    Maps,
    News,
    Productivity,
    Social,
    Tools,
    Video,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Self::Accessibility => title!("Accessibility"),
            Self::Audio => title!("Audio"),
            Self::Development => title!("Development"),
            Self::Games => title!("Games"),
            Self::Images => title!("Images"),
            Self::Maps => title!("Maps"),
            Self::News => title!("News"),
            Self::Productivity => title!("Productivity"),
            Self::Social => title!("Social"),
            Self::Tools => title!("Tools"),
            Self::Video => title!("Video"),
        }
    }
}

/// What an application takes up, in bytes.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Sizes {
    /// The application itself.
    pub app: Option<u64>,
    /// What it keeps, without its cache.
    pub data: Option<u64>,
    pub cache: Option<u64>,
}

impl Sizes {
    /// All that was read, `None` where nothing was.
    pub fn total(&self) -> Option<u64> {
        [self.app, self.data, self.cache]
            .into_iter()
            .flatten()
            .reduce(u64::saturating_add)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstalledApp {
    /// Stands for this one installation: the same application from two sources has two. Where the process list knows the
    /// application, this is the id it has there.
    pub id: String,
    pub name: String,
    /// The package or application id its source knows it by, or the file it is.
    pub package: String,
    /// What an action has to reach exactly, where the package alone does not say it.
    pub target: Option<String>,
    /// The profile it is installed in, where there is more than the main one.
    pub profile: Option<String>,
    pub version: Option<String>,
    pub source: Source,
    pub category: Option<Category>,
    pub enabled: bool,
    /// Seconds since 1970.
    pub installed: Option<u64>,
    pub updated: Option<u64>,
    pub sizes: Sizes,
    /// Only what can really be done with this one here.
    pub actions: Vec<InstalledAction>,
    /// The name or the path of its icon, where a desktop entry gives one.
    pub icon: Option<String>,
}

/// A permission an application asks for.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Permission {
    pub name: String,
    /// What the system calls it, in the language of the device.
    #[serde(default)]
    pub label: Option<String>,
    pub granted: bool,
    /// The person is asked for it, it does not come with the installation.
    #[serde(default)]
    pub asked: bool,
}

/// How many parts of each kind an application is made of.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Components {
    pub activities: u32,
    pub services: u32,
    pub receivers: u32,
    pub providers: u32,
}

/// One day of an application on the screen.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Day {
    /// Which day of the week, Sunday being 1.
    pub weekday: u8,
    /// How long the application was on the screen.
    pub seconds: u64,
}

/// How an application was used. What the system would not say is absent.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Usage {
    /// The last seven days, today being the last.
    pub days: Vec<Day>,
    /// How often it was opened today.
    pub launches: Option<u32>,
    /// Bytes sent and received today, in seven days and in thirty.
    pub wifi: Option<[(u64, u64); 3]>,
    pub mobile: Option<[(u64, u64); 3]>,
}

/// All that is read of one application when a person looks at it. What the system does not tell is absent.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Detail {
    pub uid: Option<u32>,
    /// The number the system compares versions by.
    pub code: Option<u64>,
    /// The API level it was made for, and the lowest it runs on.
    pub target: Option<u32>,
    pub minimum: Option<u32>,
    /// The system does not hold it back to spare the battery.
    pub unrestricted: Option<bool>,
    /// How many files its package has.
    pub pieces: Option<u32>,
    pub permissions: Vec<Permission>,
    pub components: Option<Components>,
    /// The SHA-256 of the certificate it is signed with.
    pub certificate: Option<String>,
    /// Its folders by what they are for: `package`, `data`, `protected`, `libraries`.
    pub folders: BTreeMap<String, String>,
    pub libraries: Vec<String>,
    pub usage: Option<Usage>,
}

/// What came of an action.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Done {
    /// Where the package was saved.
    pub saved: Option<PathBuf>,
}

/// Whether this platform can say what is installed.
pub const fn supported() -> bool {
    cfg!(any(target_os = "linux", target_os = "android", windows))
}

/// Whether the running applications carry the ids of the installed ones here. Where they do not, nothing is known of an
/// installed application being open or not.
pub const fn tells_running() -> bool {
    !cfg!(windows)
}

/// What is installed, without its sizes where they take long to read. It reads many files: never on a window's thread.
pub fn list() -> Vec<InstalledApp> {
    #[cfg(target_os = "android")]
    return android::list();
    #[cfg(target_os = "linux")]
    return linux::list();
    #[cfg(windows)]
    return windows::list();
    #[cfg(not(any(target_os = "android", target_os = "linux", windows)))]
    Vec::new()
}

/// What each of `apps` takes up, in their order. Ask for a few at a time.
pub fn sizes(apps: &[InstalledApp]) -> Vec<Sizes> {
    #[cfg(target_os = "android")]
    return android::sizes(apps);
    #[cfg(target_os = "linux")]
    return apps.iter().map(linux::sizes).collect();
    #[cfg(not(any(target_os = "android", target_os = "linux")))]
    apps.iter().map(|app| app.sizes).collect()
}

/// Everything that can be read about one application, `None` where the system tells no more than the list does. It may take
/// a second.
pub fn detail(app: &InstalledApp) -> Option<Detail> {
    #[cfg(target_os = "android")]
    return android::detail(app);
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        None
    }
}

/// Does what the person asked for, to this one application.
///
/// # Errors
/// Returns what to tell the person when it was refused or did not happen.
pub fn act(app: &InstalledApp, action: InstalledAction) -> Result<Done, String> {
    if !app.actions.contains(&action) {
        return Err(title!("This cannot be done with this application here.").into());
    }
    #[cfg(target_os = "android")]
    return android::act(app, action);
    #[cfg(target_os = "linux")]
    return linux::act(app, action);
    #[cfg(windows)]
    return windows::act(app, action);
    #[cfg(not(any(target_os = "android", target_os = "linux", windows)))]
    Err(title!("This cannot be done with this application here.").into())
}

/// Whether the system clears the caches of all applications at once.
pub const fn clears_all_caches() -> bool {
    cfg!(target_os = "android")
}

/// Has the system clear them.
///
/// # Errors
/// Returns what to tell the person when it was refused.
pub fn clear_caches() -> Result<(), String> {
    #[cfg(target_os = "android")]
    return android::clear_caches();
    #[cfg(not(target_os = "android"))]
    Err(title!("This cannot be done on this system.").into())
}

/// The picture of an application, where it has one that can be read.
pub fn icon(app: &InstalledApp) -> Option<crate::ApplicationIcon> {
    #[cfg(target_os = "android")]
    return android::icon(app);
    #[cfg(target_os = "linux")]
    return crate::desktop_icons::load(app.icon.as_deref()?, &crate::desktop_apps::data_dirs());
    #[cfg(windows)]
    return windows::icon(app);
    #[cfg(not(any(target_os = "android", target_os = "linux", windows)))]
    {
        let _ = app;
        None
    }
}
