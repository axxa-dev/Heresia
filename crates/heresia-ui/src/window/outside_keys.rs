//! Keys that work while the window is not in front, and the desktop shortcut that opens Heresia while it is not
//! running.
//!
//! While the window is in front, the window's own key handler runs a command. This module adds the second source
//! the desktop offers: on Linux the GlobalShortcuts portal session the running window owns (the desktop shows its
//! own approval dialog, may give another key where one is taken, and reports the press); on Windows a registered
//! hotkey. Both feed the same command path, which deduplicates one press ([`crate::app::shortcuts`]). Settings has
//! one switch, off by default.
//!
//! The desktop shortcut ("Open Heresia" on Ctrl+Shift+Escape) is a different mechanism: a GNOME custom keybinding
//! runs the launcher, so it also works when Heresia is not running at all. It is written only when the person
//! presses its button in Settings.
//!
//! The window picker for GNOME is the third: the piece of GNOME Shell that says whose window was pressed
//! ([`heresia_app::shell_picker`]), read at startup and written only from its buttons in Settings.
use super::{Window, confirmation};
use crate::keybinds::{self, Command, Stroke};
use crate::locale::{t, tr};
use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, TryRecvError},
};
use xen::WindowCommand;

#[cfg(target_os = "linux")]
use super::APPLICATION_ID;

/// Everything this module owns for one window: the desktop key session, the desktop shortcut worker and, on
/// Windows, the activation event.
pub(super) struct Keys {
    /// The answer of the desktop shortcut worker still on its way.
    desktop: Option<Receiver<DesktopReply>>,
    /// The answer of the window picker worker still on its way.
    picker: Option<Receiver<PickerReply>>,
    #[cfg(target_os = "linux")]
    portal: Option<portal::Portal>,
    #[cfg(windows)]
    hotkeys: Option<win_keys::Hotkeys>,
    #[cfg(windows)]
    activation: Option<heresia_app::activation::Listener>,
    /// The profile the Windows sign-in helper serves.
    #[cfg(windows)]
    profile: PathBuf,
    /// The keys last handed to the desktop, so an unchanged list is not asked for again.
    registered: Option<Vec<(Command, Stroke)>>,
    wake: heresia_plugins::service::Wake,
}

impl Keys {
    /// `demo` windows have no real profile and register nothing.
    pub(super) fn new(demo: bool, profile: PathBuf, wake: heresia_plugins::service::Wake) -> Self {
        #[cfg(windows)]
        let activation = (!demo)
            .then(|| heresia_app::activation::Listener::start(&profile, wake.clone()))
            .flatten();
        #[cfg(not(windows))]
        let _ = (demo, profile);
        Self {
            desktop: None,
            picker: None,
            #[cfg(target_os = "linux")]
            portal: None,
            #[cfg(windows)]
            hotkeys: None,
            #[cfg(windows)]
            activation,
            #[cfg(windows)]
            profile,
            registered: None,
            wake,
        }
    }
}

enum DesktopReply {
    Status(heresia_app::desktop_shortcut::Status),
    Failed(String),
}

type PickerReply = Result<heresia_app::shell_picker::Status, String>;

#[derive(Clone, Copy)]
pub(super) enum PickerAction {
    Query,
    Add,
    Remove,
}

#[derive(Clone, Copy)]
pub(super) enum DesktopAction {
    Query,
    Register,
    /// Take the key from another custom shortcut that holds it, after the person asked for it.
    Replace,
    Remove,
}

