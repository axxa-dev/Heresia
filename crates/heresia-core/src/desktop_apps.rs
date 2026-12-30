//! Linux launched-application identities from desktop entries, cgroups and sandbox roots.
//! No window titles, account identifiers, environment values or command lines are exported.
use crate::{Application, ProcessContext, ProcessKey, ProcessRow};
use std::os::unix::ffi::OsStringExt;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

/// Desktop entries are checked for additions, removals and edits this often. Only files whose
/// size or modification time changed are read again.
const SCAN_INTERVAL: Duration = Duration::from_secs(30);
/// Every entry is parsed again this often, so a launcher that appears on `PATH` later is found.
const FULL_PARSE_INTERVAL: Duration = Duration::from_secs(300);
/// A symlinked executable path is resolved again this long (plus a per-path offset) after the
/// last time.
const CANONICAL_TTL: Duration = Duration::from_secs(60);
/// Flatpak sandbox roots are listed this often.
const ROOTS_TTL: Duration = Duration::from_secs(3);

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) executable: Option<PathBuf>,
    pub(crate) flatpak: Option<String>,
    pub(crate) icon: Option<String>,
    /// `Categories`, as it stands in the file.
    pub(crate) categories: Option<String>,
    pub(crate) try_exec: Option<String>,
    /// `StartupWMClass`: the X11 class its windows carry.
    wm_class: Option<String>,
}

impl Entry {
    /// Whether a window with these `WM_CLASS` names belongs to this entry: the class it declares,
    /// or without one its desktop id, as the desktop's own window tracking matches them.
    fn declares(&self, classes: &[String]) -> bool {
        match &self.wm_class {
            Some(declared) => classes.iter().any(|class| class == declared),
            None => classes
                .iter()
                .any(|class| class.eq_ignore_ascii_case(&self.id)),
        }
    }
}

/// Window evidence from the same sample.
pub(crate) struct WindowFacts<'a> {
    /// Processes that show a window.
    pub(crate) owners: HashSet<ProcessKey>,
    /// The X11 `WM_CLASS` names of each window owner's windows.
    pub(crate) classes: &'a HashMap<ProcessKey, Vec<String>>,
}

/// What was read from one desktop file, to tell later whether it needs reading again.
struct ScannedFile {
    stamp: (Option<SystemTime>, u64),
    entry: Option<Entry>,
}

/// Canonical paths of the executables seen, so the symlink walk is not repeated for every
/// process on every sample.
#[derive(Default)]
struct Canonical {
    paths: HashMap<PathBuf, (PathBuf, Instant, u64)>,
    round: u64,
}

impl Canonical {
    fn resolve(&mut self, path: &Path, now: Instant) -> PathBuf {
        let round = self.round;
        if let Some((canonical, checked, seen)) = self.paths.get_mut(path) {
            *seen = round;
            if now.duration_since(*checked)
                < CANONICAL_TTL + crate::stagger::offset_of(&path, CANONICAL_TTL)
            {
                return canonical.clone();
            }
        }
        let canonical = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        self.paths
            .insert(path.to_owned(), (canonical.clone(), now, round));
        canonical
    }

    /// Forget paths no process used in this round.
    fn finish_round(&mut self) {
        let round = self.round;
        self.paths.retain(|_, (_, _, seen)| *seen == round);
        self.round += 1;
    }
}

#[derive(Default)]
pub(crate) struct Catalog {
    loaded: Option<Instant>,
    fully_parsed: Option<Instant>,
    files: HashMap<PathBuf, ScannedFile>,
    entries: Vec<Entry>,
    icons: HashMap<String, Option<crate::ApplicationIcon>>,
    /// The desktop entry a scope unit belongs to, until the entries change.
    unit_matches: RefCell<HashMap<String, Option<usize>>>,
    canonical: Canonical,
    roots: Option<(Instant, HashSet<u32>)>,
    /// Launcher names of every desktop entry, rebuilt when the entries are.
    launchers: std::sync::Arc<HashMap<String, crate::Launcher>>,
    /// Whether a process is the very program a desktop launch started, by process identity.
    launched: RefCell<HashMap<ProcessKey, bool>>,
}

pub(crate) fn command_words(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut escape = false;
    for ch in text.chars() {
        if escape {
            word.push(ch);
            escape = false;
        } else if ch == '\\' {
            escape = true;
        } else if ch == '"' {
            quoted = !quoted;
        } else if ch.is_whitespace() && !quoted {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            if words.len() > 128 {
                return None;
            }
        } else {
            word.push(ch);
        }
    }
    if quoted || escape {
        return None;
    }
    if !word.is_empty() {
        words.push(word);
    }
    Some(words)
}

