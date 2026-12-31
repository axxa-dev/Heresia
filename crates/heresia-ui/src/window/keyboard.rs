//! The keys of the window that no control took: Escape steps back one layer at a time, the person's shortcuts run
//! their commands, and typing opens the search or jumps to a name.
use super::{Window, confirmation, inspector, performance_view, pick_view};
use crate::app::{Workbench, contextual_search::Scope, plugin_view};
use crate::config::Workspace;
use crate::keybinds::{self, Command};
use std::time::Instant;
use xen::{KeyValue, Keystroke, NamedKey};

pub(super) fn key(window: &mut Window, key: &Keystroke) -> bool {
    // Escape alone steps back; held with Ctrl, Alt or Super it is a key like any other, which a command may have.
    let escape = key.key == KeyValue::Named(NamedKey::Escape)
        && !(key.modifiers.control() || key.modifiers.alt() || key.modifiers.meta());
    if pick_view::showing(&window.app) {
        // Escape called the pick off before it came here. The keys that begin one do too, and no other key acts.
        let command = shortcut(key)
            .and_then(|stroke| window.app.keymap().and_then(|map| map.command(stroke)));
        if let Some(command @ (Command::IdentifyWindow | Command::KillWindow)) = command {
            window.dispatch(|app, ui| app.run_command(ui, command));
        }
        return true;
    }
    if confirmation::showing(&window.app) {
        if escape {
            window.dispatch(|app, _| {
                if app.plugin_confirm_open() {
                    app.resolve_plugin_confirmation(false);
                } else if app.pending_control.is_some() {
                    app.resolve_process_confirmation(false);
                } else if app.containers.pending.is_some() {
                    app.confirm_container(false);
                } else {
                    app.resolve_service_confirmation(false);
                }
            });
        }
        // The dialog owns Tab, the side arrows, Enter and Space: it starts on Cancel.
        return escape || confirmation::key(window, key);
    }
    let editing = window.ui.search.editor().is_some();
    let stroke = shortcut(key);
    if let Some(slot) = window.app.recording_shortcut {
        let plain = key.modifiers.is_empty();
        if plain && escape {
            window.app.recording_shortcut = None;
        } else if plain
            && key.key == KeyValue::Named(NamedKey::Backspace)
            && slot.replaces.is_some()
        {
            window.app.recording_shortcut = None;
            window.app.record_shortcut(slot, None);
        } else if let Some(stroke) = stroke {
            window.app.recording_shortcut = None;
            window.app.record_shortcut(slot, Some(stroke));
        }
        return true;
    }
    if let Some(dialog) = &window.app.launch_process {
        if escape && !dialog.running {
            window.app.launch_process = None;
            return true;
        }
        return escape;
    }
    if escape {
        escape_step(window);
        return true;
    }
    let scope = window.app.search_scope();
    if let Some(stroke) = stroke
        && let Some(command) = window.app.keymap().and_then(|map| map.command(stroke))
    {
        if command == Command::Search {
            if let Some(scope) = scope {
                window.show_search(scope);
            }
            return true;
        }
        if !window.app.settings_open && !editing {
            window.dispatch(|app, ui| app.run_command(ui, command));
            return true;
        }
    }
    // The field's editor takes what is typed into it; composition and dead keys are left to the system and editor.
    if editing {
        return false;
    }
    let modifiers = key.modifiers;
    if let Some(scope) = scope
        && !modifiers.control()
        && !modifiers.alt()
        && !modifiers.meta()
        && let Some(text) = key.text.or(match key.key {
            KeyValue::Character(text) => Some(text),
            _ => None,
        })
        && !text.chars().any(char::is_control)
        // A space starts nothing, but it belongs to a name or query already being typed.
        && (!text.trim().is_empty() || typing_continues(window, &scope))
    {
        if window.search_is_open(&scope) || window.app.config.typing_opens_search {
            let mut query = window.app.search_query(&scope).to_owned();
            query.push_str(text);
            window.set_search_query(&scope, query);
            window.show_search(scope);
        } else if scope == Scope::Apps {
            window.type_to_jump(text, Instant::now());
        } else {
            return false;
        }
        return true;
    }
    false
}