impl Window {
    /// Ask the desktop about its shortcut, register Heresia's entry or remove it. The `gsettings` work runs on a
    /// thread of its own; its answer arrives in [`Self::keys_tick`].
    pub(super) fn desktop_keys(&mut self, action: DesktopAction) {
        let chord = self
            .app
            .keymap()
            .and_then(|map| map.bindings(Command::Open).first().copied())
            .as_ref()
            .and_then(keybinds::accelerator);
        let launcher = heresia_app::desktop_shortcut::launcher();
        self.app.shortcuts.outside.desktop_pending = true;
        self.app.shortcuts.outside.desktop_error = None;
        let (send, receive) = std::sync::mpsc::channel();
        self.keys.desktop = Some(receive);
        let wake = self.keys.wake.clone();
        #[cfg(windows)]
        let profile = self.keys.profile.clone();
        let spawned = std::thread::Builder::new()
            .name("heresia-desktop-keys".into())
            .spawn(move || {
                #[cfg(windows)]
                let outcome = {
                    let _ = &chord;
                    windows_desktop_keys(action, launcher.as_deref(), &profile)
                };
                #[cfg(not(windows))]
                let outcome = gsettings_desktop_keys(action, launcher.as_deref(), chord.as_deref());
                let _ = send.send(outcome.unwrap_or_else(DesktopReply::Failed));
                wake();
            });
        if spawned.is_err() {
            self.keys.desktop = None;
            self.app.shortcuts.outside.desktop_pending = false;
            self.app.shortcuts.outside.desktop_error =
                Some(t!("Could not start the desktop shortcut worker.").into());
        }
    }

    /// Ask GNOME about the piece of its shell that lets every window be picked, add it or take it out. Nothing is
    /// asked on a desktop that does not take it. The work runs on a thread of its own; its answer arrives in
    /// [`Self::keys_tick`].
    pub(super) fn shell_picker(&mut self, action: PickerAction) {
        use heresia_app::shell_picker as piece;
        let offer = piece::offer();
        self.app.shortcuts.outside.picker_offer = offer;
        if offer != piece::Offer::Here {
            return;
        }
        let Some(extensions) = piece::extensions_directory() else {
            self.app.shortcuts.outside.picker_error =
                Some(t!("There is no user data directory for GNOME's extensions.").into());
            return;
        };
        self.app.shortcuts.outside.picker_pending = true;
        self.app.shortcuts.outside.picker_error = None;
        let (send, receive) = std::sync::mpsc::channel();
        self.keys.picker = Some(receive);
        let wake = self.keys.wake.clone();
        let spawned = std::thread::Builder::new()
            .name("heresia-shell-picker".into())
            .spawn(move || {
                let loaded = heresia_core::window_target::helper_present();
                let runner = heresia_app::desktop_shortcut::Gsettings;
                let outcome = match action {
                    PickerAction::Query => piece::query(&runner, &extensions, loaded),
                    PickerAction::Add => piece::add(&runner, &extensions, loaded),
                    PickerAction::Remove => piece::remove(
                        &runner,
                        &extensions,
                        heresia_core::window_target::helper_present,
                    ),
                };
                let _ = send.send(outcome);
                wake();
            });
        if spawned.is_err() {
            self.keys.picker = None;
            self.app.shortcuts.outside.picker_pending = false;
            self.app.shortcuts.outside.picker_error =
                Some(t!("Could not start the window picker worker.").into());
        }
    }

    fn drain_picker_replies(&mut self) {
        let Some(receiver) = &self.keys.picker else {
            return;
        };
        let reply = match receiver.try_recv() {
            Ok(reply) => reply,
            Err(TryRecvError::Empty) => return,
            // A worker that ended without an answer must not leave Settings saying "reading…".
            Err(TryRecvError::Disconnected) => {
                Err(t!("The window picker worker stopped before answering.").into())
            }
        };
        self.keys.picker = None;
        let outside = &mut self.app.shortcuts.outside;
        outside.picker_pending = false;
        match reply {
            Ok(status) => {
                outside.picker_error = None;
                outside.picker = Some(status);
            }
            Err(error) => outside.picker_error = Some(error),
        }
    }

