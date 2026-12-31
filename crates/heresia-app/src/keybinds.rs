//! Keyboard shortcuts: one registry of commands and up to three strokes per command.
use languages::title;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_BINDINGS: usize = 3;
pub type Overrides = BTreeMap<String, BindingOverride>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BindingOverride {
    Single(String),
    Multiple(Vec<String>),
}

impl From<Vec<String>> for BindingOverride {
    fn from(mut bindings: Vec<String>) -> Self {
        if bindings.len() <= 1 {
            Self::Single(bindings.pop().unwrap_or_default())
        } else {
            Self::Multiple(bindings)
        }
    }
}

impl BindingOverride {
    fn texts(&self) -> &[String] {
        match self {
            Self::Single(text) if text.trim().is_empty() => &[],
            Self::Single(text) => std::slice::from_ref(text),
            Self::Multiple(texts) => texts,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    Deselect,
    Search,
    Refresh,
    Pause,
    Properties,
    EndTask,
    ForceEnd,
    SuspendResume,
    CopyPid,
    Settings,
    Apps,
    Performance,
    Services,
    Open,
    IdentifyWindow,
    KillWindow,
}

impl Command {
    pub const ALL: [Self; 16] = [
        Self::Deselect,
        Self::Search,
        Self::Refresh,
        Self::Pause,
        Self::Properties,
        Self::EndTask,
        Self::ForceEnd,
        Self::SuspendResume,
        Self::CopyPid,
        Self::Settings,
        Self::Apps,
        Self::Performance,
        Self::Services,
        Self::Open,
        Self::IdentifyWindow,
        Self::KillWindow,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Deselect => "deselect",
            Self::Search => "search",
            Self::Refresh => "refresh",
            Self::Pause => "pause",
            Self::Properties => "properties",
            Self::EndTask => "end_task",
            Self::ForceEnd => "force_end",
            Self::SuspendResume => "suspend_resume",
            Self::CopyPid => "copy_pid",
            Self::Settings => "settings",
            Self::Apps => "workspace_apps",
            Self::Performance => "workspace_performance",
            Self::Services => "workspace_services",
            Self::Open => "open",
            Self::IdentifyWindow => "identify_window",
            Self::KillWindow => "kill_window",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Deselect => title!("Clear search / deselect process"),
            Self::Search => title!("Focus search"),
            Self::Refresh => title!("Refresh now"),
            Self::Pause => title!("Pause / resume sampling"),
            Self::Properties => title!("Process properties"),
            Self::EndTask => title!("End task"),
            Self::ForceEnd => title!("Force end"),
            Self::SuspendResume => title!("Suspend / resume process"),
            Self::CopyPid => title!("Copy PID"),
            Self::Settings => title!("Open settings"),
            Self::Apps => title!("Apps"),
            Self::Performance => title!("Performance"),
            Self::Services => title!("Services"),
            Self::Open => title!("Open Heresia"),
            Self::IdentifyWindow => title!("Identify window"),
            Self::KillWindow => title!("Kill window"),
        }
    }

    pub fn default_binding(self) -> &'static str {
        match self {
            Self::Deselect => "Escape",
            Self::Search => "Ctrl+F",
            Self::Refresh => "F5",
            Self::Pause => "Ctrl+P",
            Self::Properties => "Alt+Enter",
            Self::EndTask => "Delete",
            Self::ForceEnd => "Shift+Delete",
            Self::SuspendResume => "Ctrl+Shift+S",
            Self::CopyPid => "Ctrl+C",
            Self::Settings => "Ctrl+Comma",
            Self::Apps => "Ctrl+1",
            Self::Performance => "Ctrl+2",
            Self::Services => "Ctrl+3",
            Self::Open => "Ctrl+Shift+Escape",
            Self::IdentifyWindow => "Ctrl+Alt+I",
            Self::KillWindow => "Ctrl+Alt+Escape",
        }
    }

    /// Whether the command still means something while the window is behind another one, without
    /// acting on a selection the person cannot see. Searching, clearing a selection, opening
    /// Settings, switching workspace and the process actions that need a selected row all need the
    /// window in front; these act on the system, on a window the person points at, or bring the
    /// window back.
    pub fn outside(self) -> bool {
        matches!(
            self,
            Self::Refresh | Self::Pause | Self::Open | Self::IdentifyWindow | Self::KillWindow
        )
    }

