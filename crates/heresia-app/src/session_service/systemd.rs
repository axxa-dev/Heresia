//! The systemd user manager (Linux): a unit written where the manager reads units and enabled with `systemctl --user
//! enable`. Nothing is installed system-wide and nothing asks for a password. Turning it off only disables the unit: a
//! program that runs is not stopped and the unit file is left in place. An installation something else keeps current
//! (Flatpak, AppImage) is refused: the unit would name a program the session's manager cannot start.
use super::{NOT_WRITTEN, REFUSED_OFF, REFUSED_ON, Status, UNUSABLE_PROGRAM, Unit};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    process::Command,
};

const UNAVAILABLE: &str = "The system's user service manager is not available, so recording cannot be started with your session.";
const NO_DIRECTORY: &str = "This account has no configuration directory, so recording cannot be started with your session.";
const FLATPAK: &str = "A Flatpak installation cannot be started with your session by Heresia.";
const APPIMAGE: &str = "An AppImage cannot be started with your session by Heresia.";

impl Unit {
    /// The unit's name in the person's user manager.
    fn unit_name(self) -> &'static str {
        match self {
            Self::Recorder => "heresia-record.service",
            Self::Owner => "heresia-owner.service",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Recorder => "Heresia history recording",
            Self::Owner => "Heresia running with no window",
        }
    }
}

/// The person's own systemd user manager and unit directory.
#[derive(Clone, Debug)]
pub struct Manager {
    systemctl: PathBuf,
    unit_directory: PathBuf,
    unit: Unit,
}

impl Manager {
    /// The manager of this session, or why this installation cannot use one.
    pub fn detect(unit: Unit) -> Result<Self, String> {
        if Path::new("/.flatpak-info").exists() || std::env::var_os("FLATPAK_ID").is_some() {
            return Err(FLATPAK.into());
        }
        if std::env::var_os("APPIMAGE").is_some() {
            return Err(APPIMAGE.into());
        }
        let unit_directory = unit_directory_from(
            std::env::var_os("XDG_CONFIG_HOME"),
            std::env::var_os("HOME"),
        )
        .ok_or_else(|| NO_DIRECTORY.to_owned())?;
        Ok(Self {
            systemctl: PathBuf::from("systemctl"),
            unit_directory,
            unit,
        })
    }

    fn unit_path(&self) -> PathBuf {
        self.unit_directory.join(self.unit.unit_name())
    }

    /// What the system says now.
    pub fn status(&self) -> Result<Status, String> {
        Ok(Status {
            enabled: self.is_enabled()?,
            running: self.query(&["--user", "is-active", self.unit.unit_name()])? == "active",
        })
    }

    fn is_enabled(&self) -> Result<bool, String> {
        match self
            .query(&["--user", "is-enabled", self.unit.unit_name()])?
            .as_str()
        {
            "enabled" | "enabled-runtime" => Ok(true),
            "disabled" | "not-found" | "masked" | "masked-runtime" => Ok(false),
            _ => Err(UNAVAILABLE.to_owned()),
        }
    }

    /// Write the unit that starts `program record` for the profile at `config`, reload the manager and enable it.
    /// Starts nothing now.
    pub fn enable(&self, program: &Path, config: &Path) -> Result<(), String> {
        let argument = |path: &Path| {
            path.to_str()
                .filter(|text| text.starts_with('/') && !text.chars().any(char::is_control))
                .map(quoted)
                .ok_or_else(|| UNUSABLE_PROGRAM.to_owned())
        };
        self.write_unit(&unit_file(
            self.unit,
            &argument(program)?,
            &argument(config)?,
        ))?;
        self.run(&["--user", "daemon-reload"])
            .map_err(|_| REFUSED_ON.to_owned())?;
        self.run(&["--user", "enable", self.unit.unit_name()])
            .map_err(|_| REFUSED_ON.to_owned())
    }

    /// Stop the system from starting the recorder with the person's session.
    pub fn disable(&self) -> Result<(), String> {
        if self
            .run(&["--user", "disable", self.unit.unit_name()])
            .is_ok()
        {
            return Ok(());
        }
        match self.is_enabled() {
            Ok(false) => Ok(()),
            Ok(true) => Err(REFUSED_OFF.to_owned()),
            Err(reason) => Err(reason),
        }
    }

    fn write_unit(&self, contents: &str) -> Result<(), String> {
        use std::io::Write;
        std::fs::create_dir_all(&self.unit_directory).map_err(|_| NOT_WRITTEN.to_owned())?;
        let path = self.unit_path();
        // A unit of ours for another program or profile is replaced; anything else with this name (a link, a
        // folder) is left alone.
        if path
            .symlink_metadata()
            .is_ok_and(|metadata| !metadata.is_file())
        {
            return Err(NOT_WRITTEN.to_owned());
        }
        let mut temporary = tempfile::NamedTempFile::new_in(&self.unit_directory)
            .map_err(|_| NOT_WRITTEN.to_owned())?;
        temporary
            .write_all(contents.as_bytes())
            .map_err(|_| NOT_WRITTEN.to_owned())?;
        temporary
            .persist(&path)
            .map(|_| ())
            .map_err(|_| NOT_WRITTEN.to_owned())
    }

    /// Ask the manager for one state, as text. A manager that cannot be reached is an error, never an "off".
    fn query(&self, arguments: &[&str]) -> Result<String, String> {
        let output = Command::new(&self.systemctl)
            .args(arguments)
            .output()
            .map_err(|_| UNAVAILABLE.to_owned())?;
        let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if text.is_empty() {
            return Err(UNAVAILABLE.to_owned());
        }
        Ok(text)
    }

