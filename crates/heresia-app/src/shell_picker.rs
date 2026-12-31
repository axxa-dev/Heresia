//! The piece of GNOME Shell that names the window a person presses, so that Identify window and Kill window
//! reach every window of a GNOME Wayland desktop.
//!
//! A Wayland desktop keeps the windows of other programs to itself; on GNOME only code inside the shell can say
//! whose window was pressed. Heresia carries that code (`packaging/linux/gnome-shell/`): it answers on the session
//! bus only while it is asked ([`heresia_core::window_target::HELPER_NAME`]), names the process and the title of
//! the pressed window and changes nothing. This module writes it to the person's shell extension directory and
//! switches it on in GNOME's settings only after the person asks for that in Settings, and takes it out the same
//! way. GNOME reads its extension directories when a session starts: a piece added now works from the next
//! sign-in. Every command goes through [`Runner`], so the behaviour is tested without a live desktop.
use crate::desktop_shortcut::{self, Desktop, Runner, parse_string_array, string_list_value};
use languages::title;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// The name GNOME knows the piece by, and the name of its directory.
pub const UUID: &str = "heresia-window-target@DarkPhilosophy.github.io";
/// The GNOME Shell releases the piece was run on. Its `metadata.json` names the same ones, and the shell loads it
/// on no other.
pub const SHELL_VERSIONS: &[&str] = &["51"];

const FILES: [(&str, &str); 2] = [
    (
        "extension.js",
        include_str!(
            "../../../packaging/linux/gnome-shell/heresia-window-target@DarkPhilosophy.github.io/extension.js"
        ),
    ),
    (
        "metadata.json",
        include_str!(
            "../../../packaging/linux/gnome-shell/heresia-window-target@DarkPhilosophy.github.io/metadata.json"
        ),
    ),
];
const SHELL_SCHEMA: &str = "org.gnome.shell";
const ENABLED_KEY: &str = "enabled-extensions";
/// GNOME's list of extensions a person switched off; it wins over [`ENABLED_KEY`].
const DISABLED_KEY: &str = "disabled-extensions";
/// GNOME's one switch for every extension of the person.
const ALL_OFF_KEY: &str = "disable-user-extensions";

/// How long the shell is given to let go of a piece that was switched off: ten short looks.
const LET_GO_CHECKS: u32 = 10;
const LET_GO_PAUSE: std::time::Duration = std::time::Duration::from_millis(150);

/// Whether this desktop takes the piece.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Offer {
    /// A GNOME Wayland session whose extension directory Heresia can write.
    Here,
    /// A GNOME Wayland session seen from inside a Flatpak sandbox, which has neither the person's extension
    /// directory nor the desktop's settings.
    Sandboxed,
    /// Not needed or not possible: another desktop, or an X11 session, where every window can be picked already.
    #[default]
    No,
}

/// What the files in the extension directory are, compared with the ones this build carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
    Absent,
    Current,
    /// Of another build, or changed by hand.
    Different,
}

/// The state Settings shows for the piece.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub files: Files,
    /// Listed among GNOME's enabled extensions and not among the ones switched off.
    pub enabled: bool,
    /// The release of the running desktop's shell is one of [`SHELL_VERSIONS`].
    pub supported: bool,
    /// The shell has it loaded: it answers on the session bus.
    pub loaded: bool,
    pub note: String,
}

impl Status {
    /// Whether adding it would change anything.
    pub fn addable(&self) -> bool {
        self.supported && !(self.files == Files::Current && self.enabled)
    }

    /// Whether there is anything of it to take out.
    pub fn removable(&self) -> bool {
        self.files != Files::Absent || self.enabled
    }
}

/// Whether this session takes the piece, from its environment.
pub fn offer() -> Offer {
    if !cfg!(target_os = "linux") || desktop_shortcut::detect() != Desktop::Gnome {
        return Offer::No;
    }
    let wayland = std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind == "wayland")
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty());
    if !wayland {
        return Offer::No;
    }
    if Path::new("/.flatpak-info").exists() || std::env::var_os("FLATPAK_ID").is_some() {
        return Offer::Sandboxed;
    }
    Offer::Here
}