fn resolve(command: &str) -> Option<PathBuf> {
    let path = Path::new(command);
    if path.is_absolute() {
        return path.canonicalize().ok();
    }
    if command.contains('/') {
        return None;
    }
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(|dir| {
        let candidate = dir.join(command);
        candidate
            .is_file()
            .then(|| candidate.canonicalize().ok())
            .flatten()
    })
}

pub(crate) fn parse_entry(id: String, text: &str) -> Option<Entry> {
    let mut active = false;
    let mut fields = HashMap::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            active = line == "[Desktop Entry]";
            continue;
        }
        if !active || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            fields.insert(key, value);
        }
    }
    if fields.get("Type") != Some(&"Application")
        || fields.get("Hidden") == Some(&"true")
        || fields.get("NoDisplay") == Some(&"true")
    {
        return None;
    }
    let name = fields.get("Name")?.to_string();
    if name.is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
        return None;
    }
    let executable = fields
        .get("Exec")
        .and_then(|exec| command_words(exec))
        .and_then(|words| {
            let mut index = 0;
            if words.first().is_some_and(|word| {
                Path::new(word)
                    .file_name()
                    .is_some_and(|name| name == "env")
            }) {
                index = 1;
                while words
                    .get(index)
                    .is_some_and(|word| word.contains('=') || word == "--")
                {
                    index += 1;
                }
            }
            let command = words.get(index)?;
            // Subcommands/documents identify a launcher target, not the executable itself.
            if words[index + 1..]
                .iter()
                .any(|word| !word.starts_with('%') && !word.starts_with('-'))
            {
                return None;
            }
            // A generic launcher is not the executable identity of all its clients.
            if matches!(
                Path::new(command).file_name()?.to_str()?,
                "flatpak" | "env" | "sh" | "bash" | "python" | "python3" | "node" | "gio"
            ) {
                return None;
            }
            resolve(command)
        });
    Some(Entry {
        id,
        name,
        executable,
        flatpak: fields.get("X-Flatpak").map(|value| (*value).to_owned()),
        icon: fields.get("Icon").map(|value| (*value).to_owned()),
        categories: fields.get("Categories").map(|value| (*value).to_owned()),
        try_exec: fields.get("TryExec").map(|value| (*value).to_owned()),
        wm_class: fields
            .get("StartupWMClass")
            .filter(|value| !value.is_empty() && value.len() <= 256)
            .map(|value| (*value).to_owned()),
    })
}

pub(crate) fn data_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        dirs.push(path.into());
    } else if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share"));
    }
    dirs.extend(std::env::split_paths(
        &std::env::var_os("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into()),
    ));
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share"));
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join(".local/share/flatpak/exports/share"));
    }
    dirs
}

fn unescape_unit(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            if bytes.get(index + 1) != Some(&b'x') {
                return None;
            }
            let value = u8::from_str_radix(text.get(index + 2..index + 4)?, 16).ok()?;
            if value == 0 {
                return None;
            }
            output.push(value);
            index += 4;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).ok()
}

fn unit_matches(unit: &str, id: &str) -> bool {
    let Some(body) = unit.strip_prefix("app-").and_then(|value| {
        value
            .strip_suffix(".scope")
            .or_else(|| value.strip_suffix(".service"))
    }) else {
        return false;
    };
    let body = body.split('@').next().unwrap_or(body);
    [Some(body), body.rsplit_once('-').map(|(prefix, _)| prefix)]
        .into_iter()
        .flatten()
        .any(|candidate| {
            unescape_unit(candidate).is_some_and(|candidate| {
                candidate == id
                    || candidate
                        .strip_suffix(id)
                        .is_some_and(|prefix| prefix.ends_with('-'))
            })
        })
}

/// The process id a launcher names its application scope after (`app-gnome-<id>-<pid>.scope`).
fn scope_pid(unit: &str) -> Option<u32> {
    let (_, pid) = unit.strip_suffix(".scope")?.rsplit_once('-')?;
    pid.bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| pid.parse().ok())
        .flatten()
        .filter(|&pid| pid != 0)
}

fn sandbox_roots() -> HashSet<u32> {
    let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return HashSet::new();
    };
    let Ok(instances) = std::fs::read_dir(PathBuf::from(runtime).join(".flatpak")) else {
        return HashSet::new();
    };
    instances
        .take(2048)
        .filter_map(Result::ok)
        .filter_map(|instance| {
            let text = crate::bounded::read_text(instance.path().join("bwrapinfo.json"), 16_384)?;
            let value: serde_json::Value = serde_json::from_str(&text).ok()?;
            u32::try_from(value.get("child-pid")?.as_u64()?)
                .ok()
                .filter(|pid| *pid != 0)
        })
        .collect()
}

