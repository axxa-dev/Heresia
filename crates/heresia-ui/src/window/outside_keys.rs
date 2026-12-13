//! Keys that work while the window is not in front, and the desktop shortcut that opens Heresia
//! while it is not running.
//!
//! While the window is in front, Freya's own keyboard event runs a command. This module adds the
//! second source the desktop offers: on Linux the GlobalShortcuts portal session the running window
//! owns (the desktop shows its own approval dialog, may give another key where one is taken, and
//! reports the press); on Windows a registered hotkey. Both feed the same command path, which
//! deduplicates one press ([`crate::app::shortcuts`]). Settings has one switch, off by default.
//!
//! The desktop shortcut ("Open Heresia" on Ctrl+Shift+Escape) is a different mechanism: a GNOME
//! custom keybinding runs the launcher, so it also works when Heresia is not running at all. It is
//! written only when the person presses its button in Settings.
use super::*;
use crate::keybinds::{self, Command, Stroke};
use freya_winit::winit::raw_window_handle::HasDisplayHandle;
use std::{
    cell::RefCell,
    path::PathBuf,
    sync::mpsc::{Receiver, TryRecvError},
};

/// The application id the desktop knows this window by. It must be the dotted form: the portal
/// refuses a bare name, and the window, the portal session and the installed desktop entry all use
/// the same id.
pub(crate) const APPLICATION_ID: &str = "io.github.DarkPhilosophy.Heresia";

/// Everything this module owns for one window: the desktop key session, the desktop shortcut worker
/// and, on Windows, the activation event.
pub(crate) struct Keys {
    desktop: RefCell<DesktopWorker>,
    #[cfg(target_os = "linux")]
    portal: RefCell<Option<portal::Portal>>,
    #[cfg(windows)]
    hotkeys: RefCell<Option<win_keys::Hotkeys>>,
    #[cfg(windows)]
    activation: Option<heresia_app::activation::Listener>,
    /// The profile the Windows sign-in helper serves.
    #[cfg(windows)]
    profile: PathBuf,
    /// The keys last handed to the desktop, so an unchanged list is not asked for again.
    registered: RefCell<Option<Vec<(Command, Stroke)>>>,
    #[cfg(any(target_os = "linux", windows))]
    wake: heresia_plugins::service::Wake,
}

impl Keys {
    /// `demo` windows have no real profile and register nothing.
    pub(crate) fn new(demo: bool, profile: PathBuf, wake: heresia_plugins::service::Wake) -> Self {
        #[cfg(windows)]
        let activation = (!demo)
            .then(|| heresia_app::activation::Listener::start(&profile, wake.clone()))
            .flatten();
        #[cfg(not(windows))]
        let _ = (demo, profile);
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = wake;
        Self {
            desktop: RefCell::new(DesktopWorker::default()),
            #[cfg(target_os = "linux")]
            portal: RefCell::new(None),
            #[cfg(windows)]
            hotkeys: RefCell::new(None),
            #[cfg(windows)]
            activation,
            #[cfg(windows)]
            profile,
            registered: RefCell::new(None),
            #[cfg(any(target_os = "linux", windows))]
            wake,
        }
    }
}

#[derive(Default)]
struct DesktopWorker {
    receiver: Option<Receiver<DesktopReply>>,
}

enum DesktopReply {
    Status(heresia_app::desktop_shortcut::Status),
    Failed(String),
}

#[derive(Clone, Copy)]
pub(crate) enum DesktopAction {
    Query,
    Register,
    /// Take the key from another custom shortcut that holds it, after the person asked for it.
    Replace,
    Remove,
}

impl Link {
    /// Read the desktop shortcut state once at startup; nothing is written.
    pub(super) fn start_desktop_query(&self) {
        self.desktop_keys(DesktopAction::Query);
    }

