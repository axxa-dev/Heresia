//! Public test fixtures for a locally built Linux store demo. Never used by a stock build.
use crate::{
    store::trust::{Key, Refusal},
    store_branch::fixtures,
    store_runtime::{StoreFetcher, fake::MapFetcher},
};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const DIRECTORY: &str = "HERESIA_STORE_DEMO_DIR";
const PROFILE_ERROR: &str = "The store demo requires the private profile created by store-demo.sh";

pub fn requested() -> bool {
    std::env::var_os(DIRECTORY).is_some()
}

/// Check both the window and its owner before opening the profile or discovering any package.
pub fn check_profile(path: Option<&Path>) -> Result<(), String> {
    let Some(root) = std::env::var_os(DIRECTORY).map(PathBuf::from) else {
        return Ok(());
    };
    let config = root.join("config/heresia");
    let private = |path: &Path| {
        fs::symlink_metadata(path).is_ok_and(|meta| {
            meta.is_dir()
                && meta.uid() == rustix::process::geteuid().as_raw()
                && meta.mode() & 0o077 == 0
        }) && path.canonicalize().as_deref().ok() == Some(path)
    };
    let absent_or = |path: &Path, valid: &dyn Fn(&Path) -> bool| match fs::symlink_metadata(path) {
        Err(error) => error.kind() == std::io::ErrorKind::NotFound,
        Ok(_) => valid(path),
    };
    if !root
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with("session-"))
        || !private(&root)
        || !private(&config)
        || path != Some(config.join("settings.toml").as_path())
        || !absent_or(&config.join("plugins"), &private)
        || !absent_or(&config.join("store"), &private)
        || !absent_or(&config.join("settings.toml"), &|path| {
            fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file())
        })
    {
        return Err(PROFILE_ERROR.into());
    }
    Ok(())
}

pub(super) fn catalog() -> Result<(Key, Box<dyn StoreFetcher>), Refusal> {
    const ID: &str = "store-demo";
    const VERSION: &str = "0.1.0";
    // A complete guest with no permissions. It drains events until shutdown if explicitly enabled.
    let guest = wat::parse_str(
        r#"(module
        (import "heresia_v1" "receive" (func $receive (param i32 i32) (result i32)))
        (memory (export "memory") 9)
        (func (export "heresia_plugin_main_v1") (result i32)
            (loop $events
                i32.const 0 i32.const 524288 call $receive
                i32.const 0 i32.gt_s br_if $events)
            i32.const 0))"#,
    )
    .map_err(|_| Refusal("The store demo fixture could not be built"))?;
    let archive = fixtures::archive(
        ID,
        &[
            (
                heresia_api::api::MANIFEST_FILE,
                fixtures::manifest(ID, VERSION).as_bytes(),
            ),
            ("guest.wasm", &guest),
            ("LICENSE", include_bytes!("../../../../LICENSE")),
            (
                "NOTICE",
                b"Local store demo fixture. Uses a public test signature and requests no access.\n",
            ),
        ],
    );
    let files = MapFetcher::default();
    let blob = "a".repeat(40);
    files.put("store-tree", fixtures::tree(&[(ID, &blob)]));
    let public_key = fixtures::publish_archive(&files, 7, ID, VERSION, &blob, archive);
    Ok((Key::store(Some(public_key))?, Box::new(files)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{store::trust::APPROVAL_CONTEXT, store_branch};

    #[test]
    fn fixture_is_verified_with_its_own_key_but_not_an_independent_key() {
        let state = tempfile::tempdir().unwrap();
        let (key, fetch) = catalog().unwrap();
        let (index, problems) = store_branch::discover(fetch.as_ref(), None).unwrap();
        assert!(problems.is_empty());
        let (other, _) = super::super::trust::testing::sign(23, APPROVAL_CONTEXT, b"");
        let other = Key::store(Some(other)).unwrap();
        let rejected = store_branch::verify(&other, &index, state.path()).unwrap();
        assert!(rejected.listings.is_empty());
        let verified = store_branch::verify(&key, &index, state.path()).unwrap();
        let [listing] = verified.listings.as_slice() else {
            panic!("expected one signed fixture")
        };
        let download = store_branch::download(fetch.as_ref(), listing, state.path()).unwrap();
        let package = crate::plugin_host::load(&download.package).unwrap();
        assert_eq!(package.manifest.id, "store-demo");
        assert!(package.manifest.capabilities.is_empty());
    }
}
