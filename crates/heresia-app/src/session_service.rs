//! Starting a program of Heresia with the person's session: the recorder of the past (`heresia record`) or the owner
//! that keeps the application running with no window (`heresia owner --serve --service`).
//!
//! This is not "keep running after the window closes": that keeps an owner a window started. Here the system starts the
//! program itself at sign-in, with no window. The recorder still follows the settings: it ends at once unless writing
//! the history and recording in the background are both switched on.
//!
//! What starts it is the person's own session manager, never the machine's: the systemd user manager on Linux
//! ([`systemd`]), a launch agent of the user's launchd on macOS ([`launchd`]), a value in the user's `Run` key on
//! Windows ([`run_key`]). Nothing is installed for other users and nothing asks for a password. Turning it off only
//! stops the system from starting it: a program that runs is not stopped.
use languages::title;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[cfg(any(target_os = "macos", all(test, unix)))]
mod launchd;
#[cfg(any(windows, test))]
mod run_key;
#[cfg(target_os = "linux")]
mod systemd;

#[cfg(target_os = "linux")]
use systemd::Manager;

#[cfg(target_os = "macos")]
use launchd::Manager;

#[cfg(windows)]
use run_key::Manager;

/// What the system starts with the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// `heresia record`: the history written with no window.
    Recorder,
    /// `heresia owner --serve --service`: the owner of the application, which windows attach to.
    Owner,
}

impl Unit {
    /// What follows `--config <profile>` on the command line.
    fn arguments(self) -> &'static [&'static str] {
        match self {
            Self::Recorder => &["record"],
            Self::Owner => &["owner", "--serve", "--service"],
        }
    }
}

const REFUSED_ON: &str = title!("The system refused to turn the service on.");
const REFUSED_OFF: &str = title!("The system refused to turn the service off.");
const UNUSABLE_PROGRAM: &str = title!("The program to start with your session cannot be used.");
#[cfg(unix)]
const NOT_WRITTEN: &str = title!("The service file could not be written.");

/// What the system's manager says, read from it each time and never from a saved preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    /// The system will start the program with the person's session.
    pub enabled: bool,
    /// The program the system started is running now. Windows has no manager that says so: there it is always `false`.
    pub running: bool,
}

/// The program the system starts for `unit`, given `here`, the program that is running, which has the others beside it.
/// The recorder is `here` and the owner is the headless program next to it, except on Windows: the headless program is
/// a console program, which a sign-in entry would open a console window for, so there both are the window program,
/// which has no console and hands them to the headless program (`heresia-ui record`, `heresia-ui owner --serve`).
pub fn program(unit: Unit, here: &Path) -> PathBuf {
    if cfg!(windows) {
        here.with_file_name(format!("heresia-ui{}", std::env::consts::EXE_SUFFIX))
    } else if unit == Unit::Owner {
        here.with_file_name(format!("heresia{}", std::env::consts::EXE_SUFFIX))
    } else {
        here.to_owned()
    }
}

/// Read what the manager says, after switching the start with the session on or off when `switch` says so, for
/// the `unit` of `program` and the profile at `config`.
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
pub fn apply(
    unit: Unit,
    switch: Option<bool>,
    program: &Path,
    config: &Path,
) -> Result<Status, String> {
    let manager = Manager::detect(unit)?;
    match switch {
        Some(true) => manager.enable(program, config)?,
        Some(false) => manager.disable()?,
        None => {}
    }
    manager.status()
}

/// Where there is no session manager of Heresia's to ask, switching on or off is refused and nothing is asked.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn apply(_: Unit, _: Option<bool>, _: &Path, _: &Path) -> Result<Status, String> {
    Err(title!("Starting Heresia with your session is not available on this system.").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_programs_are_the_ones_beside_the_running_one_and_the_window_program_where_a_console_would_open()
     {
        let here = Path::new("/opt/heresia/heresia");
        if cfg!(windows) {
            assert_eq!(
                program(Unit::Owner, here),
                Path::new("/opt/heresia/heresia-ui.exe")
            );
            assert_eq!(
                program(Unit::Recorder, here),
                Path::new("/opt/heresia/heresia-ui.exe")
            );
        } else {
            assert_eq!(program(Unit::Owner, here), here);
            assert_eq!(program(Unit::Recorder, here), here);
            assert_eq!(
                program(Unit::Owner, Path::new("/opt/heresia/heresia-ui")),
                here
            );
            assert_eq!(
                program(Unit::Recorder, Path::new("/opt/heresia/heresia-ui")),
                Path::new("/opt/heresia/heresia-ui")
            );
        }
        assert_eq!(Unit::Recorder.arguments(), ["record"]);
        assert_eq!(Unit::Owner.arguments(), ["owner", "--serve", "--service"]);
    }
}