    /// Ask the desktop about its shortcut, register Heresia's entry or remove it. The `gsettings`
    /// work runs on a thread of its own; its answer arrives in [`Self::keys_tick`].
    pub(super) fn desktop_keys(&self, action: DesktopAction) {
        let chord = {
            let mut app = self.0.app.borrow_mut();
            let stroke = app
                .keymap()
                .and_then(|map| map.bindings(Command::Open).first().copied());
            drop(app);
            stroke.as_ref().and_then(keybinds::accelerator)
        };
        let launcher = heresia_app::desktop_shortcut::launcher();
        {
            let mut app = self.0.app.borrow_mut();
            app.shortcuts.outside.desktop_pending = true;
            app.shortcuts.outside.desktop_error = None;
        }
        let (send, receive) = std::sync::mpsc::channel();
        self.0.keys.desktop.borrow_mut().receiver = Some(receive);
        let wake = self.0.wake.clone();
        #[cfg(windows)]
        let profile = self.0.keys.profile.clone();
        let spawned = std::thread::Builder::new()
            .name("heresia-desktop-keys".into())
            .spawn(move || {
                #[cfg(windows)]
                let outcome = {
                    let _ = &chord;
                    windows_desktop_keys(action, launcher.as_deref(), &profile)
                };
                #[cfg(not(windows))]
                let runner = heresia_app::desktop_shortcut::Gsettings;
                #[cfg(not(windows))]
                let outcome = match action {
                    DesktopAction::Query => heresia_app::desktop_shortcut::query(
                        &runner,
                        launcher.as_deref(),
                        chord.as_deref(),
                    )
                    .map(DesktopReply::Status),
                    DesktopAction::Register => match (&launcher, &chord) {
                        (Some(launcher), Some(chord)) => {
                            heresia_app::desktop_shortcut::register(&runner, launcher, chord)
                                .map(DesktopReply::Status)
                        }
                        _ => Err(
                            "Heresia has no launcher or no Open Heresia shortcut to register."
                                .into(),
                        ),
                    },
                    DesktopAction::Replace => match (&launcher, &chord) {
                        (Some(launcher), Some(chord)) => {
                            heresia_app::desktop_shortcut::replace(&runner, launcher, chord)
                                .map(DesktopReply::Status)
                        }
                        _ => Err(
                            "Heresia has no launcher or no Open Heresia shortcut to register."
                                .into(),
                        ),
                    },
                    DesktopAction::Remove => match heresia_app::desktop_shortcut::remove(&runner) {
                        Ok(_) => heresia_app::desktop_shortcut::query(
                            &runner,
                            launcher.as_deref(),
                            chord.as_deref(),
                        )
                        .map(DesktopReply::Status),
                        Err(error) => Err(error),
                    },
                };
                let _ = send.send(outcome.unwrap_or_else(DesktopReply::Failed));
                let _ = wake.try_send(());
            });
        if spawned.is_err() {
            let mut app = self.0.app.borrow_mut();
            app.shortcuts.outside.desktop_pending = false;
            app.shortcuts.outside.desktop_error =
                Some("Could not start the desktop shortcut worker.".into());
        }
        self.request_repaint();
    }

    /// Every wake of the window: take what the desktop reported and keep its registration in step
    /// with the switch and the keys. Cheap while nothing changed: no portal call, no thread, only a
    /// comparison of the short key list.
    pub(super) fn keys_tick(&self) {
        #[cfg(windows)]
        if self
            .0
            .keys
            .activation
            .as_ref()
            .is_some_and(heresia_app::activation::Listener::take)
        {
            self.raise_window();
        }
        self.drain_desktop_replies();
        let mut notes = Vec::new();
        #[cfg(any(target_os = "linux", windows))]
        let mut pressed = Vec::new();
        #[cfg(not(any(target_os = "linux", windows)))]
        let pressed = [];
        #[cfg(target_os = "linux")]
        if let Some(portal) = self.0.keys.portal.borrow().as_ref() {
            while let Some(note) = portal.event() {
                notes.push(note);
            }
            while let Some(command) = portal.pressed() {
                pressed.push(command);
            }
        }
        #[cfg(windows)]
        if let Some(hotkeys) = self.0.keys.hotkeys.borrow().as_ref() {
            while let Some(note) = hotkeys.event() {
                notes.push(note);
            }
            while let Some(command) = hotkeys.pressed() {
                pressed.push(command);
            }
        }
        if let Some(note) = notes.pop() {
            let changed = {
                let mut app = self.0.app.borrow_mut();
                let changed = app.shortcuts.outside.note.as_ref() != Some(&note);
                if changed {
                    app.shortcuts.outside.note = Some(note);
                }
                changed
            };
            if changed {
                self.request_repaint();
            }
        }
        for command in pressed {
            self.run_outside_command(command);
        }
        self.sync_outside_keys();
    }

