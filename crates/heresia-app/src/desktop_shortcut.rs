//! The desktop's own keybinding that opens Heresia while it is not running (GNOME), and an honest
//! report of what the current desktop can and cannot register.
//!
//! GNOME has no API by which an application registers a key that starts it; the person's desktop
//! settings hold that. This module writes exactly one custom keybinding entry — the one at
//! [`ENTRY_PATH`], named [`ENTRY_NAME`] — only after the person asks for it in Settings, leaves
//! every other entry alone, and can remove its own entry again. When another custom shortcut
//! already holds the key, the person may explicitly give that key to Heresia: only that entry's
//! binding is cleared, its old binding is kept in the inactive entry at [`DISPLACED_PATH`], and
//! removing Heresia's entry gives it back. The desktop's own keys are never taken. Every command it
//! would run is returned through [`Runner`] so the behaviour is tested without writing a live
//! profile.
use languages::title;
use std::path::{Path, PathBuf};

/// GNOME's media-key schema: the list of custom keybinding entry paths.
pub const SETTINGS_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
pub const LIST_KEY: &str = "custom-keybindings";
/// The relocatable schema of one custom keybinding entry.
pub const ENTRY_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";
/// The one entry Heresia owns. Fixed, so removal never has to guess.
pub const ENTRY_PATH: &str =
    "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/heresia/";
pub const ENTRY_NAME: &str = "Heresia";
/// Not in the custom list, so the desktop never acts on it: `name` holds the path of the entry
/// whose key Heresia took with the person's consent and `binding` the key it had.
pub const DISPLACED_PATH: &str =
    "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/heresia-displaced/";

/// Schemas whose keys are checked for a binding that is already taken. The first two are the
/// window manager's and GNOME's own media keys; the others are checked when they exist.
const SYSTEM_SCHEMAS: &[&str] = &[
    "org.gnome.desktop.wm.keybindings",
    "org.gnome.settings-daemon.plugins.media-keys",
    "org.gnome.mutter.keybindings",
    "org.gnome.mutter.wayland.keybindings",
    "org.gnome.shell.keybindings",
];

/// Runs one read-only or writing command. Tests provide their own; the program runs the
/// desktop's `gsettings`.
pub trait Runner {
    fn run(&self, program: &str, args: &[&str]) -> Result<String, String>;
}

/// Where a desktop installs its own tools. A `gsettings` earlier on `PATH` (Homebrew, Conda) is
/// built against its own GLib, which has no dconf backend: it reads and writes a key file the
/// desktop never looks at, and still reports success.
const SYSTEM_TOOL_DIRS: &[&str] = &["/usr/bin", "/bin"];

/// The real runner: the desktop's own `gsettings`, held to the store the desktop reads.
pub struct Gsettings;

impl Runner for Gsettings {
    fn run(&self, program: &str, args: &[&str]) -> Result<String, String> {
        run_on_desktop_store(&system_tool(SYSTEM_TOOL_DIRS, program), program, args)
    }
}

