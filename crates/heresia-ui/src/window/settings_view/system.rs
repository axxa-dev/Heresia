//! Monitoring (sampling, the Apps toolbar graphs) and Binds (the person's shortcuts and the desktop shortcut).
use super::super::{
    Cx,
    outside_keys::{DesktopAction, PickerAction},
    performance_view,
};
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
    vec![
        sampling,
        background_settings(cx),
        history_settings(cx),
        graph_settings(cx),
    ]
}

/// How much `bytes` is, in the unit a person reads it in.
fn size(bytes: u64) -> String {
    heresia_core::performance::Unit::Bytes.format(Some(bytes as f64), ByteUnit::Auto)
}

/// The day of `millis` where this machine is, as `21 Dec 2026`.
fn day(millis: u64) -> String {
    let date = heresia_core::history::clock::local(millis);
    format!(
        "{} {} {}",
        date.day,
        crate::app::past::month_name(date.month),
        date.year
    )
}

/// Whether Heresia goes on running with no window, and whether the system starts it with the session.
fn background_settings(cx: &mut Cx) -> Card {
    let app = &*cx.app;
    let mut card = Card::plain("background").gap(8.);
    card.heading("Running in the background").toggle(
        "Keep running after the window closes",
        "Heresia goes on with no window: the extensions, the history and the samples. The next window attaches to it and shows the same state. Switched off, closing the window ends Heresia.",
        app.config.keep_running,
        !app.demo,
        |window, value| window.app.config.keep_running = value,
    );
    let (on, known) = match &app.past.owner_service {
        Some(Ok((enabled, _))) => (*enabled, true),
        _ => (false, false),
    };
    card.toggle(
        "Start when you sign in",
        "The system starts Heresia with your session, with no window; opening Heresia then shows its window.",
        on,
        !app.demo && known,
        |window, value| window.dispatch(move |app, fx| app.set_owner_service(fx, value)),
    );
    match &app.past.owner_service {
        Some(Ok((true, running))) => {
            card.muted(if *running {
                "The Heresia the system started is running."
            } else {
                "Heresia starts at your next sign-in."
            });
        }
        Some(Err(error)) => {
            card.styled(error.clone(), Ink::Bad, 13.);
        }
        _ => {}
    }
    card
}

