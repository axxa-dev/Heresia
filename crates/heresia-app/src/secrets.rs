//! Plugin secret settings in the OS credential store (Secret Service, Windows Credential
//! Manager, macOS Keychain, or a file sealed with a key of the Android Keystore). Values never enter preferences, logs or plugin arguments. Calls
//! can block (an unlock prompt), so they always run on a short-lived worker thread.
use std::sync::mpsc;

const SERVICE: &str = "Heresia plugins";

fn account(plugin: &str, key: &str) -> String {
    format!("{plugin}/{key}")
}

pub type Presence = std::collections::BTreeMap<String, bool>;

/// Check for nonempty stored values without sending their contents to the UI.
pub fn load_presence(
    plugin: String,
    keys: Vec<String>,
    wake: Option<heresia_plugins::service::Wake>,
) -> mpsc::Receiver<Presence> {
    let (sender, receiver) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("heresia-secrets-load".into())
        .spawn(move || {
            let presence = keys
                .into_iter()
                .map(|key| {
                    let stored = read(&plugin, &key).is_some_and(|value| !value.is_empty());
                    (key, stored)
                })
                .collect();
            let _ = sender.send(presence);
            if let Some(wake) = wake {
                wake();
            }
        });
    receiver
}

/// Stores (or, for an empty value, deletes) one secret in the background.
/// Reports the new presence only if the credential store accepted the change.
pub fn store(
    plugin: &str,
    key: &str,
    value: String,
    wake: Option<heresia_plugins::service::Wake>,
) -> mpsc::Receiver<Option<bool>> {
    let (sender, receiver) = mpsc::channel();
    let (plugin, key) = (plugin.to_owned(), key.to_owned());
    let _ = std::thread::Builder::new()
        .name("heresia-secrets-store".into())
        .spawn(move || {
            let _ = sender.send(write(&plugin, &key, &value).then_some(!value.is_empty()));
            if let Some(wake) = wake {
                wake();
            }
        });
    receiver
}

#[cfg(target_os = "linux")]
fn native_entry(plugin: &str, key: &str) -> keyring_core::Result<keyring_core::Entry> {
    use keyring_core::api::CredentialStoreApi;
    // Keyring 3 wrote target=default as an item attribute in the default collection.
    // Keep the attribute so updates also remain visible to older installations.
    zbus_secret_service_keyring_store::Store::new()?.build(
        SERVICE,
        &account(plugin, key),
        Some(&std::collections::HashMap::from([("target", "default")])),
    )
}

#[cfg(windows)]
fn native_entry(plugin: &str, key: &str) -> keyring_core::Result<keyring_core::Entry> {
    use keyring_core::api::CredentialStoreApi;
    // The native store retains keyring 3's username.service target and UTF-16LE password.
    windows_native_keyring_store::Store::new()?.build(SERVICE, &account(plugin, key), None)
}

#[cfg(any(target_os = "linux", windows))]
/// Read a single binding on a host worker. Do not use for plugin event serialization.
pub(crate) fn read(plugin: &str, key: &str) -> Option<String> {
    native_entry(plugin, key).ok()?.get_password().ok()
}

#[cfg(any(target_os = "linux", windows))]
fn write(plugin: &str, key: &str, value: &str) -> bool {
    let Ok(entry) = native_entry(plugin, key) else {
        return false;
    };
    if value.is_empty() {
        matches!(
            entry.delete_credential(),
            Ok(()) | Err(keyring_core::Error::NoEntry)
        )
    } else {
        entry.set_password(value).is_ok()
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn read(plugin: &str, key: &str) -> Option<String> {
    let password =
        security_framework::passwords::get_generic_password(SERVICE, &account(plugin, key)).ok()?;
    String::from_utf8(password).ok()
}

#[cfg(target_os = "macos")]
fn write(plugin: &str, key: &str, value: &str) -> bool {
    use security_framework::passwords::{delete_generic_password, set_generic_password};
    let account = account(plugin, key);
    if value.is_empty() {
        !delete_generic_password(SERVICE, &account)
            .is_err_and(|error| error.code() != security_framework_sys::base::errSecItemNotFound)
    } else {
        set_generic_password(SERVICE, &account, value.as_bytes()).is_ok()
    }
}

#[cfg(target_os = "android")]
pub(crate) fn read(plugin: &str, key: &str) -> Option<String> {
    (crate::phone::around()?.secret)(&format!("{SERVICE}/{}", account(plugin, key)))
}

#[cfg(target_os = "android")]
fn write(plugin: &str, key: &str, value: &str) -> bool {
    crate::phone::around().is_some_and(|around| {
        (around.keep_secret)(&format!("{SERVICE}/{}", account(plugin, key)), value)
    })
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "android",
    windows
)))]
pub(crate) fn read(_plugin: &str, _key: &str) -> Option<String> {
    let _ = (SERVICE, account(_plugin, _key));
    None
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "macos",
    target_os = "android",
    windows
)))]
fn write(_plugin: &str, _key: &str, _value: &str) -> bool {
    false
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos", windows)))]
mod tests {
    /// Needs a real credential store: `cargo test -p heresia-app secrets -- --ignored`.
    /// Writes and then deletes one throwaway entry.
    #[test]
    #[ignore]
    fn round_trip_through_the_system_credential_store() {
        assert!(super::write("heresia-selftest", "probe", "value-1"));
        assert_eq!(
            super::read("heresia-selftest", "probe").as_deref(),
            Some("value-1")
        );
        assert!(super::write("heresia-selftest", "probe", ""));
        assert_eq!(super::read("heresia-selftest", "probe"), None);
    }
}