    /// Whether the command is for the time the window is behind another one, so that its key is
    /// offered to the desktop even when the person never saved one for it.
    pub fn outside_by_default(self) -> bool {
        matches!(self, Self::Open | Self::IdentifyWindow | Self::KillWindow)
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|command| command.id() == id)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub super_key: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stroke {
    pub key: &'static str,
    pub modifiers: Modifiers,
}

// These spellings are stored in preferences. Keep them independent of the window toolkit.
const LETTERS: &[&str] = &[
    "A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P", "Q", "R", "S",
    "T", "U", "V", "W", "X", "Y", "Z",
];
const DIGITS: &[&str] = &["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
const FUNCTIONS: &[&str] = &[
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14", "F15",
    "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24", "F25", "F26", "F27", "F28",
    "F29", "F30", "F31", "F32", "F33", "F34", "F35",
];
const SIMPLE_KEYS: &[&str] = &[
    "Tab",
    "Backspace",
    "Insert",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Copy",
    "Cut",
    "Paste",
    "BrowserBack",
    "BrowserForward",
    "BrowserRefresh",
    "BrowserSearch",
    "BrowserHome",
    "BrowserFavorites",
    "BrowserStop",
    "MediaPlayPause",
    "MediaTrackNext",
    "MediaTrackPrevious",
    "MediaStop",
    "AudioVolumeMute",
    "AudioVolumeDown",
    "AudioVolumeUp",
    "LaunchMail",
    "ShiftLeft",
    "ShiftRight",
    "ControlLeft",
    "ControlRight",
    "AltLeft",
    "AltRight",
    "IntlBackslash",
    "CapsLock",
    "NumLock",
    "ScrollLock",
    "PrintScreen",
    "Pause",
    "Eject",
    "Help",
    "Power",
    "Clear",
];
const ALIASES: &[(&str, &[&str])] = &[
    ("Down", &["⏷", "ArrowDown"]),
    ("Left", &["⏴", "ArrowLeft"]),
    ("Right", &["⏵", "ArrowRight"]),
    ("Up", &["⏶", "ArrowUp"]),
    ("Escape", &["Esc"]),
    ("Enter", &["Return", "NumpadEnter"]),
    ("Delete", &["Del"]),
    ("Space", &[" "]),
    ("Colon", &[":"]),
    ("Comma", &[",", "NumpadComma"]),
    ("Minus", &["-", "−", "NumpadSubtract"]),
    ("Period", &[".", "NumpadDecimal"]),
    ("Plus", &["+", "NumpadAdd"]),
    ("Equals", &["=", "Equal", "NumpadEqual"]),
    ("Semicolon", &[";"]),
    ("Backslash", &["\\"]),
    ("Slash", &["/", "NumpadDivide"]),
    ("Pipe", &["|"]),
    ("Questionmark", &["?"]),
    ("Exclamationmark", &["!"]),
    ("OpenBracket", &["[", "BracketLeft"]),
    ("CloseBracket", &["]", "BracketRight"]),
    ("OpenCurlyBracket", &["{"]),
    ("CloseCurlyBracket", &["}"]),
    ("Backtick", &["`", "Backquote", "Grave"]),
    ("Quote", &["'"]),
    ("LaunchApp1", &["LaunchApplication1"]),
    ("LaunchApp2", &["LaunchApplication2"]),
    ("SuperLeft", &["MetaLeft", "OSLeft"]),
    ("SuperRight", &["MetaRight", "OSRight"]),
    ("Menu", &["ContextMenu", "Apps"]),
    ("Fn", &["FnLock", "Globe"]),
    ("Sleep", &["Standby"]),
];

impl Stroke {
    pub fn from_key(key: &str, modifiers: Modifiers) -> Option<Self> {
        Some(Self {
            key: canonical_key(key)?,
            modifiers,
        })
    }
}

fn canonical_key(key: &str) -> Option<&'static str> {
    let byte = |name: &str| (name.len() == 1).then(|| name.as_bytes()[0]);
    if let Some(letter) =
        byte(key.strip_prefix("Key").unwrap_or(key)).filter(u8::is_ascii_alphabetic)
    {
        return Some(LETTERS[usize::from(letter.to_ascii_uppercase() - b'A')]);
    }
    if let Some(digit) = byte(
        key.strip_prefix("Digit")
            .or_else(|| key.strip_prefix("Numpad"))
            .unwrap_or(key),
    )
    .filter(u8::is_ascii_digit)
    {
        return Some(DIGITS[usize::from(digit - b'0')]);
    }
    ALIASES
        .iter()
        .find_map(|&(canonical, aliases)| {
            (canonical.eq_ignore_ascii_case(key)
                || aliases.iter().any(|alias| alias.eq_ignore_ascii_case(key)))
            .then_some(canonical)
        })
        .or_else(|| {
            SIMPLE_KEYS
                .iter()
                .chain(FUNCTIONS)
                .copied()
                .find(|name| name.eq_ignore_ascii_case(key))
        })
}

pub fn parse(text: &str) -> Result<Stroke, String> {
    let mut modifiers = Modifiers::default();
    let mut key = None;
    for token in text.split('+').map(str::trim) {
        match token {
            _ if ["ctrl", "control"]
                .iter()
                .any(|name| name.eq_ignore_ascii_case(token)) =>
            {
                modifiers.ctrl = true
            }
            _ if token.eq_ignore_ascii_case("shift") => modifiers.shift = true,
            _ if ["alt", "option"]
                .iter()
                .any(|name| name.eq_ignore_ascii_case(token)) =>
            {
                modifiers.alt = true
            }
            _ if ["cmd", "command", "super", "meta"]
                .iter()
                .any(|name| name.eq_ignore_ascii_case(token)) =>
            {
                modifiers.super_key = true
            }
            "" => return Err(format!("empty key in \"{text}\"")),
            _ if key.is_none() => {
                key = Some(canonical_key(token).ok_or_else(|| format!("unknown key \"{token}\""))?);
            }
            _ => return Err(format!("more than one key in \"{text}\"")),
        }
    }
    key.map(|key| Stroke { key, modifiers })
        .ok_or_else(|| format!("no key in \"{text}\""))
}

pub fn format(shortcut: &Stroke) -> String {
    let m = shortcut.modifiers;
    let mut result = String::new();
    for (held, label) in [
        (m.ctrl, "Ctrl+"),
        (m.super_key, "Cmd+"),
        (m.alt, "Alt+"),
        (m.shift, "Shift+"),
    ] {
        if held {
            result.push_str(label);
        }
    }
    result.push_str(shortcut.key);
    result
}

/// The key's name as the desktop's shortcut specifications write it (XKB keysym names, which GTK
/// accelerators and the GlobalShortcuts portal both use), when it has one that can be registered
/// outside the window. Keys without a portable name are left out instead of being guessed.
fn desktop_key(key: &str) -> Option<String> {
    let named = match key {
        "Escape" => "Escape",
        "Enter" => "Return",
        "Tab" => "Tab",
        "Space" => "space",
        "Backspace" => "BackSpace",
        "Delete" => "Delete",
        "Insert" => "Insert",
        "Home" => "Home",
        "End" => "End",
        "PageUp" => "Page_Up",
        "PageDown" => "Page_Down",
        "Up" => "Up",
        "Down" => "Down",
        "Left" => "Left",
        "Right" => "Right",
        "Comma" => "comma",
        "Period" => "period",
        "Minus" => "minus",
        "Equals" => "equal",
        "Plus" => "plus",
        "Slash" => "slash",
        "Backslash" => "backslash",
        "Semicolon" => "semicolon",
        "Quote" => "apostrophe",
        "Backtick" => "grave",
        "OpenBracket" => "bracketleft",
        "CloseBracket" => "bracketright",
        _ => {
            let mut chars = key.chars();
            return match (chars.next(), chars.next()) {
                (Some(letter), None) if letter.is_ascii_alphabetic() => {
                    Some(letter.to_ascii_lowercase().to_string())
                }
                (Some(digit), None) if digit.is_ascii_digit() => Some(digit.to_string()),
                _ if key.len() > 1
                    && key.starts_with('F')
                    && key[1..]
                        .parse::<u8>()
                        .is_ok_and(|number| (1..=35).contains(&number)) =>
                {
                    Some(key.to_string())
                }
                _ => None,
            };
        }
    };
    Some(named.to_owned())
}

/// Whether a key may be registered outside the window. It must hold Ctrl, Alt or Super: a bare key
/// or Shift alone would take Delete or F5 away from every other application.
pub fn outside_capable(shortcut: &Stroke) -> bool {
    // The same rule as the sibling application's chords.
    shortcut.modifiers.ctrl || shortcut.modifiers.alt || shortcut.modifiers.super_key
}

/// The keys to offer to the desktop for use while the window is not in front: the commands that
/// work there (see [`Command::outside`]), holding a modifier, and with a name the desktop
/// understands. Refresh and Pause count only when the person saved a key for them — their default
/// F5 and Ctrl+P are ordinary application keys and stay inside the window — while the keys of Open
/// Heresia, Identify window and Kill window count whether saved or the default, which is what
/// those commands are for.
pub fn outside_strokes(overrides: &Overrides, map: &Keymap) -> Vec<(Command, Stroke)> {
    let mut strokes = Vec::new();
    for command in Command::ALL.into_iter().filter(|command| command.outside()) {
        if !command.outside_by_default() && !overrides.contains_key(command.id()) {
            continue;
        }
        for &stroke in map.bindings(command) {
            if outside_capable(&stroke) && trigger(&stroke).is_some() {
                strokes.push((command, stroke));
            }
        }
    }
    strokes
}

/// The `preferred_trigger` text of the shortcuts specification (`CTRL+SHIFT+Escape`), used by the
/// desktop's global shortcuts portal.
pub fn trigger(shortcut: &Stroke) -> Option<String> {
    let m = shortcut.modifiers;
    let mut parts = Vec::new();
    for (held, name) in [
        (m.ctrl, "CTRL"),
        (m.alt, "ALT"),
        (m.shift, "SHIFT"),
        (m.super_key, "LOGO"),
    ] {
        if held {
            parts.push(name.to_owned());
        }
    }
    parts.push(desktop_key(shortcut.key)?);
    Some(parts.join("+"))
}

/// The GTK accelerator text (`<Primary><Shift>Escape`), used by a desktop keybinding that launches
/// the application itself.
pub fn accelerator(shortcut: &Stroke) -> Option<String> {
    let m = shortcut.modifiers;
    let mut result = String::new();
    for (held, name) in [
        (m.ctrl, "<Primary>"),
        (m.alt, "<Alt>"),
        (m.shift, "<Shift>"),
        (m.super_key, "<Super>"),
    ] {
        if held {
            result.push_str(name);
        }
    }
    result.push_str(&desktop_key(shortcut.key)?);
    Some(result)
}

/// The Windows virtual-key code of a stored key name, for `RegisterHotKey`.
pub fn windows_virtual_key(key: &str) -> Option<u32> {
    let named = match key {
        "Escape" => 0x1B,
        "Enter" => 0x0D,
        "Tab" => 0x09,
        "Space" => 0x20,
        "Backspace" => 0x08,
        "Delete" => 0x2E,
        "Insert" => 0x2D,
        "Home" => 0x24,
        "End" => 0x23,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "Left" => 0x25,
        "Up" => 0x26,
        "Right" => 0x27,
        "Down" => 0x28,
        "Comma" => 0xBC,
        "Period" => 0xBE,
        "Minus" => 0xBD,
        "Equals" => 0xBB,
        "Plus" => 0x6B,
        "Slash" => 0xBF,
        "Backslash" => 0xDC,
        "Semicolon" => 0xBA,
        "Quote" => 0xDE,
        "Backtick" => 0xC0,
        "OpenBracket" => 0xDB,
        "CloseBracket" => 0xDD,
        _ => {
            let mut characters = key.chars();
            return match (characters.next(), characters.next()) {
                (Some(letter), None) if letter.is_ascii_alphabetic() => {
                    Some(letter.to_ascii_uppercase() as u32)
                }
                (Some(digit), None) if digit.is_ascii_digit() => Some(digit as u32),
                _ if key.len() > 1
                    && key.starts_with('F')
                    && key[1..]
                        .parse::<u32>()
                        .is_ok_and(|number| (1..=24).contains(&number)) =>
                {
                    Some(0x70 + key[1..].parse::<u32>().ok()? - 1)
                }
                _ => None,
            };
        }
    };
    Some(named)
}

/// Validate user overrides: known commands, parseable strokes and no two commands on one stroke.
pub fn validate(overrides: &Overrides) -> Result<(), String> {
    Keymap::build(overrides).map(drop)
}

#[derive(Clone, Debug)]
pub struct Keymap {
    bindings: Vec<(Command, Vec<Stroke>)>,
}

impl Keymap {
    pub fn build(overrides: &Overrides) -> Result<Self, String> {
        for id in overrides.keys() {
            if Command::from_id(id).is_none() {
                return Err(format!("Unknown keyboard command \"{id}\""));
            }
        }
        let mut bindings = Vec::<(Command, Vec<Stroke>)>::new();
        for command in Command::ALL {
            let mut strokes = Vec::new();
            if let Some(value) = overrides.get(command.id()) {
                if value.texts().len() > MAX_BINDINGS {
                    return Err(format!(
                        "At most {MAX_BINDINGS} shortcuts can run \"{}\"",
                        command.label()
                    ));
                }
                for text in value.texts() {
                    let stroke = parse(text)?;
                    if strokes.contains(&stroke) {
                        return Err(format!(
                            "{} is already assigned to \"{}\"",
                            format(&stroke),
                            command.label()
                        ));
                    }
                    strokes.push(stroke);
                }
            } else {
                strokes.push(parse(command.default_binding())?);
            }
            for stroke in &strokes {
                if let Some((other, _)) = bindings
                    .iter()
                    .find(|(_, existing)| existing.contains(stroke))
                {
                    return Err(format!(
                        "{} is assigned to both \"{}\" and \"{}\"",
                        format(stroke),
                        other.label(),
                        command.label()
                    ));
                }
            }
            bindings.push((command, strokes));
        }
        Ok(Self { bindings })
    }

