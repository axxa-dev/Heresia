//! A launch agent of the person's own launchd (macOS): a property list in `~/Library/LaunchAgents`, which launchd reads
//! when the person signs in, switched on and off in launchd's own database with `launchctl enable` and `launchctl
//! disable`. Nothing is installed for other users and nothing asks for a password. Turning it off only disables the
//! agent: a program that runs is not stopped and the property list is left in place.
//!
//! The list asks launchd to start the program when it loads and again when it ends with an error, the way the Linux
//! unit does; a program that ends on its own (another owner serves the profile) is not started again. An installation
//! launched from the temporary place macOS gives a downloaded application until it is moved (`AppTranslocation`) is
//! refused: the list would name a path that is gone at the next sign-in.
//!
//! Compiled on every system so that its text and its use of `launchctl` are tested wherever the tests run; only macOS
//! uses it.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]
use super::{NOT_WRITTEN, REFUSED_OFF, REFUSED_ON, Status, UNUSABLE_PROGRAM, Unit};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

const UNAVAILABLE: &str =
    "launchd is not available, so Heresia cannot be started with your session.";
const NO_DIRECTORY: &str =
    "This account has no home folder, so Heresia cannot be started with your session.";
const TRANSLOCATED: &str = "Heresia is running from a temporary location. Move it to the Applications folder and open it again to start it with your session.";

impl Unit {
    /// The agent's label: the name launchd knows it by, and the name of its file.
    fn label(self) -> &'static str {
        match self {
            Self::Recorder => "io.github.DarkPhilosophy.Heresia.record",
            Self::Owner => "io.github.DarkPhilosophy.Heresia.owner",
        }
    }
}

/// The person's own launchd and agent directory.
#[derive(Clone, Debug)]
pub struct Manager {
    launchctl: PathBuf,
    agents_directory: PathBuf,
    /// The person's graphical session as launchd names it: `gui/<user number>`.
    domain: String,
    unit: Unit,
}

impl Manager {
    /// The manager of this session, or why this installation cannot use one.
    pub fn detect(unit: Unit) -> Result<Self, String> {
        // SAFETY: getuid takes no arguments and has no memory preconditions.
        let user = unsafe { libc::getuid() };
        Ok(Self {
            launchctl: PathBuf::from("/bin/launchctl"),
            agents_directory: agents_directory_from(std::env::var_os("HOME"))
                .ok_or_else(|| NO_DIRECTORY.to_owned())?,
            domain: format!("gui/{user}"),
            unit,
        })
    }

    fn plist_path(&self) -> PathBuf {
        self.agents_directory
            .join(format!("{}.plist", self.unit.label()))
    }

    /// The agent as `launchctl` names one: its domain and its label.
    fn target(&self) -> String {
        format!("{}/{}", self.domain, self.unit.label())
    }

    /// What the system says now.
    pub fn status(&self) -> Result<Status, String> {
        Ok(Status {
            enabled: self.is_enabled()?,
            running: self.is_running()?,
        })
    }

    /// Whether launchd starts the agent at sign-in: its list is in place and launchd's database does not switch it off,
    /// whether `disable` did or the person did, in the settings of the system.
    fn is_enabled(&self) -> Result<bool, String> {
        if !self.plist_path().is_file() {
            return Ok(false);
        }
        let listing = self.query(&["print-disabled", &self.domain])?;
        Ok(!disabled_in(&listing, self.unit.label()))
    }

    fn is_running(&self) -> Result<bool, String> {
        let output = Command::new(&self.launchctl)
            .args(["print", &self.target()])
            .output()
            .map_err(|_| UNAVAILABLE.to_owned())?;
        // An agent that is not loaded makes `print` fail, and that is "not running".
        Ok(output.status.success() && running_in(&String::from_utf8_lossy(&output.stdout)))
    }

