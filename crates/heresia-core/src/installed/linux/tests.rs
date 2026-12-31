use super::*;
use std::os::unix::fs::symlink;
use tempfile::TempDir;

const ID: &str = "org.example.Paint";
const REF: &str = "app/org.example.Paint/x86_64/stable";
const IMAGE: &[u8] = b"\x7fELF\x02\x01\x01\0AI\x02image";

struct Fixture {
    _dir: TempDir,
    root: PathBuf,
    roots: Roots,
}

fn put(path: &Path, contents: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, contents).unwrap();
}

impl Fixture {
    fn new() -> Self {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        fs::create_dir_all(&target).unwrap();
        let dir = tempfile::tempdir_in(target).unwrap();
        let root = dir.path().canonicalize().unwrap();
        let data = root.join("share");
        fs::create_dir_all(&data).unwrap();
        let config = root.join("config");
        put(
            &config.join("installations.d/extra.conf"),
            format!(
                "[Installation \"extra\"]\nPath={}\n",
                root.join("extra").display()
            ),
        );
        // Only this recorder is on the fixture PATH. It cannot reach a real installation.
        let tool = root.join("bin/flatpak");
        put(
            &tool,
            r#"#!/bin/sh
printf '%s\n' "$@" > "$0.args"
if [ "$1" = ps ] && [ -f "$0.running" ]; then printf '%s\n' org.example.Paint; fi
if [ -f "$0.denied" ]; then echo 'Permission denied' >&2; exit 1; fi
"#,
        );
        fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).unwrap();
        let roots = Roots {
            home: Some(root.clone()),
            data: Some(data.clone()),
            dirs: vec![data, root.join("system")],
            desktops: vec!["Example".into()],
            path: vec![root.join("bin")],
            installations: flatpak::installations(
                Some(root.join("user")),
                root.join("default"),
                &config,
            ),
            config,
        };
        Self {
            _dir: dir,
            root,
            roots,
        }
    }

    fn desktop(&self, dir: &str, name: &str, keys: &str) -> PathBuf {
        let path = self.root.join(format!("{dir}/applications/{name}.desktop"));
        put(
            &path,
            format!("[Desktop Entry]\nType=Application\nName={name}\n{keys}\n"),
        );
        path
    }

    fn flatpak(&self, installation: &str) -> PathBuf {
        let branch = self.root.join(installation).join(REF);
        let active = branch.join("commit");
        // GLib-serialized (ssasta{sv}), big-endian size 256, name and version.
        put(
            &active.join("deploy"),
            hex::decode(concat!(
                "746573742d72656d6f746500636f6d6d69740000000000000000000000000100",
                "617070646174612d6e616d65000000004d79204170700000730d000000000000",
                "617070646174612d76657273696f6e00312e32000073101a3713130c"
            ))
            .unwrap(),
        );
        symlink("commit", branch.join("active")).unwrap();
        symlink(
            "x86_64/stable",
            branch.parent().unwrap().parent().unwrap().join("current"),
        )
        .unwrap();
        active
    }

    fn app(&self) -> InstalledApp {
        let apps = list_in(&self.roots);
        assert_eq!(apps.len(), 1);
        apps.into_iter().next().unwrap()
    }
}

#[test]
fn launchers_follow_precedence_visibility_and_try_exec() {
    let f = Fixture::new();
    f.desktop(
        "system",
        "System",
        "OnlyShowIn=Other;Example;\nTryExec=flatpak",
    );
    f.desktop("share", "Mine", "NotShowIn=Other;");
    f.desktop("system", "Masked", "");
    f.desktop("share", "Masked", "Hidden=true");
    f.desktop("share", "Internal", "NoDisplay=true");
    f.desktop("share", "Other", "OnlyShowIn=Other;");
    f.desktop("system", "Excluded", "NotShowIn=Example;");
    f.desktop("system", "Missing", "TryExec=missing");
    f.desktop("share", "Huge", &"#".repeat(65_536));
    put(
        &f.root.join("share/applications/Broken.desktop"),
        [255, 254],
    );
    let apps = list_in(&f.roots);
    assert_eq!(
        apps.iter()
            .map(|a| (a.id.as_str(), &a.source))
            .collect::<Vec<_>>(),
        [("Mine", &Source::Person), ("System", &Source::System)]
    );
    assert!(apps.iter().all(|app| app.actions.is_empty()));
}

