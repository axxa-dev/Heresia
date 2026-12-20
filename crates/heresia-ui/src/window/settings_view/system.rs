//! Monitoring (sampling, the Apps toolbar graphs) and Binds (the person's shortcuts and the desktop shortcut).
use super::super::{Cx, outside_keys::DesktopAction, performance_view};
use super::rows::{Button, Card, Entry, Ink, key};
use crate::app::shortcuts;
use crate::keybinds::{self, Command, Keymap};
use heresia_app::desktop_shortcut::Desktop;
use heresia_core::performance::{ByteUnit, Command as Performance};
use std::time::Duration;

pub(super) fn monitoring(cx: &mut Cx) -> Vec<Card> {
    let app = &*cx.app;
    let mut sampling = Card::plain("sampling");
    sampling
        .heading("Sampling")
        .text(format!("Refresh interval · {} ms", app.config.interval_ms))
        .slider(
            "Refresh interval",
            app.config.interval_ms as f32,
            (250., 60_000.),
            250.,
            280.,
            |window, value, _| {
                let interval = (value.round() as u64).clamp(250, 60_000);
                window.app.config.interval_ms = interval;
                if let Some(monitor) = &window.app.monitor {
                    monitor.set_interval(Duration::from_millis(interval));
                }
            },
        )
        .muted("Monitoring is read-only. Unavailable driver counters are not replaced with zeros.");
    vec![sampling, graph_settings(cx)]
}

/// The metrics the Apps toolbar draws, by device.
fn graph_settings(cx: &mut Cx) -> Card {
    let app = &*cx.app;
    let model = &app.performance_state.model;
    let mut card = Card::plain("quick graphs");
    let salt = card.salt();
    card.styled("Apps toolbar graphs", Ink::Text, 17.)
        .text("Memory and transfer units")
        .choice(
            "Memory and transfer units",
            &[
                (ByteUnit::Auto, "Automatic"),
                (ByteUnit::MiB, "MiB"),
                (ByteUnit::GiB, "GiB"),
            ],
            app.config.performance.byte_unit,
            |window, unit| {
                window.dispatch(move |app, fx| {
                    app.performance_command(fx, Performance::SetByteUnit { unit })
                })
            },
        );
    if let Some(error) = &app.performance_control.error {
        card.text(error.clone()).buttons(vec![Button::new(
            salt,
            "Retry saving changes",
            |window| {
                window.dispatch(|app, fx| app.finish_performance_edit(fx));
            },
        )]);
    }
    card.buttons(vec![
        Button::new(salt, "Clear quick graphs", |window| {
            window.dispatch(|app, fx| {
                app.performance_command(
                    fx,
                    Performance::SetQuickGraphs {
                        metrics: Vec::new(),
                    },
                )
            });
        })
        .enabled(!app.config.performance.quick_graphs.is_empty()),
    ]);
    if model.catalog().devices.is_empty() {
        card.styled("Waiting for the first telemetry sample…", Ink::Muted, 13.);
    }
    for device in &model.catalog().devices {
        let color = performance_view::device_color(cx.t, device.kind, app.config.dark);
        let open = cx.ui.settings.open_groups.contains(&device.id);
        let id = device.id.clone();
        let mut header = Entry::new(
            key((salt, "group", &device.id)),
            device.name.clone(),
            move |window| {
                let groups = &mut window.ui.settings.open_groups;
                if !groups.remove(&id) {
                    groups.insert(id.clone());
                }
            },
        );
        header.detail = device.description.clone();
        header.trailing = if open { "▾" } else { "▸" }.into();
        header.dot = Some(color);
        header.selected = open;
        card.entry(header);
        if !open {
            continue;
        }
        for metric in device.metrics.iter().filter_map(|id| model.metric(id)) {
            let pinned = app.config.performance.quick_graphs.contains(&metric.id);
            let id = metric.id.clone();
            let mut row = Entry::new(
                key((salt, "metric", &metric.id)),
                metric.name.clone(),
                move |window| {
                    let metric = id.clone();
                    window.dispatch(move |app, fx| {
                        app.performance_command(
                            fx,
                            Performance::SetQuickGraph {
                                metric,
                                enabled: !pinned,
                            },
                        );
                    });
                },
            );
            row.mark = Some((if pinned { "✓" } else { " " }, color));
            row.trailing = metric
                .unit
                .format(metric.value, app.config.performance.byte_unit);
            row.selected = pinned;
            card.entry(row);
        }
    }
    card
}

