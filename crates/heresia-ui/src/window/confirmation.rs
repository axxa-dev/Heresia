//! Presentation for pending actions. Admission and resolution stay with each workspace.
use super::{
    Action, Cx, Window,
    paint::{Palette, Rgb, Text, ink, tone},
    ui,
};
use crate::app::{Workbench, containers, process_actions};
use crate::locale::{t, tr};
use xen::{Description, Event, ListState, Rect, Role};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Shade,
    Card,
    Body,
    Cancel,
    Alternative,
    Accept,
}

/// What the dialog keeps between frames.
#[derive(Default)]
pub(super) struct State {
    presence: ui::Presence,
    body: ListState,
    /// The intent shown, so a different one that takes its place starts at the top.
    shown: Option<Source>,
    /// The button the keyboard is on, by its place in the row. A dialog starts on Cancel.
    cursor: usize,
}

#[cfg(test)]
impl State {
    /// How far the details are scrolled.
    pub(super) fn scrolled(&self) -> f32 {
        self.body.offset()
    }
}

pub(super) fn showing(app: &Workbench) -> bool {
    app.plugin_confirm_open()
        || app.pending_control.is_some()
        || app.containers.pending.is_some()
        || app.installed.pending.is_some()
        || app.installed.pending_caches
        || app.service_state.confirming()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Source {
    Plugin(u64),
    Process,
    Container,
    Installed,
    Service,
}

/// The text of the pending intent.
struct Dialog {
    source: Source,
    title: String,
    target: String,
    caution: String,
    action: String,
    destructive: bool,
    alternative: Option<String>,
}

/// The application `key` belongs to, as its row names it, with the profile where that is another one: what Android stops.
pub(super) fn whole_application(app: &Workbench, key: heresia_core::ProcessKey) -> Option<String> {
    let entries = &app.snapshot.applications.entries;
    let owner = entries
        .iter()
        .find(|one| one.root == key || one.members.contains(&key))?;
    Some(match &owner.profile {
        Some(profile) => format!("{} · {profile}", owner.name),
        None => owner.name.clone(),
    })
}

fn dialog(app: &Workbench) -> Option<Dialog> {
    let dialog = if let Some(pending) = app.plugin_confirmation() {
        let owner = app
            .plugin_package(&pending.trigger.plugin)
            .map_or("", |package| package.manifest.name.as_str());
        let target = pending
            .trigger
            .target
            .as_str()
            .map_or_else(String::new, |text| {
                t!(
                    "Target: {value}",
                    value = text.chars().take(80).collect::<String>()
                )
            });
        Dialog {
            source: Source::Plugin(pending.id),
            title: format!("{}?", pending.label),
            target,
            caution: t!(
                "{text}\n\nRequested by the {owner} extension.",
                text = pending.text,
                owner = owner
            ),
            action: pending.label.clone(),
            destructive: pending.destructive,
            alternative: None,
        }
    } else if let Some(pending) = &app.pending_control {
        if let Some(group) = &app.pending_group {
            // One intent for every process of an application: the dialog names the application and how many
            // processes are about to end.
            let force = pending.action == heresia_core::ProcessAction::ForceEnd;
            Dialog {
                source: Source::Process,
                title: if force { t!("Force end all processes?") } else { t!("End all processes?") }.to_owned(),
                target: t!("{name} · {named} process(es)", name = pending.name, named = group.named),
                caution: if force {
                    t!("Every process of this application stops immediately without saving its work.")
                } else {
                    t!("Every process of this application is ended, children first. Unsaved work in it is lost.")
                }
                .to_owned(),
                action: if force { t!("Force end all") } else { t!("End all") }.to_owned(),
                destructive: true,
                alternative: None,
            }
        } else {
            let action = process_actions::action_label(pending.action, pending.tree);
            let caution = match (pending.action, pending.tree) {
                (heresia_core::ProcessAction::ForceEnd, _) if cfg!(target_os = "android") => {
                    t!(
                        "The whole application stops, with its services and everything it does in the background, until it is opened again."
                    )
                }
                (heresia_core::ProcessAction::Uninstall, _) => {
                    t!(
                        "The application is removed from this profile together with all of its data there. This cannot be undone. The same application in another profile stays."
                    )
                }
                (heresia_core::ProcessAction::ForceEnd, _) => {
                    t!("The process stops immediately without saving its work.")
                }
                (_, true) => t!("The process and every descendant are affected, children first."),
                _ => t!(
                    "This is a system process; ending or pausing it can affect the whole machine."
                ),
            };
            let (caution, alternative) = match &pending.service {
                Some(service) => (
                    t!(
                        "{name} is managed by {service} and may be restarted by it. Stopping the service keeps it from coming back.\n\n{caution}",
                        name = pending.name,
                        service = service.display(),
                        caution = caution
                    ),
                    Some(t!("Stop service").to_owned()),
                ),
                None => (caution.to_owned(), None),
            };
            let caution = match pending.window.as_deref() {
                Some(title) if !title.is_empty() => {
                    t!(
                        "This is the process of the window “{title}”.\n\n{caution}",
                        title = title,
                        caution = caution
                    )
                }
                Some(_) => t!(
                    "This is the process of the window you picked.\n\n{caution}",
                    caution = caution
                ),
                None => caution,
            };
            Dialog {
                source: Source::Process,
                title: format!("{action}?"),
                target: whole_application(app, pending.key)
                    .filter(|_| cfg!(target_os = "android"))
                    .unwrap_or_else(|| {
                        t!(
                            "{name} · PID {pid}",
                            name = pending.name,
                            pid = pending.key.pid
                        )
                    }),
                caution,
                action: action.into(),
                destructive: pending.action != heresia_core::ProcessAction::Resume,
                alternative,
            }
        }
    } else if let Some((container, action)) = &app.containers.pending {
        Dialog {
            source: Source::Container,
            title: t!("{action} container?", action = tr(action.label())),
            target: format!("{} · {}", container.name, container.engine.kind),
            caution: action.caution().into(),
            action: tr(action.label()).into(),
            destructive: *action != containers::Action::Start,
            alternative: None,
        }
    } else if app.installed.pending_caches {
        Dialog {
            source: Source::Installed,
            title: t!("Clear all caches?").into(),
            target: String::new(),
            caution: t!("Android clears the caches of all applications. They make them again, and may open slower the first time. Data and settings stay.").into(),
            action: t!("Clear all").into(),
            destructive: false,
            alternative: None,
        }
    } else if let Some((one, action)) = &app.installed.pending {
        Dialog {
            source: Source::Installed,
            title: format!("{}?", tr(action.label())),
            target: match &one.profile {
                Some(profile) => format!("{} · {profile}\n{}", one.name, one.package),
                None => format!("{}\n{}", one.name, one.package),
            },
            caution: super::installed_view::caution(*action).into(),
            action: tr(action.label()).into(),
            destructive: *action != heresia_core::installed::InstalledAction::ClearCache,
            alternative: None,
        }
    } else if let Some((id, action)) = &app.service_state.confirm {
        Dialog {
            source: Source::Service,
            title: match app.service_state.others.len() {
                0 => t!("{action} service?", action = tr(action.label())),
                others => t!("Stop {count} services?", count = others + 1),
            },
            target: {
                let mut target = if id.name.contains('/') {
                    super::tools::component_title(&id.name)
                } else {
                    id.display()
                };
                for other in &app.service_state.others {
                    target.push_str(", ");
                    target.push_str(&super::tools::component_title(&other.name));
                }
                let theme = Palette::of(&app.config);
                match super::profile_mark::Mark::of_service(app, theme, &id.name) {
                    Some(profile) => format!("{target} · {}", profile.name()),
                    None => target,
                }
            },
            caution: t!("Stopping or disabling a service can interrupt features that depend on it. The system may ask for authorization.").into(),
            action: tr(action.label()).into(),
            destructive: !matches!(
                action,
                heresia_core::ServiceAction::Start | heresia_core::ServiceAction::Enable
            ),
            alternative: None,
        }
    } else {
        return None;
    };
    Some(if app.demo {
        Dialog {
            caution: t!(
                "{caution}\n\nDemo preview: no processes will be changed.",
                caution = dialog.caution
            ),
            ..dialog
        }
    } else {
        dialog
    })
}

const PADDING: f32 = 18.;
const GAP: f32 = 12.;
const BUTTON_HEIGHT: f32 = 36.;

pub(super) fn paint(cx: &mut Cx, window: Rect) {
    let dialog = dialog(cx.app);
    let instant = ui::instant(cx.app);
    let progress = cx
        .ui
        .confirmation
        .presence
        .progress(cx.s, dialog.is_some(), instant);
    let Some(dialog) = dialog else {
        cx.ui.confirmation.shown = None;
        return;
    };
    if cx.ui.confirmation.shown != Some(dialog.source) {
        cx.ui.confirmation.shown = Some(dialog.source);
        cx.ui.confirmation.body = ListState::default();
        cx.ui.confirmation.cursor = 0;
    }
    let cursor = cx.ui.confirmation.cursor;
    let theme = cx.t;
    let width = 540.0_f32.min(window.w - 24.);
    let inner_w = width - 2. * PADDING;
    let title = Text::new(&dialog.title, 21., theme.text)
        .title()
        .wrapped()
        .lines(2);
    let title_h = title.height(cx.f, inner_w);
    let target =
        (!dialog.target.is_empty()).then(|| Text::new(&dialog.target, 14., theme.text).wrapped());
    let target_h = target
        .as_ref()
        .map_or(0., |text| text.height(cx.f, inner_w) + 8.);
    let caution = Text::new(&dialog.caution, 14., theme.muted).wrapped();
    let caution_h = caution.height(cx.f, inner_w);
    let content_h = target_h + caution_h;
    let body_room = (window.h - 160.).clamp(36., 290.);
    let body_h = content_h.min(body_room);
    let height = PADDING * 2. + title_h + GAP + body_h + GAP + BUTTON_HEIGHT;
    let faces = cx.f;
    ui::modal(
        cx,
        window,
        (Action::Confirm(Act::Shade), Action::Confirm(Act::Card)),
        &dialog.title,
        (width, height),
        progress,
        |cx, card| {
            let inner = card.inset(PADDING, PADDING);
            // Red where something can be lost.
            let edge = if dialog.destructive {
                tone(theme, heresia_api::api::Tone::Bad)
            } else {
                theme.accent
            };
            super::hero::held(cx.s, card, edge, progress);
            title.paint(cx.s, faces, Rect::new(inner.x, inner.y, inner.w, title_h));
            let body = Rect::new(inner.x, inner.y + title_h + GAP, inner.w, body_h);
            let mut state = std::mem::take(&mut cx.ui.confirmation.body);
            state.content(
                cx.s,
                body,
                content_h,
                20.,
                Action::Confirm(Act::Body),
                |s, area| {
                    if let Some(target) = target {
                        target.paint(s, faces, Rect::new(area.x, area.y, area.w, target_h - 8.));
                    }
                    caution.paint(
                        s,
                        faces,
                        Rect::new(area.x, area.y + target_h, area.w, caution_h),
                    );
                },
            );
            cx.ui.confirmation.body = state;
            // The one danger colour the application already uses, not a second red.
            let warning = tone(theme, heresia_api::api::Tone::Bad);
            let row_y = inner.y + inner.h - BUTTON_HEIGHT;
            let buttons = buttons(&dialog);
            let count = buttons.len() as f32;
            let button_w = (inner.w - 8. * (count - 1.)) / count;
            for (index, (act, label)) in buttons.into_iter().enumerate() {
                let rect = Rect::new(
                    inner.x + index as f32 * (button_w + 8.),
                    row_y,
                    button_w,
                    BUTTON_HEIGHT,
                );
                let danger = match act {
                    Act::Alternative => Some(warning),
                    Act::Accept => dialog.destructive.then_some(warning),
                    _ => None,
                };
                let look = Look {
                    danger,
                    cancel: act == Act::Cancel,
                    keyboard: index == cursor,
                };
                action_button(cx, Action::Confirm(act), rect, label, look);
            }
        },
    );
}

/// The buttons of the dialog, left to right: Cancel first.
fn buttons(dialog: &Dialog) -> Vec<(Act, &str)> {
    let mut buttons = vec![(Act::Cancel, t!("Cancel"))];
    if let Some(alternative) = &dialog.alternative {
        buttons.push((Act::Alternative, alternative.as_str()));
    }
    buttons.push((Act::Accept, dialog.action.as_str()));
    buttons
}

/// How a button of the dialog looks: in the danger colour, as the quiet Cancel, with the keyboard on it.
struct Look {
    danger: Option<Rgb>,
    cancel: bool,
    keyboard: bool,
}

/// The keys of the dialog, which owns the keyboard: Tab, Shift+Tab and the side arrows move along its buttons,
/// Enter and Space press the one the keyboard is on.
pub(super) fn key(window: &mut Window, key: &xen::Keystroke) -> bool {
    use xen::{KeyValue, NamedKey};
    let Some(dialog) = dialog(&window.app) else {
        return false;
    };
    let buttons = buttons(&dialog);
    let count = buttons.len();
    let cursor = window.ui.confirmation.cursor.min(count - 1);
    let back = key.modifiers.shift();
    match key.key {
        KeyValue::Named(NamedKey::Tab) => {
            window.ui.confirmation.cursor = if back {
                (cursor + count - 1) % count
            } else {
                (cursor + 1) % count
            };
        }
        KeyValue::Named(NamedKey::ArrowLeft) => {
            window.ui.confirmation.cursor = cursor.saturating_sub(1)
        }
        KeyValue::Named(NamedKey::ArrowRight) => {
            window.ui.confirmation.cursor = (cursor + 1).min(count - 1)
        }
        KeyValue::Named(NamedKey::Enter) | KeyValue::Character(" ") if !key.repeat => {
            let act = buttons[cursor].0;
            return event(window, act, Event::Press);
        }
        _ => return false,
    }
    true
}

/// The name of the button the keyboard is on in the open dialog.
#[cfg(test)]
pub(super) fn keyboard_button(window: &Window) -> Option<String> {
    let dialog = dialog(&window.app)?;
    buttons(&dialog)
        .get(window.ui.confirmation.cursor)
        .map(|(_, label)| (*label).to_owned())
}

fn action_button(cx: &mut Cx, id: Action, rect: Rect, label: &str, look: Look) {
    let Look {
        danger,
        cancel,
        keyboard,
    } = look;
    let theme = cx.t;
    let focused = keyboard;
    let hovered = cx.s.feedback.hovered == Some(id);
    let ring = danger.unwrap_or(theme.text);
    let fill = match danger {
        Some(tint) => super::paint::mixed(tint, theme.panel, 28. / 255.),
        None if cancel || hovered => super::paint::mixed(theme.muted, theme.panel, 20. / 255.),
        None => theme.panel,
    };
    let fill = if hovered && danger.is_some() {
        super::paint::mixed(ring, fill, 0.08)
    } else {
        fill
    };
    let edge = super::paint::mixed(ring, fill, if focused { 216. } else { 72. } / 255.);
    let width = if focused { 1.5 } else { 1. };
    let faces = cx.f;
    cx.s.describe(
        Description::new(Role::Button, rect).target(id).name(label),
        |s| {
            s.quad(rect, 7., ink(edge));
            s.quad(rect.inset(width, width), 7. - width, ink(fill));
            Text::new(label, 13., danger.unwrap_or(theme.text))
                .semibold()
                .center()
                .paint(s, faces, rect.inset(8., 0.));
            s.control(rect, id);
            s.cursor(rect, xen::Cursor::Pointer);
        },
    );
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match (act, event) {
        (Act::Body, Event::Scroll(by)) => window.ui.confirmation.body.scroll(by),
        (Act::Cancel, Event::Press) => {
            decide(window, false);
            true
        }
        (Act::Accept, Event::Press) => {
            decide(window, true);
            true
        }
        (Act::Alternative, Event::Press) => {
            window.dispatch(|app, _| app.stop_service_instead());
            true
        }
        // The shade and the card take every other press, so nothing under the dialog answers it.
        (Act::Shade | Act::Card, _) => true,
        _ => false,
    }
}

/// Answer the intent shown.
fn decide(window: &mut Window, confirmed: bool) {
    window.dispatch(|app, _| {
        if let Some(pending) = app.plugin_confirmation() {
            if let Err(reason) = app.answer_plugin_confirmation(pending.id, confirmed) {
                app.status = reason;
            }
        } else if app.pending_control.is_some() {
            app.resolve_process_confirmation(confirmed);
        } else if app.containers.pending.is_some() {
            app.confirm_container(confirmed);
        } else if app.installed.pending.is_some() || app.installed.pending_caches {
            app.confirm_installed(confirmed);
        } else if app.service_state.confirm.is_some() {
            app.resolve_service_confirmation(confirmed);
        }
    });
}