/// `name` from the first of `directories` that has it, else the bare name for `PATH`.
fn system_tool(directories: &[&str], name: &str) -> PathBuf {
    directories
        .iter()
        .map(|directory| Path::new(directory).join(name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Run `tool` against dconf, the store GNOME reads. A GLib that cannot load that backend only
/// warns and then answers from another store, so the warning is a refusal here.
fn run_on_desktop_store(tool: &Path, name: &str, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new(tool)
        .args(args)
        .env("GSETTINGS_BACKEND", "dconf")
        .output()
        .map_err(|_| format!("could not run {name}"))?;
    let warnings = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(format!("{name} refused the request: {}", warnings.trim()));
    }
    if warnings.contains("GSETTINGS_BACKEND") {
        return Err(format!(
            "the {name} on this system cannot reach the desktop's settings"
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// What this system offers for a key that starts the application.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Desktop {
    /// GNOME keeps custom keybindings in `gsettings`; Heresia may write its own entry.
    Gnome,
    /// Ctrl+Shift+Esc opens Task Manager here; Heresia takes its place only on request.
    Windows,
    /// Anything else, with the sentence Settings shows.
    Other(String),
}

/// The state Settings shows for the desktop shortcut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub desktop: Desktop,
    pub launcher: Option<PathBuf>,
    /// The accelerator of the current Open Heresia binding, when it has one.
    pub chord: Option<String>,
    /// The list holds Heresia's entry and its command is this launcher.
    pub registered: bool,
    /// The binding the desktop entry actually holds, once registered.
    pub registered_chord: Option<String>,
    /// A key that is already in use, written as a sentence for Settings.
    pub conflict: Option<String>,
    /// The name of another custom shortcut that holds the key and may be replaced on request.
    /// `None` when the key belongs to the desktop itself, which Heresia never takes.
    pub replaceable: Option<String>,
    /// One plain sentence describing the state.
    pub note: String,
}

/// Which desktop this is, from `XDG_CURRENT_DESKTOP`; Windows and other systems never use GNOME.
pub fn detect() -> Desktop {
    if cfg!(windows) {
        return Desktop::Windows;
    }
    if cfg!(target_os = "linux") {
        let current = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        return desktop_from(&current);
    }
    Desktop::Other(
        title!("This system has no desktop shortcut settings that Heresia can write.").into(),
    )
}

/// The desktop named by `XDG_CURRENT_DESKTOP`, a `:`-separated list such as `ubuntu:GNOME`.
pub fn desktop_from(current: &str) -> Desktop {
    if current
        .split(':')
        .any(|part| part.trim().eq_ignore_ascii_case("GNOME"))
    {
        return Desktop::Gnome;
    }
    if cfg!(windows) {
        return Desktop::Windows;
    }
    Desktop::Other(if current.trim().is_empty() {
        title!("This desktop has no shortcut settings Heresia knows; register the launcher in its keyboard settings instead.").into()
    } else {
        format!(
            "{current} keeps shortcuts in its own settings; Heresia only writes GNOME's. Register the launcher below in this desktop's keyboard settings instead."
        )
    })
}

/// The executable a desktop key should start: the launcher beside the window program, so a cold
/// start goes through the same entry point as the desktop's menu entry.
pub fn launcher() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let name = executable
        .file_name()?
        .to_string_lossy()
        .to_ascii_lowercase();
    let window_program = format!("heresia-ui{}", std::env::consts::EXE_SUFFIX);
    if name == window_program {
        let launcher =
            executable.with_file_name(format!("heresia{}", std::env::consts::EXE_SUFFIX));
        if launcher.is_file() {
            return Some(launcher);
        }
    }
    Some(executable)
}

/// Read the current state without writing anything.
pub fn query(
    runner: &impl Runner,
    launcher: Option<&Path>,
    chord: Option<&str>,
) -> Result<Status, String> {
    let desktop = detect();
    if desktop != Desktop::Gnome {
        return Ok(Status {
            desktop: desktop.clone(),
            launcher: launcher.map(Path::to_owned),
            chord: chord.map(str::to_owned),
            registered: false,
            registered_chord: None,
            conflict: None,
            replaceable: None,
            note: unsupported_note(&desktop),
        });
    }
    gnome_status(runner, launcher, chord)
}

/// The state of Heresia's GNOME entry, whatever the current desktop is; [`detect`] decides whether
/// Settings offers the actions.
pub fn gnome_status(
    runner: &impl Runner,
    launcher: Option<&Path>,
    chord: Option<&str>,
) -> Result<Status, String> {
    let desktop = Desktop::Gnome;
    let Some(launcher) = launcher else {
        return Ok(Status {
            desktop,
            launcher: None,
            chord: chord.map(str::to_owned),
            registered: false,
            registered_chord: None,
            conflict: None,
            replaceable: None,
            note: title!("Heresia could not find its own launcher program.").into(),
        });
    };
    let Some(chord) = chord else {
        return Ok(Status {
            desktop,
            launcher: Some(launcher.to_owned()),
            chord: None,
            registered: false,
            registered_chord: None,
            conflict: None,
            replaceable: None,
            note: title!("The Open Heresia command has no shortcut, so there is nothing to put on the desktop.")
                .into(),
        });
    };
    let list = string_list(runner, SETTINGS_SCHEMA, LIST_KEY)?;
    let holds_entry = list.iter().any(|path| path == ENTRY_PATH);
    let entry = entry_schema();
    let command = if holds_entry {
        string_value(runner, &entry, "command").unwrap_or_default()
    } else {
        String::new()
    };
    let registered = holds_entry && command.trim() == command_text(launcher);
    let registered_chord = if registered {
        string_value(runner, &entry, "binding").ok()
    } else {
        None
    };
    let conflict = conflict(runner, chord)?;
    let replaceable = conflict
        .as_ref()
        .filter(|_| !registered)
        .and_then(|found| found.custom.as_ref())
        .map(|(_, name)| name.clone());
    let note = if registered {
        let mut note = format!(
            "{} opens Heresia from the desktop, even when it is not running.",
            registered_chord.as_deref().unwrap_or(chord)
        );
        if !displaced(runner)?.0.is_empty() {
            note.push_str(title!(
                " Removing it gives the key back to the shortcut it replaced."
            ));
        }
        note
    } else if holds_entry {
        title!(
            "The desktop entry at Heresia's own path runs something else; Heresia leaves it alone."
        )
        .into()
    } else {
        title!("Not registered. The desktop starts Heresia when you press the key, even after it was closed.")
            .into()
    };
    Ok(Status {
        desktop,
        launcher: Some(launcher.to_owned()),
        chord: Some(chord.to_owned()),
        registered,
        registered_chord,
        conflict: conflict.map(|found| found.text),
        replaceable,
        note,
    })
}

/// Write Heresia's own custom keybinding: the entry path in the custom list, and the entry's name,
/// command and binding. Refuses on a conflict instead of taking a key from something else.
pub fn register(runner: &impl Runner, launcher: &Path, chord: &str) -> Result<Status, String> {
    if detect() != Desktop::Gnome {
        return Err(unsupported_note(&detect()));
    }
    gnome_register(runner, launcher, chord)
}

/// [`register`] without the desktop check, for the desktop that keeps these settings.
pub fn gnome_register(
    runner: &impl Runner,
    launcher: &Path,
    chord: &str,
) -> Result<Status, String> {
    if let Some(conflict) = conflict(runner, chord)? {
        return Err(conflict.text);
    }
    let mut list = string_list(runner, SETTINGS_SCHEMA, LIST_KEY)?;
    if !list.iter().any(|path| path == ENTRY_PATH) {
        list.push(ENTRY_PATH.to_owned());
        set(runner, SETTINGS_SCHEMA, LIST_KEY, &string_list_value(&list))?;
    }
    let entry = entry_schema();
    set(runner, &entry, "name", &string_value_text(ENTRY_NAME))?;
    set(
        runner,
        &entry,
        "command",
        &string_value_text(&command_text(launcher)),
    )?;
    set(runner, &entry, "binding", &string_value_text(chord))?;
    let status = gnome_status(runner, Some(launcher), Some(chord))?;
    if !status.registered {
        return Err("the desktop did not keep the shortcut entry".into());
    }
    Ok(status)
}

/// Give the key of another custom shortcut to Heresia, after the person asked for exactly that.
/// Refuses when the key belongs to the desktop itself.
pub fn replace(runner: &impl Runner, launcher: &Path, chord: &str) -> Result<Status, String> {
    if detect() != Desktop::Gnome {
        return Err(unsupported_note(&detect()));
    }
    gnome_replace(runner, launcher, chord)
}

/// [`replace`] without the desktop check.
pub fn gnome_replace(runner: &impl Runner, launcher: &Path, chord: &str) -> Result<Status, String> {
    let Some(found) = conflict(runner, chord)? else {
        return gnome_register(runner, launcher, chord);
    };
    let Some((path, _)) = found.custom else {
        return Err(found.text);
    };
    let (kept, _) = displaced(runner)?;
    if !kept.is_empty() && kept != path {
        return Err(title!(
            "Heresia already holds the key of another shortcut; remove Heresia's shortcut first."
        )
        .into());
    }
    let other = entry_schema_of(&path);
    let old = string_value(runner, &other, "binding")?;
    let store = entry_schema_of(DISPLACED_PATH);
    set(runner, &store, "name", &string_value_text(&path))?;
    set(runner, &store, "binding", &string_value_text(&old))?;
    set(runner, &other, "binding", &string_value_text(""))?;
    gnome_register(runner, launcher, chord).inspect_err(|_| {
        // Put the other shortcut back exactly as it was; nothing of Heresia's stays behind.
        let _ = set(runner, &other, "binding", &string_value_text(&old));
        for key in ["name", "command", "binding"] {
            let _ = runner.run("gsettings", &["reset", &store, key]);
        }
    })
}

/// The entry path and binding Heresia took with the person's consent, or empty strings.
fn displaced(runner: &impl Runner) -> Result<(String, String), String> {
    let store = entry_schema_of(DISPLACED_PATH);
    let path = string_value(runner, &store, "name").unwrap_or_default();
    if path.is_empty() {
        return Ok((path, String::new()));
    }
    Ok((path, string_value(runner, &store, "binding")?))
}

/// Remove exactly Heresia's entry, leaving every other custom keybinding in place. Returns whether
/// the entry was listed.
pub fn remove(runner: &impl Runner) -> Result<bool, String> {
    if detect() != Desktop::Gnome {
        return Err(unsupported_note(&detect()));
    }
    gnome_remove(runner)
}

/// [`remove`] without the desktop check.
pub fn gnome_remove(runner: &impl Runner) -> Result<bool, String> {
    let mut list = string_list(runner, SETTINGS_SCHEMA, LIST_KEY)?;
    let before = list.len();
    list.retain(|path| path != ENTRY_PATH);
    let removed = list.len() != before;
    if removed {
        set(runner, SETTINGS_SCHEMA, LIST_KEY, &string_list_value(&list))?;
    }
    let entry = entry_schema();
    for key in ["name", "command", "binding"] {
        // The entry is no longer reachable; clearing it only drops what Heresia wrote.
        let _ = runner.run("gsettings", &["reset", &entry, key]);
    }
    let (path, binding) = displaced(runner)?;
    if !path.is_empty() {
        // Give the key back only while the other entry still exists and nobody rebound it.
        let other = entry_schema_of(&path);
        if list.contains(&path)
            && string_value(runner, &other, "binding").is_ok_and(|now| now.is_empty())
        {
            set(runner, &other, "binding", &string_value_text(&binding))?;
        }
        let store = entry_schema_of(DISPLACED_PATH);
        for key in ["name", "command", "binding"] {
            let _ = runner.run("gsettings", &["reset", &store, key]);
        }
    }
    Ok(removed)
}

/// A key that is already in use, and the custom shortcut holding it when it is not the desktop's own.
struct Conflict {
    text: String,
    custom: Option<(String, String)>,
}

/// A key already taken by another custom entry or by one of the desktop's own keys. The desktop's
/// own keys win: a key that both hold is never offered for replacement.
fn conflict(runner: &impl Runner, chord: &str) -> Result<Option<Conflict>, String> {
    let list = string_list(runner, SETTINGS_SCHEMA, LIST_KEY)?;
    let mut custom = None;
    for path in &list {
        if path == ENTRY_PATH {
            continue;
        }
        let entry = entry_schema_of(path);
        let binding = string_value(runner, &entry, "binding").unwrap_or_default();
        if same_accelerator(&binding, chord) {
            let name = string_value(runner, &entry, "name").unwrap_or_default();
            custom = Some((path.clone(), name));
            break;
        }
    }
    for (index, schema) in SYSTEM_SCHEMAS.iter().enumerate() {
        let output = match runner.run("gsettings", &["list-recursively", schema]) {
            Ok(output) => output,
            Err(error) => {
                if index < 2 {
                    return Err(format!("could not check {schema} for {chord}: {error}"));
                }
                continue;
            }
        };
        for line in output.lines() {
            let mut parts = line.splitn(3, ' ');
            let (_schema, Some(key), Some(value)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            if parse_string_array(value)
                .is_some_and(|keys| keys.iter().any(|key| same_accelerator(key, chord)))
            {
                return Ok(Some(Conflict {
                    text: format!("{chord} is already used by {schema} {key}."),
                    custom: None,
                }));
            }
        }
    }
    Ok(custom.map(|(path, name)| {
        let label = if name.trim().is_empty() {
            path.clone()
        } else {
            name
        };
        Conflict {
            text: format!("{chord} is already used by the desktop shortcut “{label}” at {path}."),
            custom: Some((path, label)),
        }
    }))
}

fn same_accelerator(left: &str, right: &str) -> bool {
    fn parts(mut text: &str) -> Option<(u8, &str)> {
        let mut modifiers = 0;
        while let Some(rest) = text.strip_prefix('<') {
            let (modifier, key) = rest.split_once('>')?;
            modifiers |= match modifier.to_ascii_lowercase().as_str() {
                "primary" | "control" | "ctrl" => 1,
                "shift" => 2,
                "alt" | "mod1" => 4,
                "super" => 8,
                _ => return None,
            };
            text = key;
        }
        Some((modifiers, text))
    }

    let (left, right) = (left.trim(), right.trim());
    left.eq_ignore_ascii_case(right)
        || matches!((parts(left), parts(right)), (Some((a, left)), Some((b, right))) if a == b && left.eq_ignore_ascii_case(right))
}

fn unsupported_note(desktop: &Desktop) -> String {
    match desktop {
        Desktop::Gnome => String::new(),
        Desktop::Windows => title!("Ctrl+Shift+Esc belongs to Task Manager on Windows. Heresia can take Task Manager's place in Settings, with administrator approval, or you can bind another shortcut for Open Heresia above.").into(),
        Desktop::Other(reason) => reason.clone(),
    }
}

fn entry_schema() -> String {
    entry_schema_of(ENTRY_PATH)
}

fn entry_schema_of(path: &str) -> String {
    format!("{ENTRY_SCHEMA}:{path}")
}

fn set(runner: &impl Runner, schema: &str, key: &str, value: &str) -> Result<(), String> {
    runner
        .run("gsettings", &["set", schema, key, value])
        .map(|_| ())
        .map_err(|error| format!("could not write {schema} {key}: {error}"))
}

fn string_list(runner: &impl Runner, schema: &str, key: &str) -> Result<Vec<String>, String> {
    let text = runner
        .run("gsettings", &["get", schema, key])
        .map_err(|error| format!("could not read {schema} {key}: {error}"))?;
    parse_string_array(&text)
        .ok_or_else(|| format!("{schema} {key} did not hold a list of strings"))
}

fn string_value(runner: &impl Runner, schema: &str, key: &str) -> Result<String, String> {
    let text = runner
        .run("gsettings", &["get", schema, key])
        .map_err(|error| format!("could not read {schema} {key}: {error}"))?;
    parse_string(&text).ok_or_else(|| format!("{schema} {key} did not hold a string"))
}

/// How a launcher path is written as a command line for the desktop's keybinding.
fn command_text(launcher: &Path) -> String {
    let text = launcher.to_string_lossy();
    if text
        .chars()
        .any(|character| character.is_whitespace() || "'\"\\$`".contains(character))
    {
        format!("'{}'", text.replace('\'', r"'\''"))
    } else {
        text.into_owned()
    }
}

/// GVariant text for a list of strings, as `gsettings set` accepts it.
pub fn string_list_value(items: &[String]) -> String {
    if items.is_empty() {
        return "@as []".into();
    }
    let quoted: Vec<String> = items.iter().map(|item| string_value_text(item)).collect();
    format!("[{}]", quoted.join(", "))
}

/// GVariant text for one string value, as `gsettings set` accepts it.
pub fn string_value_text(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('\'');
    for character in value.chars() {
        match character {
            '\\' => quoted.push_str(r"\\"),
            '\'' => quoted.push_str(r"\'"),
            other => quoted.push(other),
        }
    }
    quoted.push('\'');
    quoted
}

/// The strings of a GVariant `as` value, or `None` when the text is not a list of strings.
pub fn parse_string_array(text: &str) -> Option<Vec<String>> {
    let mut text = text.trim();
    // An empty typed array is written `@as []`.
    if let Some(rest) = text.strip_prefix('@') {
        text = rest.split_once(' ').map_or(rest, |(_, rest)| rest).trim();
    }
    let inner = text.strip_prefix('[')?.strip_suffix(']')?;
    let mut strings = Vec::new();
    let mut characters = inner.trim().chars().peekable();
    loop {
        while characters
            .peek()
            .is_some_and(|character| character.is_whitespace() || *character == ',')
        {
            characters.next();
        }
        match characters.peek() {
            None => break,
            Some('\'') => {
                characters.next();
                let mut value = String::new();
                loop {
                    match characters.next() {
                        None => return None,
                        Some('\\') => match characters.next()? {
                            'n' => value.push('\n'),
                            't' => value.push('\t'),
                            escaped => value.push(escaped),
                        },
                        Some('\'') => break,
                        Some(other) => value.push(other),
                    }
                }
                strings.push(value);
            }
            Some(_) => return None,
        }
    }
    Some(strings)
}

/// The string of a GVariant `s` value, or `None`.
pub fn parse_string(text: &str) -> Option<String> {
    let mut value = parse_string_array(&format!("[{}]", text.trim()))?;
    (value.len() == 1).then(|| value.remove(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keybinds;
    use std::{cell::RefCell, collections::BTreeMap};

    /// A GSettings stand-in with the same shapes the real one returns.
    #[derive(Default)]
    struct Fake {
        values: RefCell<BTreeMap<(String, String), String>>,
        recursive: BTreeMap<String, String>,
        calls: RefCell<Vec<Vec<String>>>,
    }

    impl Fake {
        fn with_list(paths: &[&str]) -> Self {
            let fake = Self::default();
            fake.values.borrow_mut().insert(
                (SETTINGS_SCHEMA.into(), LIST_KEY.into()),
                string_list_value(
                    &paths
                        .iter()
                        .map(|path| path.to_string())
                        .collect::<Vec<_>>(),
                ),
            );
            fake
        }

        fn put(&self, schema: &str, key: &str, value: &str) {
            self.values
                .borrow_mut()
                .insert((schema.into(), key.into()), value.into());
        }

        fn get(&self, schema: &str, key: &str) -> Option<String> {
            self.values
                .borrow()
                .get(&(schema.into(), key.into()))
                .cloned()
        }

        fn writes(&self) -> Vec<Vec<String>> {
            self.calls
                .borrow()
                .iter()
                .filter(|call| call.first().is_some_and(|verb| verb == "set"))
                .cloned()
                .collect()
        }
    }

    impl Runner for Fake {
        fn run(&self, _: &str, args: &[&str]) -> Result<String, String> {
            self.calls
                .borrow_mut()
                .push(args.iter().map(|arg| (*arg).to_owned()).collect());
            match args {
                ["get", schema, key] => {
                    match self.values.borrow().get(&((*schema).into(), (*key).into())) {
                        Some(value) => Ok(value.clone()),
                        None if *schema == SETTINGS_SCHEMA && *key == LIST_KEY => {
                            Ok("@as []".into())
                        }
                        None if schema.starts_with(ENTRY_SCHEMA) => Ok("''".into()),
                        None => Err("no such key".into()),
                    }
                }
                ["set", schema, key, value] => {
                    self.put(schema, key, value);
                    Ok(String::new())
                }
                ["reset", schema, key] => {
                    self.values
                        .borrow_mut()
                        .remove(&((*schema).to_owned(), (*key).to_owned()));
                    Ok(String::new())
                }
                ["list-recursively", schema] => {
                    Ok(self.recursive.get(*schema).cloned().unwrap_or_default())
                }
                other => Err(format!("unexpected gsettings call {other:?}")),
            }
        }
    }

    const LAUNCHER: &str = "/home/example/.local/bin/heresia";
    const OTHER: &str = "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/other/";

    #[test]
    fn values_round_trip_through_gvariant_text() {
        assert_eq!(
            parse_string_array("[@as []]"),
            None,
            "the annotation is not a list"
        );
        assert_eq!(parse_string_array("@as []"), Some(Vec::new()));
        assert_eq!(parse_string_array("[]"), Some(Vec::new()));
        assert_eq!(
            parse_string_array("['a', 'b c']"),
            Some(vec!["a".into(), "b c".into()])
        );
        assert_eq!(parse_string("'Heresia'"), Some("Heresia".into()));
        assert_eq!(parse_string("''"), Some(String::new()));
        assert_eq!(parse_string("'it\\'s'"), Some("it's".into()));
        assert_eq!(parse_string("Heresia"), None);
        assert_eq!(string_value_text("it's\\here"), r"'it\'s\\here'".to_owned());
        assert_eq!(string_list_value(&[]), "@as []");
        assert_eq!(
            string_list_value(&["/a/".into(), "/b/".into()]),
            "['/a/', '/b/']"
        );
    }

    #[test]
    fn registering_writes_one_entry_and_keeps_the_others() {
        let fake = Fake::with_list(&[OTHER]);
        fake.put(&entry_schema_of(OTHER), "binding", "'<Primary><Alt>k'");
        let status = gnome_register(&fake, Path::new(LAUNCHER), "<Primary><Shift>Escape").unwrap();
        assert!(status.registered);
        assert_eq!(
            status.registered_chord.as_deref(),
            Some("<Primary><Shift>Escape")
        );
        assert_eq!(
            parse_string_array(&fake.get(SETTINGS_SCHEMA, LIST_KEY).unwrap()).unwrap(),
            [OTHER, ENTRY_PATH],
            "the other entry stays and Heresia's is added once"
        );
        let entry = entry_schema();
        assert_eq!(fake.get(&entry, "name"), Some(string_value_text("Heresia")));
        assert_eq!(
            fake.get(&entry, "command"),
            Some(string_value_text(LAUNCHER))
        );
        assert_eq!(
            fake.get(&entry, "binding"),
            Some(string_value_text("<Primary><Shift>Escape"))
        );
        // Registering again does not add a second path.
        gnome_register(&fake, Path::new(LAUNCHER), "<Primary><Shift>Escape").unwrap();
        assert_eq!(
            parse_string_array(&fake.get(SETTINGS_SCHEMA, LIST_KEY).unwrap())
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn a_taken_key_is_refused_before_anything_is_written() {
        let fake = Fake::with_list(&[OTHER]);
        fake.put(
            &entry_schema_of(OTHER),
            "binding",
            "'<Shift><Control>Escape'",
        );
        let error =
            gnome_register(&fake, Path::new(LAUNCHER), "<Primary><Shift>Escape").unwrap_err();
        assert!(
            error.contains(OTHER),
            "the refusal names the entry: {error}"
        );
        assert!(
            fake.writes().is_empty(),
            "nothing may be written when the key is taken"
        );
    }

    #[test]
    fn a_key_used_by_a_desktop_action_is_a_conflict_too() {
        let mut fake = Fake::with_list(&[]);
        fake.recursive.insert(
            "org.gnome.desktop.wm.keybindings".into(),
            "org.gnome.desktop.wm.keybindings switch-applications ['<Alt>Tab']\n\
             org.gnome.desktop.wm.keybindings cycle-windows ['<Primary><Shift>Escape']"
                .into(),
        );
        let error =
            gnome_register(&fake, Path::new(LAUNCHER), "<Primary><Shift>Escape").unwrap_err();
        assert!(error.contains("cycle-windows"), "{error}");
        assert!(fake.writes().is_empty());
    }

    #[test]
    fn removal_takes_only_heresias_entry() {
        let fake = Fake::with_list(&[OTHER, ENTRY_PATH]);
        fake.put(&entry_schema_of(OTHER), "binding", "'<Primary><Alt>k'");
        fake.put(&entry_schema(), "name", "'Heresia'");
        assert!(gnome_remove(&fake).unwrap());
        assert_eq!(
            parse_string_array(&fake.get(SETTINGS_SCHEMA, LIST_KEY).unwrap()).unwrap(),
            [OTHER]
        );
        assert!(fake.get(&entry_schema(), "name").is_none());
        assert!(!gnome_remove(&fake).unwrap(), "nothing left to remove");
    }

    #[test]
    fn the_reported_state_follows_what_the_desktop_holds() {
        let fake = Fake::with_list(&[]);
        let status = gnome_status(
            &fake,
            Some(Path::new(LAUNCHER)),
            Some("<Primary><Shift>Escape"),
        )
        .unwrap();
        assert_eq!(status.desktop, Desktop::Gnome);
        assert!(!status.registered);
        assert!(status.note.starts_with("Not registered"), "{}", status.note);
        gnome_register(&fake, Path::new(LAUNCHER), "<Primary><Shift>Escape").unwrap();
        let status = gnome_status(
            &fake,
            Some(Path::new(LAUNCHER)),
            Some("<Primary><Shift>Escape"),
        )
        .unwrap();
        assert!(status.registered);
        assert!(
            status.note.contains("<Primary><Shift>Escape"),
            "{}",
            status.note
        );
        assert_eq!(
            status.registered_chord.as_deref(),
            Some("<Primary><Shift>Escape")
        );
    }

    #[test]
    fn an_entry_at_heresias_path_that_runs_another_program_is_not_heresias() {
        let fake = Fake::with_list(&[ENTRY_PATH]);
        fake.put(&entry_schema(), "command", "'/somewhere/else'");
        fake.put(&entry_schema(), "binding", "'<Primary><Shift>Escape'");
        let status = gnome_status(
            &fake,
            Some(Path::new(LAUNCHER)),
            Some("<Primary><Shift>Escape"),
        )
        .unwrap();
        assert!(!status.registered);
        assert!(
            status.note.contains("runs something else"),
            "{}",
            status.note
        );
        assert!(
            status.conflict.is_none(),
            "Heresia's own entry path is not a conflict with itself"
        );
    }

    #[test]
    fn desktops_other_than_gnome_say_what_they_offer() {
        assert_eq!(desktop_from("GNOME"), Desktop::Gnome);
        assert_eq!(desktop_from("ubuntu:GNOME:wayland"), Desktop::Gnome);
        assert_eq!(desktop_from("gnome"), Desktop::Gnome);
        for desktop in ["KDE", ""] {
            if cfg!(windows) {
                assert_eq!(desktop_from(desktop), Desktop::Windows);
            } else {
                assert!(matches!(desktop_from(desktop), Desktop::Other(_)));
            }
        }
        let note = unsupported_note(&Desktop::Windows);
        assert!(note.contains("Task Manager"));
    }

    #[test]
    fn a_launcher_path_with_spaces_is_quoted_as_one_command() {
        assert_eq!(command_text(Path::new("/a b/heresia")), "'/a b/heresia'");
        assert_eq!(command_text(Path::new("/a/heresia")), "/a/heresia");
        assert_eq!(
            command_text(Path::new("/it's/heresia")),
            r"'/it'\''s/heresia'"
        );
    }

    #[test]
    fn the_open_command_default_is_an_accelerator() {
        let stroke = keybinds::parse(keybinds::Command::Open.default_binding()).unwrap();
        assert_eq!(
            keybinds::accelerator(&stroke).as_deref(),
            Some("<Primary><Shift>Escape")
        );
    }

    #[test]
    fn another_custom_shortcut_can_give_its_key_and_gets_it_back() {
        let fake = Fake::with_list(&[OTHER]);
        let other = entry_schema_of(OTHER);
        fake.put(&other, "name", "'Mission Center'");
        fake.put(&other, "binding", "'<Control><Shift>Escape'");
        fake.put(
            &other,
            "command",
            "'flatpak run io.missioncenter.MissionCenter'",
        );
        let launcher = Path::new(LAUNCHER);
        let chord = "<Primary><Shift>Escape";
        let before = gnome_status(&fake, Some(launcher), Some(chord)).unwrap();
        assert_eq!(before.replaceable.as_deref(), Some("Mission Center"));
        assert!(before.conflict.unwrap().contains("Mission Center"));
        assert!(
            gnome_register(&fake, launcher, chord).is_err(),
            "plain registration still refuses"
        );

        let status = gnome_replace(&fake, launcher, chord).unwrap();
        assert!(status.registered && status.conflict.is_none() && status.replaceable.is_none());
        assert!(status.note.contains("gives the key back"));
        assert_eq!(fake.get(&other, "binding").as_deref(), Some("''"));
        assert_eq!(
            fake.get(&other, "command").as_deref(),
            Some("'flatpak run io.missioncenter.MissionCenter'"),
            "only the other entry's key moves"
        );

        assert!(gnome_remove(&fake).unwrap());
        assert_eq!(
            fake.get(&other, "binding").as_deref(),
            Some("'<Control><Shift>Escape'")
        );
        assert!(fake.get(&entry_schema_of(DISPLACED_PATH), "name").is_none());
        assert_eq!(
            parse_string_array(&fake.get(SETTINGS_SCHEMA, LIST_KEY).unwrap()).unwrap(),
            [OTHER]
        );
    }

    #[test]
    fn a_key_rebound_meanwhile_is_not_overwritten_on_removal() {
        let fake = Fake::with_list(&[OTHER]);
        let other = entry_schema_of(OTHER);
        fake.put(&other, "binding", "'<Primary><Shift>Escape'");
        gnome_replace(&fake, Path::new(LAUNCHER), "<Primary><Shift>Escape").unwrap();
        fake.put(&other, "binding", "'<Super>m'");
        gnome_remove(&fake).unwrap();
        assert_eq!(fake.get(&other, "binding").as_deref(), Some("'<Super>m'"));
        assert!(
            fake.get(&entry_schema_of(DISPLACED_PATH), "binding")
                .is_none()
        );
    }

    #[test]
    fn the_desktops_own_key_is_never_offered_or_taken() {
        let mut fake = Fake::with_list(&[OTHER]);
        let other = entry_schema_of(OTHER);
        fake.put(&other, "binding", "'<Primary><Shift>Escape'");
        fake.recursive.insert(
            "org.gnome.desktop.wm.keybindings".into(),
            "org.gnome.desktop.wm.keybindings cycle-windows ['<Primary><Shift>Escape']\n".into(),
        );
        let launcher = Path::new(LAUNCHER);
        let status = gnome_status(&fake, Some(launcher), Some("<Primary><Shift>Escape")).unwrap();
        assert!(status.replaceable.is_none());
        let error = gnome_replace(&fake, launcher, "<Primary><Shift>Escape").unwrap_err();
        assert!(error.contains("cycle-windows"), "{error}");
        assert!(fake.writes().is_empty());
    }

    #[test]
    fn the_desktops_own_tool_wins_over_one_on_the_path() {
        let root = tempfile::tempdir().unwrap();
        let (first, second) = (root.path().join("first"), root.path().join("second"));
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let directories = [first.to_str().unwrap(), second.to_str().unwrap()];
        assert_eq!(
            system_tool(&directories, "gsettings"),
            PathBuf::from("gsettings"),
            "without a system copy the name is left to PATH"
        );
        std::fs::write(second.join("gsettings"), "").unwrap();
        assert_eq!(
            system_tool(&directories, "gsettings"),
            second.join("gsettings")
        );
        std::fs::write(first.join("gsettings"), "").unwrap();
        assert_eq!(
            system_tool(&directories, "gsettings"),
            first.join("gsettings")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_that_answers_from_another_store_is_refused() {
        let shell = Path::new("/bin/sh");
        assert_eq!(
            run_on_desktop_store(
                shell,
                "gsettings",
                &["-c", "printf %s \"$GSETTINGS_BACKEND\""]
            )
            .as_deref(),
            Ok("dconf"),
            "the tool is held to the store the desktop reads"
        );
        // What a GLib without the dconf backend does: a warning, exit status 0 and an answer.
        let foreign = "echo \"Can't find module 'dconf' specified in GSETTINGS_BACKEND\" >&2; \
                       echo \"['/a/']\"";
        assert!(
            run_on_desktop_store(shell, "gsettings", &["-c", foreign]).is_err(),
            "an answer from another store is not the desktop's"
        );
    }
}
