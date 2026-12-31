use crate::{ProcessGeneral, ProcessKey};
use languages::title;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ProcessPublisher {
    pub publisher: Option<String>,
    pub publisher_source: Option<String>,
}

/// Publisher-only metadata: never reads command lines or process environments.
pub fn process_publisher(key: ProcessKey) -> Result<ProcessPublisher, String> {
    if ProcessKey::current(key.pid)? != key {
        return Err(title!("The process exited or its PID was reused.").into());
    }
    #[cfg(target_os = "linux")]
    let result = publisher_at(&std::path::PathBuf::from(format!("/proc/{}", key.pid)));
    #[cfg(not(target_os = "linux"))]
    let result = ProcessPublisher::default();
    if ProcessKey::current(key.pid)? != key {
        return Err(title!("The process exited or its PID was reused.").into());
    }
    Ok(result)
}

fn sensitive(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['-', '_'], "");
    [
        "password",
        "passwd",
        "apikey",
        "token",
        "secret",
        "authorization",
        "cookie",
        "credential",
        "privatekey",
    ]
    .iter()
    .any(|word| name.contains(word))
}

fn command_line(bytes: &[u8]) -> String {
    let mut hide_next = false;
    bytes
        .split(|byte| *byte == 0)
        .filter(|argument| !argument.is_empty())
        .take(128)
        .enumerate()
        .map(|(index, argument)| {
            let argument = String::from_utf8_lossy(argument);
            let value = if hide_next {
                hide_next = false;
                "[redacted]".into()
            } else if let Some((key, _)) =
                argument.split_once('=').filter(|(key, _)| sensitive(key))
            {
                format!("{key}=[redacted]")
            } else if argument.starts_with('-') && sensitive(&argument) {
                hide_next = true;
                argument.into_owned()
            } else if index > 0
                && (!argument.starts_with('-')
                    && !std::path::Path::new(argument.as_ref()).is_absolute()
                    || argument.len() > 64 && !argument.contains('/')
                    || argument.split_once("://").is_some_and(|(_, rest)| {
                        rest.split('/')
                            .next()
                            .is_some_and(|authority| authority.contains('@'))
                    }))
            {
                "[private argument]".into()
            } else {
                argument.into_owned()
            };
            let value: String = value
                .chars()
                .flat_map(|ch| {
                    if ch.is_control() {
                        ch.escape_default().collect::<Vec<_>>()
                    } else {
                        vec![ch]
                    }
                })
                .collect();
            if value.chars().any(char::is_whitespace) {
                format!("\"{}\"", value.replace('"', "\\\""))
            } else {
                value
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(any(target_os = "linux", target_os = "android"))]
pub(crate) fn query(key: ProcessKey) -> Result<ProcessGeneral, String> {
    use std::{io::Read, path::PathBuf};
    let base = PathBuf::from(format!("/proc/{}", key.pid));
    let mut result = ProcessGeneral::default();
    let mut bytes = Vec::new();
    match std::fs::File::open(base.join("cmdline"))
        .and_then(|file| file.take(32769).read_to_end(&mut bytes))
    {
        Ok(_) => {
            let truncated = bytes.len() > 32768;
            bytes.truncate(32768);
            // Android writes an application's name over the arguments of the program it came from, and zeros after it.
            #[cfg(target_os = "android")]
            while bytes.ends_with(&[0]) {
                bytes.pop();
            }
            result.command_line = Some(command_line(&bytes));
            result.command_line_note = if truncated {
                title!("Shortened to 32 KiB; sensitive options and positional values are hidden.")
            } else {
                title!("Sensitive options and positional values are hidden.")
            }
            .into();
        }
        Err(_) => {
            result.command_line_note =
                title!("The OS does not allow this command line to be read.").into()
        }
    }
    if let Ok(status) = std::fs::read_to_string(base.join("status")) {
        result.thread_count = status.lines().find_map(|line| {
            line.strip_prefix("Threads:")
                .and_then(|value| value.trim().parse().ok())
        });
    }
    #[cfg(target_os = "linux")]
    {
        let publisher = publisher_at(&base);
        result.publisher = publisher.publisher;
        result.publisher_source = publisher.publisher_source;
    }
    Ok(result)
}

#[cfg(target_os = "linux")]
fn publisher_at(base: &std::path::Path) -> ProcessPublisher {
    let mut result = ProcessPublisher::default();
    if let Some(publisher) = flatpak_publisher(base) {
        result.publisher = Some(publisher);
        result.publisher_source =
            Some(title!("Installed application metadata · not a signature verification").into());
    } else if let Ok(executable) = std::fs::read_link(base.join("exe"))
        && let Some(publisher) = package_publisher(&executable)
    {
        result.publisher = Some(publisher);
        result.publisher_source =
            Some(title!("Installed package vendor · not a signature verification").into());
    }
    result
}

#[cfg(target_os = "linux")]
fn flatpak_publisher(base: &std::path::Path) -> Option<String> {
    let info = crate::bounded::read_text(base.join("root/.flatpak-info"), 65_536)?;
    let mut application = false;
    let mut id = None;
    for line in info.lines() {
        if line.starts_with('[') {
            application = line == "[Application]";
        } else if application && let Some(value) = line.strip_prefix("name=") {
            id = Some(value.to_owned());
            break;
        }
    }
    let id = id?;
    if !id
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return None;
    }
    for directory in ["root/app/share/metainfo", "root/app/share/appdata"] {
        for suffix in ["metainfo.xml", "appdata.xml"] {
            let path = base.join(directory).join(format!("{id}.{suffix}"));
            let Some(xml) = crate::bounded::read_text(path, 262_144) else {
                continue;
            };
            let Ok(document) = roxmltree::Document::parse(&xml) else {
                continue;
            };
            if let Some(name) = document
                .descendants()
                .find(|node| node.has_tag_name("developer_name"))
                .and_then(|node| node.text())
                .or_else(|| {
                    document
                        .descendants()
                        .find(|node| node.has_tag_name("developer"))
                        .and_then(|node| node.children().find(|child| child.has_tag_name("name")))
                        .and_then(|node| node.text())
                })
            {
                let name = name.trim();
                if !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control) {
                    return Some(name.into());
                }
            }
        }
    }
    None
}

/// Answers of the package manager, shared by every caller and keyed by executable path.
///
/// One file backs many processes, and a package manager that cannot open its database
/// fails the same way for every file. Asking again for each row on every refresh would
/// start a helper process per row for nothing, so answers are remembered per path and a
/// tool-level failure ends the lookups for the rest of the session.
#[cfg(target_os = "linux")]
mod package {
    use std::{
        collections::HashMap,
        path::{Path, PathBuf},
        sync::{LazyLock, Mutex},
        time::{Duration, Instant},
    };

    /// What the package manager said about one file.
    pub(super) enum Reply {
        Vendor(String),
        /// Owned by a package that names no vendor, or owned by none.
        NoVendor,
        /// The tool itself could not answer (missing, database inaccessible, timed out).
        ToolFailure,
    }

    /// Ownership of a path does not change while the session runs, short of a package
    /// update; half an hour keeps a changed answer from living forever.
    const ANSWER_TTL: Duration = Duration::from_secs(30 * 60);
    /// Consecutive tool-level failures that end lookups for the session.
    const FAILURES_TO_DISABLE: u32 = 2;
    const MAX_PATHS: usize = 4096;

    pub(super) struct Lookups {
        answers: HashMap<PathBuf, (Instant, Option<String>)>,
        failures: u32,
        disabled: bool,
    }

    impl Lookups {
        fn new() -> Self {
            Self {
                answers: HashMap::new(),
                failures: 0,
                disabled: false,
            }
        }

        pub(super) fn lookup(
            this: &Mutex<Self>,
            path: &Path,
            run: impl FnOnce(&Path) -> Reply,
        ) -> Option<String> {
            {
                let state = this.lock().ok()?;
                if state.disabled {
                    return None;
                }
                if let Some((at, vendor)) = state.answers.get(path)
                    && at.elapsed() < ANSWER_TTL
                {
                    return vendor.clone();
                }
            }
            // The helper runs without the lock; another path may be asked meanwhile.
            let reply = run(path);
            let mut state = this.lock().ok()?;
            let vendor = match reply {
                Reply::Vendor(vendor) => Some(vendor),
                Reply::NoVendor => None,
                Reply::ToolFailure => {
                    state.failures += 1;
                    state.disabled |= state.failures >= FAILURES_TO_DISABLE;
                    // Until it is disabled, a failing path is not asked again at once.
                    state.remember(path, None);
                    return None;
                }
            };
            state.failures = 0;
            state.remember(path, vendor.clone());
            vendor
        }

        fn remember(&mut self, path: &Path, vendor: Option<String>) {
            if self.answers.len() >= MAX_PATHS && !self.answers.contains_key(path) {
                self.answers
                    .retain(|_, (at, _)| at.elapsed() < ANSWER_TTL / 2);
                if self.answers.len() >= MAX_PATHS {
                    self.answers.clear();
                }
            }
            self.answers
                .insert(path.to_owned(), (Instant::now(), vendor));
        }
    }

    pub(super) static SHARED: LazyLock<Mutex<Lookups>> =
        LazyLock::new(|| Mutex::new(Lookups::new()));

    #[cfg(test)]
    pub(super) fn fresh() -> Mutex<Lookups> {
        Mutex::new(Lookups::new())
    }

    #[cfg(test)]
    impl Lookups {
        pub(super) fn disabled(&self) -> bool {
            self.disabled
        }
    }
}

#[cfg(target_os = "linux")]
fn package_publisher(path: &std::path::Path) -> Option<String> {
    package::Lookups::lookup(&package::SHARED, path, ask_rpm)
}

#[cfg(target_os = "linux")]
fn ask_rpm(path: &std::path::Path) -> package::Reply {
    use package::Reply;
    use std::{
        io::Read,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    // A fixed locale keeps the "not owned" wording comparable.
    let Ok(mut child) = Command::new("rpm")
        .args(["-qf", "--queryformat", "%{VENDOR}", "--"])
        .arg(path)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    else {
        return Reply::ToolFailure;
    };
    let deadline = Instant::now() + Duration::from_millis(700);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Reply::ToolFailure;
            }
        }
    };
    let read = |stream: Option<&mut dyn Read>| {
        let mut text = String::new();
        if let Some(stream) = stream {
            let _ = stream.take(1025).read_to_string(&mut text);
        }
        text
    };
    let output = read(child.stdout.as_mut().map(|s| s as &mut dyn Read));
    let errors = read(child.stderr.as_mut().map(|s| s as &mut dyn Read));
    classify_rpm(status.success(), &output, &errors)
}

