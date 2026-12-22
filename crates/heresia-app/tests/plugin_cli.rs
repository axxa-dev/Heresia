#![cfg(target_os = "linux")]

use std::{fs, path::Path, process::Command};

fn cli(profile: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_heresia"))
        .env("HOME", profile)
        .env("XDG_CONFIG_HOME", profile)
        .env("XDG_DATA_HOME", profile.join("data"))
        .env("XDG_RUNTIME_DIR", profile)
        .args(args)
        .output()
        .unwrap()
}

fn result(output: std::process::Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn an_earlier_profile_location_never_stops_the_default_profile() {
    // The installed window once exited at start while an earlier location existed, so it never
    // opened from the desktop. That location is neither read nor changed now.
    let home = tempfile::tempdir().unwrap();
    let old = home.path().join("heresia");
    let package = old.join("plugins/old-probe");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("heresia-plugin.toml"), "id = \"old-probe\"\n").unwrap();
    fs::write(old.join("settings.toml"), "dark = false\n").unwrap();
    let diagnostics = old.join("diagnostics");
    fs::create_dir_all(&diagnostics).unwrap();
    let _left_behind =
        std::os::unix::net::UnixListener::bind(diagnostics.join("crash-monitor-1.sock")).unwrap();

    let listing = result(cli(home.path(), &["plugin-list"]));
    assert_eq!(
        listing,
        serde_json::json!([]),
        "nothing is taken from there"
    );
    assert_eq!(
        fs::read(old.join("settings.toml")).unwrap(),
        b"dark = false\n"
    );
    assert!(package.join("heresia-plugin.toml").is_file());
}

#[test]
fn a_package_awaiting_native_review_survives_restart_but_never_skips_consent() {
    let profile = tempfile::tempdir().unwrap();
    let home = profile.path();
    let source = home.join("local-offer");
    fs::create_dir(&source).unwrap();
    fs::write(
        source.join("heresia-plugin.toml"),
        r#"api_version = 2
id = "local-offer"
name = "Offline tool"
version = "0.1.0"
[service]
kind = "wasm"
abi = 1
file = "tool.wasm"
"#,
    )
    .unwrap();
    fs::write(source.join("tool.wasm"), b"\0asm\x01\0\0\0").unwrap();
    fs::write(source.join("LICENSE"), "Example license").unwrap();
    let request = [
        "plugin-install",
        source.to_str().unwrap(),
        "--review-in-app",
    ];
    assert!(!cli(home, &request).status.success());
    fs::write(source.join("NOTICE"), "Initial notice").unwrap();
    let staged = result(cli(home, &request));
    assert_eq!(staged["status"], "awaiting-agreement");
    assert_eq!(result(cli(home, &request)), staged);
    assert_eq!(result(cli(home, &["plugins"])), serde_json::json!([]));
    assert!(
        !cli(home, &["enable-plugin", "local-offer"])
            .status
            .success()
    );
    let copy = home.join("data/heresia/extension-reviews/local-offer");
    let path = copy.to_str().unwrap();
    let preview = result(cli(home, &["plugin-install", path]));
    assert_eq!(preview["accept"], staged["digest"]);
    assert_eq!(preview["verified_store"], false);
    let digest = preview["accept"].as_str().unwrap();
    assert!(
        !cli(
            home,
            &[
                "plugin-install",
                path,
                "--review-in-app",
                "--accept",
                digest,
                "--accept-outside-store-risk"
            ]
        )
        .status
        .success()
    );
    fs::write(source.join("NOTICE"), "Unreviewed change").unwrap();
    assert!(!cli(home, &request).status.success());
    let pending = result(cli(home, &["plugin-pending"]));
    assert_eq!(pending["packages"][0]["digest"], digest);
    assert_eq!(
        fs::read_to_string(copy.join("NOTICE")).unwrap(),
        "Initial notice"
    );
    let accepted = [
        "plugin-install",
        path,
        "--accept",
        digest,
        "--accept-outside-store-risk",
    ];
    fs::write(copy.join("NOTICE"), "Changed after preview").unwrap();
    assert!(!cli(home, &accepted).status.success());
    assert_eq!(result(cli(home, &["plugin-list"])), serde_json::json!([]));
    fs::write(copy.join("NOTICE"), "Initial notice").unwrap();
    assert_eq!(result(cli(home, &accepted))["status"], "needs-approval");
    assert!(!copy.exists());
    assert!(source.is_dir());
    assert_eq!(
        result(cli(home, &["plugin-pending"]))["packages"],
        serde_json::json!([])
    );
    let installed = result(cli(home, &["plugins"]));
    assert_eq!(installed[0]["enabled"], false);
    assert_eq!(installed[0]["grants"], serde_json::json!([]));
}