#[test]
fn exports_are_not_another_installation_and_the_launcher_id_is_kept() {
    let f = Fixture::new();
    f.flatpak("user");
    fs::create_dir_all(
        f.root
            .join("user/runtime/org.example.Runtime/x86_64/stable/active"),
    )
    .unwrap();
    f.desktop("system", "Paint", &format!("X-Flatpak={ID}\nIcon=paint"));
    let app = f.app();
    assert_eq!(app.id, "Paint");
    assert_eq!(app.package, ID);
    assert_eq!(app.target.as_deref(), Some(REF));
    assert_eq!(app.icon.as_deref(), Some("paint"));
    assert_eq!(app.version.as_deref(), Some("1.2"));
    assert_eq!(app.source, Source::Flatpak(Some("test-remote".into())));
    assert_eq!(app.sizes.app, Some(256));
    assert!(!f.root.join("bin/flatpak.args").exists());
}

#[test]
fn identical_launchers_collapse_but_a_native_override_keeps_its_id() {
    let f = Fixture::new();
    f.flatpak("user");
    for name in [ID, "org.example.PaintAlias"] {
        f.desktop("share", name, "Name=My App\nExec=paint %F");
    }
    f.desktop("share", "other", "Name=My App\nExec=paint --private %F");
    let entries = list_in(&f.roots);
    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries
            .iter()
            .map(|app| &app.id)
            .collect::<HashSet<_>>()
            .len(),
        3
    );
    assert!(
        entries
            .iter()
            .any(|a| a.id == ID && a.source == Source::Person)
    );
    assert!(
        entries
            .iter()
            .any(|a| a.id != ID && a.package == ID && matches!(a.source, Source::Flatpak(_)))
    );
}

#[test]
fn uninstall_names_the_exact_installation_and_never_asks_to_delete_data() {
    let f = Fixture::new();
    for dir in ["user", "default", "extra"] {
        f.flatpak(dir);
    }
    let apps = list_in(&f.roots);
    assert_eq!(apps.len(), 3);
    assert_eq!(apps.iter().map(|a| &a.id).collect::<HashSet<_>>().len(), 3);
    for (profile, option) in [
        ("User", "--user"),
        ("System", "--system"),
        ("extra", "--installation=extra"),
    ] {
        let app = apps
            .iter()
            .find(|app| app.profile.as_deref() == Some(profile))
            .unwrap();
        assert_eq!(app.name, "My App");
        act_in(&f.roots, app, InstalledAction::Uninstall).unwrap();
        assert_eq!(
            fs::read_to_string(f.root.join("bin/flatpak.args")).unwrap(),
            format!("uninstall\n{option}\n--noninteractive\n{REF}\n")
        );
    }
    put(&f.root.join("bin/flatpak.denied"), "");
    let error = act_in(&f.roots, &apps[0], InstalledAction::Uninstall).unwrap_err();
    assert!(error.contains("permission"));
}

#[test]
fn clear_cache_refuses_running_apps_and_unlinks_only_inside_cache() {
    let f = Fixture::new();
    f.flatpak("user");
    let data = f.root.join(".var/app").join(ID);
    let cache = data.join("cache");
    put(&cache.join("nested/file"), "1234");
    put(&data.join("config/data"), "saved");
    symlink(data.join("config"), cache.join("outside")).unwrap();
    let app = f.app();
    assert_eq!(
        sizes_in(&f.roots, &app),
        Sizes {
            app: Some(256),
            data: Some(5),
            cache: Some(4)
        }
    );
    let running = f.root.join("bin/flatpak.running");
    put(&running, "");
    assert!(act_in(&f.roots, &app, InstalledAction::ClearCache).is_err());
    assert!(cache.join("nested/file").exists());
    fs::remove_file(running).unwrap();
    act_in(&f.roots, &app, InstalledAction::ClearCache).unwrap();
    assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    assert_eq!(
        fs::read_to_string(data.join("config/data")).unwrap(),
        "saved"
    );
    fs::remove_dir(&cache).unwrap();
    symlink(data.join("config"), &cache).unwrap();
    assert!(act_in(&f.roots, &app, InstalledAction::ClearCache).is_err());
    assert_eq!(sizes_in(&f.roots, &app).cache, None);
    assert!(data.join("config/data").exists());
}

