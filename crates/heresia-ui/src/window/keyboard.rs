use super::*;
use crate::keybinds::{self, Command};

impl Link {
    pub(super) fn handle_key(&self, event: &KeyboardEventData) {
        let native = Platform::get().current_window();
        let window_focused = *native.is_app_focused.peek();
        if !window_focused {
            return;
        }
        let input_focused = matches!(
            native.focused_accessibility_node.peek().role(),
            AccessibilityRole::TextInput
                | AccessibilityRole::MultilineTextInput
                | AccessibilityRole::SearchInput
                | AccessibilityRole::PasswordInput
        );
        let search_focused = self.0.search_focus.get().is_some_and(|id| id.is_focused());
        let escape = event.key == Key::Named(NamedKey::Escape);
        if confirmation::showing(&self.0.app.borrow()) {
            if escape {
                self.dispatch(|app, _| {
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
            return;
        }
        if self
            .0
            .reorder
            .get()
            .is_some_and(|drag| drag.peek().is_some())
        {
            if escape {
                reorder::cancel(self);
            }
            return;
        }
        if self
            .0
            .device_drag
            .get()
            .is_some_and(|drag| drag.peek().is_some())
        {
            if escape {
                device_editor::cancel(self);
            }
            return;
        }
        if self
            .0
            .tile_drag
            .get()
            .is_some_and(|drag| drag.peek().is_some())
        {
            if escape {
                performance_view::cancel_tile_drag(self);
            }
            return;
        }
        if let Some(mut drag) = self.0.process_drag.get()
            && drag.peek().is_some()
        {
            if escape {
                processes::cancel_drag(&mut drag);
            }
            return;
        }
        // The Window controls button is the way into the batch by keyboard: the arrow toward the
        // batch (down under a header at the top, up over one at the bottom; either is taken) moves
        // focus onto the Settings disc, and Tab lets the normal focus order reach it (the batch is next).
        if !input_focused
            && self.0.app.borrow().config.window_buttons == WindowButtons::OnApproach
            && self.window_batch_trigger_focused()
            && let Some(focus) = match event.key {
                Key::Named(NamedKey::ArrowDown | NamedKey::ArrowUp)
                    if event.modifiers.is_empty() =>
                {
                    Some(true)
                }
                Key::Named(NamedKey::Tab) if event.modifiers.is_empty() => Some(false),
                _ => None,
            }
        {
            self.open_window_batch_from_keyboard(focus);
            return;
        }
        let stroke = shortcut(event);
        self.dispatch(|app, ui| {
            if let Some(slot) = app.recording_shortcut {
                if event.modifiers.is_empty() && escape {
                    app.recording_shortcut = None;
                } else if event.modifiers.is_empty()
                    && matches!(event.key, Key::Named(NamedKey::Backspace))
                    && slot.replaces.is_some()
                {
                    app.recording_shortcut = None;
                    app.record_shortcut(slot, None);
                } else if let Some(stroke) = stroke {
                    app.recording_shortcut = None;
                    app.record_shortcut(slot, Some(stroke));
                }
                return;
            }
            if let Some(dialog) = &app.launch_process {
                if escape && !dialog.running {
                    app.launch_process = None;
                }
                return;
            }
            if escape {
                if app.plugin_permissions.review.take().is_some() {
                    return;
                }
                if (app.process_menu.is_some()
                    || app.service_state.menu.is_some()
                    || app.app_menu.is_some())
                    && ui::step_back(ui)
                {
                    return;
                }
                let menu = ui.0.workspace_menu.borrow_mut().take();
                let had_process_menu = app.process_menu.take().is_some();
                let had_service_menu = app.service_state.menu.take().is_some();
                let had_app_menu = app.app_menu.take().is_some();
                let had_menu = had_process_menu || had_service_menu || had_app_menu;
                if had_process_menu {
                    app.menu_priority = None;
                }
                if had_menu || matches!(menu, Some((workspace_menu::Target::Container(_), _))) {
                    ui::restore_inspector_focus(ui);
                    return;
                }
                if menu.is_some() {
                    return;
                }
                if ui.0.window_batch_open.get() {
                    ui.set_window_batch_open(false);
                    return;
                }
                // A floating panel is a layer above the page: Escape closes it first. A docked
                // one is part of the page, so a search is cleared before it.
                let floating = inspector::modal(app);
                if !floating
                    && let Some(scope) = app.search_scope()
                    && (ui.search_is_open(&scope) || !app.search_query(&scope).is_empty())
                {
                    ui.set_search_query(app, &scope, String::new());
                    ui.hide_search();
                    return;
                }
                if app.settings_open {
                    app.close_settings(ui);
                    return;
                }
                if floating {
                    release_selection(app, app.config.last_workspace);
                    ui::restore_inspector_focus(ui);
                    return;
                }
                if app.edit_devices {
                    app.finish_performance_edit(ui);
                    return;
                }
                if app.config.last_workspace == Workspace::Plugins {
                    app.switch_workspace(ui, Workspace::Processes);
                    return;
                }
                let workspace = app.config.last_workspace;
                let side = app.side_panel_at(
                    &plugin_view::view_name(workspace, app.config.plugin_view.as_deref()),
                    heresia_api::api::Side::Left,
                );
                let devices_open = performance_view::sidebar_open(app, side.as_deref());
                if devices_open
                    && ui.0.dock_active.get() == Some((workspace, heresia_api::api::Side::Left))
                {
                    ui.0.dock_active.set(None);
                    app.set_device_sidebar(ui, false, true);
                    return;
                }
                if release_selection(app, workspace) {
                    ui::restore_inspector_focus(ui);
                    return;
                }
                if devices_open {
                    app.set_device_sidebar(ui, false, true);
                    return;
                }
                if workspace == Workspace::Processes && app.process_status.is_some() {
                    ui.clear_process_filters(app);
                    return;
                }
                if matches!(workspace, Workspace::Services | Workspace::Containers) {
                    app.inventory_grid_mut(workspace).state = None;
                }
                return;
            }
            if app.service_state.menu.is_some()
                || app.app_menu.is_some()
                || app.plugin_permissions.review.is_some()
                || app.process_menu.is_some()
                || ui.0.workspace_menu.borrow().is_some()
            {
                return;
            }
            let scope = app.search_scope();
            let search_open = scope.as_ref().is_some_and(|scope| ui.search_is_open(scope));
            if let Some(stroke) = stroke
                && let Some(command) = app.keymap().and_then(|map| map.command(stroke))
            {
                if command == Command::Search {
                    if let Some(scope) = scope {
                        ui.show_search(scope);
                    }
                    return;
                }
                if !app.settings_open && !input_focused {
                    app.run_command(ui, command);
                    return;
                }
            }
            // Non-character composition and dead keys are left entirely to the OS and editor.
            if (!input_focused || search_focused)
                && let Some(scope) = scope
                && !event.modifiers.ctrl()
                && !event.modifiers.alt()
                && !event.modifiers.meta()
                && let Key::Character(text) = &event.key
                && !text.trim().is_empty()
                && !text.chars().any(char::is_control)
            {
                if search_open && search_focused {
                    return; // The native editor consumes this character.
                }
                if search_open || app.config.typing_opens_search {
                    let mut query = app.search_query(&scope).to_owned();
                    query.push_str(text);
                    ui.set_search_query(app, &scope, query);
                    ui.show_search(scope);
                } else if scope == contextual_search::Scope::Apps {
                    ui.type_to_jump(app, text, Instant::now());
                }
            }
        });
    }
}

/// Close the panel of the selected row and release the selection, as Escape does. Closing the
/// panel with its own button keeps the row selected instead.
fn release_selection(app: &mut Workbench, workspace: Workspace) -> bool {
    match workspace {
        Workspace::Processes if app.selected_app.take().is_some() => true,
        Workspace::Processes if app.selected.is_some() => {
            app.inspector_suppressed = true;
            app.selected = None;
            true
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

fn shortcut(event: &KeyboardEventData) -> Option<keybinds::Stroke> {
    let modifiers = keybinds::Modifiers {
        ctrl: event.modifiers.ctrl(),
        shift: event.modifiers.shift(),
        alt: event.modifiers.alt(),
        super_key: event.modifiers.meta(),
    };
    if let Key::Character(text) = &event.key
        && let Some(stroke) = keybinds::Stroke::from_key(text, modifiers)
    {
        return Some(stroke);
    }
    if let Key::Named(key) = &event.key
        && !matches!(key, NamedKey::Unidentified)
    {
        return keybinds::Stroke::from_key(&key.to_string(), modifiers);
    }
    keybinds::Stroke::from_key(&event.code.to_string(), modifiers)
}