/// What is kept of the past, where, for how long, and whether it goes on with no window.
fn history_settings(cx: &mut Cx) -> Card {
    use crate::config::HistoryConfig;
    use heresia_app::history::State;
    let app = &*cx.app;
    let history = &app.config.history;
    let mut card = Card::plain("history").gap(8.);
    let salt = card.salt();
    card.heading("History").toggle(
        "Keep a history on disk",
        "What is measured and the busiest processes are written to the history folder of this profile, as numbers and process names only, and are never sent anywhere. Switched off, the last hour of this run is kept in memory.",
        history.enabled,
        !app.demo,
        |window, value| window.app.config.history.enabled = value,
    );
    match &app.past.status {
        Some(Ok(status)) => {
            let kept = if status.days == 0 {
                "Nothing on disk yet".to_owned()
            } else {
                format!(
                    "{} {} on disk, {}{}",
                    status.days,
                    if status.days == 1 { "day" } else { "days" },
                    size(status.bytes),
                    status
                        .oldest_millis
                        .map(|millis| format!(", since {}", day(millis)))
                        .unwrap_or_default()
                )
            };
            let (ink, state) = match status.state {
                State::Recording => (Ink::Muted, "Recording"),
                State::Memory => (Ink::Muted, "In memory only"),
                State::Waiting => (
                    Ink::Muted,
                    "Waiting for the recorder with no window to let go of the files",
                ),
                State::Failed => (Ink::Bad, "The history folder could not be written"),
            };
            card.styled(format!("{state} · {kept}"), ink, 13.);
        }
        Some(Err(error)) => {
            card.styled(error.clone(), Ink::Bad, 13.);
        }
        None => {
            card.styled("Reading the history folder…", Ink::Muted, 13.);
        }
    }
    card.text("Days kept")
        .choice(
            "Days kept",
            &[
                (7, "7"),
                (14, "14"),
                (30, "30"),
                (90, "90"),
                (180, "180"),
                (365, "365"),
            ],
            history.days,
            |window, days| window.app.config.history.days = days,
        )
        .text("Space on disk at most")
        .choice(
            "Space on disk at most",
            &[
                (256, "256 MiB"),
                (512, "512 MiB"),
                (1024, "1 GiB"),
                (2048, "2 GiB"),
                (4096, "4 GiB"),
                (8192, "8 GiB"),
            ],
            history.megabytes,
            |window, megabytes| window.app.config.history.megabytes = megabytes,
        )
        .muted("Days older than a week are kept as one reading a minute. When the space is used up the oldest days go first.")
        .text("Busiest processes kept every few seconds")
        .choice(
            "Busiest processes kept every few seconds",
            &[(4, "4"), (8, "8"), (16, "16"), (32, "32")],
            history.top,
            |window, top| window.app.config.history.top = top,
        )
        .muted("Of each ranking: processor, memory, transfer and graphics. While a window is open, transfer and graphics are those the window measures.");
    let key = card.field_key("Follow a process");
    let typed = cx
        .ui
        .settings
        .controls
        .draft(key)
        .unwrap_or_default()
        .trim()
        .to_owned();
    let room = history.follow.len() < heresia_core::history::MOST_FOLLOW;
    let known = history
        .follow
        .iter()
        .any(|name| name.eq_ignore_ascii_case(&typed));
    let follow = move |window: &mut super::super::Window, name: String| {
        let name = name.trim().to_owned();
        let follow = &mut window.app.config.history.follow;
        if HistoryConfig::valid_name(&name)
            && follow.len() < heresia_core::history::MOST_FOLLOW
            && !follow.iter().any(|kept| kept.eq_ignore_ascii_case(&name))
        {
            follow.push(name);
            window.ui.settings.controls.clear_draft(key);
        }
    };
    let add = Button::new(salt, "Follow", move |window| {
        if let Some(name) = window.ui.settings.controls.draft(key).map(str::to_owned) {
            follow(window, name);
        }
    })
    .enabled(room && !known && HistoryConfig::valid_name(&typed));
    card.text("Followed processes")
        .muted(
            "A process with one of these names is kept whenever it runs, however little it uses.",
        )
        .field(
            "Follow a process",
            "",
            "Process name",
            xen::InputKind::Text,
            true,
            Some(add),
            follow,
        );
    for name in &history.follow {
        let remove = name.clone();
        card.line(
            name.clone(),
            Ink::Text,
            vec![super::rows::Inline::Button(
                Button::new(salt, "Stop following", move |window| {
                    window
                        .app
                        .config
                        .history
                        .follow
                        .retain(|kept| *kept != remove);
                })
                .keyed(super::rows::key((salt, "unfollow", name)))
                .named(format!("Stop following {name}")),
            )],
        );
    }
    card.toggle(
        "Keep recording after the window closes",
        "A Heresia process with no window goes on recording after the last window closes, reading the system every 5 seconds, and lets go of the files when a window opens. Without it, the time Heresia is closed shows as a gap.",
        history.background,
        !app.demo && history.enabled,
        |window, value| window.app.config.history.background = value,
    );
    let (on, known) = match &app.past.service {
        Some(Ok((enabled, _))) => (*enabled, true),
        _ => (false, false),
    };
    card.toggle(
        "Start recording when you sign in",
        "The system starts the recorder with your session, with no window. It records only while the two switches above are on.",
        on,
        !app.demo && known && (on || (history.enabled && history.background)),
        |window, value| window.dispatch(move |app, fx| app.set_recording_service(fx, value)),
    );
    match &app.past.service {
        Some(Ok((true, running))) => {
            card.muted(if *running {
                "The recorder the system started is running."
            } else {
                "The recorder starts at your next sign-in."
            });
        }
        Some(Err(error)) => {
            card.styled(error.clone(), Ink::Bad, 13.);
        }
        _ => {}
    }
    let days = app
        .past
        .status
        .as_ref()
        .and_then(|status| status.as_ref().ok())
        .map_or(0, |status| status.days);
    if app.past.clear_confirm {
        card.styled(
            "Everything recorded is removed, on disk and in memory. This cannot be undone.",
            Ink::Bad,
            13.,
        )
        .buttons(vec![
            Button::new(salt, "Remove the history", |window| {
                window.app.past.clear_confirm = false;
                window.dispatch(|app, fx| app.clear_history(fx));
            }),
            Button::new(salt, "Keep it", |window| {
                window.app.past.clear_confirm = false;
            }),
        ]);
    } else {
        card.buttons(vec![
            Button::new(salt, "Remove the history…", |window| {
                window.app.past.clear_confirm = true;
            })
            .enabled(!app.demo && days != 0),
        ]);
    }
    card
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
    cards.extend(shell_picker(cx));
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

/// The piece of GNOME Shell that lets Identify window and Kill window reach every window. Shown only where the
/// desktop takes it: a GNOME Wayland session.
fn shell_picker(cx: &mut Cx) -> Option<Card> {
    use heresia_app::shell_picker::Offer;
    let outside = &cx.app.shortcuts.outside;
    if outside.picker_offer == Offer::No {
        return None;
    }
    let mut card = Card::plain("window picker").gap(6.);
    let salt = card.salt();
    card.heading("Window picker for GNOME");
    if outside.picker_offer == Offer::Sandboxed {
        card.text(
            "On GNOME only the shell can say whose window was pressed. Heresia can add a small piece to GNOME Shell for that, but not from inside Flatpak: here Identify window and Kill window reach the windows of X11 applications only.",
        );
        return Some(card);
    }
    if outside.picker_pending {
        card.styled("Reading GNOME's extension settings…", Ink::Muted, 13.);
    }
    if let Some(error) = &outside.picker_error {
        card.styled(error.clone(), Ink::Bad, 13.);
    }
    let Some(status) = &outside.picker else {
        return Some(card);
    };
    card.text(status.note.clone());
    card.muted(
        "A small piece of GNOME Shell, kept with your extensions. It answers only while Heresia asks which window you press, names that window's process and title, and changes nothing.",
    );
    let pending = outside.picker_pending;
    let run =
        |action: PickerAction| move |window: &mut super::super::Window| window.shell_picker(action);
    card.buttons(vec![
        Button::new(salt, "Add to GNOME Shell", run(PickerAction::Add))
            .enabled(!pending && status.addable()),
        Button::new(salt, "Remove from GNOME Shell", run(PickerAction::Remove))
            .enabled(!pending && status.removable()),
    ]);
    Some(card)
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