    /// Every update of the window: take what the desktop reported and keep its registration in step with the
    /// switch and the keys. Cheap while nothing changed: no portal call, no thread, only a comparison of the short
    /// key list.
    pub(super) fn keys_tick(&mut self) {
        #[cfg(windows)]
        if self
            .keys
            .activation
            .as_ref()
            .is_some_and(heresia_app::activation::Listener::take)
        {
            self.raise_window();
        }
        self.drain_desktop_replies();
        self.drain_picker_replies();
        #[cfg(any(target_os = "linux", windows))]
        let mut notes = Vec::new();
        #[cfg(not(any(target_os = "linux", windows)))]
        let mut notes: Vec<String> = Vec::new();
        #[cfg(any(target_os = "linux", windows))]
        let mut pressed = Vec::new();
        #[cfg(not(any(target_os = "linux", windows)))]
        let pressed: Vec<Command> = Vec::new();
        #[cfg(target_os = "linux")]
        if let Some(portal) = &self.keys.portal {
            while let Some(note) = portal.event() {
                notes.push(note);
            }
            while let Some(command) = portal.pressed() {
                pressed.push(command);
            }
        }
        #[cfg(windows)]
        if let Some(hotkeys) = &self.keys.hotkeys {
            while let Some(note) = hotkeys.event() {
                notes.push(note);
            }
            while let Some(command) = hotkeys.pressed() {
                pressed.push(command);
            }
        }
        if let Some(note) = notes.pop() {
            self.app.shortcuts.outside.note = Some(note);
        }
        for command in pressed {
            self.run_outside_command(command);
        }
        self.sync_outside_keys();
    }

    fn drain_desktop_replies(&mut self) {
        let Some(receiver) = &self.keys.desktop else {
            return;
        };
        let replies: Vec<DesktopReply> = receiver.try_iter().collect();
        if replies.is_empty() {
            // A worker that ended without an answer must not leave Settings saying "reading…".
            if matches!(receiver.try_recv(), Err(TryRecvError::Disconnected)) {
                self.keys.desktop = None;
                let outside = &mut self.app.shortcuts.outside;
                outside.desktop_pending = false;
                outside.desktop_error =
                    Some(t!("The desktop shortcut worker stopped before answering.").into());
            }
            return;
        }
        self.keys.desktop = None;
        let outside = &mut self.app.shortcuts.outside;
        outside.desktop_pending = false;
        for reply in replies {
            match reply {
                DesktopReply::Status(status) => {
                    outside.desktop_queried = true;
                    outside.desktop_error = None;
                    outside.desktop = Some(status);
                }
                DesktopReply::Failed(error) => outside.desktop_error = Some(error),
            }
        }
    }

    /// Run a command the desktop reported, through the same guards and the same path as a press in the window.
    /// One press is run once by the shared deduplication in `run_command_from`.
    pub(super) fn run_outside_command(&mut self, command: Command) {
        if self.app.demo
            || self.app.recording_shortcut.is_some()
            || confirmation::showing(&self.app)
        {
            return;
        }
        if command == Command::Open {
            self.raise_window();
            return;
        }
        let in_front = self.ui.focused;
        self.dispatch(|app, ui| app.run_command_from(ui, command, in_front));
    }

    /// Ask the desktop to bring the window forward. X11 and Windows do; a Wayland compositor decides by itself and
    /// may only mark the window, since a key the desktop runs brings no activation token with it.
    pub(super) fn raise_window(&mut self) {
        self.ui.command(WindowCommand::Focus);
    }