/// Where GNOME Shell looks for the person's extensions: beside Heresia's own data directory.
pub fn extensions_directory() -> Option<PathBuf> {
    let data = crate::profile::data_directory()?;
    Some(data.parent()?.join("gnome-shell").join("extensions"))
}

/// Read the current state without writing anything. `loaded` is whether the piece answers on the session bus.
pub fn query(runner: &impl Runner, extensions: &Path, loaded: bool) -> Result<Status, String> {
    let files = files_in(&extensions.join(UUID));
    let enabled = list(runner, ENABLED_KEY)?.iter().any(|item| item == UUID)
        && !list(runner, DISABLED_KEY)?.iter().any(|item| item == UUID);
    let all_off = runner
        .run("gsettings", &["get", SHELL_SCHEMA, ALL_OFF_KEY])
        .is_ok_and(|text| text.trim() == "true");
    let release = shell_release(runner);
    let supported = release
        .as_deref()
        .is_some_and(|release| SHELL_VERSIONS.contains(&release));
    let note = if !supported {
        let written_for = SHELL_VERSIONS.join(", ");
        match &release {
            Some(release) => format!(
                "This piece is written for GNOME Shell {written_for}; this desktop runs GNOME Shell {release}, which would not load it."
            ),
            None => format!(
                "This piece is written for GNOME Shell {written_for}; this desktop did not say which release it runs."
            ),
        }
    } else {
        match (loaded, files, enabled) {
            (true, Files::Current, _) => {
                title!("Working: Identify window and Kill window reach every window.")
            }
            (true, Files::Different, _) => {
                title!("An older copy is working. Add it again to update it; GNOME loads the new copy the next time you sign in.")
            }
            (true, Files::Absent, _) => {
                title!("Working until you sign out: its files are no longer there.")
            }
            (false, Files::Absent, _) => {
                title!("Not added. On GNOME only the shell can say whose window was pressed: without this piece, Identify window and Kill window reach the windows of X11 applications only.")
            }
            (false, _, false) => {
                title!("Added, but switched off in GNOME's extensions. Add it again to switch it on.")
            }
            (false, _, true) if all_off => {
                title!("Added, but every extension is switched off in GNOME. The Extensions application has the switch.")
            }
            (false, _, true) => {
                title!("Added. GNOME loads it when a session starts: sign out and in again.")
            }
        }
        .to_owned()
    };
    Ok(Status {
        files,
        enabled,
        supported,
        loaded,
        note,
    })
}

/// Write the piece into the person's extension directory and switch it on, after the person asked for it.
pub fn add(runner: &impl Runner, extensions: &Path, loaded: bool) -> Result<Status, String> {
    let before = query(runner, extensions, loaded)?;
    if !before.supported {
        return Err(before.note);
    }
    write_files(&extensions.join(UUID)).map_err(|_| {
        title!("Could not write the piece into GNOME's extension directory.").to_owned()
    })?;
    let mut off = list(runner, DISABLED_KEY)?;
    if off.iter().any(|item| item == UUID) {
        off.retain(|item| item != UUID);
        set(runner, DISABLED_KEY, &off)?;
    }
    let mut on = list(runner, ENABLED_KEY)?;
    if !on.iter().any(|item| item == UUID) {
        on.push(UUID.to_owned());
        set(runner, ENABLED_KEY, &on)?;
    }
    query(runner, extensions, loaded)
}