/// Whether this system can be asked for keys that work outside the window at all.
fn outside_supported() -> bool {
    cfg!(any(target_os = "linux", windows))
}

fn outside_description() -> &'static str {
    if cfg!(windows) {
        "Refresh, Pause / resume sampling and Open Heresia are registered with Windows while Heresia runs. Only keys holding Ctrl, Alt or the Windows key are used; a key another program owns is refused. Ctrl+Shift+Escape belongs to Task Manager. Choose a key for Refresh or Pause in the list below to use it outside."
    } else if cfg!(target_os = "linux") {
        "Refresh, Pause / resume sampling and Open Heresia also run while the window is behind another program. Only keys holding Ctrl, Alt or the Windows key are registered; choose a key for Refresh or Pause in the list below to use it outside. The desktop asks you to approve the keys and may give another key where one is taken."
    } else {
        "This system has no way to register keys outside the window; every shortcut works while the window is in front."
    }
}

pub(super) fn keyboard(cx: &mut Cx) -> Vec<Card> {
    let app = &*cx.app;
    let map = Keymap::build(&app.config.keybinds).ok();
    let outside = &app.shortcuts.outside;
    let mut card = Card::plain("binds").gap(8.);
    let salt = card.salt();
    card.muted(
        "Add up to three shortcuts per action. Select a shortcut to replace it, Backspace to remove it, or Escape to cancel recording.",
    );
    if let Some(error) = &app.shortcut_error {
        card.styled(error.clone(), Ink::Bad, 13.);
    }
    card.toggle(
        "Also while the window is not in front",
        outside_description(),
        app.config.bindings_outside,
        outside_supported(),
        |window, value| window.app.config.bindings_outside = value,
    );
    if let Some(note) = &outside.note {
        card.muted(note.clone());
    }
    let mut cards = vec![card, desktop_shortcut(cx)];
    let app = &*cx.app;
    let mut list = Card::plain("bind list").gap(8.);
    for command in Command::ALL {
        let bindings = map.as_ref().map_or(&[][..], |map| map.bindings(command));
        let slot_button = |replaces: Option<keybinds::Stroke>| {
            let slot = shortcuts::Slot { command, replaces };
            let recording = app.recording_shortcut == Some(slot);
            let title = if recording {
                "Press keys…".to_owned()
            } else {
                replaces
                    .as_ref()
                    .map_or_else(|| "+".into(), keybinds::format)
            };
            let mut button = Button::new(salt, title, move |window| {
                window.hide_search();
                window.app.shortcut_error = None;
                window.app.recording_shortcut = (!recording).then_some(slot);
            })
            .keyed(key((
                salt,
                command.id(),
                replaces.as_ref().map(keybinds::format),
            )))
            .selected(recording);
            if replaces.is_none() && !recording {
                button = button.named(format!("Add shortcut: {}", command.label()));
            }
            super::rows::Inline::Button(button)
        };
        let mut controls: Vec<_> = bindings
            .iter()
            .map(|&stroke| slot_button(Some(stroke)))
            .collect();
        if bindings.len() < keybinds::MAX_BINDINGS {
            controls.push(slot_button(None));
        }
        if app.config.keybinds.contains_key(command.id()) {
            controls.push(super::rows::Inline::Button(
                Button::new(salt, "Reset", move |window| {
                    window.app.recording_shortcut = None;
                    window.app.reset_shortcut(command);
                })
                .keyed(key((salt, "reset", command.id())))
                .named(format!("Reset {}", command.label())),
            ));
        }
        list.line(command.label(), Ink::Text, controls);
    }
    list.buttons(vec![
        Button::new(salt, "Reset all shortcuts", |window| {
            window.app.config.keybinds.clear();
            window.app.shortcut_error = None;
            window.app.recording_shortcut = None;
        })
        .enabled(!app.config.keybinds.is_empty()),
    ]);
    cards.push(list);
    cards
}