    pub fn bindings(&self, command: Command) -> &[Stroke] {
        self.bindings
            .iter()
            .find(|(c, _)| *c == command)
            .map_or(&[], |(_, strokes)| strokes.as_slice())
    }

    pub fn command(&self, stroke: Stroke) -> Option<Command> {
        self.bindings
            .iter()
            .find_map(|(command, bindings)| bindings.contains(&stroke).then_some(*command))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_unique() {
        let map = Keymap::build(&BTreeMap::new()).unwrap();
        assert_eq!(
            map.bindings(Command::ForceEnd),
            &[parse("Shift+Delete").unwrap()]
        );
    }

    #[test]
    fn alternate_shortcuts_dispatch_the_same_command_and_reject_conflicts() {
        let config: crate::config::Config =
            toml::from_str("[keybinds]\nsearch = [\"Ctrl+F\", \"F3\"]\n").unwrap();
        let mut overrides = config.keybinds;
        let map = Keymap::build(&overrides).unwrap();
        assert_eq!(map.command(parse("Ctrl+F").unwrap()), Some(Command::Search));
        assert_eq!(map.command(parse("F3").unwrap()), Some(Command::Search));
        let conflicting: crate::config::Config =
            toml::from_str("[keybinds]\nrefresh = \"F3\"\n").unwrap();
        overrides.extend(conflicting.keybinds);
        assert!(
            Keymap::build(&overrides)
                .unwrap_err()
                .contains("assigned to both")
        );
    }

    #[test]
    fn parse_and_format_round_trip() {
        for text in [
            "Ctrl+Shift+S",
            "F5",
            "Alt+Enter",
            "Escape",
            "Ctrl+Comma",
            "Ctrl+1",
        ] {
            assert_eq!(format(&parse(text).unwrap()), text);
        }
        assert_eq!(format(&parse("ctrl+esc").unwrap()), "Ctrl+Escape");
        assert!(parse("Ctrl+").is_err());
        assert!(parse("Ctrl+A+B").is_err());
        assert!(parse("Hyper+K").is_err());
    }

    #[test]
    fn persisted_aliases_keep_their_meaning() {
        for (alias, canonical) in [
            ("ctrl+ArrowUp", "Ctrl+Up"),
            ("control+KeyZ", "Ctrl+Z"),
            ("option+Numpad9", "Alt+9"),
            ("super+ContextMenu", "Cmd+Menu"),
            ("shift+BracketLeft", "Shift+OpenBracket"),
            ("NumpadAdd", "Plus"),
        ] {
            assert_eq!(format(&parse(alias).unwrap()), canonical);
        }
    }

    #[test]
    fn modified_delete_dispatches_only_its_exact_command() {
        let map = Keymap::build(&BTreeMap::new()).unwrap();
        assert_eq!(
            map.command(parse("Delete").unwrap()),
            Some(Command::EndTask)
        );
        assert_eq!(
            map.command(parse("Shift+Delete").unwrap()),
            Some(Command::ForceEnd)
        );
        assert_eq!(map.command(parse("Ctrl+Shift+Delete").unwrap()), None);
    }

    #[test]
    fn overrides_unbind_replace_and_reject_conflicts_or_unknown_commands() {
        let mut overrides = BTreeMap::from([(
            "end_task".to_owned(),
            BindingOverride::Single(String::new()),
        )]);
        let map = Keymap::build(&overrides).unwrap();
        assert!(map.bindings(Command::EndTask).is_empty());
        overrides.insert("force_end".into(), BindingOverride::Single("Ctrl+K".into()));
        assert_eq!(
            Keymap::build(&overrides)
                .unwrap()
                .bindings(Command::ForceEnd),
            &[parse("Ctrl+K").unwrap()]
        );
        overrides.insert("refresh".into(), BindingOverride::Single("Ctrl+K".into()));
        assert!(
            Keymap::build(&overrides)
                .unwrap_err()
                .contains("assigned to both")
        );
        assert!(
            validate(&BTreeMap::from([(
                "launch_rockets".into(),
                BindingOverride::Single("F1".into())
            )]))
            .is_err()
        );
    }

    #[test]
    fn open_heresia_is_a_default_command_on_ctrl_shift_escape() {
        let map = Keymap::build(&BTreeMap::new()).unwrap();
        assert_eq!(
            map.bindings(Command::Open),
            &[parse("Ctrl+Shift+Esc").unwrap()]
        );
        assert_eq!(
            map.command(parse("Ctrl+Shift+Escape").unwrap()),
            Some(Command::Open)
        );
        assert_eq!(Command::Open.id(), "open");
    }

    #[test]
    fn only_commands_that_work_without_the_window_in_front_are_outside_ones() {
        let outside: Vec<_> = Command::ALL
            .into_iter()
            .filter(|command| command.outside())
            .map(Command::id)
            .collect();
        assert_eq!(
            outside,
            ["refresh", "pause", "open", "identify_window", "kill_window"]
        );
        for command in [
            Command::Search,
            Command::Deselect,
            Command::Settings,
            Command::EndTask,
            Command::ForceEnd,
            Command::CopyPid,
        ] {
            assert!(!command.outside(), "{} needs the window", command.label());
        }
    }

    #[test]
    fn outside_keys_need_a_modifier_so_delete_and_f5_keep_reaching_other_apps() {
        assert!(outside_capable(&parse("Ctrl+Shift+Esc").unwrap()));
        assert!(outside_capable(&parse("Alt+1").unwrap()));
        assert!(outside_capable(&parse("Cmd+F5").unwrap()));
        assert!(!outside_capable(&parse("Delete").unwrap()));
        assert!(!outside_capable(&parse("F5").unwrap()));
        assert!(!outside_capable(&parse("Shift+Delete").unwrap()));
        assert_eq!(
            trigger(&parse("Shift+Delete").unwrap()).as_deref(),
            Some("SHIFT+Delete"),
            "the name exists; the registration rule is what leaves it out"
        );
    }

    #[test]
    fn desktop_names_follow_the_shortcut_specifications() {
        let stroke = |text: &str| parse(text).unwrap();
        assert_eq!(
            trigger(&stroke("Ctrl+Shift+Esc")).as_deref(),
            Some("CTRL+SHIFT+Escape")
        );
        assert_eq!(
            accelerator(&stroke("Ctrl+Shift+Esc")).as_deref(),
            Some("<Primary><Shift>Escape")
        );
        assert_eq!(
            trigger(&stroke("Alt+F5")).as_deref(),
            Some("ALT+F5"),
            "function keys pass through"
        );
        assert_eq!(
            accelerator(&stroke("Ctrl+Comma")).as_deref(),
            Some("<Primary>comma")
        );
        assert_eq!(
            trigger(&stroke("Cmd+Enter")).as_deref(),
            Some("LOGO+Return")
        );
        assert_eq!(
            trigger(&stroke("Shift+Delete")).as_deref(),
            Some("SHIFT+Delete")
        );
        assert_eq!(
            trigger(&stroke("Shift+Left")).as_deref(),
            Some("SHIFT+Left")
        );
        for unsupported in ["PrintScreen", "MediaPlayPause", "ShiftLeft"] {
            assert_eq!(
                trigger(&stroke(unsupported)),
                None,
                "{unsupported} must be left out, not guessed"
            );
        }
    }

    #[test]
    fn a_command_bound_to_several_keys_yields_one_desktop_name_each() {
        let overrides = BTreeMap::from([(
            "refresh".to_owned(),
            BindingOverride::Multiple(vec!["F5".into(), "Ctrl+R".into()]),
        )]);
        let map = Keymap::build(&overrides).unwrap();
        let names: Vec<_> = map
            .bindings(Command::Refresh)
            .iter()
            .map(|stroke| trigger(stroke).unwrap())
            .collect();
        assert_eq!(names, ["F5", "CTRL+r"]);
    }
}