/// Switch the piece off and take its files out. Only the two files this module writes are deleted, and the
/// directory only when nothing else is left in it. `loaded` is asked afterwards: the shell lets go of the piece a
/// moment after it is switched off.
pub fn remove(
    runner: &impl Runner,
    extensions: &Path,
    loaded: impl Fn() -> bool,
) -> Result<Status, String> {
    let mut on = list(runner, ENABLED_KEY)?;
    if on.iter().any(|item| item == UUID) {
        on.retain(|item| item != UUID);
        set(runner, ENABLED_KEY, &on)?;
    }
    let directory = extensions.join(UUID);
    if is_plain_directory(&directory) {
        for (name, _) in FILES {
            match fs::remove_file(directory.join(name)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => {
                    return Err(title!(
                        "Could not take the piece out of GNOME's extension directory."
                    )
                    .into());
                }
            }
        }
        // Refused while something that is not Heresia's is in it; that is left where it is.
        let _ = fs::remove_dir(&directory);
    }
    let mut still = loaded();
    for _ in 0..LET_GO_CHECKS {
        if !still {
            break;
        }
        std::thread::sleep(LET_GO_PAUSE);
        still = loaded();
    }
    query(runner, extensions, still)
}

/// A directory itself, not a link to one: nothing is written or deleted through a link.
fn is_plain_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

fn files_in(directory: &Path) -> Files {
    if !is_plain_directory(directory) {
        return Files::Absent;
    }
    let mut present = 0;
    let mut same = 0;
    for (name, text) in FILES {
        // Far larger than the piece: a file that is not it is only told apart, never read whole.
        let limit = text.len() as u64 + 1;
        let Ok(file) = fs::File::open(directory.join(name)) else {
            continue;
        };
        present += 1;
        let mut found = Vec::new();
        if io::Read::read_to_end(&mut io::Read::take(file, limit), &mut found).is_ok()
            && found == text.as_bytes()
        {
            same += 1;
        }
    }
    match (present, same) {
        (0, _) => Files::Absent,
        (_, same) if same == FILES.len() => Files::Current,
        _ => Files::Different,
    }
}

fn write_files(directory: &Path) -> io::Result<()> {
    if fs::symlink_metadata(directory).is_ok() && !is_plain_directory(directory) {
        return Err(io::Error::other("not a directory"));
    }
    fs::create_dir_all(directory)?;
    for (name, text) in FILES {
        // Whole or not at all: the shell never reads half a file.
        let partial = directory.join(format!(".{name}.new"));
        fs::write(&partial, text)?;
        if let Err(error) = fs::rename(&partial, directory.join(name)) {
            let _ = fs::remove_file(&partial);
            return Err(error);
        }
    }
    Ok(())
}

/// The release of the desktop's shell, from `GNOME Shell 51.1`: the number before the first dot.
fn shell_release(runner: &impl Runner) -> Option<String> {
    let text = runner.run("gnome-shell", &["--version"]).ok()?;
    let version = text.split_whitespace().last()?;
    let release = version.split('.').next()?;
    (!release.is_empty() && release.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| release.to_owned())
}

fn list(runner: &impl Runner, key: &str) -> Result<Vec<String>, String> {
    const UNREADABLE: &str = title!("Could not read GNOME's extension settings.");
    let text = runner
        .run("gsettings", &["get", SHELL_SCHEMA, key])
        .map_err(|_| UNREADABLE.to_owned())?;
    parse_string_array(&text).ok_or_else(|| UNREADABLE.to_owned())
}

