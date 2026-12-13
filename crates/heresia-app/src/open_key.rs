//! Opening Heresia with a key while it is not running, on Windows.
//!
//! Windows has no keybinding setting that starts a program: a hotkey belongs to the thread that
//! registered it. With the person's consent, Settings adds one value, [`RUN_VALUE`], to the current
//! user's `Run` key. It starts the small window-less helper `heresia-open-key` at sign-in, which
//! registers the Open Heresia key with `RegisterHotKey` and, on a press, raises the running window
//! or starts it. Nothing runs as a service or with elevation. Removing the value also stops the
//! helper that is running.
//!
//! Ctrl+Shift+Esc is not a hotkey any program can register: Windows starts Task Manager with it.
//! Only on an explicit request, Heresia can take Task Manager's place the way Process Explorer
//! does: an `Image File Execution Options` entry for `taskmgr.exe` whose `Debugger` is the helper
//! ([`task_manager_command`]). Windows then starts the helper instead of Task Manager, from the
//! key and from every other way of opening Task Manager, and the helper opens Heresia. The entry
//! is machine-wide, so writing and removing it asks for administrator approval; removing it gives
//! Task Manager back. The Windows key and Ctrl+Alt+Delete are never asked for.
use crate::{
    config::Config,
    desktop_shortcut::{Desktop, Status},
    keybinds::{self, Command, Keymap, Stroke},
};
use std::path::{Path, PathBuf};

/// The name of the value in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
pub const RUN_VALUE: &str = "Heresia open key";
/// The helper program, beside the launcher.
pub const HELPER: &str = "heresia-open-key";
/// The helper's argument when Windows starts it in Task Manager's place.
pub const TASK_MANAGER_FLAG: &str = "--task-manager";
/// The helper's arguments, run with administrator approval, that write and remove that entry.
pub const REPLACE_FLAG: &str = "--replace-task-manager";
pub const RESTORE_FLAG: &str = "--restore-task-manager";

/// The `Debugger` value that starts `helper` instead of Task Manager. Windows appends Task
/// Manager's own path and arguments, which the helper ignores. It names no profile: the entry is
/// machine-wide, and whoever presses the key opens their own default profile.
pub fn task_manager_command(helper: &Path) -> String {
    format!("\"{}\" {TASK_MANAGER_FLAG}", helper.display())
}

/// Whether a `Debugger` value is one Heresia wrote: a quoted `heresia-open-key` program followed
/// by the Task Manager flag and nothing else. Another program's entry is never removed. The value
/// is a Windows path, read the same way on every system.
pub fn is_task_manager_command(value: &str) -> bool {
    let Some((program, rest)) = value
        .strip_prefix('"')
        .and_then(|rest| rest.split_once('"'))
    else {
        return false;
    };
    let name = program.rsplit(['\\', '/']).next().unwrap_or(program);
    let stem = name
        .len()
        .checked_sub(4)
        .filter(|&dot| {
            name.get(dot..)
                .is_some_and(|ext| ext.eq_ignore_ascii_case(".exe"))
        })
        .map_or(name, |dot| &name[..dot]);
    rest.trim() == TASK_MANAGER_FLAG && stem.eq_ignore_ascii_case(HELPER)
}

/// Whether a key is Ctrl+Shift+Esc, which only Task Manager's place can give.
pub fn is_task_manager_key(stroke: &Stroke) -> bool {
    let held = stroke.modifiers;
    stroke.key == "Escape" && held.ctrl && held.shift && !held.alt && !held.super_key
}

/// The helper beside `launcher`.
pub fn helper_path(launcher: &Path) -> PathBuf {
    launcher.with_file_name(format!("{HELPER}{}", std::env::consts::EXE_SUFFIX))
}

/// The command line the `Run` value holds: the helper and the profile it serves.
pub fn run_command(helper: &Path, profile: &Path) -> String {
    format!(
        "\"{}\" --config \"{}\"",
        helper.display(),
        profile.display()
    )
}