#[test]
fn cli_approval_and_grants_follow_the_installed_revision() {
    let profile = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let package = source.path().join("probe");
    fs::create_dir(&package).unwrap();
    fs::write(
        package.join("heresia-plugin.toml"),
        r#"
api_version = 2
id = "probe"
name = "CLI fixture"
version = "0.1.0"
capabilities = ["notifications"]
[service]
kind = "wasm"
abi = 1
file = "module.wasm"
"#,
    )
    .unwrap();
    fs::write(package.join("LICENSE"), "Test-only licence\n").unwrap();
    fs::write(
        package.join("NOTICE"),
        "Test fixture; no outside dependencies\n",
    )
    .unwrap();
    fs::write(package.join("module.wasm"), b"\0asm\x01\0\0\0").unwrap();
    let source = package.to_str().unwrap();
    let home = profile.path();
    let manifest = package.join("heresia-plugin.toml");
    let preview = result(cli(home, &["plugin-install", manifest.to_str().unwrap()]));
    let token = preview["accept"].as_str().unwrap();
    assert_eq!(result(cli(home, &["plugin-list"])), serde_json::json!([]));
    assert!(
        !cli(home, &["plugin-install", source, "--accept", token])
            .status
            .success()
    );
    let changed = package.join("NOTICE");
    let notice = fs::read(&changed).unwrap();
    fs::write(&changed, "Changed after review\n").unwrap();
    assert!(
        !cli(
            home,
            &[
                "plugin-install",
                source,
                "--accept",
                token,
                "--accept-outside-store-risk"
            ]
        )
        .status
        .success()
    );
    assert_eq!(result(cli(home, &["plugin-list"])), serde_json::json!([]));
    fs::write(changed, notice).unwrap();
    result(cli(
        home,
        &[
            "plugin-install",
            source,
            "--accept",
            token,
            "--accept-outside-store-risk",
        ],
    ));
    let plugins = result(cli(home, &["plugin-list"]));
    let plugin = &plugins[0];
    assert_eq!(plugin["status"], "needs-approval");
    let alternate = home.join("alternate/settings.toml");
    assert_eq!(
        result(cli(
            home,
            &["--config", alternate.to_str().unwrap(), "plugin-list"],
        )),
        serde_json::json!([]),
        "an explicit settings profile must not discover the default profile's packages"
    );
    let digest = plugin["digest"].as_str().unwrap();
    {
        // The owner lease deliberately has no Linux socket, as on Windows.
        let _owner =
            heresia_app::plugin_profile::Lease::acquire(&home.join("data/heresia/settings.toml"))
                .unwrap();
        for mutation in [
            vec!["approve-plugin", "probe", "--program", digest],
            vec!["plugin-remove", "probe", "--yes"],
            vec![
                "plugin-install",
                source,
                "--accept",
                token,
                "--accept-outside-store-risk",
            ],
        ] {
            let refusal = cli(home, &mutation);
            assert!(!refusal.status.success());
            assert!(String::from_utf8_lossy(&refusal.stderr).contains("owns the plugin profile"));
        }
        assert_eq!(
            result(cli(home, &["plugin-list"]))[0]["status"],
            "needs-approval"
        );
    }
    assert!(
        !cli(home, &["grant", "probe", "--allow", "notifications"])
            .status
            .success()
    );
    result(cli(home, &["approve-plugin", "probe", "--program", digest]));
    assert!(
        !cli(home, &["grant", "probe", "--allow", "process-data"])
            .status
            .success()
    );
    result(cli(home, &["grant", "probe", "--allow", "notifications"]));
    assert_eq!(
        result(cli(home, &["plugin-list"]))[0]["grants"],
        serde_json::json!(["notifications"])
    );
    let installed = home.join("data/heresia/plugins/probe/module.wasm");
    fs::write(&installed, b"\0asm\x01\0\0\0\0\x01\0").unwrap();
    assert!(
        !cli(home, &["approve-plugin", "probe", "--program", digest])
            .status
            .success()
    );
    let listing = result(cli(home, &["plugin-list"]));
    assert_eq!(listing[0]["status"], "changed");
    assert_eq!(listing[0]["grants"], serde_json::json!([]));
    let removed = result(cli(home, &["plugin-remove", "probe", "--yes"]));
    let recovery = home
        .join("data/heresia/plugins")
        .join(removed["recovery_directory"].as_str().unwrap())
        .join("probe/module.wasm");
    assert_eq!(fs::read(recovery).unwrap(), b"\0asm\x01\0\0\0\0\x01\0");
    assert!(!installed.exists());
    assert_eq!(result(cli(home, &["plugin-list"])), serde_json::json!([]));
    result(cli(
        home,
        &[
            "plugin-install",
            source,
            "--accept",
            token,
            "--accept-outside-store-risk",
        ],
    ));
    let reinstalled = result(cli(home, &["plugin-list"]));
    assert!(!reinstalled[0]["approved"].as_bool().unwrap());
    assert_eq!(reinstalled[0]["grants"], serde_json::json!([]));
}