fn set(runner: &impl Runner, key: &str, items: &[String]) -> Result<(), String> {
    runner
        .run(
            "gsettings",
            &["set", SHELL_SCHEMA, key, &string_list_value(items)],
        )
        .map(|_| ())
        .map_err(|_| title!("Could not write GNOME's extension settings.").to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::BTreeMap};

    /// GNOME's settings and its shell, with the shapes the real ones answer in.
    struct Desk {
        values: RefCell<BTreeMap<String, String>>,
        shell: Option<&'static str>,
        writes: RefCell<Vec<String>>,
    }

    impl Desk {
        fn new(shell: Option<&'static str>) -> Self {
            let desk = Self {
                values: RefCell::default(),
                shell,
                writes: RefCell::default(),
            };
            desk.put(ENABLED_KEY, "['other@example.org']");
            desk.put(DISABLED_KEY, "@as []");
            desk.put(ALL_OFF_KEY, "false");
            desk
        }

        fn put(&self, key: &str, value: &str) {
            self.values.borrow_mut().insert(key.into(), value.into());
        }

        fn strings(&self, key: &str) -> Vec<String> {
            parse_string_array(&self.values.borrow()[key]).unwrap()
        }
    }

    impl Runner for Desk {
        fn run(&self, program: &str, args: &[&str]) -> Result<String, String> {
            match (program, args) {
                ("gnome-shell", ["--version"]) => self
                    .shell
                    .map(|version| format!("GNOME Shell {version}\n"))
                    .ok_or_else(|| "could not run gnome-shell".into()),
                ("gsettings", ["get", SHELL_SCHEMA, key]) => self
                    .values
                    .borrow()
                    .get(*key)
                    .map(|value| format!("{value}\n"))
                    .ok_or_else(|| "no such key".into()),
                ("gsettings", ["set", SHELL_SCHEMA, key, value]) => {
                    self.put(key, value);
                    self.writes.borrow_mut().push((*key).to_owned());
                    Ok(String::new())
                }
                other => panic!("unexpected command {other:?}"),
            }
        }
    }

    #[test]
    fn the_piece_names_itself_and_the_shells_it_was_run_on() {
        let metadata: serde_json::Value = serde_json::from_str(FILES[1].1).unwrap();
        assert_eq!(metadata["uuid"], UUID);
        let versions: Vec<&str> = metadata["shell-version"]
            .as_array()
            .unwrap()
            .iter()
            .map(|version| version.as_str().unwrap())
            .collect();
        assert_eq!(versions, SHELL_VERSIONS);
        assert!(
            FILES[0]
                .1
                .contains(heresia_core::window_target::HELPER_NAME),
            "the piece answers on the name Heresia asks"
        );
    }

    #[test]
    fn adding_writes_the_piece_and_switches_it_on_beside_what_was_there() {
        let home = tempfile::tempdir().unwrap();
        let desk = Desk::new(Some("51.1"));
        let before = query(&desk, home.path(), false).unwrap();
        assert_eq!((before.files, before.enabled), (Files::Absent, false));
        assert!(before.addable() && !before.removable());
        assert!(desk.writes.borrow().is_empty(), "a question writes nothing");

        let added = add(&desk, home.path(), false).unwrap();
        assert_eq!((added.files, added.enabled), (Files::Current, true));
        assert!(!added.addable() && added.removable());
        assert!(
            added.note.contains("sign out and in again"),
            "{}",
            added.note
        );
        assert_eq!(desk.strings(ENABLED_KEY), ["other@example.org", UUID]);
        for (name, text) in FILES {
            assert_eq!(
                fs::read_to_string(home.path().join(UUID).join(name)).unwrap(),
                text
            );
        }
        let names: Vec<_> = fs::read_dir(home.path().join(UUID))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(
            names.len(),
            FILES.len(),
            "nothing partial is left: {names:?}"
        );

        // Once the shell has it, there is nothing left to add.
        desk.writes.borrow_mut().clear();
        let working = add(&desk, home.path(), true).unwrap();
        assert!(working.note.starts_with("Working"), "{}", working.note);
        assert!(desk.writes.borrow().is_empty(), "nothing is written twice");
    }

    #[test]
    fn adding_takes_it_off_the_list_of_extensions_switched_off() {
        let home = tempfile::tempdir().unwrap();
        let desk = Desk::new(Some("51.0"));
        add(&desk, home.path(), false).unwrap();
        desk.put(DISABLED_KEY, &format!("['{UUID}', 'other@example.org']"));
        let off = query(&desk, home.path(), false).unwrap();
        assert!(!off.enabled && off.addable());
        assert!(off.note.contains("switched off"), "{}", off.note);

        let on = add(&desk, home.path(), false).unwrap();
        assert!(on.enabled);
        assert_eq!(desk.strings(DISABLED_KEY), ["other@example.org"]);
    }

    #[test]
    fn removing_takes_out_only_what_heresia_put_there() {
        let home = tempfile::tempdir().unwrap();
        let desk = Desk::new(Some("51.1"));
        add(&desk, home.path(), false).unwrap();
        let kept = home.path().join(UUID).join("notes.txt");
        fs::write(&kept, "the person's").unwrap();

        let removed = remove(&desk, home.path(), || false).unwrap();
        assert_eq!((removed.files, removed.enabled), (Files::Absent, false));
        assert_eq!(desk.strings(ENABLED_KEY), ["other@example.org"]);
        assert!(kept.is_file(), "a file that is not Heresia's stays");
        assert!(!home.path().join(UUID).join("extension.js").exists());

        fs::remove_file(&kept).unwrap();
        remove(&desk, home.path(), || false).unwrap();
        assert!(!home.path().join(UUID).exists(), "an empty directory goes");
    }

    #[test]
    fn a_piece_the_shell_lets_go_of_a_moment_later_is_not_reported_as_working() {
        let home = tempfile::tempdir().unwrap();
        let desk = Desk::new(Some("51.1"));
        add(&desk, home.path(), false).unwrap();
        let looks = std::cell::Cell::new(0);
        let removed = remove(&desk, home.path(), || {
            looks.set(looks.get() + 1);
            looks.get() < 3
        })
        .unwrap();
        assert!(
            !removed.loaded && removed.note.starts_with("Not added"),
            "{}",
            removed.note
        );
        assert_eq!(looks.get(), 3, "it stops looking once the shell let go");
    }

    #[test]
    fn another_release_of_the_shell_is_refused_and_nothing_is_written() {
        let home = tempfile::tempdir().unwrap();
        for shell in [Some("50.2"), Some("52.alpha"), None] {
            let desk = Desk::new(shell);
            let status = query(&desk, home.path(), false).unwrap();
            assert!(!status.supported && !status.addable(), "{shell:?}");
            let refused = add(&desk, home.path(), false).unwrap_err();
            assert!(refused.contains("written for GNOME Shell 51"), "{refused}");
            assert!(desk.writes.borrow().is_empty());
            assert!(!home.path().join(UUID).exists());
        }
    }

    #[test]
    fn a_copy_of_another_build_is_told_apart_and_replaced() {
        let home = tempfile::tempdir().unwrap();
        let desk = Desk::new(Some("51.1"));
        add(&desk, home.path(), false).unwrap();
        fs::write(home.path().join(UUID).join("extension.js"), "// older").unwrap();
        let older = query(&desk, home.path(), true).unwrap();
        assert_eq!(older.files, Files::Different);
        assert!(older.addable());
        assert!(older.note.starts_with("An older copy"), "{}", older.note);
        assert_eq!(add(&desk, home.path(), true).unwrap().files, Files::Current);
    }

    #[cfg(unix)]
    #[test]
    fn nothing_is_written_or_deleted_through_a_link() {
        let home = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        fs::write(elsewhere.path().join("extension.js"), "theirs").unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), home.path().join(UUID)).unwrap();
        let desk = Desk::new(Some("51.1"));
        assert_eq!(
            query(&desk, home.path(), false).unwrap().files,
            Files::Absent
        );
        assert!(add(&desk, home.path(), false).is_err());
        assert!(
            desk.writes.borrow().is_empty(),
            "it is not switched on either"
        );
        remove(&desk, home.path(), || false).unwrap();
        assert_eq!(
            fs::read_to_string(elsewhere.path().join("extension.js")).unwrap(),
            "theirs"
        );
    }

    #[test]
    fn settings_that_cannot_be_read_are_an_error_not_a_guess() {
        let home = tempfile::tempdir().unwrap();
        let desk = Desk::new(Some("51.1"));
        desk.values.borrow_mut().remove(ENABLED_KEY);
        assert_eq!(
            query(&desk, home.path(), false).unwrap_err(),
            "Could not read GNOME's extension settings."
        );
    }
}