/// Why Windows would not give this key to Heresia, as a sentence for Settings.
pub fn reserved(stroke: &Stroke) -> Option<&'static str> {
    let held = stroke.modifiers;
    if is_task_manager_key(stroke) {
        return Some(
            "Ctrl+Shift+Esc belongs to Task Manager on Windows; a sign-in helper cannot hold it. Replace Task Manager below to open Heresia with it, or bind another key to Open Heresia above.",
        );
    }
    if stroke.key == "Delete" && held.ctrl && held.alt {
        return Some("Ctrl+Alt+Delete belongs to Windows.");
    }
    if held.super_key {
        return Some("Windows keeps keys with the Windows key for itself.");
    }
    None
}

/// The Open Heresia key the helper registers: the first one that holds a modifier, has a Windows
/// virtual key and is not kept by Windows. The error says why there is none.
pub fn open_stroke(config: &Config) -> Result<Stroke, String> {
    let map = Keymap::build(&config.keybinds)?;
    let strokes = map.bindings(Command::Open);
    let mut refusal = None;
    for stroke in strokes {
        if let Some(reason) = reserved(stroke) {
            refusal.get_or_insert(reason);
            continue;
        }
        if keybinds::outside_capable(stroke) && keybinds::windows_virtual_key(stroke.key).is_some()
        {
            return Ok(*stroke);
        }
    }
    Err(refusal
        .unwrap_or("Open Heresia has no key with Ctrl or Alt that Windows can register.")
        .into())
}

/// The state Settings shows on Windows.
pub fn status_text(
    launcher: Option<&Path>,
    chord: Option<&str>,
    registered: bool,
    refusal: Option<&str>,
) -> Status {
    let note = if registered {
        format!(
            "{} opens Heresia at any time: a small helper starts when you sign in to Windows.",
            chord.unwrap_or("Open Heresia")
        )
    } else {
        "Not registered. A small helper that starts when you sign in to Windows can open Heresia with the Open Heresia key, even after it was closed.".into()
    };
    Status {
        desktop: Desktop::Windows,
        launcher: launcher.map(helper_path),
        chord: chord.map(str::to_owned),
        registered,
        registered_chord: registered.then(|| chord.map(str::to_owned)).flatten(),
        conflict: refusal.map(str::to_owned),
        replaceable: None,
        note,
    }
}

/// The state Settings shows on Windows when Open Heresia is Ctrl+Shift+Esc: whether Heresia has
/// taken Task Manager's place.
pub fn task_manager_status(launcher: Option<&Path>, replaced: bool) -> Status {
    Status {
        desktop: Desktop::Windows,
        launcher: launcher.map(helper_path),
        chord: Some("Ctrl+Shift+Escape".into()),
        registered: replaced,
        registered_chord: replaced.then(|| "Ctrl+Shift+Escape".into()),
        conflict: None,
        replaceable: (!replaced).then(|| "Task Manager".into()),
        note: if replaced {
            "Ctrl+Shift+Esc opens Heresia instead of Task Manager, even when Heresia is closed. Removing it gives the key back to Task Manager.".into()
        } else {
            "Ctrl+Shift+Esc opens Task Manager. Heresia can take its place, as Process Explorer does: Windows asks for administrator approval, and the change applies to every account on this computer until it is removed.".into()
        },
    }
}

/// Whether Open Heresia's first key is Ctrl+Shift+Esc.
pub fn wants_task_manager_key(config: &Config) -> bool {
    Keymap::build(&config.keybinds)
        .ok()
        .and_then(|map| map.bindings(Command::Open).first().copied())
        .is_some_and(|stroke| is_task_manager_key(&stroke))
}

#[cfg(windows)]
pub use windows::{
    delete_task_manager_entry, open_as_task_manager, register, registered, remove,
    replace_task_manager, restore_task_manager, serve, status, task_manager_replaced,
    write_task_manager_entry,
};