    fn run(&self, arguments: &[&str]) -> Result<(), ()> {
        let output = Command::new(&self.systemctl)
            .args(arguments)
            .output()
            .map_err(|_| ())?;
        output.status.success().then_some(()).ok_or(())
    }
}

/// Where the systemd user manager reads this person's units, or `None` when neither variable gives a directory.
fn unit_directory_from(
    xdg_config_home: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    let base = xdg_config_home
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            home.filter(|value| !value.is_empty())
                .map(|home| PathBuf::from(home).join(".config"))
        })?;
    Some(base.join("systemd/user"))
}

fn unit_file(unit: Unit, program: &str, config: &str) -> String {
    format!(
        "[Unit]\n\
         Description={description}\n\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={program} --config {config} {command}\n\
         Restart=on-failure\n\
         RestartSec=5\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        description = unit.description(),
        command = unit.arguments().join(" "),
    )
}

/// A path as one argument of `ExecStart`, quoted so that a space cannot split it, with the characters the unit
/// file reads specially escaped.
fn quoted(path: &str) -> String {
    let mut quoted = String::with_capacity(path.len() + 2);
    quoted.push('"');
    for character in path.chars() {
        match character {
            '"' | '\\' => {
                quoted.push('\\');
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            '$' => quoted.push_str("$$"),
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A manager whose `systemctl` is a script that records what it is asked and answers with the given states.
    fn fake(root: &Path, enabled: &str, active: &str) -> (Manager, PathBuf) {
        let log = root.join("calls");
        let script = root.join("systemctl");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" >> '{}'\ncase \"$2\" in\n  is-enabled) echo {enabled};;\n  is-active) echo {active};;\nesac\n",
                log.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        (
            Manager {
                systemctl: script,
                unit_directory: root.join("units"),
                unit: Unit::Recorder,
            },
            log,
        )
    }

    #[test]
    fn the_unit_starts_the_recorder_of_one_profile_and_never_a_window() {
        let unit = unit_file(
            Unit::Recorder,
            &quoted("/opt/her esia/heresia"),
            &quoted("/home/a/100%/settings.toml"),
        );
        assert!(unit.contains(
            "ExecStart=\"/opt/her esia/heresia\" --config \"/home/a/100%%/settings.toml\" record\n"
        ));
        assert!(unit.contains("WantedBy=default.target"));
        // The owner's unit starts the owner that waits for windows, as a service, and never the recorder.
        let owner = unit_file(Unit::Owner, "\"/opt/heresia\"", "\"/p/settings.toml\"");
        assert!(owner.contains(
            "ExecStart=\"/opt/heresia\" --config \"/p/settings.toml\" owner --serve --service\n"
        ));
        assert_eq!(Unit::Owner.unit_name(), "heresia-owner.service");
        assert_eq!(quoted("/a\"b\\c$d"), "\"/a\\\"b\\\\c$$d\"");
        assert_eq!(
            unit_directory_from(Some("/x".into()), Some("/home/a".into())),
            Some("/x/systemd/user".into())
        );
        assert_eq!(
            unit_directory_from(Some("relative".into()), Some("/home/a".into())),
            Some("/home/a/.config/systemd/user".into())
        );
        assert_eq!(unit_directory_from(None, None), None);
    }

    #[test]
    fn switching_on_writes_the_unit_and_enables_it_and_switching_off_only_disables_it() {
        let root = tempfile::tempdir().unwrap();
        let (manager, log) = fake(root.path(), "disabled", "inactive");
        assert_eq!(
            manager.status(),
            Ok(Status {
                enabled: false,
                running: false
            })
        );
        manager
            .enable(Path::new("/opt/heresia"), Path::new("/p/settings.toml"))
            .unwrap();
        let unit = std::fs::read_to_string(manager.unit_path()).unwrap();
        assert!(unit.contains("ExecStart=\"/opt/heresia\" --config \"/p/settings.toml\" record"));
        // Written again for another program, the unit names the new one.
        manager
            .enable(Path::new("/new/heresia"), Path::new("/p/settings.toml"))
            .unwrap();
        assert!(
            std::fs::read_to_string(manager.unit_path())
                .unwrap()
                .contains("\"/new/heresia\"")
        );
        manager.disable().unwrap();
        assert!(
            manager.unit_path().is_file(),
            "turning it off removes nothing"
        );
        let calls = std::fs::read_to_string(log).unwrap();
        let asked: Vec<&str> = calls.lines().skip(2).collect();
        assert_eq!(
            asked,
            [
                "--user daemon-reload",
                "--user enable heresia-record.service",
                "--user daemon-reload",
                "--user enable heresia-record.service",
                "--user disable heresia-record.service",
            ]
        );
        // A path that cannot be one argument of a unit writes nothing and asks nothing.
        assert!(
            manager
                .enable(Path::new("relative"), Path::new("/p"))
                .is_err()
        );
        assert!(manager.enable(Path::new("/a\nb"), Path::new("/p")).is_err());
    }

    #[test]
    fn a_manager_that_cannot_be_reached_is_an_error_and_never_an_off() {
        let root = tempfile::tempdir().unwrap();
        let (mut manager, _) = fake(root.path(), "enabled", "active");
        assert_eq!(
            manager.status(),
            Ok(Status {
                enabled: true,
                running: true
            })
        );
        manager.systemctl = root.path().join("absent");
        assert_eq!(manager.status(), Err(UNAVAILABLE.to_owned()));
        let (silent, _) = fake(root.path(), "", "");
        assert_eq!(silent.status(), Err(UNAVAILABLE.to_owned()));
    }
}