    /// Write the agent that starts `program` for the profile at `config` and switch it on. Starts nothing now.
    pub fn enable(&self, program: &Path, config: &Path) -> Result<(), String> {
        fn argument(path: &Path) -> Result<&str, String> {
            path.to_str()
                .filter(|text| text.starts_with('/') && !text.chars().any(char::is_control))
                .ok_or_else(|| UNUSABLE_PROGRAM.to_owned())
        }
        let (program, config) = (argument(program)?, argument(config)?);
        if program.contains("/AppTranslocation/") {
            return Err(TRANSLOCATED.to_owned());
        }
        self.write_plist(&plist(self.unit, program, config))?;
        self.run(&["enable", &self.target()])
            .map_err(|_| REFUSED_ON.to_owned())
    }

    /// Stop launchd from starting the agent with the person's session.
    pub fn disable(&self) -> Result<(), String> {
        if self.run(&["disable", &self.target()]).is_ok() {
            return Ok(());
        }
        match self.is_enabled() {
            Ok(false) => Ok(()),
            Ok(true) => Err(REFUSED_OFF.to_owned()),
            Err(reason) => Err(reason),
        }
    }

    fn write_plist(&self, contents: &str) -> Result<(), String> {
        use std::io::Write;
        std::fs::create_dir_all(&self.agents_directory).map_err(|_| NOT_WRITTEN.to_owned())?;
        let path = self.plist_path();
        // A list of ours for another program or profile is replaced; anything else with this name (a link, a folder) is
        // left alone.
        if path
            .symlink_metadata()
            .is_ok_and(|metadata| !metadata.is_file())
        {
            return Err(NOT_WRITTEN.to_owned());
        }
        let mut temporary = tempfile::NamedTempFile::new_in(&self.agents_directory)
            .map_err(|_| NOT_WRITTEN.to_owned())?;
        temporary
            .write_all(contents.as_bytes())
            .map_err(|_| NOT_WRITTEN.to_owned())?;
        temporary
            .persist(&path)
            .map(|_| ())
            .map_err(|_| NOT_WRITTEN.to_owned())
    }

    /// Ask launchd for one listing, as text. A launchd that cannot be reached is an error, never an "off".
    fn query(&self, arguments: &[&str]) -> Result<String, String> {
        let output = Command::new(&self.launchctl)
            .args(arguments)
            .output()
            .map_err(|_| UNAVAILABLE.to_owned())?;
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        if !output.status.success() || text.trim().is_empty() {
            return Err(UNAVAILABLE.to_owned());
        }
        Ok(text)
    }

    fn run(&self, arguments: &[&str]) -> Result<(), ()> {
        let output = Command::new(&self.launchctl)
            .args(arguments)
            .output()
            .map_err(|_| ())?;
        output.status.success().then_some(()).ok_or(())
    }
}

/// Where launchd reads this person's agents, or `None` when the home folder is not a usable path.
fn agents_directory_from(home: Option<std::ffi::OsString>) -> Option<PathBuf> {
    home.filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .map(|home| home.join("Library/LaunchAgents"))
}