    /// Stop asking, or ask again, when the switch or the keys changed.
    fn sync_outside_keys(&mut self) {
        if self.app.demo {
            return;
        }
        let outside = &self.app.shortcuts.outside;
        let desktop_known = outside.desktop_queried || outside.desktop_error.is_some();
        // The desktop shortcut already starts Heresia from Ctrl+Shift+Escape; asking the desktop's own key
        // session for it too would make the two compete for one key.
        let skip_open = outside
            .desktop
            .as_ref()
            .is_some_and(|status| status.registered);
        let wanted: Vec<(Command, Stroke)> = if self.app.config.bindings_outside && desktop_known {
            let overrides = self.app.config.keybinds.clone();
            self.app
                .keymap()
                .map(|map| offered(&overrides, map, skip_open))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if self.keys.registered.as_ref() == Some(&wanted) {
            return;
        }
        self.keys.registered = Some(wanted.clone());
        if wanted.is_empty() {
            #[cfg(target_os = "linux")]
            {
                self.keys.portal = None;
            }
            #[cfg(windows)]
            {
                self.keys.hotkeys = None;
            }
            return;
        }
        #[cfg(target_os = "linux")]
        {
            if self.keys.portal.is_none() {
                self.keys.portal = portal::Portal::start(self.keys.wake.clone());
            }
            match &self.keys.portal {
                Some(portal) => portal.ask(&wanted),
                None => {
                    self.app.shortcuts.outside.note =
                        Some(t!("The desktop does not offer global keys here.").into());
                }
            }
        }
        #[cfg(windows)]
        {
            self.keys.hotkeys = None;
            self.keys.hotkeys = win_keys::Hotkeys::start(&wanted, self.keys.wake.clone());
            if self.keys.hotkeys.is_none() {
                self.app.shortcuts.outside.note =
                    Some(t!("Windows did not accept these keys.").into());
            }
        }
    }
}

/// The commands to offer to the desktop: [`keybinds::outside_strokes`], less Open Heresia while the desktop
/// shortcut already starts it.
fn offered(
    overrides: &keybinds::Overrides,
    map: &keybinds::Keymap,
    skip_open: bool,
) -> Vec<(Command, Stroke)> {
    keybinds::outside_strokes(overrides, map)
        .into_iter()
        .filter(|(command, _)| !(skip_open && *command == Command::Open))
        .collect()
}

/// The GNOME side of the desktop shortcut card: its custom keybinding, read and written through `gsettings`.
#[cfg(not(windows))]
fn gsettings_desktop_keys(
    action: DesktopAction,
    launcher: Option<&std::path::Path>,
    chord: Option<&str>,
) -> Result<DesktopReply, String> {
    use heresia_app::desktop_shortcut as shortcut;
    const MISSING: &str =
        languages::title!("Heresia has no launcher or no Open Heresia shortcut to register.");
    let runner = shortcut::Gsettings;
    let status = match action {
        DesktopAction::Query => shortcut::query(&runner, launcher, chord)?,
        DesktopAction::Register => match (launcher, chord) {
            (Some(launcher), Some(chord)) => shortcut::register(&runner, launcher, chord)?,
            _ => return Err(tr(MISSING).into()),
        },
        DesktopAction::Replace => match (launcher, chord) {
            (Some(launcher), Some(chord)) => shortcut::replace(&runner, launcher, chord)?,
            _ => return Err(tr(MISSING).into()),
        },
        DesktopAction::Remove => {
            shortcut::remove(&runner)?;
            shortcut::query(&runner, launcher, chord)?
        }
    };
    Ok(DesktopReply::Status(status))
}

#[cfg(target_os = "linux")]
mod portal {
    //! The desktop's GlobalShortcuts session. It runs on a thread of its own: a desktop that is slow to answer the
    //! approval dialog never holds the window.
    use super::*;
    use ashpd::desktop::{
        CreateSessionOptions, Session,
        global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut},
    };
    use futures_lite::StreamExt;
    use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

    /// One key asked of the desktop: the command it runs, the id the desktop reports, the trigger and the words
    /// its dialog shows.
    struct Asked {
        command: Command,
        id: String,
        trigger: String,
        words: &'static str,
    }

    pub(super) struct Portal {
        orders: async_channel::Sender<Vec<Asked>>,
        pressed: Receiver<Command>,
        notes: Receiver<String>,
    }

    impl Portal {
        pub(super) fn start(wake: heresia_plugins::service::Wake) -> Option<Self> {
            let (orders, order_rx) = async_channel::bounded(2);
            let (pressed_tx, pressed) = sync_channel(8);
            let (notes_tx, notes) = sync_channel(8);
            std::thread::Builder::new()
                .name("heresia-outside-keys".into())
                .spawn(move || {
                    let outcome = async_io::block_on(run(
                        order_rx,
                        pressed_tx,
                        notes_tx.clone(),
                        wake.clone(),
                    ));
                    if let Err(error) = outcome {
                        let _ = notes_tx.try_send(t!(
                            "The desktop did not offer its keys: {error}",
                            error = error
                        ));
                        wake();
                    }
                })
                .ok()?;
            Some(Self {
                orders,
                pressed,
                notes,
            })
        }