#[test]
fn generic_network_review_and_confirmed_uninstall_remove_only_owned_storage() {
    let profile = tempfile::tempdir().unwrap();
    let source = tempfile::tempdir().unwrap();
    let package = source.path().join("storage-probe");
    fs::create_dir(&package).unwrap();
    fs::write(
        package.join("heresia-plugin.toml"),
        r#"
api_version = 2
id = "storage-probe"
name = "Storage probe"
version = "1.0.0"
capabilities = ["storage", "network"]
[service]
kind = "wasm"
abi = 1
file = "module.wasm"
[network]
origins = ["https://api.example.test:8443"]
[[imports]]
provider = "heresia"
service = "http"
version = 1
methods = ["request"]
[[imports]]
provider = "heresia"
service = "storage"
version = 1
methods = ["put"]
"#,
    )
    .unwrap();
    fs::write(package.join("module.wasm"), b"\0asm\x01\0\0\0").unwrap();
    fs::write(package.join("LICENSE"), "Test only").unwrap();
    fs::write(package.join("NOTICE"), "Synthetic fixture").unwrap();
    let home = profile.path();
    let path = package.to_str().unwrap();
    assert_eq!(result(cli(home, &["plugins"])), serde_json::json!([]));
    let preview = result(cli(home, &["plugin-install", path]));
    result(cli(
        home,
        &[
            "plugin-install",
            path,
            "--accept",
            preview["accept"].as_str().unwrap(),
            "--accept-outside-store-risk",
        ],
    ));
    let listed = result(cli(home, &["plugins"]));
    assert_eq!(
        listed[0]["network"]["origins"],
        serde_json::json!(["https://api.example.test:8443"])
    );
    assert_eq!(listed[0]["grants"], serde_json::json!([]));
    let digest = listed[0]["digest"].as_str().unwrap();
    result(cli(
        home,
        &["approve-plugin", "storage-probe", "--program", digest],
    ));
    let grant = result(cli(home, &["grant", "storage-probe", "--allow", "network"]));
    assert_eq!(grant["grants"], serde_json::json!(["network"]));

    let plugin_data = home.join("data/heresia/extension-data");
    let storage = plugin_data.join("storage-probe/storage");
    let unrelated = plugin_data.join("other-probe/storage");
    for directory in [&storage, &unrelated] {
        fs::create_dir_all(directory).unwrap();
        fs::write(directory.join("test.json"), b"1").unwrap();
    }
    assert!(
        !cli(home, &["plugin-remove", "storage-probe"])
            .status
            .success()
    );
    assert!(storage.join("test.json").is_file());
    let removed = result(cli(home, &["plugin-remove", "storage-probe", "--yes"]));
    assert!(!storage.exists());
    let recovered = home
        .join("data/heresia/plugins")
        .join(removed["recovery_directory"].as_str().unwrap())
        .join("storage-probe/NOTICE");
    assert_eq!(fs::read_to_string(recovered).unwrap(), "Synthetic fixture");
    assert_eq!(fs::read(unrelated.join("test.json")).unwrap(), b"1");
}