    fn drain_desktop_replies(&self) {
        let replies: Vec<DesktopReply> = {
            let worker = self.0.keys.desktop.borrow();
            match worker.receiver.as_ref() {
                Some(receiver) => receiver.try_iter().collect(),
                None => return,
            }
        };
        if replies.is_empty() {
            // A worker that ended without an answer must not leave Settings saying "reading…".
            let disconnected = self
                .0
                .keys
                .desktop
                .borrow_mut()
                .receiver
                .as_ref()
                .is_some_and(|receiver| {
                    matches!(receiver.try_recv(), Err(TryRecvError::Disconnected))
                });
            if disconnected {
                self.0.keys.desktop.borrow_mut().receiver = None;
                let mut app = self.0.app.borrow_mut();
                app.shortcuts.outside.desktop_pending = false;
                app.shortcuts.outside.desktop_error =
                    Some("The desktop shortcut worker stopped before answering.".into());
            }
            return;
        }
        {
            let mut app = self.0.app.borrow_mut();
            app.shortcuts.outside.desktop_pending = false;
            for reply in replies {
                match reply {
                    DesktopReply::Status(status) => {
                        app.shortcuts.outside.desktop_queried = true;
                        app.shortcuts.outside.desktop_error = None;
                        app.shortcuts.outside.desktop = Some(status);
                    }
                    DesktopReply::Failed(error) => {
                        app.shortcuts.outside.desktop_error = Some(error);
                    }
                }
            }
        }
        self.0.keys.desktop.borrow_mut().receiver = None;
        self.request_repaint();
    }

    /// Run a command the desktop reported, through the same guards and the same path as a press in
    /// the window. One press is run once by the shared deduplication in `run_command`.
    fn run_outside_command(&self, command: Command) {
        let blocked = {
            let app = self.0.app.borrow();
            app.demo || app.recording_shortcut.is_some() || confirmation::showing(&app)
        };
        if blocked {
            return;
        }
        if command == Command::Open {
            self.raise_window();
            return;
        }
        self.dispatch(|app, ui| app.run_command(ui, command));
    }

    /// Bring the window forward. X11 and Windows can be asked directly. A Wayland client cannot
    /// focus its own window without an activation token, and a key the desktop runs (GNOME's
    /// custom shortcuts) brings none, so a window that is not in front is opened again in place
    /// of the old one, with the same page and size: the compositor focuses a new window. Returns
    /// whether the request could be queued (the window existed).
    pub(super) fn raise_window(&self) -> bool {
        let Some(id) = self.0.window_id.get() else {
            return false;
        };
        let window_id = freya_winit::winit::window::WindowId::from_raw(id);
        let link = self.clone();
        drop(Platform::get().post_callback(move |context| {
            let replaced = context.replace_window(window_id, |window| {
                let wayland = window.display_handle().is_ok_and(|handle| {
                    matches!(
                        handle.as_raw(),
                        freya_winit::winit::raw_window_handle::RawDisplayHandle::Wayland(_)
                    )
                });
                if !wayland {
                    window.set_minimized(false);
                    window.focus_window();
                    return None;
                }
                if window.has_focus() {
                    return None;
                }
                let spec = link.0.window_spec.get()?;
                let size = window
                    .surface_size()
                    .to_logical::<f64>(window.scale_factor());
                link.0.reopening.set(true);
                Some(link.window_config(spec, (size.width, size.height), window.is_maximized()))
            });
            link.0.reopening.set(false);
            if let Some(Err(_)) = replaced {
                // No window is left; stop as a failed start does.
                link.retire_view();
                context.exit();
            }
        }));
        true
    }

