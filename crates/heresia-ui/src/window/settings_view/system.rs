use super::*;
use crate::window::outside_keys::DesktopAction;
use heresia_app::desktop_shortcut::Desktop;

pub(super) fn monitoring(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let sampling = link.clone();
    rect()
        .width(Size::fill())
        .spacing(10.)
        .padding(6.)
        .child(heading("Sampling", theme))
        .child(
            label()
                .color(theme.text)
                .text(format!("Refresh interval · {} ms", app.config.interval_ms)),
        )
        .child(
            Slider::new(move |value: f64| {
                sampling.dispatch(|app, _| {
                    app.config.interval_ms = (value * 2.39).round() as u64 * 250 + 250;
                    if let Some(monitor) = &app.monitor {
                        monitor.set_interval(Duration::from_millis(app.config.interval_ms));
                    }
                })
            })
            .value((app.config.interval_ms.saturating_sub(250) as f64) / 597.5)
            .size(Size::px(280.))
            .scroll_enabled(false),
        )
        .child(paragraph().color(theme.muted).span(
            "Monitoring is read-only. Unavailable driver counters are not replaced with zeros.",
        ))
        .child(performance_view::graph_settings(link, app, theme))
        .into_element()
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

pub(super) fn keyboard(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let map = Keymap::build(&app.config.keybinds).ok();
    let reset = link.clone();
    let outside = &app.shortcuts.outside;
    rect().width(Size::fill()).spacing(8.).padding(6.)
        .child(paragraph().color(theme.muted).span(
            "Add up to three shortcuts per action. Select a shortcut to replace it, Backspace to remove it, or Escape to cancel recording.",
        ))
        .maybe_child(app.shortcut_error.as_ref().map(|error| {
            paragraph().width(Size::fill()).color(tone(theme, heresia_api::api::Tone::Bad)).span(error.clone())
        }))
        .child(toggle(
            link,
            theme,
            "Also while the window is not in front",
            outside_description(),
            app.config.bindings_outside,
            outside_supported(),
            |app, value| app.config.bindings_outside = value,
        ))
        .maybe_child(outside.note.as_ref().map(|note| {
            paragraph().width(Size::fill()).color(theme.muted).font_size(12.).span(note.clone())
        }))
        .child(desktop_shortcut(link, app, theme))
        .children(Command::ALL.into_iter().map(|command| {
            let bindings = map.as_ref().map_or(&[][..], |map| map.bindings(command));
            let slot_button = |replaces| {
                let slot = shortcuts::Slot { command, replaces };
                let recording = app.recording_shortcut == Some(slot);
                let title = if recording {
                    "Press keys…".into()
                } else {
                    replaces.as_ref().map_or_else(|| "+".into(), keybinds::format)
                };
                let link = link.clone();
                control(theme, recording, true)
                    .on_press(move |_| link.dispatch(|app, ui| {
                        ui.hide_search();
                        app.shortcut_error = None;
                        app.recording_shortcut = (!recording).then_some(slot);
                    }))
                    .child(
                        rect()
                            .maybe(replaces.is_none() && !recording, |el| {
                                el.a11y_alt(format!("Add shortcut: {}", command.label()))
                            })
                            .child(label().font_size(13.).color(theme.text).text(title)),
                    )
            };
            let reset = link.clone();
            rect()
                .width(Size::fill())
                .horizontal()
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .spacing(10.)
                .child(
                    label()
                        .width(Size::percent(44.))
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis)
                        .color(theme.text)
                        .text(command.label()),
                )
                .child(
                    ScrollView::new()
                        .direction(Direction::Horizontal)
                        .width(Size::flex(1.))
                        .height(Size::px(34.))
                        .show_scrollbar(false)
                        .child(
                            rect()
                                .height(Size::px(34.))
                                .horizontal()
                                .cross_align(Alignment::Center)
                                .spacing(6.)
                                .children(bindings.iter().map(|&stroke| slot_button(Some(stroke))))
                                .maybe_child((bindings.len() < keybinds::MAX_BINDINGS).then(|| slot_button(None)))
                                .maybe_child(app.config.keybinds.contains_key(command.id()).then(|| {
                                    button("Reset", theme, false, true, move || {
                                        reset.dispatch(|app, _| {
                                            app.recording_shortcut = None;
                                            app.reset_shortcut(command);
                                        })
                                    })
                                })),
                        ),
                )
        }))
        .child(button("Reset all shortcuts",theme,false,!app.config.keybinds.is_empty(),move || reset.dispatch(|app,_| {app.config.keybinds.clear();app.shortcut_error=None;app.recording_shortcut=None;})))
        .into_element()
}