        /// The keys to ask for now; the ones asked before and missing here are given back.
        pub(super) fn ask(&self, keys: &[(Command, Stroke)]) {
            let asked: Vec<Asked> = keys
                .iter()
                .enumerate()
                .map(|(index, (command, stroke))| Asked {
                    command: *command,
                    id: format!("{}#{index}", command.id()),
                    trigger: keybinds::trigger(stroke).unwrap_or_default(),
                    words: tr(command.label()),
                })
                .collect();
            let _ = self.orders.try_send(asked);
        }

        pub(super) fn pressed(&self) -> Option<Command> {
            self.pressed.try_recv().ok()
        }

        pub(super) fn event(&self) -> Option<String> {
            self.notes.try_recv().ok()
        }
    }

    enum Step {
        Order(Option<Vec<Asked>>),
        Press(Option<ashpd::desktop::global_shortcuts::Activated>),
    }

    fn same(left: &[Asked], right: &[Asked]) -> bool {
        left.len() == right.len()
            && left
                .iter()
                .zip(right)
                .all(|(left, right)| left.id == right.id && left.trigger == right.trigger)
    }

    async fn run(
        orders: async_channel::Receiver<Vec<Asked>>,
        pressed: SyncSender<Command>,
        notes: SyncSender<String>,
        wake: heresia_plugins::service::Wake,
    ) -> Result<(), ashpd::Error> {
        // Outside a sandbox the portal knows a program by the id its window and desktop entry carry; without it
        // the desktop cannot name who asks for the keys.
        if let Ok(id) = APPLICATION_ID.parse() {
            let _ = ashpd::register_host_app(id).await;
        }
        let shortcuts_portal = GlobalShortcuts::new().await?;
        let mut activated = shortcuts_portal.receive_activated().await?;
        let mut session: Option<Session<GlobalShortcuts>> = None;
        let mut asked: Vec<Asked> = Vec::new();
        loop {
            let step = futures_lite::future::race(
                async { Step::Order(orders.recv().await.ok()) },
                async { Step::Press(activated.next().await) },
            )
            .await;
            match step {
                Step::Order(None) | Step::Press(None) => break,
                Step::Order(Some(keys)) => {
                    if same(&keys, &asked) {
                        continue;
                    }
                    // A new session for each list: the desktop is asked for exactly these keys and approves again
                    // only what is new; the old session's keys stop working now.
                    if let Some(old) = session.take() {
                        let _ = old.close().await;
                    }
                    asked = keys;
                    if asked.is_empty() {
                        continue;
                    }
                    let new = shortcuts_portal
                        .create_session(CreateSessionOptions::default())
                        .await?;
                    let new_shortcuts: Vec<NewShortcut> = asked
                        .iter()
                        .map(|asked| {
                            NewShortcut::new(asked.id.as_str(), asked.words)
                                .preferred_trigger(asked.trigger.as_str())
                        })
                        .collect();
                    let note = match shortcuts_portal
                        .bind_shortcuts(&new, &new_shortcuts, None, BindShortcutsOptions::default())
                        .await
                        .and_then(|request| request.response())
                    {
                        Ok(bound) => {
                            let bound = bound.shortcuts();
                            let descriptions: Vec<String> = bound
                                .iter()
                                .map(|shortcut| shortcut.trigger_description().to_owned())
                                .collect();
                            let missing: Vec<&str> = asked
                                .iter()
                                .filter(|asked| {
                                    !bound.iter().any(|shortcut| shortcut.id() == asked.id)
                                })
                                .map(|asked| asked.words)
                                .collect();
                            if missing.is_empty() {
                                t!(
                                    "The desktop accepted every key: {value}.",
                                    value = descriptions.join(", ")
                                )
                            } else {
                                t!(
                                    "The desktop did not accept: {value}. It keeps: {value2}.",
                                    value = missing.join(", "),
                                    value2 = descriptions.join(", ")
                                )
                            }
                        }
                        Err(error) => t!(
                            "The desktop did not bind these keys: {error}",
                            error = error
                        ),
                    };
                    let _ = notes.try_send(note);
                    wake();
                    session = Some(new);
                }
                Step::Press(Some(press)) => {
                    if session.is_none() {
                        continue;
                    }
                    let Some(asked) = asked.iter().find(|asked| asked.id == press.shortcut_id())
                    else {
                        continue;
                    };
                    let _ = pressed.try_send(asked.command);
                    wake();
                }
            }
        }
        if let Some(old) = session {
            let _ = old.close().await;
        }
        Ok(())
    }
}