#[test]
fn failed_deploy_read_falls_back_to_files_but_an_incomplete_walk_has_no_size() {
    let f = Fixture::new();
    let active = f.flatpak("default");
    put(&active.join("deploy"), [0xff; 8]);
    put(&active.join("files/bin/app"), "abc");
    let cache = f.root.join(".var/app").join(ID).join("cache");
    put(&cache.join("level/".repeat(65)).join("file"), "123");
    let app = f.app();
    assert_eq!(app.sizes.app, None);
    let sizes = sizes_in(&f.roots, &app);
    assert_eq!(sizes.app, Some(3));
    assert_eq!(sizes.cache, None);
}

#[test]
fn appimages_need_magic_and_a_personal_launcher_can_point_elsewhere() {
    let f = Fixture::new();
    for dir in ["Applications", ".local/bin", "AppImages", "Downloads"] {
        put(&f.root.join(dir).join("nested/App"), IMAGE);
    }
    put(
        &f.root.join("Downloads/wrong.AppImage"),
        b"\x7fELF\x02\x01\x01\0AI\x03",
    );
    put(&f.root.join("Downloads/too/deep/to/be/seen"), IMAGE);
    let image = f.root.join("elsewhere/An App");
    put(&image, IMAGE);
    f.desktop(
        "share",
        "Elsewhere",
        &format!("Exec=\"{}\" %U", image.display()),
    );
    let apps = list_in(&f.roots);
    assert_eq!(apps.len(), 5);
    assert!(apps.iter().all(|app| app.source == Source::AppImage));
    let other = apps.iter().find(|a| a.id == "Elsewhere").unwrap();
    assert_eq!(Path::new(&other.package), image);
    assert_eq!(other.sizes.app, Some(IMAGE.len() as u64));
    assert!(other.actions.is_empty());
}

#[test]
fn trash_preserves_an_existing_name_and_moves_only_the_matching_launcher() {
    let f = Fixture::new();
    symlink("/usr/bin/gio", f.root.join("bin/gio")).unwrap();
    let image = f.root.join("Applications/My Paint.AppImage");
    put(&image, IMAGE);
    let launcher = f.desktop(
        "share",
        "Paint",
        &format!("Exec=\"{}\" %F", image.display()),
    );
    let other = f.desktop(
        "share",
        "Other",
        &format!("Exec=other-program \"{}\"", image.display()),
    );
    let trash = f.root.join("share/Trash");
    let occupied = trash.join("files/My Paint.AppImage");
    put(&occupied, "previous");
    put(
        &trash.join("info/My Paint.AppImage.trashinfo"),
        "previous info",
    );
    let apps = list_in(&f.roots);
    assert_eq!(apps.len(), 2);
    let app = apps.iter().find(|a| a.id == "Paint").unwrap();
    act_in(&f.roots, app, InstalledAction::Uninstall).unwrap();
    assert!(!image.exists() && !launcher.exists() && other.exists());
    assert_eq!(fs::read(occupied).unwrap(), b"previous");
    assert!(trash.join("files/Paint.desktop").is_file());
    let moved = files(&trash.join("files"), 8)
        .find(|file| fs::read(file.path()).unwrap() == IMAGE)
        .unwrap();
    let info = trash
        .join("info")
        .join(format!("{}.trashinfo", moved.file_name().to_str().unwrap()));
    let record = fs::read_to_string(info).unwrap();
    assert!(record.contains("/Applications/My%20Paint.AppImage\n"));
    assert!(record.contains("DeletionDate="));
}

#[test]
fn replaced_file_or_deployment_is_not_the_confirmed_target() {
    let f = Fixture::new();
    symlink("/usr/bin/gio", f.root.join("bin/gio")).unwrap();
    let image = f.root.join("AppImages/app");
    put(&image, IMAGE);
    let app = f.app();
    let replacement = f.root.join("replacement");
    put(&replacement, IMAGE);
    fs::rename(&replacement, &image).unwrap();
    assert!(act_in(&f.roots, &app, InstalledAction::Uninstall).is_err());
    assert!(image.exists());
    f.flatpak("user");
    let app = list_in(&f.roots)
        .into_iter()
        .find(|a| a.package == ID)
        .unwrap();
    fs::rename(
        f.root.join("user").join(REF),
        f.root.join("user/app/org.example.Paint/x86_64/beta"),
    )
    .unwrap();
    assert!(act_in(&f.roots, &app, InstalledAction::Uninstall).is_err());
    assert!(!f.root.join("bin/flatpak.args").exists());
}