    /// Stop asking, or ask again, when the switch or the keys changed.
    fn sync_outside_keys(&self) {
        let (demo, outside, desired) = {
            let mut app = self.0.app.borrow_mut();
            let demo = app.demo;
            let desktop_known = app.shortcuts.outside.desktop_queried
                || app.shortcuts.outside.desktop_error.is_some();
            // The desktop shortcut already starts Heresia from Ctrl+Shift+Escape; asking the
            // desktop's own key session for it too would make the two compete for one key.
            let skip_open = app
                .shortcuts
                .outside
                .desktop
                .as_ref()
                .is_some_and(|status| status.registered);
            let overrides = app.config.keybinds.clone();
            let bindings_outside = app.config.bindings_outside;
            let desired = app
                .keymap()
                .map(|map| offered(&overrides, map, skip_open))
                .unwrap_or_default();
            drop(app);
            (demo, bindings_outside && desktop_known, desired)
        };
        if demo {
            return;
        }
        let wanted: Vec<(Command, Stroke)> = if outside { desired } else { Vec::new() };
        if self.0.keys.registered.borrow().as_ref() == Some(&wanted) {
            return;
        }
        *self.0.keys.registered.borrow_mut() = Some(wanted.clone());
        if wanted.is_empty() {
            #[cfg(target_os = "linux")]
            self.0.keys.portal.borrow_mut().take();
            #[cfg(windows)]
            self.0.keys.hotkeys.borrow_mut().take();
            return;
        }
        #[cfg(target_os = "linux")]
        {
            let mut portal = self.0.keys.portal.borrow_mut();
            if portal.is_none() {
                *portal = portal::Portal::start(self.0.keys.wake.clone());
                if portal.is_none() {
                    self.0.app.borrow_mut().shortcuts.outside.note =
                        Some("The desktop does not offer global keys here.".into());
                    return;
                }
            }
            if let Some(portal) = portal.as_ref() {
                portal.ask(&wanted);
            }
        }
        #[cfg(windows)]
        {
            let mut hotkeys = self.0.keys.hotkeys.borrow_mut();
            *hotkeys = None;
            match win_keys::Hotkeys::start(&wanted, self.0.keys.wake.clone()) {
                Some(started) => *hotkeys = Some(started),
                None => {
                    self.0.app.borrow_mut().shortcuts.outside.note =
                        Some("Windows did not accept these keys.".into());
                }
            }
        }
    }
}

/// The commands to offer to the desktop: [`keybinds::outside_strokes`], less Open Heresia while the
/// desktop shortcut already starts it.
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