pub(crate) fn interpreter_script(base: &Path, executable: &Path) -> Option<PathBuf> {
    let name = executable.file_name()?.to_str()?;
    if !(name == "python"
        || name.strip_prefix("python").is_some_and(|version| {
            !version.is_empty() && version.chars().all(|ch| ch.is_ascii_digit() || ch == '.')
        })
        || matches!(name, "bash" | "sh" | "ruby" | "perl"))
    {
        return None;
    }
    // Read only argv[0] and argv[1], never the script's arguments. Non-path options fail closed.
    let mut file = std::fs::File::open(base.join("cmdline")).ok()?;
    script_identity(&mut file)?.canonicalize().ok()
}

fn script_identity(reader: &mut impl std::io::Read) -> Option<PathBuf> {
    let mut argument = Vec::new();
    let mut ordinal = 0;
    // Deliberately do not buffer: prefetching would collect subsequent private arguments.
    for _ in 0..4096 {
        let mut byte = [0_u8];
        reader.read_exact(&mut byte).ok()?;
        let byte = byte[0];
        if byte == 0 {
            if ordinal == 1 {
                let path = PathBuf::from(std::ffi::OsString::from_vec(argument));
                return path.is_absolute().then_some(path);
            }
            ordinal += 1;
            argument.clear();
        } else {
            argument.push(byte);
        }
    }
    None
}

fn infrastructure(process: &ProcessRow) -> bool {
    process
        .executable
        .as_ref()
        .and_then(|path| path.file_name())
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            matches!(
                name,
                "bwrap"
                    | "flatpak-bwrap"
                    | "flatpak"
                    | "xdg-dbus-proxy"
                    | "zypak-helper"
                    | "zypak-sandbox"
            )
        })
}

impl Catalog {
    fn refresh(&mut self) {
        let now = Instant::now();
        if self
            .loaded
            .is_some_and(|loaded| now.duration_since(loaded) < SCAN_INTERVAL)
        {
            return;
        }
        let full = self
            .fully_parsed
            .is_none_or(|at| now.duration_since(at) >= FULL_PARSE_INTERVAL);
        let mut previous = std::mem::take(&mut self.files);
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for dir in data_dirs() {
            let Ok(files) = std::fs::read_dir(dir.join("applications")) else {
                continue;
            };
            for file in files.take(4096).filter_map(Result::ok) {
                let path = file.path();
                if path.extension().is_none_or(|ext| ext != "desktop") {
                    continue;
                }
                let Some(id) = path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .map(str::to_owned)
                else {
                    continue;
                };
                if !seen.insert(id.clone()) {
                    continue;
                }
                let stamp = std::fs::metadata(&path)
                    .map(|metadata| (metadata.modified().ok(), metadata.len()))
                    .ok();
                let scanned = match (previous.remove(&path), stamp) {
                    (Some(old), Some(stamp)) if !full && old.stamp == stamp => old,
                    (_, stamp) => ScannedFile {
                        stamp: stamp.unwrap_or((None, 0)),
                        entry: crate::bounded::read_text(&path, 65_536)
                            .and_then(|text| parse_entry(id, &text)),
                    },
                };
                entries.extend(scanned.entry.clone());
                self.files.insert(path, scanned);
            }
        }
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        self.entries = entries;
        self.launchers = std::sync::Arc::new(
            self.entries
                .iter()
                .map(|entry| {
                    (
                        entry.id.clone(),
                        crate::Launcher {
                            try_exec: entry.try_exec.clone(),
                            icon: entry.icon.clone(),
                        },
                    )
                })
                .collect(),
        );
        self.unit_matches.get_mut().clear();
        self.loaded = Some(now);
        if full {
            self.fully_parsed = Some(now);
        }
    }

    /// What each desktop entry names for its launcher, by entry id. Shared, not copied.
    pub(crate) fn launchers(&self) -> std::sync::Arc<HashMap<String, crate::Launcher>> {
        std::sync::Arc::clone(&self.launchers)
    }

    /// Flatpak sandbox roots, listed at most every few seconds.
    fn sandbox_roots(&mut self, now: Instant) -> HashSet<u32> {
        match &self.roots {
            Some((at, roots)) if now.duration_since(*at) < ROOTS_TTL => roots.clone(),
            _ => {
                let roots = sandbox_roots();
                self.roots = Some((now, roots.clone()));
                roots
            }
        }
    }