/// "Open Heresia" on Ctrl+Shift+Escape, registered with the desktop so it also works when Heresia is not running.
/// The entry is read at startup; the buttons only appear where it can be written.
fn desktop_shortcut(cx: &mut Cx) -> Card {
    let outside = &cx.app.shortcuts.outside;
    let mut card = Card::plain("desktop shortcut").gap(6.);
    let salt = card.salt();
    card.heading("Desktop shortcut");
    if outside.desktop_pending {
        card.styled("Reading the desktop's shortcut settings…", Ink::Muted, 13.);
    }
    if let Some(error) = &outside.desktop_error {
        card.styled(error.clone(), Ink::Bad, 13.);
    }
    let Some(status) = &outside.desktop else {
        card.styled(
            "Ctrl+Shift+Escape opens Heresia when registered with the desktop, even while Heresia is not running.",
            Ink::Muted,
            13.,
        );
        return card;
    };
    card.text(status.note.clone());
    if let Some(conflict) = &status.conflict {
        card.styled(conflict.clone(), Ink::Bad, 13.);
    }
    if let Some(launcher) = &status.launcher {
        card.muted(format!("Starts: {}", launcher.display()));
    }
    let pending = outside.desktop_pending;
    let run = |action: DesktopAction| {
        move |window: &mut super::super::Window| window.desktop_keys(action)
    };
    match &status.desktop {
        Desktop::Gnome => {
            let can_register = !pending
                && !status.registered
                && status.conflict.is_none()
                && status.chord.is_some();
            let mut buttons = vec![
                Button::new(
                    salt,
                    "Register with the desktop",
                    run(DesktopAction::Register),
                )
                .enabled(can_register),
            ];
            if let Some(name) = status
                .replaceable
                .as_ref()
                .filter(|_| !pending && status.chord.is_some())
            {
                buttons.push(Button::new(
                    salt,
                    format!("Use the key for Heresia instead of “{name}”"),
                    run(DesktopAction::Replace),
                ));
            }
            buttons.push(
                Button::new(salt, "Remove from the desktop", run(DesktopAction::Remove))
                    .enabled(status.registered && !pending),
            );
            card.buttons(buttons);
        }
        Desktop::Windows => {
            // Ctrl+Shift+Esc is Task Manager's place, offered instead of the sign-in helper.
            let task_manager = status.replaceable.is_some()
                || status.chord.as_deref() == Some("Ctrl+Shift+Escape");
            let can_register = !pending
                && !status.registered
                && status.conflict.is_none()
                && status.chord.is_some();
            let mut buttons = Vec::new();
            if !task_manager {
                buttons.push(
                    Button::new(
                        salt,
                        "Start the helper with Windows",
                        run(DesktopAction::Register),
                    )
                    .enabled(can_register),
                );
            }
            if status.replaceable.is_some() {
                buttons.push(
                    Button::new(salt, "Replace Task Manager", run(DesktopAction::Replace))
                        .enabled(!pending),
                );
            }
            buttons.push(
                Button::new(
                    salt,
                    if task_manager {
                        "Give Ctrl+Shift+Esc back to Task Manager"
                    } else {
                        "Remove the helper"
                    },
                    run(DesktopAction::Remove),
                )
                .enabled(status.registered && !pending),
            );
            card.buttons(buttons);
        }
        Desktop::Other(_) => {}
    }
    card
}
