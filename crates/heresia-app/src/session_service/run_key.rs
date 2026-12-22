//! A value in the current user's `Run` key (Windows): `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, which
//! Windows starts when the person signs in. Nothing runs as a service or with elevation, nothing is written for other
//! users and nothing asks for approval. Turning it off removes the value: a program that runs is not stopped.
//!
//! Windows has no manager to ask whether the program of a value is running, so [`Status::running`] is always `false`
//! here; whether the value is there is read from the registry each time.
//!
//! The command line holds the program and the profile, each in quotes. It never starts the headless program directly:
//! that is a console program, and Windows opens a console window for one started at sign-in. The program is the window
//! program (see [`super::program`]), which has no console and starts the headless one with none of its own.
//!
//! Compiled on every system so that the command line is tested wherever the tests run; only Windows uses the rest.
#![cfg_attr(not(windows), allow(dead_code))]
use super::Unit;
use std::path::Path;

impl Unit {
    /// The name of the value in the `Run` key.
    fn value_name(self) -> &'static str {
        match self {
            Self::Recorder => "Heresia history recording",
            Self::Owner => "Heresia running with no window",
        }
    }
}

/// `path` as the text of a quoted argument of a command line, or `None` when it cannot be one: empty, holding a quote or
/// a control character, or ending in a backslash, which would escape the closing quote.
fn argument(path: &Path) -> Option<&str> {
    path.to_str().filter(|text| {
        !text.is_empty()
            && !text.ends_with('\\')
            && !text
                .chars()
                .any(|character| character.is_control() || character == '"')
    })
}

/// The command line the value holds: `program` for the profile at `config`.
fn command_line(unit: Unit, program: &str, config: &str) -> String {
    format!(
        "\"{program}\" --config \"{config}\" {}",
        unit.arguments().join(" ")
    )
}

#[cfg(windows)]
pub use windows::Manager;

#[cfg(windows)]
mod windows {
    use super::{Unit, argument, command_line};
    use crate::session_service::{REFUSED_OFF, REFUSED_ON, Status, UNUSABLE_PROGRAM};
    use std::path::Path;
    use windows_sys::Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::Registry::{
            HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
            RegSetKeyValueW,
        },
    };

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The person's own `Run` key, for one unit.
    #[derive(Clone, Copy, Debug)]
    pub struct Manager {
        unit: Unit,
    }

    impl Manager {
        pub fn detect(unit: Unit) -> Result<Self, String> {
            Ok(Self { unit })
        }

        /// Whether the value is there, read from the registry now. Whether its program runs is not known.
        pub fn status(&self) -> Result<Status, String> {
            let (key, name) = (wide(RUN_KEY), wide(self.unit.value_name()));
            let mut bytes = 0_u32;
            // SAFETY: both names are NUL-terminated; with no data buffer, Windows only reports the size of a value of
            // the type asked for, and the size is written to a live integer.
            let found = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    RRF_RT_REG_SZ,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut bytes,
                )
            };
            Ok(Status {
                enabled: found == 0,
                running: false,
            })
        }

        /// Write the value that starts `program` for the profile at `config` at sign-in. Starts nothing now.
        pub fn enable(&self, program: &Path, config: &Path) -> Result<(), String> {
            let (Some(program_text), Some(config)) = (argument(program), argument(config)) else {
                return Err(UNUSABLE_PROGRAM.to_owned());
            };
            // A value for a program that is not there would only fail at every sign-in.
            if !program.is_file() {
                return Err(UNUSABLE_PROGRAM.to_owned());
            }
            let command = wide(&command_line(self.unit, program_text, config));
            let (key, name) = (wide(RUN_KEY), wide(self.unit.value_name()));
            // SAFETY: the names and data are NUL-terminated UTF-16 and the size counts the NUL.
            let status = unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    command.as_ptr().cast(),
                    (command.len() * 2) as u32,
                )
            };
            if status == 0 {
                Ok(())
            } else {
                Err(REFUSED_ON.to_owned())
            }
        }

        /// Remove the value, so that Windows no longer starts the program at sign-in. A value that is not there is off.
        pub fn disable(&self) -> Result<(), String> {
            let (key, name) = (wide(RUN_KEY), wide(self.unit.value_name()));
            // SAFETY: both names are NUL-terminated.
            let status =
                unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
            match status {
                0 => Ok(()),
                code if code == ERROR_FILE_NOT_FOUND => Ok(()),
                _ => Err(REFUSED_OFF.to_owned()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_value_starts_the_window_program_for_one_profile_with_the_arguments_of_its_unit() {
        let owner = command_line(
            Unit::Owner,
            r"C:\Program Files\Heresia\heresia-ui.exe",
            r"C:\Users\a\AppData\Local\heresia\settings.toml",
        );
        assert_eq!(
            owner,
            r#""C:\Program Files\Heresia\heresia-ui.exe" --config "C:\Users\a\AppData\Local\heresia\settings.toml" owner --serve --service"#
        );
        let recorder = command_line(
            Unit::Recorder,
            r"C:\h\heresia-ui.exe",
            r"C:\h\settings.toml",
        );
        assert!(recorder.ends_with(r#"--config "C:\h\settings.toml" record"#));
        assert_ne!(Unit::Owner.value_name(), Unit::Recorder.value_name());
    }

    #[test]
    fn a_path_that_cannot_be_a_quoted_argument_is_refused() {
        assert_eq!(argument(Path::new(r"C:\a b\c.exe")), Some(r"C:\a b\c.exe"));
        for path in ["", "C:\\dir\\", "C:\\a\"b", "C:\\a\nb"] {
            assert_eq!(argument(Path::new(path)), None, "{path:?}");
        }
    }
}