/// Separates "this file has no vendor" from "the tool could not answer".
#[cfg(target_os = "linux")]
fn classify_rpm(success: bool, output: &str, errors: &str) -> package::Reply {
    use package::Reply;
    if success {
        let value = output.trim();
        return if !value.is_empty()
            && value.len() <= 1024
            && value != "(none)"
            && !value.chars().any(char::is_control)
        {
            Reply::Vendor(value.into())
        } else {
            Reply::NoVendor
        };
    }
    if output.contains("is not owned by any package")
        || errors.contains("is not owned by any package")
    {
        Reply::NoVendor
    } else {
        Reply::ToolFailure
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub(crate) fn query(key: ProcessKey) -> Result<ProcessGeneral, String> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, UpdateKind};
    let mut system = crate::collector::system()?;
    let pid = Pid::from_u32(key.pid);
    system.refresh_processes_specifics(
        ProcessesToUpdate::Some(&[pid]),
        true,
        ProcessRefreshKind::nothing()
            .without_tasks()
            .with_cmd(UpdateKind::Always),
    );
    let process = system
        .process(pid)
        .filter(|process| process.start_time() == key.start_time)
        .ok_or(title!("The process exited or its PID was reused."))?;
    let mut bytes = Vec::new();
    for argument in process.cmd().iter().take(128) {
        let argument = argument.to_string_lossy();
        if bytes.len() + argument.len() > 32768 {
            break;
        }
        bytes.extend_from_slice(argument.as_bytes());
        bytes.push(0);
    }
    Ok(ProcessGeneral {
        command_line: Some(command_line(&bytes)),
        command_line_note: title!("Sensitive options and positional values are hidden.").into(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    #[test]
    fn publisher_only_reads_installed_metadata_without_command_line_files() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("root");
        let metadata = root.join("app/share/metainfo");
        std::fs::create_dir_all(&metadata).unwrap();
        std::fs::write(
            root.join(".flatpak-info"),
            "[Application]\nname=org.example.App\n",
        )
        .unwrap();
        std::fs::write(
            metadata.join("org.example.App.metainfo.xml"),
            "<component><developer><name>Example Publisher</name></developer></component>",
        )
        .unwrap();
        let result = publisher_at(directory.path());
        assert_eq!(result.publisher.as_deref(), Some("Example Publisher"));
        assert!(
            result
                .publisher_source
                .as_deref()
                .unwrap()
                .contains("Installed application")
        );
    }

    #[test]
    fn publisher_lookup_rejects_reused_process_identity() {
        let mut key = ProcessKey::current(std::process::id()).unwrap();
        key.start_time = key.start_time.saturating_add(1);
        assert!(process_publisher(key).is_err());
    }
    #[test]
    fn sensitive_option_values_and_private_positionals_do_not_escape() {
        let path = if cfg!(windows) {
            r"C:\Temp\input.txt"
        } else {
            "/tmp/input.txt"
        };
        let args = format!(
            "example\0--api-key=example-value\0--password\0fake-password\0private-input\0--verbose\0{path}\0"
        );
        let value = command_line(args.as_bytes());
        assert!(!value.contains("example-value"));
        assert!(!value.contains("fake-password"));
        assert!(!value.contains("private-input"));
        assert!(value.contains("--verbose"));
        assert!(value.contains(path));
    }
    #[test]
    fn command_line_control_characters_are_escaped() {
        assert!(!command_line(b"/tmp/application\nname\0").contains('\n'));
    }

    #[cfg(target_os = "linux")]
    mod package_lookup {
        use super::*;
        use package::{Lookups, Reply};
        use std::{cell::Cell, path::Path};

        fn vendor(name: &str) -> Reply {
            Reply::Vendor(name.into())
        }

        #[test]
        fn one_answer_serves_every_process_running_the_same_file() {
            let lookups = package::fresh();
            let asked = Cell::new(0);
            let run = |_: &Path| {
                asked.set(asked.get() + 1);
                vendor("Example Vendor")
            };
            for _ in 0..40 {
                assert_eq!(
                    Lookups::lookup(&lookups, Path::new("/usr/bin/shared"), run).as_deref(),
                    Some("Example Vendor")
                );
            }
            assert_eq!(asked.get(), 1);
            Lookups::lookup(&lookups, Path::new("/usr/bin/other"), run);
            assert_eq!(asked.get(), 2);
        }

        #[test]
        fn files_without_a_vendor_are_remembered_and_never_count_as_tool_failures() {
            let lookups = package::fresh();
            let asked = Cell::new(0);
            for index in 0..8 {
                let path = format!("/opt/unowned-{index}");
                for _ in 0..3 {
                    let none = Lookups::lookup(&lookups, Path::new(&path), |_| {
                        asked.set(asked.get() + 1);
                        Reply::NoVendor
                    });
                    assert_eq!(none, None);
                }
            }
            assert_eq!(asked.get(), 8, "one question per path");
            assert!(!lookups.lock().unwrap().disabled());
        }

        #[test]
        fn a_package_manager_that_cannot_answer_is_given_up_on_for_the_session() {
            let lookups = package::fresh();
            let asked = Cell::new(0);
            let broken = |_: &Path| {
                asked.set(asked.get() + 1);
                Reply::ToolFailure
            };
            Lookups::lookup(&lookups, Path::new("/usr/bin/a"), broken);
            // The failing path is not asked again right away, but other paths still are.
            Lookups::lookup(&lookups, Path::new("/usr/bin/a"), broken);
            assert_eq!(asked.get(), 1);
            assert!(!lookups.lock().unwrap().disabled());
            Lookups::lookup(&lookups, Path::new("/usr/bin/b"), broken);
            assert_eq!(asked.get(), 2);
            assert!(lookups.lock().unwrap().disabled());
            // From now on no helper process is started, even for a path never asked about.
            for index in 0..100 {
                let path = format!("/usr/bin/new-{index}");
                let answer = Lookups::lookup(&lookups, Path::new(&path), |_| {
                    panic!("lookups are disabled for the session")
                });
                assert_eq!(answer, None);
            }
        }

        #[test]
        fn a_success_between_failures_keeps_lookups_alive() {
            let lookups = package::fresh();
            Lookups::lookup(&lookups, Path::new("/usr/bin/a"), |_| Reply::ToolFailure);
            Lookups::lookup(&lookups, Path::new("/usr/bin/b"), |_| vendor("Example"));
            Lookups::lookup(&lookups, Path::new("/usr/bin/c"), |_| Reply::ToolFailure);
            assert!(!lookups.lock().unwrap().disabled());
        }

        #[test]
        fn rpm_output_is_classified_by_what_it_says_not_only_by_exit_status() {
            assert!(
                matches!(classify_rpm(true, "Example Vendor\n", ""), Reply::Vendor(v) if v == "Example Vendor")
            );
            assert!(matches!(classify_rpm(true, "(none)", ""), Reply::NoVendor));
            assert!(matches!(classify_rpm(true, "", ""), Reply::NoVendor));
            assert!(matches!(
                classify_rpm(false, "file /opt/x is not owned by any package\n", ""),
                Reply::NoVendor
            ));
            assert!(matches!(
                classify_rpm(false, "", "file /opt/x is not owned by any package"),
                Reply::NoVendor
            ));
            // The same exit status with a database complaint is the tool failing.
            assert!(matches!(
                classify_rpm(
                    false,
                    "",
                    "error: cannot open Packages database in /usr/lib/sysimage/rpm"
                ),
                Reply::ToolFailure
            ));
            assert!(matches!(classify_rpm(false, "", ""), Reply::ToolFailure));
        }
    }
}
