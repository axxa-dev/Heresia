//! Dispatches configured keyboard shortcuts to the same actions as menus and buttons.
use super::*;
use crate::keybinds::{self, Command, Keymap, Stroke};
use crate::locale::t;
use heresia_core::{ProcessAction, window_target::Purpose};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Slot {
    pub command: Command,
    pub replaces: Option<Stroke>,
}

#[derive(Default)]
pub(crate) struct State {
    source: Option<keybinds::Overrides>,
    keymap: Option<Keymap>,
    /// The last command run, whichever path reported it: the window's key handler while the window is
    /// in front, or the desktop's report while it is not. One press must run once.
    last: Option<(Command, Instant)>,
    pub(crate) outside: Outside,
}

/// What Settings shows about the keys that work while the window is not in front.
#[derive(Default)]
pub(crate) struct Outside {
    /// The desktop's answer about the keys it actually bound, or why it refused.
    pub(crate) note: Option<String>,
    /// The desktop shortcut entry ("Register with the desktop"), once read.
    pub(crate) desktop: Option<heresia_app::desktop_shortcut::Status>,
    pub(crate) desktop_pending: bool,
    pub(crate) desktop_error: Option<String>,
    pub(crate) desktop_queried: bool,
    /// Whether this desktop takes the piece of GNOME Shell that lets every window be picked.
    pub(crate) picker_offer: heresia_app::shell_picker::Offer,
    /// That piece, once read.
    pub(crate) picker: Option<heresia_app::shell_picker::Status>,
    pub(crate) picker_pending: bool,
    pub(crate) picker_error: Option<String>,
}

/// One press of a key: the window and the desktop can report the same press.
const ONE_PRESS: Duration = Duration::from_millis(300);

impl Workbench {
    pub(crate) fn keymap(&mut self) -> Option<&Keymap> {
        if self.shortcuts.source.as_ref() != Some(&self.config.keybinds) {
            // Config validation guarantees a valid map; a rejected draft keeps the last good one.
            if let Ok(map) = Keymap::build(&self.config.keybinds) {
                self.shortcuts.keymap = Some(map);
            }
            self.shortcuts.source = Some(self.config.keybinds.clone());
        }
        self.shortcuts.keymap.as_ref()
    }

    fn selected_row(&self) -> Option<heresia_core::ProcessRow> {
        let key = self.selected?;
        self.snapshot
            .processes
            .iter()
            .find(|row| row.key == key)
            .cloned()
    }

    /// Run a command whose key was pressed in this window.
    pub(crate) fn run_command(&mut self, ctx: &impl UiEffects, command: Command) {
        self.run_command_from(ctx, command, true);
    }

    /// Run a command whose key was pressed while this window was in front, or while another program's was: the commands
    /// about a window are then about that one, where the person already is.
    pub(crate) fn run_command_from(
        &mut self,
        ctx: &impl UiEffects,
        command: Command,
        in_front: bool,
    ) {
        let now = Instant::now();
        if let Some((last, at)) = self.shortcuts.last
            && last == command
            && now.duration_since(at) < ONE_PRESS
        {
            return;
        }
        self.shortcuts.last = Some((command, now));
        let processes = self.config.last_workspace == Workspace::Processes;
        match command {
            Command::Deselect if processes => {
                // Escape first clears a search, then releases the current selection.
                if self.search.is_empty() {
                    self.selected = None;
                } else {
                    self.search.clear();
                    self.reindex();
                }
            }
            Command::Refresh => self.request_manual_refresh(),
            Command::Pause => self.toggle_pause(),
            Command::Properties if processes => {
                if let Some(key) = self.selected {
                    self.open_inspector(ctx, key, details::Tab::Overview, false);
                }
            }
            Command::EndTask | Command::ForceEnd | Command::SuspendResume | Command::CopyPid
                if processes =>
            {
                let Some(row) = self.selected_row() else {
                    return;
                };
                match command {
                    Command::CopyPid => ctx.copy_text(row.key.pid.to_string()),
                    Command::EndTask => self.request_control(&row, ProcessAction::EndTask, false),
                    Command::ForceEnd => self.request_control(&row, ProcessAction::ForceEnd, false),
                    _ if !cfg!(windows) => {
                        let action = if row.status.eq_ignore_ascii_case("stopped") {
                            ProcessAction::Resume
                        } else {
                            ProcessAction::Suspend
                        };
                        self.request_control(&row, action, false);
                    }
                    _ => {
                        self.status =
                            t!("Suspend and resume are unavailable on this platform.").into()
                    }
                }
            }
            Command::Settings => self.open_settings(ctx),
            Command::Apps => self.switch_workspace(ctx, Workspace::Processes),
            Command::Performance => self.switch_workspace(ctx, Workspace::Resources),
            Command::Services => self.switch_workspace(ctx, Workspace::Services),
            Command::IdentifyWindow | Command::KillWindow => {
                let purpose = if command == Command::KillWindow {
                    Purpose::End
                } else {
                    Purpose::Identify
                };
                if in_front {
                    self.pick_window(ctx, purpose);
                } else {
                    self.take_current_window(ctx, purpose);
                }
            }
            // A press inside the window already has the window in front; only a press reported by
            // the desktop while another window is in front has to raise it, which the window does.
            Command::Open => {}
            _ => {}
        }
    }
    pub(crate) fn record_shortcut(&mut self, slot: Slot, new: Option<Stroke>) {
        let mut bindings = self
            .keymap()
            .map_or_else(Vec::new, |map| map.bindings(slot.command).to_vec());
        match slot.replaces {
            Some(old) => {
                let Some(index) = bindings.iter().position(|&stroke| stroke == old) else {
                    return;
                };
                if let Some(stroke) = new {
                    bindings[index] = stroke;
                } else {
                    bindings.remove(index);
                }
            }
            None => bindings.extend(new),
        }
        self.apply_shortcut_override(slot.command, Some(bindings));
    }

    pub(crate) fn reset_shortcut(&mut self, command: Command) {
        self.apply_shortcut_override(command, None);
    }

    fn apply_shortcut_override(&mut self, command: Command, bindings: Option<Vec<Stroke>>) {
        let mut next = self.config.keybinds.clone();
        if let Some(bindings) = bindings.filter(|bindings| {
            bindings.as_slice() != keybinds::parse(command.default_binding()).ok().as_slice()
        }) {
            let texts: Vec<_> = bindings.iter().map(keybinds::format).collect();
            next.insert(command.id().to_owned(), texts.into());
        } else {
            next.remove(command.id());
        }
        match Keymap::build(&next) {
            Ok(_) => {
                self.config.keybinds = next;
                self.shortcut_error = None;
            }
            Err(error) => self.shortcut_error = Some(error),
        }
    }
}