#[cfg(target_os = "linux")]
mod portal {
    //! The desktop's GlobalShortcuts session. It runs on a thread of its own: a desktop that is slow
    //! to answer the approval dialog never holds the window.
    use super::*;
    use ashpd::desktop::{
        CreateSessionOptions, Session,
        global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut},
    };
    use futures_lite::StreamExt;

    /// One key asked of the desktop: the command it runs, the id the desktop reports, the trigger
    /// and the words its dialog shows.
    struct Asked {
        command: Command,
        id: String,
        trigger: String,
        words: &'static str,
    }

    pub(super) struct Portal {
        orders: async_channel::Sender<Vec<Asked>>,
        pressed: async_channel::Receiver<Command>,
        notes: async_channel::Receiver<String>,
    }

    impl Portal {
        pub(super) fn start(wake: heresia_plugins::service::Wake) -> Option<Self> {
            let (orders, order_rx) = async_channel::bounded(2);
            let (pressed_tx, pressed) = async_channel::bounded(8);
            let (notes_tx, notes) = async_channel::bounded(8);
            std::thread::Builder::new()
                .name("heresia-outside-keys".into())
                .spawn(move || {
                    let outcome =
                        async_io::block_on(run(order_rx, pressed_tx, notes_tx.clone(), wake));
                    if let Err(error) = outcome {
                        let _ = notes_tx
                            .try_send(format!("The desktop did not offer its keys: {error}"));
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
                    words: command.label(),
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
        pressed: async_channel::Sender<Command>,
        notes: async_channel::Sender<String>,
        wake: heresia_plugins::service::Wake,
    ) -> Result<(), ashpd::Error> {
        // Outside a sandbox the portal knows a program by the id its window and desktop entry
        // carry; without it the desktop cannot name who asks for the keys.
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
                Step::Order(None) => break,
                Step::Order(Some(keys)) => {
                    if same(&keys, &asked) {
                        continue;
                    }
                    // A new session for each list: the desktop is asked for exactly these keys and
                    // approves again only what is new; the old session's keys stop working now.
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
                    match shortcuts_portal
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
                            let note = if missing.is_empty() {
                                format!(
                                    "The desktop accepted every key: {}.",
                                    descriptions.join(", ")
                                )
                            } else {
                                format!(
                                    "The desktop did not accept: {}. It keeps: {}.",
                                    missing.join(", "),
                                    descriptions.join(", ")
                                )
                            };
                            let _ = notes.try_send(note);
                        }
                        Err(error) => {
                            let _ = notes
                                .try_send(format!("The desktop did not bind these keys: {error}"));
                        }
                    }
                    session = Some(new);
                }
                Step::Press(None) => break,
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
            let launcher = launcher.ok_or("Heresia could not find its own launcher program.")?;
            heresia_app::open_key::register(launcher, profile)?;
        }
        DesktopAction::Remove => {
            if let Some(launcher) = launcher {
                heresia_app::open_key::restore_task_manager(launcher)?;
            }
            heresia_app::open_key::remove()?;
        }
        DesktopAction::Replace => {
            let launcher = launcher.ok_or("Heresia could not find its own launcher program.")?;
            heresia_app::open_key::replace_task_manager(launcher)?;
        }
    }
    Ok(DesktopReply::Status(heresia_app::open_key::status(
        launcher, profile,
    )))
}

#[cfg(windows)]
mod win_keys {
    //! Hotkeys registered with Windows while the window runs. The registration belongs to the thread
    //! that made it, and Windows posts `WM_HOTKEY` to that thread's queue, so both live here.
    use super::*;
    use std::sync::mpsc;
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
        pressed: async_channel::Receiver<Command>,
        notes: async_channel::Receiver<String>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Hotkeys {
        pub(super) fn start(
            keys: &[(Command, Stroke)],
            wake: heresia_plugins::service::Wake,
        ) -> Option<Self> {
            let (pressed_tx, pressed) = async_channel::bounded(8);
            let (notes_tx, notes) = async_channel::bounded(8);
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
                            let _ = notes_tx.try_send(format!(
                                "Windows cannot register {}.",
                                keybinds::format(stroke)
                            ));
                            continue;
                        };
                        if stroke.modifiers.super_key {
                            let _ = notes_tx.try_send(format!(
                                "Windows keeps the Windows key for itself: {}.",
                                keybinds::format(stroke)
                            ));
                            continue;
                        }
                        // SAFETY: a null window registers the hotkey for this thread's queue, which
                        // is the queue the message loop below reads; the id is unique per key and
                        // the modifiers and virtual-key code are documented constants.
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
                            let _ = notes_tx.try_send(format!(
                                "Windows did not accept {} ({}): another program owns it.",
                                keybinds::format(stroke),
                                command.label()
                            ));
                        }
                    }
                    let mut message = MSG::default();
                    // SAFETY: the buffer is live. Peeking creates the thread queue before we
                    // publish its id, so Drop can always post WM_QUIT, even with no accepted key.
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
    fn only_the_open_key_is_offered_by_default_and_only_with_a_modifier() {
        let map = default_map();
        let default_offer = offered(&keybinds::Overrides::new(), &map, false);
        assert_eq!(
            default_offer,
            [(Command::Open, keybinds::parse("Ctrl+Shift+Escape").unwrap())],
            "no saved key for Refresh or Pause, so their in-window keys stay in the window"
        );
        assert!(
            offered(&keybinds::Overrides::new(), &map, true).is_empty(),
            "the desktop shortcut already starts Heresia from that key"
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