    /// The one desktop entry a scope unit belongs to, if exactly one does.
    fn unit_app(&self, unit: &str) -> Option<usize> {
        if let Some(known) = self.unit_matches.borrow().get(unit) {
            return *known;
        }
        let mut matches = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| {
                unit_matches(unit, &entry.id)
                    || entry
                        .flatpak
                        .as_ref()
                        .is_some_and(|id| unit_matches(unit, id))
            })
            .map(|(index, _)| index);
        let found = matches.next().filter(|_| matches.next().is_none());
        let mut known = self.unit_matches.borrow_mut();
        if known.len() >= 4096 {
            known.clear();
        }
        known.insert(unit.to_owned(), found);
        found
    }

    pub(crate) fn collect(
        &mut self,
        processes: &[ProcessRow],
        contexts: &crate::process_context::Cache,
        executables: &crate::collector::executables::Cache,
        windows: &WindowFacts<'_>,
    ) -> Vec<Application> {
        self.refresh();
        let now = Instant::now();
        let flatpak = self.sandbox_roots(now);
        let mut scopes: HashMap<String, Vec<usize>> = HashMap::new();
        let mut launches: HashMap<String, Vec<usize>> = HashMap::new();
        let mut direct: HashMap<PathBuf, Vec<usize>> = HashMap::new();
        for (index, process) in processes.iter().enumerate() {
            if process.context != ProcessContext::User {
                continue;
            }
            if let Some(unit) = contexts.application_unit(process.key) {
                scopes.entry(unit.to_owned()).or_default().push(index);
            }
            if let Some(unit) = contexts.launch_unit(process.key) {
                launches.entry(unit.to_owned()).or_default().push(index);
            }
            if let Some(path) = &process.executable {
                let canonical = self.canonical.resolve(path, now);
                direct.entry(canonical).or_default().push(index);
            }
            if let Some(script) = executables.script(process.key) {
                direct.entry(script.to_owned()).or_default().push(index);
            }
        }
        self.canonical.finish_round();
        let live: HashSet<ProcessKey> = processes.iter().map(|process| process.key).collect();
        self.launched.get_mut().retain(|key, _| live.contains(key));
        let mut applications = self.classify(
            processes,
            scopes,
            direct,
            &flatpak,
            &launches,
            windows,
            &|process| self.launched_itself(process.key),
        );
        let roots = data_dirs();
        for application in &mut applications {
            if let Some(name) = self
                .entries
                .iter()
                .find(|entry| entry.id == application.id)
                .and_then(|entry| entry.icon.as_ref())
            {
                application.icon = self
                    .icons
                    .entry(name.clone())
                    .or_insert_with(|| crate::desktop_icons::load(name, &roots))
                    .clone();
            }
        }
        applications
    }

    /// Whether the process is the program a desktop launch started: GLib's launch sets
    /// `GIO_LAUNCHED_DESKTOP_FILE_PID` to the started process's own id, and everything that
    /// process starts (a shell in a terminal, then whatever the shell runs) inherits the same
    /// value. Only that one variable is compared; nothing of the environment is kept.
    fn launched_itself(&self, key: ProcessKey) -> bool {
        if let Some(&known) = self.launched.borrow().get(&key) {
            return known;
        }
        let wanted = format!("GIO_LAUNCHED_DESKTOP_FILE_PID={}", key.pid);
        let found = crate::bounded::read_bytes(format!("/proc/{}/environ", key.pid), 1 << 18)
            .is_some_and(|environment| {
                environment
                    .split(|&byte| byte == 0)
                    .any(|variable| variable == wanted.as_bytes())
            });
        self.launched.borrow_mut().insert(key, found);
        found
    }

    #[allow(clippy::too_many_arguments)]
    fn classify(
        &self,
        processes: &[ProcessRow],
        scopes: HashMap<String, Vec<usize>>,
        direct: HashMap<PathBuf, Vec<usize>>,
        flatpak: &HashSet<u32>,
        launches: &HashMap<String, Vec<usize>>,
        windows: &WindowFacts<'_>,
        launched: &dyn Fn(&ProcessRow) -> bool,
    ) -> Vec<Application> {
        let mut assigned = HashMap::new();
        let mut roots: HashMap<usize, Vec<usize>> = HashMap::new();
        for (unit, members) in scopes {
            let Some(app) = self.unit_app(&unit) else {
                continue;
            };
            // A scope outlives its application while anything started inside it runs on: a
            // container started from a terminal, a program started by hand from its shell.
            // The scope is the application only while the application itself runs there.
            let unit_pid = scope_pid(&unit);
            let own = self.entries[app]
                .executable
                .as_ref()
                .and_then(|path| direct.get(path));
            let running = members.iter().any(|&index| {
                let process = &processes[index];
                flatpak.contains(&process.key.pid)
                    || unit_pid == Some(process.key.pid)
                    || windows.owners.contains(&process.key)
                    || own.is_some_and(|own| own.contains(&index))
            }) || members
                .iter()
                .take(64)
                .any(|&index| launched(&processes[index]));
            if !running {
                continue;
            }
            let members_set: HashSet<_> = members
                .iter()
                .map(|&index| processes[index].key.pid)
                .collect();
            let root = members
                .iter()
                .copied()
                .filter(|&index| !infrastructure(&processes[index]))
                .min_by_key(|&index| {
                    let process = &processes[index];
                    (
                        !flatpak.contains(&process.key.pid),
                        process
                            .parent_pid
                            .is_some_and(|pid| members_set.contains(&pid)),
                        process.key.start_time,
                        process.key.pid,
                    )
                });
            if let Some(root) = root {
                roots.entry(app).or_default().push(root);
                for index in members {
                    assigned.insert(index, app);
                }
            }
        }
        let scope_assignment = assigned.clone();
        let mut direct_assignment = HashMap::new();
        for (app, entry) in self.entries.iter().enumerate() {
            let Some(matches) = entry.executable.as_ref().and_then(|path| direct.get(path)) else {
                continue;
            };
            for &index in matches {
                if infrastructure(&processes[index]) {
                    continue;
                }
                if self
                    .entries
                    .iter()
                    .filter(|other| other.executable == entry.executable)
                    .count()
                    != 1
                {
                    continue;
                }
                assigned.insert(index, app);
                direct_assignment.insert(index, app);
                roots.entry(app).or_default().push(index);
            }
        }
        let by_pid: HashMap<_, _> = processes
            .iter()
            .enumerate()
            .map(|(index, process)| (process.key.pid, index))
            .collect();
        // A window's X11 class names the desktop entry that declares it, as the desktop's own
        // window tracking matches them: a program started through a wrapper script is not the
        // entry's executable, and a launch that escaped its scope has no unit to go by.
        for (key, classes) in windows.classes {
            let Some(&index) = by_pid.get(&key.pid) else {
                continue;
            };
            let process = &processes[index];
            if process.key != *key
                || process.context != ProcessContext::User
                || assigned.contains_key(&index)
                || infrastructure(process)
            {
                continue;
            }
            let mut declaring = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.declares(classes));
            let (Some((app, _)), None) = (declaring.next(), declaring.next()) else {
                continue;
            };
            assigned.insert(index, app);
            direct_assignment.insert(index, app);
            roots.entry(app).or_default().push(index);
        }
        let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
        for (index, process) in processes.iter().enumerate() {
            if let Some(parent) = process.parent_pid.and_then(|pid| by_pid.get(&pid)).copied()
                && processes[parent].key.start_time <= process.key.start_time
            {
                children.entry(parent).or_default().push(index);
            }
        }
        let mut explicit_queue: VecDeque<_> = direct_assignment
            .iter()
            .map(|(&index, &app)| (index, app))
            .collect();
        let mut visited = HashSet::new();
        while let Some((parent, app)) = explicit_queue.pop_front() {
            if !visited.insert(parent) {
                continue;
            }
            for &child in children.get(&parent).into_iter().flatten() {
                if processes[child].context != ProcessContext::User
                    || direct_assignment.contains_key(&child)
                {
                    continue;
                }
                if scope_assignment.get(&child) == scope_assignment.get(&parent)
                    || !assigned.contains_key(&child)
                {
                    assigned.insert(child, app);
                    explicit_queue.push_back((child, app));
                }
            }
        }
        let mut queue: VecDeque<_> = assigned.iter().map(|(&index, &app)| (index, app)).collect();
        while let Some((parent, app)) = queue.pop_front() {
            for &child in children.get(&parent).into_iter().flatten() {
                if processes[child].context == ProcessContext::User
                    && !assigned.contains_key(&child)
                {
                    assigned.insert(child, app);
                    queue.push_back((child, app));
                }
            }
        }
        // Processes launched together in one transient unit (systemd-run, D-Bus activation)
        // belong to the application any of them was matched to, so a launcher that starts or
        // re-executes the program is part of its application, not a stray process.
        for members in launches.values() {
            let mut owners = members
                .iter()
                .filter_map(|index| assigned.get(index))
                .copied();
            let Some(app) = owners.next() else {
                continue;
            };
            if owners.any(|other| other != app) {
                continue;
            }
            for &index in members {
                if !assigned.contains_key(&index) && !infrastructure(&processes[index]) {
                    assigned.insert(index, app);
                    roots.entry(app).or_default().push(index);
                }
            }
        }
        let mut result = Vec::new();
        for (app, candidates) in roots {
            let Some(root) = candidates
                .into_iter()
                .filter(|index| assigned.get(index) == Some(&app))
                .min_by_key(|&index| {
                    let process = &processes[index];
                    (
                        process
                            .parent_pid
                            .and_then(|pid| by_pid.get(&pid))
                            .is_some_and(|parent| assigned.get(parent) == Some(&app)),
                        process.key.start_time,
                        process.key.pid,
                    )
                })
            else {
                continue;
            };
            let mut members: Vec<ProcessKey> = assigned
                .iter()
                .filter(|(_, owner)| **owner == app)
                .map(|(&index, _)| processes[index].key)
                .collect();
            members.sort_unstable();
            result.push(Application {
                id: self.entries[app].id.clone(),
                name: self.entries[app].name.clone(),
                root: processes[root].key,
                members,
                usage: None,
                icon: None,
                profile: None,
            });
        }
        result.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn process(pid: u32, parent: Option<u32>, executable: &str) -> ProcessRow {
        ProcessRow {
            key: ProcessKey {
                pid,
                start_time: u64::from(pid),
            },
            parent_pid: parent,
            name: executable.into(),
            cpu_percent: 0.0,
            memory_bytes: Some(0),
            thread_count: None,
            read_bytes: Some(0),
            write_bytes: Some(0),
            status: "Running".into(),
            executable: Some(PathBuf::from(executable)),
            context: ProcessContext::User,
            gpu: crate::ProcessGpu::default(),
            service: None,
        }
    }

    fn windows(owners: impl IntoIterator<Item = ProcessKey>) -> WindowFacts<'static> {
        static NONE: std::sync::LazyLock<HashMap<ProcessKey, Vec<String>>> =
            std::sync::LazyLock::new(HashMap::new);
        WindowFacts {
            owners: owners.into_iter().collect(),
            classes: &NONE,
        }
    }

    fn entry(id: &str, name: &str, executable: &str, wm_class: Option<&str>) -> Entry {
        Entry {
            id: id.into(),
            name: name.into(),
            executable: Some(executable.into()),
            flatpak: None,
            icon: None,
            categories: None,
            try_exec: None,
            wm_class: wm_class.map(str::to_owned),
        }
    }

    #[test]
    fn a_scope_its_application_left_is_not_the_application() {
        let catalog = Catalog {
            entries: vec![entry("tabby", "Tabby", "/example/tabby", None)],
            ..Catalog::default()
        };
        // The terminal closed; a container it started still runs in its old scope.
        let processes = vec![
            process(30, Some(1), "/usr/bin/podman"),
            process(40, Some(1), "/example/tabby-launcher"),
            process(41, Some(40), "/usr/bin/fish"),
        ];
        let classify = |launched: &dyn Fn(&ProcessRow) -> bool, scopes: &[(&str, Vec<usize>)]| {
            catalog.classify(
                &processes,
                scopes
                    .iter()
                    .map(|(unit, members)| ((*unit).to_owned(), members.clone()))
                    .collect(),
                HashMap::new(),
                &HashSet::new(),
                &HashMap::new(),
                &windows([]),
                launched,
            )
        };
        assert!(classify(&|_| false, &[("app-tabby-990.scope", vec![0])]).is_empty());
        // Each kind of evidence that the application itself runs in its scope keeps it.
        let live = [
            ("app-tabby-990.scope", vec![0]),
            ("app-tabby-40.scope", vec![1, 2]),
        ];
        let apps = classify(&|_| false, &live);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].root, processes[1].key);
        assert_eq!(apps[0].members, [processes[1].key, processes[2].key]);
        let started = [
            ("app-tabby-990.scope", vec![0]),
            ("app-tabby-7.scope", vec![1, 2]),
        ];
        assert!(classify(&|_| false, &started).is_empty());
        let apps = classify(&|process| process.key.pid == 40, &started);
        assert_eq!(apps[0].members, [processes[1].key, processes[2].key]);
    }

    #[test]
    fn only_the_launched_program_carries_its_own_launch_marker() {
        let spawn = |script: &str| {
            let child = std::process::Command::new("sh")
                .args(["-c", script])
                .stdout(std::process::Stdio::null())
                .spawn()
                .unwrap();
            // Wait until the shell has replaced itself with the program.
            let deadline = Instant::now() + Duration::from_secs(5);
            while !std::fs::read(format!("/proc/{}/cmdline", child.id()))
                .is_ok_and(|line| line.starts_with(b"sleep"))
            {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            }
            child
        };
        let catalog = Catalog::default();
        let mut launched = spawn("GIO_LAUNCHED_DESKTOP_FILE_PID=$$ exec sleep 30");
        // What a program started from the launched one inherits names its ancestor.
        let mut inherited = spawn("GIO_LAUNCHED_DESKTOP_FILE_PID=1 exec sleep 30");
        let key = |child: &std::process::Child| ProcessKey {
            pid: child.id(),
            start_time: 0,
        };
        assert!(catalog.launched_itself(key(&launched)));
        assert!(!catalog.launched_itself(key(&inherited)));
        for child in [&mut launched, &mut inherited] {
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }

    #[test]
    fn a_window_class_names_the_entry_of_a_program_started_through_a_script() {
        let mut catalog = Catalog {
            entries: vec![
                entry(
                    "dev.example.Term",
                    "Example Terminal",
                    "/example/wrap",
                    Some("dev.example.Term"),
                ),
                entry("other", "Other", "/example/other", None),
            ],
            ..Catalog::default()
        };
        let processes = vec![
            process(10, Some(1), "/example/term"),
            process(11, Some(10), "/example/term"),
            process(12, Some(11), "/usr/bin/fish"),
            process(20, Some(1), "/example/stray"),
        ];
        let classes = HashMap::from([
            (processes[0].key, vec!["dev.example.Term".to_owned()]),
            (processes[3].key, vec!["unknown".to_owned()]),
        ]);
        let facts = WindowFacts {
            owners: classes.keys().copied().collect(),
            classes: &classes,
        };
        let classify = |catalog: &Catalog| {
            catalog.classify(
                &processes,
                HashMap::new(),
                HashMap::new(),
                &HashSet::new(),
                &HashMap::new(),
                &facts,
                &|_| false,
            )
        };
        let apps = classify(&catalog);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].name, "Example Terminal");
        assert_eq!(apps[0].root, processes[0].key);
        assert_eq!(
            apps[0].members,
            processes[..3].iter().map(|p| p.key).collect::<Vec<_>>()
        );
        // Two entries declaring the same class name neither.
        catalog.entries[1].wm_class = Some("dev.example.Term".into());
        assert!(classify(&catalog).is_empty());
    }

    #[test]
    fn exact_application_inside_another_scope_owns_its_helpers() {
        let catalog = Catalog {
            icons: HashMap::new(),
            entries: vec![
                Entry {
                    id: "terminal".into(),
                    name: "Terminal".into(),
                    executable: None,
                    flatpak: None,
                    icon: None,
                    categories: None,
                    try_exec: None,
                    wm_class: None,
                },
                Entry {
                    id: "app".into(),
                    name: "Application".into(),
                    executable: Some("/example/app".into()),
                    flatpak: None,
                    icon: None,
                    categories: None,
                    try_exec: None,
                    wm_class: None,
                },
            ],
            ..Catalog::default()
        };
        let processes = vec![
            process(10, None, "/example/terminal"),
            process(20, Some(10), "/example/app"),
            process(30, Some(20), "/example/helper"),
            process(40, None, "/example/background"),
        ];
        let apps = catalog.classify(
            &processes,
            HashMap::from([("app-terminal-1.scope".into(), vec![0, 1, 2])]),
            HashMap::from([(PathBuf::from("/example/app"), vec![1])]),
            &HashSet::new(),
            &HashMap::new(),
            &windows([processes[0].key]),
            &|_| false,
        );
        let app = apps.iter().find(|app| app.id == "app").unwrap();
        assert_eq!(app.root, processes[1].key);
        assert_eq!(app.members, [processes[1].key, processes[2].key]);
        assert_eq!(
            apps.iter()
                .find(|app| app.id == "terminal")
                .unwrap()
                .members,
            [processes[0].key]
        );
    }

    #[test]
    fn flatpak_scope_uses_sandbox_main_and_deduplicates_instances() {
        let catalog = Catalog {
            icons: HashMap::new(),
            entries: vec![Entry {
                id: "org.example.App".into(),
                name: "Application".into(),
                executable: None,
                flatpak: None,
                icon: None,
                categories: None,
                try_exec: None,
                wm_class: None,
            }],
            ..Catalog::default()
        };
        let processes = vec![
            process(10, None, "/usr/bin/bwrap"),
            process(20, Some(10), "/app/main"),
            process(30, Some(20), "/app/helper"),
            process(40, None, "/usr/bin/xdg-dbus-proxy"),
            process(50, Some(40), "/app/main"),
        ];
        let apps = catalog.classify(
            &processes,
            HashMap::from([
                ("app-flatpak-org.example.App-1.scope".into(), vec![0, 1, 2]),
                ("app-flatpak-org.example.App-2.scope".into(), vec![3, 4]),
            ]),
            HashMap::new(),
            &HashSet::from([20, 50]),
            &HashMap::new(),
            &windows([]),
            &|_| false,
        );
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].root, processes[1].key);
        assert_eq!(
            apps[0].members,
            processes
                .iter()
                .map(|process| process.key)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn ambiguous_executables_do_not_choose_an_arbitrary_desktop_entry() {
        let catalog = Catalog {
            icons: HashMap::new(),
            entries: ["first", "second"]
                .into_iter()
                .map(|id| Entry {
                    id: id.into(),
                    name: id.into(),
                    executable: Some("/example/shared".into()),
                    flatpak: None,
                    icon: None,
                    categories: None,
                    try_exec: None,
                    wm_class: None,
                })
                .collect(),
            ..Catalog::default()
        };
        let processes = vec![process(10, None, "/example/shared")];
        assert!(
            catalog
                .classify(
                    &processes,
                    HashMap::new(),
                    HashMap::from([(PathBuf::from("/example/shared"), vec![0])]),
                    &HashSet::new(),
                    &HashMap::new(),
                    &windows([]),
                    &|_| false,
                )
                .is_empty()
        );
    }

    #[test]
    fn a_launcher_in_the_same_transient_unit_joins_the_application_it_started() {
        let catalog = Catalog {
            icons: HashMap::new(),
            entries: vec![Entry {
                id: "peersus".into(),
                name: "Peersus".into(),
                executable: Some("/example/peersus".into()),
                flatpak: None,
                icon: None,
                categories: None,
                try_exec: None,
                wm_class: None,
            }],
            ..Catalog::default()
        };
        // systemd-run started the interface, which re-executed itself and started the owner.
        let processes = vec![
            process(10, Some(1), "/example/peersus-ui"),
            process(20, Some(10), "/example/peersus"),
            process(30, Some(20), "/example/peersus-wasm-host"),
            process(40, Some(1), "/example/unrelated"),
        ];
        let apps = catalog.classify(
            &processes,
            HashMap::new(),
            HashMap::from([(PathBuf::from("/example/peersus"), vec![1])]),
            &HashSet::new(),
            &HashMap::from([("run-p9-i1.service".into(), vec![0, 1, 2])]),
            &windows([]),
            &|_| false,
        );
        assert_eq!(apps.len(), 1);
        assert_eq!(
            apps[0].root, processes[0].key,
            "the launcher is the group's top process"
        );
        assert_eq!(
            apps[0].members,
            [processes[0].key, processes[1].key, processes[2].key]
        );
    }
    #[test]
    fn desktop_scope_identity_handles_launchers_instances_and_escaped_hyphens() {
        assert!(unit_matches(
            "app-flatpak-org.example.App-123.scope",
            "org.example.App"
        ));
        assert!(unit_matches(
            "app-gnome-example\\x2dapp-456.scope",
            "example-app"
        ));
        assert!(unit_matches(
            "app-org.example.App@instance.service",
            "org.example.App"
        ));
        assert!(!unit_matches(
            "app-org.example.AppExtra-123.scope",
            "org.example.App"
        ));
        assert!(!unit_matches(
            "background-org.example.App.scope",
            "org.example.App"
        ));
        assert!(!unit_matches("app-bad\\xZZ-1.scope", "bad"));
    }
    #[test]
    fn desktop_visibility_and_launch_command_are_not_name_guesses() {
        assert!(
            parse_entry(
                "example".into(),
                "[Desktop Entry]\nType=Application\nName=Example\nNoDisplay=true\n"
            )
            .is_none()
        );
        let entry = parse_entry("example".into(), "[Desktop Entry]\nType=Application\nName=Example\nExec=flatpak run org.example.App\nX-Flatpak=org.example.App\n").unwrap();
        assert!(entry.executable.is_none());
        assert_eq!(entry.flatpak.as_deref(), Some("org.example.App"));
        assert_eq!(
            command_words("\"/opt/Example App/app\" %U").unwrap(),
            ["/opt/Example App/app", "%U"]
        );
        assert!(command_words("\"unfinished").is_none());
    }
    #[test]
    fn launcher_names_are_what_the_desktop_entry_declares() {
        let entry = parse_entry(
            "example".into(),
            "[Desktop Entry]\nType=Application\nName=Example\nTryExec=/opt/example/bin/example\nIcon=example-icon\n",
        )
        .unwrap();
        assert_eq!(entry.try_exec.as_deref(), Some("/opt/example/bin/example"));
        assert_eq!(entry.icon.as_deref(), Some("example-icon"));
        let plain = parse_entry(
            "plain".into(),
            "[Desktop Entry]\nType=Application\nName=Plain\n",
        )
        .unwrap();
        assert!(plain.try_exec.is_none() && plain.icon.is_none());
    }
    #[test]
    fn script_identity_never_reads_script_arguments() {
        let prefix = b"python3\0/example/script.py\0";
        let mut input = std::io::Cursor::new([prefix.as_slice(), b"private-argument\0"].concat());
        assert_eq!(
            script_identity(&mut input),
            Some(PathBuf::from("/example/script.py"))
        );
        assert_eq!(input.position(), prefix.len() as u64);
        assert!(script_identity(&mut std::io::Cursor::new(b"python3\0-c\0")).is_none());
        assert!(script_identity(&mut std::io::Cursor::new(b"python3\0relative.py\0")).is_none());
    }
}