#[cfg(windows)]
mod windows {
    use super::*;
    use std::os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, WAIT_OBJECT_0},
        System::{
            Registry::{
                HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_SZ,
                RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
            },
            Threading::{
                CREATE_NO_WINDOW, CreateEventW, CreateMutexW, DETACHED_PROCESS, EVENT_MODIFY_STATE,
                GetExitCodeProcess, INFINITE, OpenEventW, SetEvent, WaitForSingleObject,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{
                MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey,
            },
            Shell::{
                SEE_MASK_NO_CONSOLE, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
            },
            WindowsAndMessaging::{
                MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_HOTKEY, SW_HIDE,
                WM_HOTKEY, WM_QUIT,
            },
        },
    };

    const TASK_MANAGER_KEY: &str =
        r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\taskmgr.exe";
    const DEBUGGER: &str = "Debugger";
    /// How long Settings waits for the approved helper to write or remove the entry.
    const ELEVATED_WAIT_MS: u32 = 120_000;

    const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const MUTEX: &str = r"Local\Heresia.OpenKey";
    const QUIT: &str = r"Local\Heresia.OpenKey.Quit";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn string_value(root: HKEY, key: &str, name: &str) -> Option<String> {
        let (key, name) = (wide(key), wide(name));
        let mut buffer = vec![0u16; 2048];
        let mut bytes = (buffer.len() * 2) as u32;
        // SAFETY: both names are NUL-terminated; the buffer holds `bytes` bytes and Windows writes
        // at most that many, NUL included, for a REG_SZ value.
        let status = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if status != 0 {
            return None;
        }
        let units = (bytes as usize / 2).saturating_sub(1).min(buffer.len());
        String::from_utf16(&buffer[..units]).ok()
    }

    fn run_value() -> Option<String> {
        string_value(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE)
    }

    /// Whether Task Manager's `Debugger` entry is Heresia's helper.
    pub fn task_manager_replaced() -> bool {
        string_value(HKEY_LOCAL_MACHINE, TASK_MANAGER_KEY, DEBUGGER)
            .is_some_and(|value| is_task_manager_command(&value))
    }

    /// Run the helper with administrator approval for one of its entry flags and wait for it.
    fn elevated(helper: &Path, flag: &str) -> Result<(), String> {
        if !helper.is_file() {
            return Err("The helper heresia-open-key is not installed beside Heresia.".into());
        }
        let (verb, file, parameters) = (
            wide("runas"),
            wide(&helper.display().to_string()),
            wide(flag),
        );
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NO_CONSOLE,
            lpVerb: verb.as_ptr(),
            lpFile: file.as_ptr(),
            lpParameters: parameters.as_ptr(),
            nShow: SW_HIDE,
            ..Default::default()
        };
        // SAFETY: every string is NUL-terminated and outlives the call; the structure is sized.
        if unsafe { ShellExecuteExW(&mut info) } == 0 || info.hProcess.is_null() {
            return Err(
                "Windows did not run the change: administrator approval was not given.".into(),
            );
        }
        // SAFETY: SEE_MASK_NOCLOSEPROCESS hands the new process's handle to this scope.
        let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
        // SAFETY: a live process handle, waited on for a bounded time.
        if unsafe { WaitForSingleObject(process.as_raw_handle(), ELEVATED_WAIT_MS) }
            != WAIT_OBJECT_0
        {
            return Err("The change did not finish in time; check Settings again.".into());
        }
        let mut code = 1;
        // SAFETY: the process has exited and the handle is live.
        if unsafe { GetExitCodeProcess(process.as_raw_handle(), &mut code) } == 0 || code != 0 {
            return Err("Windows did not change Task Manager's entry.".into());
        }
        Ok(())
    }

    /// Ask for administrator approval and make the helper beside `launcher` start instead of
    /// Task Manager.
    pub fn replace_task_manager(launcher: &Path) -> Result<(), String> {
        elevated(&helper_path(launcher), REPLACE_FLAG)
    }

    /// Ask for administrator approval and give Task Manager back, if Heresia's entry is there.
    pub fn restore_task_manager(launcher: &Path) -> Result<(), String> {
        if !task_manager_replaced() {
            return Ok(());
        }
        elevated(&helper_path(launcher), RESTORE_FLAG)
    }

    /// In the approved helper: write the entry for this very program. An entry another program
    /// wrote is not replaced.
    pub fn write_task_manager_entry() -> Result<(), String> {
        if string_value(HKEY_LOCAL_MACHINE, TASK_MANAGER_KEY, DEBUGGER)
            .is_some_and(|value| !is_task_manager_command(&value))
        {
            return Err("Another program already replaces Task Manager.".into());
        }
        let helper = std::env::current_exe().map_err(|_| "The helper could not find itself.")?;
        let command = wide(&task_manager_command(&helper));
        let (key, name) = (wide(TASK_MANAGER_KEY), wide(DEBUGGER));
        // SAFETY: the names and data are NUL-terminated UTF-16 and the size counts the NUL.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_LOCAL_MACHINE,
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
            Err("Windows did not keep the entry.".into())
        }
    }

    /// In the approved helper: remove the entry, only if it is Heresia's.
    pub fn delete_task_manager_entry() -> Result<(), String> {
        if !task_manager_replaced() {
            return Ok(());
        }
        let (key, name) = (wide(TASK_MANAGER_KEY), wide(DEBUGGER));
        // SAFETY: both names are NUL-terminated.
        match unsafe { RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), name.as_ptr()) } {
            0 => Ok(()),
            code if code == ERROR_FILE_NOT_FOUND => Ok(()),
            _ => Err("Windows did not remove the entry.".into()),
        }
    }

    /// Started in Task Manager's place: raise or start Heresia for the default profile of the
    /// person who pressed the key, then exit.
    pub fn open_as_task_manager() -> Result<(), String> {
        let profile = crate::config::default_path()?;
        if crate::activation::raise_running(&profile).unwrap_or(false) {
            return Ok(());
        }
        let window = helper_window_program().ok_or("Heresia could not be found.")?;
        // No profile argument: the window opens the default profile of the person who pressed it.
        std::process::Command::new(window)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map(drop)
            .map_err(|_| "Heresia could not be started.".into())
    }

    /// Whether the `Run` value starts this helper for this profile.
    pub fn registered(launcher: &Path, profile: &Path) -> bool {
        run_value().is_some_and(|value| value == run_command(&helper_path(launcher), profile))
    }

    /// What Settings shows: Task Manager's place when Open Heresia is Ctrl+Shift+Esc, otherwise
    /// whether the sign-in helper is registered and the key it would hold.
    pub fn status(launcher: Option<&Path>, profile: &Path) -> Status {
        let config = Config::load(profile);
        if config.as_ref().is_ok_and(wants_task_manager_key) {
            return task_manager_status(launcher, task_manager_replaced());
        }
        let registered = launcher.is_some_and(|launcher| registered(launcher, profile));
        let chosen = config.and_then(|config| open_stroke(&config));
        let chord = chosen.as_ref().ok().map(keybinds::format);
        status_text(
            launcher,
            chord.as_deref(),
            registered,
            chosen.as_ref().err().map(String::as_str),
        )
    }

    /// Write the `Run` value and start the helper now, after checking the key Windows would get.
    pub fn register(launcher: &Path, profile: &Path) -> Result<(), String> {
        open_stroke(&Config::load(profile)?)?;
        let helper = helper_path(launcher);
        if !helper.is_file() {
            return Err("The helper heresia-open-key is not installed beside Heresia.".into());
        }
        let command = wide(&run_command(&helper, profile));
        let (key, name) = (wide(RUN_KEY), wide(RUN_VALUE));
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
        if status != 0 {
            return Err("Windows did not keep the sign-in entry.".into());
        }
        stop();
        std::process::Command::new(&helper)
            .arg("--config")
            .arg(profile)
            .creation_flags(DETACHED_PROCESS | CREATE_NO_WINDOW)
            .spawn()
            .map(drop)
            .map_err(|_| "The sign-in entry is kept, but the helper did not start now.".into())
    }

    /// Remove the `Run` value and stop the running helper. Returns whether the value existed.
    pub fn remove() -> Result<bool, String> {
        let (key, name) = (wide(RUN_KEY), wide(RUN_VALUE));
        // SAFETY: both names are NUL-terminated.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
        stop();
        match status {
            0 => Ok(true),
            code if code == ERROR_FILE_NOT_FOUND => Ok(false),
            _ => Err("Windows did not remove the sign-in entry.".into()),
        }
    }

    fn stop() {
        let name = wide(QUIT);
        // SAFETY: the name is NUL-terminated; only the right to signal is requested.
        let raw = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr()) };
        if !raw.is_null() {
            // SAFETY: the handle was just opened and is owned here.
            let event = unsafe { OwnedHandle::from_raw_handle(raw) };
            // SAFETY: the event is live and carries EVENT_MODIFY_STATE.
            unsafe { SetEvent(event.as_raw_handle()) };
        }
    }

    /// The helper: hold the Open Heresia key until signed out or asked to stop.
    pub fn serve(profile: &Path) -> Result<(), String> {
        let mutex_name = wide(MUTEX);
        // SAFETY: the name is NUL-terminated; default security, not initially owned.
        let raw = unsafe { CreateMutexW(std::ptr::null(), 0, mutex_name.as_ptr()) };
        if raw.is_null() {
            return Err("The helper could not start.".into());
        }
        // SAFETY: reads the error of the CreateMutexW call just above.
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        // SAFETY: CreateMutexW returned a live handle that this scope now owns.
        let _single = unsafe { OwnedHandle::from_raw_handle(raw) };
        if already {
            return Ok(());
        }
        let quit_name = wide(QUIT);
        // SAFETY: the name is NUL-terminated; a manual-reset event, not signaled.
        let raw = unsafe { CreateEventW(std::ptr::null(), 1, 0, quit_name.as_ptr()) };
        if raw.is_null() {
            return Err("The helper could not start.".into());
        }
        // SAFETY: CreateEventW returned a live handle that this scope now owns.
        let quit = unsafe { OwnedHandle::from_raw_handle(raw) };
        let stroke = open_stroke(&Config::load(profile)?)?;
        let key = keybinds::windows_virtual_key(stroke.key).ok_or("No Windows key code.")?;
        let held = stroke.modifiers;
        let modifiers = (if held.ctrl { MOD_CONTROL } else { 0 })
            | (if held.alt { MOD_ALT } else { 0 })
            | (if held.shift { MOD_SHIFT } else { 0 });
        // SAFETY: a null window registers the key for this thread, whose queue is read below.
        if unsafe { RegisterHotKey(std::ptr::null_mut(), 1, modifiers | MOD_NOREPEAT, key) } == 0 {
            return Err(format!(
                "Windows did not give {} to Heresia: another program owns it.",
                keybinds::format(&stroke)
            ));
        }
        let window = helper_window_program();
        let mut started: Option<std::process::Child> = None;
        let handles = [quit.as_raw_handle()];
        loop {
            // SAFETY: one live handle; wakes for the quit event or a hotkey message.
            let woke =
                unsafe { MsgWaitForMultipleObjects(1, handles.as_ptr(), 0, INFINITE, QS_HOTKEY) };
            if woke == WAIT_OBJECT_0 {
                break;
            }
            if woke != WAIT_OBJECT_0 + 1 {
                break;
            }
            let mut message = MSG::default();
            // SAFETY: the buffer is live; a null window reads this thread's queue.
            while unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0
            {
                if message.message == WM_QUIT {
                    // SAFETY: registered by this thread above.
                    unsafe { UnregisterHotKey(std::ptr::null_mut(), 1) };
                    return Ok(());
                }
                if message.message == WM_HOTKEY {
                    open(profile, window.as_deref(), &mut started);
                }
            }
        }
        // SAFETY: registered by this thread above.
        unsafe { UnregisterHotKey(std::ptr::null_mut(), 1) };
        Ok(())
    }

    /// The window program beside the helper.
    fn helper_window_program() -> Option<PathBuf> {
        let helper = std::env::current_exe().ok()?;
        Some(helper.with_file_name(format!("heresia-ui{}", std::env::consts::EXE_SUFFIX)))
    }

    /// Raise the running window, or start one for this profile without a console. A window this
    /// helper started that is still running but not yet listening is starting: a second press
    /// within that time does not start another one.
    fn open(profile: &Path, window: Option<&Path>, started: &mut Option<std::process::Child>) {
        if crate::activation::raise_running(profile).unwrap_or(false) {
            return;
        }
        if started
            .as_mut()
            .is_some_and(|child| child.try_wait().is_ok_and(|exited| exited.is_none()))
        {
            return;
        }
        if let Some(window) = window {
            *started = std::process::Command::new(window)
                .arg("--config")
                .arg(profile)
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(open: &[&str]) -> Config {
        let mut config = Config::default();
        config.keybinds.insert(
            Command::Open.id().into(),
            keybinds::BindingOverride::Multiple(open.iter().map(|text| (*text).into()).collect()),
        );
        config
    }

    #[test]
    fn task_managers_entry_is_recognized_only_as_heresias_own() {
        let command =
            task_manager_command(Path::new(r"C:\Program Files\Heresia\heresia-open-key.exe"));
        assert_eq!(
            command,
            r#""C:\Program Files\Heresia\heresia-open-key.exe" --task-manager"#
        );
        assert!(is_task_manager_command(&command));
        for foreign in [
            r#""C:\Tools\procexp64.exe""#,
            r#""C:\Tools\procexp64.exe" --task-manager"#,
            r#""C:\H\heresia-open-key.exe" --task-manager --config x"#,
            r#"C:\H\heresia-open-key.exe --task-manager"#,
            "",
        ] {
            assert!(!is_task_manager_command(foreign), "{foreign}");
        }
    }

    #[test]
    fn ctrl_shift_esc_offers_task_managers_place_instead_of_the_helper() {
        assert!(wants_task_manager_key(&Config::default()));
        assert!(!wants_task_manager_key(&config(&[
            "Ctrl+Alt+H",
            "Ctrl+Shift+Escape"
        ])));
        let offered = task_manager_status(Some(Path::new("/x/heresia")), false);
        assert_eq!(offered.replaceable.as_deref(), Some("Task Manager"));
        assert!(!offered.registered && offered.conflict.is_none());
        let replaced = task_manager_status(Some(Path::new("/x/heresia")), true);
        assert!(replaced.registered && replaced.replaceable.is_none());
        assert!(replaced.note.contains("instead of Task Manager"));
    }

    #[test]
    fn task_managers_key_is_never_asked_for_and_says_why() {
        let error = open_stroke(&Config::default()).unwrap_err();
        assert!(error.contains("Task Manager"), "{error}");
        assert!(
            open_stroke(&config(&["Super+H"]))
                .unwrap_err()
                .contains("Windows key")
        );
    }

    #[test]
    fn the_first_key_windows_can_register_is_the_helpers() {
        let stroke = open_stroke(&config(&["Ctrl+Shift+Escape", "Ctrl+Alt+H"])).unwrap();
        assert_eq!(stroke, keybinds::parse("Ctrl+Alt+H").unwrap());
        assert_eq!(
            keybinds::windows_virtual_key(stroke.key),
            Some(u32::from(b'H'))
        );
    }

    #[test]
    fn the_sign_in_command_names_the_helper_and_its_profile() {
        let helper = helper_path(Path::new("/opt/heresia/heresia"));
        assert_eq!(
            helper,
            Path::new("/opt/heresia").join(format!("{HELPER}{}", std::env::consts::EXE_SUFFIX))
        );
        assert_eq!(
            run_command(
                Path::new(r"C:\H\heresia-open-key.exe"),
                Path::new(r"C:\Users\a b\settings.toml")
            ),
            r#""C:\H\heresia-open-key.exe" --config "C:\Users\a b\settings.toml""#
        );
    }

    #[test]
    fn settings_says_what_windows_holds() {
        let refused = status_text(
            None,
            Some("Ctrl+Shift+Escape"),
            false,
            reserved(&keybinds::parse("Ctrl+Shift+Escape").unwrap()),
        );
        assert!(refused.conflict.unwrap().contains("Task Manager") && !refused.registered);
        assert!(refused.note.starts_with("Not registered."));
        let held = status_text(
            Some(Path::new("/x/heresia")),
            Some("Ctrl+Alt+H"),
            true,
            None,
        );
        assert!(held.registered && held.note.starts_with("Ctrl+Alt+H opens Heresia"));
        assert_eq!(held.launcher.unwrap().file_stem().unwrap(), HELPER);
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    /// `HERESIA_OPEN_KEY_LAUNCHER` names a launcher with `heresia-open-key.exe` beside it and a
    /// `settings.toml` whose Open Heresia key Windows can register.
    #[test]
    #[ignore = "writes the current user's Run key and starts the helper; run on a disposable Windows guest"]
    fn the_sign_in_entry_is_written_read_back_and_removed() {
        let launcher = PathBuf::from(std::env::var_os("HERESIA_OPEN_KEY_LAUNCHER").unwrap());
        let profile = launcher.with_file_name("settings.toml");
        assert!(!registered(&launcher, &profile));
        register(&launcher, &profile).unwrap();
        assert!(registered(&launcher, &profile));
        assert!(status(Some(&launcher), &profile).registered);
        assert!(remove().unwrap());
        assert!(!registered(&launcher, &profile));
        assert!(!remove().unwrap(), "nothing left to remove");
    }
}