/// The property list of the agent that starts `program` for the profile at `config`.
fn plist(unit: Unit, program: &str, config: &str) -> String {
    let arguments: String = [program, "--config", config]
        .into_iter()
        .chain(unit.arguments().iter().copied())
        .map(|argument| format!("\t\t<string>{}</string>\n", escaped(argument)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\
         \t<string>{label}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         {arguments}\
         \t</array>\n\
         \t<key>RunAtLoad</key>\n\
         \t<true/>\n\
         \t<key>KeepAlive</key>\n\
         \t<dict>\n\
         \t\t<key>SuccessfulExit</key>\n\
         \t\t<false/>\n\
         \t</dict>\n\
         \t<key>ThrottleInterval</key>\n\
         \t<integer>5</integer>\n\
         </dict>\n\
         </plist>\n",
        label = unit.label(),
    )
}

/// `text` as the content of an XML element.
fn escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

/// Whether the listing of `launchctl print-disabled` switches `label` off. Newer systems write `"label" => disabled`,
/// older ones `"label" = true;`.
fn disabled_in(listing: &str, label: &str) -> bool {
    let quoted = format!("\"{label}\"");
    listing.lines().any(|line| {
        line.trim()
            .strip_prefix(&quoted)
            .map(|rest| rest.trim_start().trim_start_matches(['=', '>']).trim())
            .map(|value| value.trim_end_matches(';').trim())
            .is_some_and(|value| value == "disabled" || value == "true")
    })
}

/// Whether the listing of `launchctl print` for an agent says it is running.
fn running_in(listing: &str) -> bool {
    listing.lines().any(|line| line.trim() == "state = running")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A manager whose `launchctl` is a script that records what it is asked and answers like launchd: `listing` for
    /// `print-disabled`, a running agent (or none loaded) for `print`.
    fn fake(root: &Path, listing: &str, running: bool) -> (Manager, PathBuf) {
        let log = root.join("calls");
        let script = root.join("launchctl");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\ncase \"$1\" in\n  print-disabled) cat <<'LISTING'\n{listing}\nLISTING\n;;\n  print) {};;\nesac\n",
                log.display(),
                if running {
                    "printf '\\tstate = running\\n'"
                } else {
                    "exit 113"
                },
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        (
            Manager {
                launchctl: script,
                agents_directory: root.join("LaunchAgents"),
                domain: "gui/501".into(),
                unit: Unit::Owner,
            },
            log,
        )
    }

    const NOTHING_OFF: &str = "disabled services = {\n\t\"com.apple.example\" => disabled\n}";

    #[test]
    fn the_agent_starts_one_program_for_one_profile_and_ends_when_it_ends_by_itself() {
        let list = plist(
            Unit::Owner,
            "/Applications/Heresia.app/Contents/MacOS/heresia",
            "/Users/a & b/<x>/settings.toml",
        );
        assert!(list.contains("<string>io.github.DarkPhilosophy.Heresia.owner</string>"));
        assert!(list.contains(
            "\t\t<string>/Applications/Heresia.app/Contents/MacOS/heresia</string>\n\
             \t\t<string>--config</string>\n\
             \t\t<string>/Users/a &amp; b/&lt;x&gt;/settings.toml</string>\n\
             \t\t<string>owner</string>\n\
             \t\t<string>--serve</string>\n\
             \t\t<string>--service</string>\n"
        ));
        // Started when loaded, and again only after an error: an owner that ends because another serves stays ended.
        assert!(list.contains("<key>SuccessfulExit</key>\n\t\t<false/>"));
        assert!(list.contains("<key>RunAtLoad</key>\n\t<true/>"));
        let recorder = plist(Unit::Recorder, "/p/heresia-ui", "/p/settings.toml");
        assert!(recorder.contains("<string>record</string>\n\t</array>"));
        assert!(recorder.contains("io.github.DarkPhilosophy.Heresia.record</string>"));
        assert_ne!(Unit::Owner.label(), Unit::Recorder.label());
        assert_eq!(escaped("a&b<c>\"d'"), "a&amp;b&lt;c&gt;&quot;d&apos;");
        assert_eq!(
            agents_directory_from(Some("/Users/a".into())),
            Some("/Users/a/Library/LaunchAgents".into())
        );
        assert_eq!(agents_directory_from(Some("relative".into())), None);
        assert_eq!(agents_directory_from(Some("".into())), None);
        assert_eq!(agents_directory_from(None), None);
    }

    #[test]
    fn what_launchd_lists_as_switched_off_is_read_in_both_of_its_forms() {
        let label = Unit::Owner.label();
        for off in [
            format!("{{\n\t\"{label}\" => disabled\n}}"),
            format!("{{\n\t\"{label}\" => true\n}}"),
            format!("{{\n\t\"{label}\" = true;\n}}"),
        ] {
            assert!(disabled_in(&off, label), "{off}");
        }
        for on in [
            NOTHING_OFF.to_owned(),
            format!("{{\n\t\"{label}\" => enabled\n}}"),
            format!("{{\n\t\"{label}\" => false\n}}"),
            format!("{{\n\t\"{label}.other\" => disabled\n}}"),
            String::new(),
        ] {
            assert!(!disabled_in(&on, label), "{on}");
        }
        assert!(running_in("foo = bar\n\tstate = running\n"));
        assert!(!running_in("\tstate = waiting\n"));
    }

    #[test]
    fn switching_on_writes_the_agent_and_enables_it_and_switching_off_only_disables_it() {
        let root = tempfile::tempdir().unwrap();
        let (manager, log) = fake(root.path(), NOTHING_OFF, false);
        // No agent written yet: off, without asking launchd about a list that is not there.
        assert_eq!(
            manager.status(),
            Ok(Status {
                enabled: false,
                running: false
            })
        );
        manager
            .enable(
                Path::new("/Applications/Heresia.app/Contents/MacOS/heresia"),
                Path::new("/Users/a/.local/share/heresia/settings.toml"),
            )
            .unwrap();
        let written = std::fs::read_to_string(manager.plist_path()).unwrap();
        assert!(written.contains("/Applications/Heresia.app/Contents/MacOS/heresia"));
        // Written again for another program, the agent names the new one.
        manager
            .enable(Path::new("/new/heresia"), Path::new("/p/settings.toml"))
            .unwrap();
        assert!(
            std::fs::read_to_string(manager.plist_path())
                .unwrap()
                .contains("<string>/new/heresia</string>")
        );
        assert_eq!(
            manager.status(),
            Ok(Status {
                enabled: true,
                running: false
            })
        );
        manager.disable().unwrap();
        assert!(
            manager.plist_path().is_file(),
            "turning it off removes nothing"
        );
        let calls = std::fs::read_to_string(log).unwrap();
        let asked: Vec<&str> = calls.lines().collect();
        let target = "gui/501/io.github.DarkPhilosophy.Heresia.owner";
        assert_eq!(
            asked,
            [
                // The first status asked for nothing: there was no list.
                "print gui/501/io.github.DarkPhilosophy.Heresia.owner",
                &format!("enable {target}"),
                &format!("enable {target}"),
                "print-disabled gui/501",
                &format!("print {target}"),
                &format!("disable {target}"),
            ]
        );
        // A path that cannot be an argument, or a copy macOS runs from a place that goes away, writes nothing.
        for program in [
            "relative",
            "/a\nb",
            "/private/var/AppTranslocation/X/Heresia.app/heresia",
        ] {
            assert!(
                manager
                    .enable(Path::new(program), Path::new("/p/settings.toml"))
                    .is_err(),
                "{program}"
            );
        }
        assert!(
            manager
                .enable(Path::new("/p/heresia"), Path::new("relative"))
                .is_err()
        );
    }

    #[test]
    fn an_agent_the_person_switched_off_is_off_and_a_loaded_one_is_running() {
        let root = tempfile::tempdir().unwrap();
        let off = format!("{{\n\t\"{}\" => disabled\n}}", Unit::Owner.label());
        let (manager, _) = fake(root.path(), &off, true);
        manager
            .enable(Path::new("/p/heresia"), Path::new("/p/settings.toml"))
            .unwrap();
        // `enable` ran, but the fake launchd still lists it off: the person's choice in the system settings stands.
        assert_eq!(
            manager.status(),
            Ok(Status {
                enabled: false,
                running: true
            })
        );
    }

    #[test]
    fn a_launchd_that_cannot_be_reached_is_an_error_and_never_an_off() {
        let root = tempfile::tempdir().unwrap();
        let (mut manager, _) = fake(root.path(), NOTHING_OFF, false);
        manager
            .enable(Path::new("/p/heresia"), Path::new("/p/settings.toml"))
            .unwrap();
        manager.launchctl = root.path().join("absent");
        assert_eq!(manager.status(), Err(UNAVAILABLE.to_owned()));
        let (silent, _) = fake(root.path(), "", false);
        assert_eq!(silent.status(), Err(UNAVAILABLE.to_owned()));
        assert_eq!(manager.disable(), Err(UNAVAILABLE.to_owned()));
    }
}