/// Whether what was typed so far goes on with the next key: a query in the field, or a jump to a name.
fn typing_continues(window: &Window, scope: &Scope) -> bool {
    if window.search_is_open(scope) || window.app.config.typing_opens_search {
        !window.app.search_query(scope).is_empty()
    } else {
        *scope == Scope::Apps && window.jump_in_progress(Instant::now())
    }
}

/// Escape: close the innermost layer that is open, one per press.
fn escape_step(window: &mut Window) {
    // The notification list is a popup over everything else: it goes first.
    if window.ui.notices.open {
        window.ui.notices.open = false;
        return;
    }
    if window.app.plugin_permissions.review.take().is_some() {
        return;
    }
    if window.batch_open() {
        window.set_batch_open(false);
        return;
    }
    // A floating panel is a layer above the page: Escape closes it first. A docked one is part of the page, so a
    // search is cleared before it.
    let floating = inspector::modal(&window.app);
    if !floating
        && let Some(scope) = window.app.search_scope()
        && (window.search_is_open(&scope) || !window.app.search_query(&scope).is_empty())
    {
        window.set_search_query(&scope, String::new());
        window.hide_search();
        return;
    }
    if window.app.settings_open {
        window.dispatch(|app, ui| app.close_settings(ui));
        return;
    }
    if floating {
        let workspace = window.app.config.last_workspace;
        release_selection(&mut window.app, workspace);
        return;
    }
    if window.app.edit_devices {
        window.dispatch(|app, ui| app.finish_performance_edit(ui));
        return;
    }
    if window.app.config.last_workspace == Workspace::Plugins {
        window.dispatch(|app, ui| app.switch_workspace(ui, Workspace::Processes));
        return;
    }
    let workspace = window.app.config.last_workspace;
    let side = window.app.side_panel_at(
        &plugin_view::view_name(workspace, window.app.config.plugin_view.as_deref()),
        heresia_api::layout::Attachment::Left,
    );
    let devices_open = performance_view::sidebar_open(&window.app, side.as_deref());
    if devices_open
        && window.ui.dock_active == Some((workspace, heresia_api::layout::Attachment::Left))
    {
        window.ui.dock_active = None;
        window.dispatch(|app, ui| app.set_device_sidebar(ui, false, true));
        return;
    }
    if release_selection(&mut window.app, workspace) {
        return;
    }
    if devices_open {
        window.dispatch(|app, ui| app.set_device_sidebar(ui, false, true));
        return;
    }
    if workspace == Workspace::Processes && window.app.process_status.is_some() {
        window.clear_process_filters();
        return;
    }
    if matches!(workspace, Workspace::Services | Workspace::Containers) {
        window.app.inventory_grid_mut(workspace).state = None;
    }
}

/// Close the panel of the selected row and release the selection, as Escape does. Closing the panel with its own
/// button keeps the row selected instead.
pub(super) fn release_selection(app: &mut Workbench, workspace: Workspace) -> bool {
    match workspace {
        Workspace::Processes if app.selected_app.take().is_some() => true,
        Workspace::Processes if app.selected.is_some() => {
            app.inspector_suppressed = true;
            app.selected = None;
            true
        }
        Workspace::Installed => {
            app.installed.tagging = false;
            app.installed.selected.take().is_some()
        }
        Workspace::Services => {
            app.service_state.open = false;
            app.service_state.selected.take().is_some()
        }
        Workspace::Containers if app.containers.selected.take().is_some() => {
            app.containers.detail = None;
            true
        }
        _ => false,
    }
}

/// The stroke of a key press in the spelling the person's shortcuts are saved in.
fn shortcut(key: &Keystroke) -> Option<keybinds::Stroke> {
    let modifiers = keybinds::Modifiers {
        ctrl: key.modifiers.control(),
        shift: key.modifiers.shift(),
        alt: key.modifiers.alt(),
        super_key: key.modifiers.meta(),
    };
    match key.key {
        KeyValue::Character(text) => {
            if let Some(stroke) = keybinds::Stroke::from_key(text, modifiers) {
                return Some(stroke);
            }
        }
        KeyValue::Named(named) => {
            if let Some(stroke) = keybinds::Stroke::from_key(&format!("{named:?}"), modifiers) {
                return Some(stroke);
            }
        }
        _ => {}
    }
    key.code
        .and_then(|code| keybinds::Stroke::from_key(&format!("{code:?}"), modifiers))
}