/// The Windows side of the desktop shortcut card: the sign-in helper's `Run` value.
#[cfg(windows)]
fn windows_desktop_keys(
    action: DesktopAction,
    launcher: Option<&std::path::Path>,
    profile: &std::path::Path,
) -> Result<DesktopReply, String> {
    match action {
        DesktopAction::Query => {}
        DesktopAction::Register => {
            let launcher =
                launcher.ok_or(t!("Heresia could not find its own launcher program."))?;
            heresia_app::open_key::register(launcher, profile)?;
        }
        DesktopAction::Remove => {
            if let Some(launcher) = launcher {
                heresia_app::open_key::restore_task_manager(launcher)?;
            }
            heresia_app::open_key::remove()?;
        }
        DesktopAction::Replace => {
            let launcher =
                launcher.ok_or(t!("Heresia could not find its own launcher program."))?;
            heresia_app::open_key::replace_task_manager(launcher)?;
        }
    }
    Ok(DesktopReply::Status(heresia_app::open_key::status(
        launcher, profile,
    )))
}

#[cfg(windows)]
mod win_keys {
    //! Hotkeys registered with Windows while the window runs. The registration belongs to the thread that made
    //! it, and Windows posts `WM_HOTKEY` to that thread's queue, so both live here.
    use super::*;
    use std::sync::mpsc::{self, Receiver};
    use windows_sys::Win32::{
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::KeyboardAndMouse::{
                MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey,
                UnregisterHotKey,
            },
            WindowsAndMessaging::{
                GetMessageW, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, WM_HOTKEY, WM_QUIT,
            },
        },
    };

    pub(super) struct Hotkeys {
        thread_id: u32,
        pressed: Receiver<Command>,
        notes: Receiver<String>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Hotkeys {
        pub(super) fn start(
            keys: &[(Command, Stroke)],
            wake: heresia_plugins::service::Wake,
        ) -> Option<Self> {
            let (pressed_tx, pressed) = mpsc::sync_channel(8);
            let (notes_tx, notes) = mpsc::sync_channel(8);
            let (ready_tx, ready_rx) = mpsc::channel::<u32>();
            let keys: Vec<(Command, Stroke)> = keys.to_vec();
            let thread = std::thread::Builder::new()
                .name("heresia-outside-keys".into())
                .spawn(move || {
                    // SAFETY: GetCurrentThreadId takes no arguments and reports the calling thread.
                    let thread_id = unsafe { GetCurrentThreadId() };
                    let mut registered = Vec::<(i32, Command)>::new();
                    for (index, (command, stroke)) in keys.iter().enumerate() {
                        let id = i32::try_from(index).unwrap_or(i32::MAX - 1) + 1;
                        let Some(key) = keybinds::windows_virtual_key(stroke.key) else {
                            let _ = notes_tx.try_send(t!("Windows cannot register {stroke}.", stroke = keybinds::format(stroke)));
                            continue;
                        };
                        if stroke.modifiers.super_key {
                            let _ = notes_tx.try_send(t!("Windows keeps the Windows key for itself: {stroke}.", stroke = keybinds::format(stroke)));
                            continue;
                        }
                        // SAFETY: a null window registers the hotkey for this thread's queue, which is the queue the
                        // message loop below reads; the id is unique per key and the modifiers and virtual-key code
                        // are documented constants.
                        let accepted = unsafe {
                            RegisterHotKey(
                                std::ptr::null_mut(),
                                id,
                                modifiers(stroke) | MOD_NOREPEAT,
                                key,
                            )
                        } != 0;
                        if accepted {
                            registered.push((id, *command));
                        } else {
                            let _ = notes_tx.try_send(t!("Windows did not accept {stroke} ({command}): another program owns it.", stroke = keybinds::format(stroke), command = tr(command.label())));
                        }
                    }
                    let mut message = MSG::default();
                    // SAFETY: the buffer is live. Peeking creates the thread queue before we publish its id, so Drop
                    // can always post WM_QUIT, even with no accepted key.
                    unsafe { PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_NOREMOVE) };
                    if ready_tx.send(thread_id).is_ok() {
                        wake();
                        // SAFETY: the buffer is live and a null window reads this thread's queue.
                        while unsafe { GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) } > 0 {
                            if message.message != WM_HOTKEY {
                                continue;
                            }
                            let id = message.wParam as i32;
                            if let Some((_, command)) =
                                registered.iter().find(|(known, _)| *known == id)
                            {
                                let _ = pressed_tx.try_send(*command);
                                wake();
                            }
                        }
                    }
                    for (id, _) in registered {
                        // SAFETY: each id was registered by this thread just above.
                        unsafe { UnregisterHotKey(std::ptr::null_mut(), id) };
                    }
                })
                .ok()?;
            let thread_id = ready_rx
                .recv_timeout(std::time::Duration::from_secs(2))
                .ok()?;
            Some(Self {
                thread_id,
                pressed,
                notes,
                thread: Some(thread),
            })
        }

        pub(super) fn pressed(&self) -> Option<Command> {
            self.pressed.try_recv().ok()
        }

        pub(super) fn event(&self) -> Option<String> {
            self.notes.try_recv().ok()
        }
    }

    impl Drop for Hotkeys {
        fn drop(&mut self) {
            // SAFETY: the thread is the one that registered the queue and it is joined right after.
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn modifiers(stroke: &Stroke) -> u32 {
        let held = stroke.modifiers;
        (if held.ctrl { MOD_CONTROL } else { 0 })
            | (if held.alt { MOD_ALT } else { 0 })
            | (if held.shift { MOD_SHIFT } else { 0 })
            | (if held.super_key { MOD_WIN } else { 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_map() -> keybinds::Keymap {
        keybinds::Keymap::build(&keybinds::Overrides::new()).unwrap()
    }

    #[test]
    fn only_the_keys_meant_for_outside_are_offered_by_default_and_only_with_a_modifier() {
        let map = default_map();
        let default_offer = offered(&keybinds::Overrides::new(), &map, false);
        let pointing = [
            (
                Command::IdentifyWindow,
                keybinds::parse("Ctrl+Alt+I").unwrap(),
            ),
            (
                Command::KillWindow,
                keybinds::parse("Ctrl+Alt+Escape").unwrap(),
            ),
        ];
        assert_eq!(
            default_offer,
            [
                (Command::Open, keybinds::parse("Ctrl+Shift+Escape").unwrap()),
                pointing[0],
                pointing[1],
            ],
            "no saved key for Refresh or Pause, so their in-window keys stay in the window"
        );
        assert_eq!(
            offered(&keybinds::Overrides::new(), &map, true),
            pointing,
            "the desktop shortcut already starts Heresia from its key"
        );
    }

    #[test]
    fn a_saved_key_for_refresh_is_offered_and_a_bare_one_is_not() {
        let overrides = keybinds::Overrides::from([
            (
                "refresh".to_owned(),
                keybinds::BindingOverride::Single("Ctrl+Shift+R".into()),
            ),
            (
                "pause".to_owned(),
                keybinds::BindingOverride::Single("F9".into()),
            ),
        ]);
        let map = keybinds::Keymap::build(&overrides).unwrap();
        let saved_offer = offered(&overrides, &map, false);
        assert!(
            saved_offer.contains(&(Command::Refresh, keybinds::parse("Ctrl+Shift+R").unwrap()))
        );
        assert!(
            !saved_offer
                .iter()
                .any(|(command, _)| *command == Command::Pause),
            "F9 has no modifier and would be taken from every other program"
        );
    }
}