/// "Open Heresia" on Ctrl+Shift+Escape, registered with the desktop so it also works when Heresia
/// is not running. The entry is read at startup; the buttons only appear where it can be written.
fn desktop_shortcut(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let outside = &app.shortcuts.outside;
    let mut card = rect()
        .width(Size::fill())
        .spacing(6.)
        .child(heading("Desktop shortcut", theme));
    if outside.desktop_pending {
        card = card.child(
            paragraph()
                .color(theme.muted)
                .span("Reading the desktop's shortcut settings…"),
        );
    }
    if let Some(error) = &outside.desktop_error {
        card = card.child(
            paragraph()
                .width(Size::fill())
                .color(tone(theme, heresia_api::api::Tone::Bad))
                .span(error.clone()),
        );
    }
    match &outside.desktop {
        None => card.child(
            paragraph().color(theme.muted).span(
                "Ctrl+Shift+Escape opens Heresia when registered with the desktop, even while Heresia is not running.",
            ),
        ),
        Some(status) => {
            card = card.child(paragraph().width(Size::fill()).color(theme.text).span(status.note.clone()));
            if let Some(conflict) = &status.conflict {
                card = card.child(
                    paragraph()
                        .width(Size::fill())
                        .color(tone(theme, heresia_api::api::Tone::Bad))
                        .span(conflict.clone()),
                );
            }
            if let Some(launcher) = &status.launcher {
                card = card.child(
                    paragraph()
                        .width(Size::fill())
                        .color(theme.muted)
                        .font_size(12.)
                        .span(format!("Starts: {}", launcher.display())),
                );
            }
            match &status.desktop {
                Desktop::Gnome => {
                    let can_register = !outside.desktop_pending
                        && !status.registered
                        && status.conflict.is_none()
                        && status.chord.is_some();
                    let register = link.clone();
                    let replace = link.clone();
                    let remove = link.clone();
                    let replace_label = status
                        .replaceable
                        .as_ref()
                        .filter(|_| !outside.desktop_pending && status.chord.is_some())
                        .map(|name| format!("Use the key for Heresia instead of “{name}”"));
                    card = card.child(
                        rect()
                            .horizontal()
                            .spacing(8.)
                            .child(button("Register with the desktop", theme, false, can_register, move || {
                                register.desktop_keys(DesktopAction::Register)
                            }))
                            .maybe_child(replace_label.map(|label| {
                                button(label, theme, false, true, move || {
                                    replace.desktop_keys(DesktopAction::Replace)
                                })
                            }))
                            .child(button("Remove from the desktop", theme, false, status.registered && !outside.desktop_pending, move || {
                                remove.desktop_keys(DesktopAction::Remove)
                            })),
                    );
                }
                Desktop::Windows => {
                    let register = link.clone();
                    let remove = link.clone();
                    let replace = link.clone();
                    let pending = outside.desktop_pending;
                    // Ctrl+Shift+Esc is Task Manager's place, offered instead of the sign-in helper.
                    let task_manager = status.replaceable.is_some()
                        || status.chord.as_deref() == Some("Ctrl+Shift+Escape");
                    let can_register =
                        !pending && !status.registered && status.conflict.is_none() && status.chord.is_some();
                    card = card.child(
                        rect()
                            .horizontal()
                            .spacing(8.)
                            .maybe_child((!task_manager).then(|| {
                                button("Start the helper with Windows", theme, false, can_register, move || {
                                    register.desktop_keys(DesktopAction::Register)
                                })
                            }))
                            .maybe_child(status.replaceable.as_ref().map(|_| {
                                button("Replace Task Manager", theme, false, !pending, move || {
                                    replace.desktop_keys(DesktopAction::Replace)
                                })
                            }))
                            .child(button(
                                if task_manager { "Give Ctrl+Shift+Esc back to Task Manager" } else { "Remove the helper" },
                                theme,
                                false,
                                status.registered && !pending,
                                move || remove.desktop_keys(DesktopAction::Remove),
                            )),
                    );
                }
                Desktop::Other(_) => {}
            }
            card
        }
    }
    .into_element()
}
