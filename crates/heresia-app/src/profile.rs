use languages::title;
#[cfg(any(not(any(windows, target_os = "android")), test))]
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const SETTINGS: &str = "settings.toml";

/// Where Heresia keeps everything of its own, by the same rule as Peersus: `$XDG_DATA_HOME/heresia`,
/// or `~/.local/share/heresia` when that is unset or empty. The default profile's settings, its
/// extensions, their data, the store state and the crash reports all live there.
///
/// The rule is a separate function over plain values because the environment is shared by every
/// test of the process and cannot be changed safely from one of them.
#[cfg(any(not(any(windows, target_os = "android")), test))]
pub(crate) fn data_directory_from(
    xdg_data_home: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    xdg_data_home
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|home| PathBuf::from(home).join(".local/share")))
        .map(|base| base.join("heresia"))
}

/// [`data_directory_from`] for this process's environment. Windows keeps it in the user's local
/// application data (`%LOCALAPPDATA%\heresia`), which only the user can read.
pub(crate) fn data_directory() -> Option<PathBuf> {
    #[cfg(windows)]
    return std::env::var_os("LOCALAPPDATA")
        .filter(|value| !value.is_empty())
        .map(|base| PathBuf::from(base).join("heresia"));
    #[cfg(target_os = "android")]
    return crate::phone::around().map(|around| around.data.clone());
    #[cfg(not(any(windows, target_os = "android")))]
    data_directory_from(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))
}

/// The one place of the default profile's settings. Whatever another location holds is not read
/// and never stops the program: settings that cannot be used are set aside and the valid ones are
/// kept when they are opened (`Config::open`).
pub(crate) fn default_path() -> Result<PathBuf, String> {
    data_directory()
        .map(|root| root.join(SETTINGS))
        .ok_or_else(|| title!("No user data directory available; supply --config").to_owned())
}

pub(crate) fn credential_prefix(profile: &Path) -> String {
    use sha2::{Digest, Sha256};
    let canonical = |path: &Path| {
        path.parent()
            .and_then(|parent| parent.canonicalize().ok())
            .zip(path.file_name())
            .map(|(parent, name)| parent.join(name))
            .or_else(|| std::path::absolute(path).ok())
            .unwrap_or_else(|| path.to_owned())
    };
    let path = canonical(profile);
    if default_path().is_ok_and(|default| path == canonical(&default)) {
        String::new()
    } else {
        format!(
            "profiles/{}/",
            hex::encode(Sha256::digest(path.as_os_str().as_encoded_bytes()))
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_directory_follows_xdg_and_falls_back_to_the_home_folder() {
        assert_eq!(
            data_directory_from(Some("/data".into()), Some("/home/a".into())),
            Some(PathBuf::from("/data/heresia"))
        );
        assert_eq!(
            data_directory_from(Some("".into()), Some("/home/a".into())),
            Some(PathBuf::from("/home/a/.local/share/heresia")),
            "an empty XDG_DATA_HOME is unset"
        );
        assert_eq!(
            data_directory_from(None, Some("/home/a".into())),
            Some(PathBuf::from("/home/a/.local/share/heresia"))
        );
        assert_eq!(data_directory_from(None, None), None);
    }
}
