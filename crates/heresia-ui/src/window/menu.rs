//! The context menus of rows: entries grouped into submenus, rebuilt from the workbench every frame, with only how
//! the menu is being navigated kept by the window. A press, Enter, the Right arrow or a short rest of the pointer
//! opens a submenu; the Left arrow or Escape steps back; the whole menu fades out once the pointer has been away
//! from it for a grace period.
use super::{
    Action, Cx, Window,
    paint::{Text, Weight, ink},
    processes::{app_menu, context_actions},
    service_menu,
    ui::{self, Presence},
};
use crate::app::Workbench;
use crate::locale::t;
use heresia_core::{ProcessKey, ServiceId};
use std::time::{Duration, Instant};
use xen::{Description, Event, KeyValue, Keystroke, NamedKey, Rect, Role};

/// How long the pointer may stay away from the menu before it starts to close.
pub(super) const GRACE: Duration = if cfg!(test) {
    Duration::from_millis(500)
} else {
    Duration::from_millis(750)
};
/// Pointer rest time on a submenu entry before it opens by itself.
const SUBMENU_INTENT: Duration = if cfg!(test) {
    Duration::from_millis(30)
} else {
    Duration::from_millis(140)
};
const WIDTH: f32 = 236.;
const ROW: f32 = 29.;
const TOUCHED_ROW: f32 = 46.;
const PAD: f32 = 6.;
const RULE: f32 = 9.;
const SLIDE: f32 = 8.;
/// What a menu keeps from the window's edge.
const EDGE: f32 = 8.;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Entry<A> {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    /// Muted text at the right edge: a signal name, a shortcut.
    pub hint: Option<String>,
    /// The current value of a choice; shown highlighted with a check.
    pub checked: bool,
    /// It takes away what does not come back: written in red.
    pub danger: bool,
    pub kind: Kind<A>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind<A> {
    Run(A),
    /// Groups of entries separated by a rule.
    Branch(Vec<Vec<Entry<A>>>),
}

impl<A> Entry<A> {
    pub fn run(title: impl Into<String>, enabled: bool, action: A) -> Self {
        let title = title.into();
        Self {
            id: title.clone(),
            title,
            enabled,
            hint: None,
            checked: false,
            danger: false,
            kind: Kind::Run(action),
        }
    }

    pub fn branch(title: impl Into<String>, enabled: bool, groups: Vec<Vec<Self>>) -> Self {
        let title = title.into();
        Self {
            id: title.clone(),
            title,
            enabled: enabled && groups.iter().any(|group| !group.is_empty()),
            hint: None,
            checked: false,
            danger: false,
            kind: Kind::Branch(groups),
        }
    }

    /// A stable identity for saved ordering; titles may change with the language or plugin.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    pub fn hint(mut self, hint: Option<&str>) -> Self {
        self.hint = hint.map(str::to_owned);
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    fn map<B>(self, wrap: &impl Fn(A) -> B) -> Entry<B> {
        Entry {
            id: self.id,
            title: self.title,
            enabled: self.enabled,
            hint: self.hint,
            checked: self.checked,
            danger: self.danger,
            kind: match self.kind {
                Kind::Run(action) => Kind::Run(wrap(action)),
                Kind::Branch(groups) => Kind::Branch(
                    groups
                        .into_iter()
                        .map(|group| group.into_iter().map(|entry| entry.map(wrap)).collect())
                        .collect(),
                ),
            },
        }
    }

    /// The leaves of a submenu, in order, rules left out.
    fn leaves(&self) -> impl Iterator<Item = &Entry<A>> {
        let groups: &[Vec<Entry<A>>] = match &self.kind {
            Kind::Branch(groups) => groups,
            Kind::Run(_) => &[],
        };
        groups.iter().flatten()
    }
}

/// Which row's menu is open. The workbench keeps it, so the window reads it from there.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Source {
    Process(ProcessKey),
    Application(String),
    Service(ServiceId),
}

/// What a leaf does, for whichever menu it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Leaf {
    Process(context_actions::Action),
    Application(app_menu::Action),
    Service(service_menu::Action),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// Everything around the menu: a press there closes it.
    Backdrop,
    /// Escape or Back.
    Back,
    /// The panes themselves, so the pointer counts as inside between entries.
    Pane,
    /// An entry of the first pane.
    Root(u16),
    /// A leaf of the open submenu, counted across its groups.
    Leaf(u16),
}

/// How the open menu is being navigated.
#[derive(Default)]
pub(super) struct State {
    /// The menu these belong to: another one starts afresh.
    shown: Option<Source>,
    /// The open submenu: the index of its entry and the top of that entry.
    sub: Option<(usize, f32)>,
    /// The submenu entry the pointer rests on, and since when.
    rest: Option<(usize, Instant)>,
    /// The entry whose submenu a key closed: the pointer still resting on it does not open it again until it
    /// leaves the entry.
    closed_under_pointer: Option<usize>,
    /// The entry the keyboard is on: in the submenu or not, and its index there.
    focus: Option<(bool, usize)>,
    /// The menu was opened by a key: its first entry takes the keyboard when it is first composed.
    pub(super) from_keyboard: bool,
    inside: bool,
    away: Option<Instant>,
    fading: bool,
    presence: Presence,
    /// The first pane as last composed.
    root: Rect,
}

/// The menu that is open, and where it was asked for.
pub(super) fn open(app: &Workbench) -> Option<(Source, [f32; 2])> {
    if let Some((key, at)) = app.process_menu {
        return Some((Source::Process(key), at));
    }
    if let Some((id, at)) = &app.app_menu {
        return Some((Source::Application(id.clone()), *at));
    }
    if let Some((id, at)) = &app.service_state.menu {
        return Some((Source::Service(id.clone()), *at));
    }
    None
}

fn entries(app: &Workbench, source: &Source) -> Option<Vec<Entry<Leaf>>> {
    fn all<A>(entries: Vec<Entry<A>>, wrap: impl Fn(A) -> Leaf) -> Vec<Entry<Leaf>> {
        entries.into_iter().map(|entry| entry.map(&wrap)).collect()
    }
    Some(match source {
        Source::Process(key) => {
            let mut entries = context_actions::entries(app, *key)?;
            context_actions::mark_current_priority(&mut entries, app.menu_priority);
            all(entries, Leaf::Process)
        }
        Source::Application(id) => all(app_menu::entries(app, id)?, Leaf::Application),
        Source::Service(id) => all(service_menu::entries(app, id), Leaf::Service),
    })
}

/// The title of the entry the keyboard is on in the open menu.
#[cfg(test)]
pub(super) fn keyboard_entry(window: &Window) -> Option<String> {
    let state = &window.ui.menu;
    let (in_sub, index) = state.focus?;
    let (source, _) = open(&window.app)?;
    let entries = entries(&window.app, &source)?;
    if !in_sub {
        return entries.get(index).map(|entry| entry.title.clone());
    }
    let (opened, _) = state.sub?;
    let Kind::Branch(groups) = &entries.get(opened)?.kind else {
        return None;
    };
    groups
        .iter()
        .flatten()
        .nth(index)
        .map(|entry| entry.title.clone())
}

fn close(app: &mut Workbench, source: &Source) {
    match source {
        Source::Process(_) => {
            app.process_menu = None;
            app.menu_priority = None;
        }
        Source::Application(_) => app.app_menu = None,
        Source::Service(_) => app.service_state.menu = None,
    }
}

/// Close whichever menu is open.
pub(super) fn dismiss(window: &mut Window) {
    if let Some((source, _)) = open(&window.app) {
        close(&mut window.app, &source);
    }
    window.ui.menu = State::default();
}

fn row_height(ui: &super::Ui) -> f32 {
    if ui.phone.on { TOUCHED_ROW } else { ROW }
}

/// The height of a pane of `rows` entries in `groups` groups, each `row` high.
fn pane_height(rows: usize, groups: usize, row: f32) -> f32 {
    rows as f32 * row + groups.saturating_sub(1) as f32 * RULE + 2. * PAD
}

pub(super) fn paint(cx: &mut Cx, window: Rect) {
    let Some((source, at)) = open(cx.app) else {
        cx.ui.menu = State::default();
        return;
    };
    let Some(entries) = entries(cx.app, &source) else {
        // The process or application went away while its menu was open.
        close(cx.app, &source);
        cx.ui.menu = State::default();
        return;
    };
    if cx.ui.menu.shown.as_ref() != Some(&source) {
        let keyboard = cx.ui.menu.from_keyboard;
        cx.ui.menu = State {
            shown: Some(source.clone()),
            focus: keyboard
                .then(|| entries.iter().position(|entry| entry.enabled))
                .flatten()
                .map(|first| (false, first)),
            ..State::default()
        };
    }
    let instant = ui::instant(cx.app);
    let now = cx.s.now();
    let hovered = cx.s.feedback.hovered;
    let row_height = row_height(cx.ui);
    let state = &mut cx.ui.menu;

    // The pointer leaving starts the grace period; coming back cancels it.
    let inside = matches!(
        hovered,
        Some(Action::Menu(Act::Pane | Act::Root(_) | Act::Leaf(_)))
    );
    if inside {
        state.away = None;
        state.fading = false;
    } else if state.inside && state.away.is_none() {
        state.away = Some(now);
    }
    state.inside = inside;
    if let Some(away) = state.away {
        let gone = now.saturating_duration_since(away);
        let exit = if instant {
            Duration::ZERO
        } else {
            Duration::from_millis(ui::EXIT_MS)
        };
        if gone >= GRACE + exit {
            close(cx.app, &source);
            cx.ui.menu = State::default();
            return;
        }
        state.fading = gone >= GRACE;
        let next = if gone < GRACE {
            GRACE - gone
        } else {
            GRACE + exit - gone
        };
        cx.s.request_frame_in(next);
    }

    let root_height = pane_height(entries.len(), 1, row_height).min(window.h - 2. * EDGE);
    let root = Rect::new(
        at[0].clamp(window.x, (window.x + window.w - WIDTH - EDGE).max(window.x)),
        at[1].clamp(
            window.y,
            (window.y + window.h - root_height - EDGE).max(window.y),
        ),
        WIDTH,
        root_height,
    );
    state.root = root;
    let row_top = |index: usize| root.y + PAD + index as f32 * row_height;

    // A short rest on a submenu entry opens it; resting on a plain entry closes the open one.
    match hovered {
        Some(Action::Menu(Act::Root(index))) => {
            let index = usize::from(index);
            match entries.get(index) {
                Some(
                    entry @ Entry {
                        kind: Kind::Branch(_),
                        ..
                    },
                ) if entry.enabled => {
                    if state.closed_under_pointer != Some(index)
                        && state.sub.map(|(open, _)| open) != Some(index)
                    {
                        state.closed_under_pointer = None;
                        match state.rest {
                            Some((resting, since)) if resting == index => {
                                let rested = now.saturating_duration_since(since);
                                if rested >= SUBMENU_INTENT {
                                    state.sub = Some((index, row_top(index)));
                                    state.rest = None;
                                } else {
                                    cx.s.request_frame_in(SUBMENU_INTENT - rested);
                                }
                            }
                            _ => {
                                state.rest = Some((index, now));
                                cx.s.request_frame_in(SUBMENU_INTENT);
                            }
                        }
                    }
                }
                _ => {
                    state.rest = None;
                    state.sub = None;
                    state.closed_under_pointer = None;
                }
            }
        }
        _ => {
            state.rest = None;
            state.closed_under_pointer = None;
        }
    }

    let progress = state.presence.progress(cx.s, !state.fading, instant);
    let slide = (1. - progress) * SLIDE;
    let (sub, focus) = (state.sub, state.focus);
    let name = match source {
        Source::Process(_) => t!("Process actions"),
        Source::Application(_) => t!("Application actions"),
        Source::Service(_) => t!("Service actions"),
    };
    cx.s.modal(|s| {
        s.hit(window, Action::Menu(Act::Backdrop));
        s.on_key(xen::Key::Back, Action::Menu(Act::Back));
    });
    let theme = cx.t;
    let faces = cx.f;
    let (app, ui_state, kit) = (&mut *cx.app, &mut *cx.ui, cx.kit);
    cx.s.opacity(progress, |s| {
        let mut cx = Cx {
            s,
            app,
            ui: ui_state,
            t: theme,
            f: faces,
            kit,
        };
        let root = Rect::new(root.x, root.y - slide, root.w, root.h);
        pane(&mut cx, root, name, |cx, body| {
            for (index, entry) in entries.iter().enumerate() {
                let rect = Rect::new(
                    body.x,
                    body.y + index as f32 * row_height,
                    body.w,
                    row_height - 2.,
                );
                let opened = sub.is_some_and(|(open, _)| open == index);
                let focused = focus == Some((false, index));
                row(
                    cx,
                    Action::Menu(Act::Root(index as u16)),
                    rect,
                    entry,
                    opened,
                    focused,
                );
            }
        });
        let Some((index, top)) = sub else {
            return;
        };
        let Some(Entry {
            kind: Kind::Branch(groups),
            title,
            ..
        }) = entries.get(index)
        else {
            return;
        };
        let rows = groups.iter().map(Vec::len).sum();
        let height = pane_height(rows, groups.len(), row_height).min(window.h - 2. * EDGE);
        let right = root.x + WIDTH - 4.;
        let left = if right + WIDTH <= window.x + window.w - 4. {
            right
        } else {
            (root.x - WIDTH + 4.).max(window.x)
        };
        let top = (top - PAD - 3.).clamp(
            window.y,
            (window.y + window.h - height - EDGE).max(window.y),
        );
        let rect = Rect::new(left, top - slide, WIDTH, height);
        pane(&mut cx, rect, title, |cx, body| {
            let mut y = body.y;
            let mut leaf = 0_usize;
            for (position, group) in groups.iter().enumerate() {
                if position > 0 {
                    let line = Rect::new(body.x + 4., y + (RULE - 1.) / 2., body.w - 8., 1.);
                    cx.s.quad(line, 0., ink(cx.t.muted_at(60, cx.t.panel)));
                    y += RULE;
                }
                for entry in group {
                    let rect = Rect::new(body.x, y, body.w, row_height - 2.);
                    let focused = focus == Some((true, leaf));
                    row(
                        cx,
                        Action::Menu(Act::Leaf(leaf as u16)),
                        rect,
                        entry,
                        false,
                        focused,
                    );
                    y += row_height;
                    leaf += 1;
                }
            }
        });
    });
}

/// A pane of the menu: a card that keeps the pointer inside, with its entries clipped to it.
fn pane(cx: &mut Cx, rect: Rect, name: &str, entries: impl FnOnce(&mut Cx, Rect)) {
    let theme = cx.t;
    cx.s.quad(rect, 8., ink(theme.accent_at(43, theme.background)));
    cx.s.quad(rect.inset(1., 1.), 7., ink(theme.panel));
    cx.s.hit(rect, Action::Menu(Act::Pane));
    let body = rect.inset(PAD, PAD);
    let (app, ui_state, faces, kit) = (&mut *cx.app, &mut *cx.ui, cx.f, cx.kit);
    cx.s.describe(Description::new(Role::List, rect).name(name), |s| {
        s.clip(body, |s| {
            let mut cx = Cx {
                s,
                app,
                ui: ui_state,
                t: theme,
                f: faces,
                kit,
            };
            entries(&mut cx, body);
        });
    });
}

/// One entry: its title, and at the right edge a check, a hint, or the sign of a submenu.
fn row(cx: &mut Cx, id: Action, rect: Rect, entry: &Entry<Leaf>, opened: bool, focused: bool) {
    let theme = cx.t;
    let faces = cx.f;
    let branch = matches!(entry.kind, Kind::Branch(_));
    let (app, ui_state, kit) = (&mut *cx.app, &mut *cx.ui, cx.kit);
    cx.s.describe(
        Description::new(Role::Button, rect)
            .target(id)
            .value(xen::Value::Selected(entry.checked))
            .name(&entry.title),
        |s| {
            let mut cx = Cx {
                s,
                app,
                ui: ui_state,
                t: theme,
                f: faces,
                kit,
            };
            ui::control_face(
                &mut cx,
                id,
                rect,
                entry.checked || opened,
                entry.enabled,
                theme.panel,
            );
            if focused {
                cx.s.quad(rect, 6., ink(theme.accent));
                cx.s.quad(rect.inset(1., 1.), 5., ink(theme.fill));
            }
            let color = if entry.enabled && entry.danger {
                super::paint::tone(theme, heresia_api::api::Tone::Bad)
            } else if entry.enabled {
                theme.text
            } else {
                theme.muted
            };
            let trailing = if branch {
                Some("›")
            } else if entry.checked {
                Some("✓")
            } else {
                entry.hint.as_deref()
            };
            let trailing_w =
                trailing.map_or(0., |text| faces.width(text, 12., Weight::Normal) + 10.);
            let inner = rect.inset(10., 0.);
            Text::new(&entry.title, 13., color).paint(
                cx.s,
                faces,
                Rect::new(inner.x, inner.y, (inner.w - trailing_w).max(0.), inner.h),
            );
            if let Some(text) = trailing {
                let color = if entry.checked {
                    theme.accent
                } else {
                    theme.muted
                };
                Text::new(text, 12., color).end().paint(cx.s, faces, inner);
            }
            if entry.enabled {
                cx.s.control(rect, id);
                cx.s.cursor(rect, xen::Cursor::Pointer);
            }
        },
    );
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    if open(&window.app).is_none() {
        return false;
    }
    match (act, event) {
        (Act::Backdrop, Event::Press | Event::Secondary { .. }) => {
            dismiss(window);
            true
        }
        (Act::Back, Event::Press) => {
            back(window);
            true
        }
        (Act::Root(index), Event::Press) => {
            activate(window, false, usize::from(index));
            true
        }
        (Act::Leaf(index), Event::Press) => {
            activate(window, true, usize::from(index));
            true
        }
        // The panes take the pointer's other gestures, so nothing under them sees them; a drag is refused, so that
        // the press it began still arrives as a press.
        (Act::Pane | Act::Root(_) | Act::Leaf(_), event) => !matches!(event, Event::Drag(_)),
        _ => false,
    }
}

/// Escape and the Left arrow: close the open submenu and return to its entry, else close the menu.
fn back(window: &mut Window) {
    let state = &mut window.ui.menu;
    if let Some((index, _)) = state.sub.take() {
        state.rest = None;
        state.closed_under_pointer = Some(index);
        if state.focus.is_some() {
            state.focus = Some((false, index));
        }
        return;
    }
    dismiss(window);
}

/// Press an entry: a submenu opens, a leaf runs.
fn activate(window: &mut Window, in_sub: bool, index: usize) {
    let Some((source, at)) = open(&window.app) else {
        return;
    };
    let Some(entries) = entries(&window.app, &source) else {
        dismiss(window);
        return;
    };
    let entry = if in_sub {
        let Some((sub, _)) = window.ui.menu.sub else {
            return;
        };
        entries
            .get(sub)
            .and_then(|branch| branch.leaves().nth(index))
    } else {
        entries.get(index)
    };
    let Some(entry) = entry.filter(|entry| entry.enabled) else {
        return;
    };
    match &entry.kind {
        Kind::Branch(_) => {
            let row_height = row_height(&window.ui);
            let state = &mut window.ui.menu;
            state.sub = Some((index, state.root.y + PAD + index as f32 * row_height));
            if state.focus.is_some() {
                let first = entry.leaves().position(|leaf| leaf.enabled);
                state.focus = first.map(|first| (true, first)).or(state.focus);
            }
        }
        Kind::Run(leaf) => {
            let leaf = leaf.clone();
            close(&mut window.app, &source);
            window.ui.menu = State::default();
            run(window, source, at, leaf);
        }
    }
}

fn run(window: &mut Window, source: Source, at: [f32; 2], leaf: Leaf) {
    match (source, leaf) {
        (Source::Process(key), Leaf::Process(action)) => {
            context_actions::run(window, key, at, action)
        }
        (Source::Application(id), Leaf::Application(action)) => {
            app_menu::run(window, &id, at, action)
        }
        (Source::Service(id), Leaf::Service(action)) => service_menu::run(window, &id, action),
        _ => {}
    }
}

/// The keyboard of an open menu: the arrows move between entries and in and out of the submenu, Enter and Space
/// press, Escape steps back. Every other key is the menu's too, so nothing behind it acts on one.
pub(super) fn key(window: &mut Window, key: &Keystroke) -> bool {
    let Some((source, _)) = open(&window.app) else {
        return false;
    };
    let Some(entries) = entries(&window.app, &source) else {
        dismiss(window);
        return true;
    };
    let named = match key.key {
        KeyValue::Named(named) => named,
        // Space presses like Enter.
        KeyValue::Character(" ") => NamedKey::Enter,
        _ => return true,
    };
    let state = &mut window.ui.menu;
    let in_sub = state.sub.is_some() && state.focus.is_some_and(|(sub, _)| sub);
    let pane: Vec<bool> = match (in_sub, state.sub) {
        (true, Some((index, _))) => entries
            .get(index)
            .map(|branch| branch.leaves().map(|leaf| leaf.enabled).collect())
            .unwrap_or_default(),
        _ => entries.iter().map(|entry| entry.enabled).collect(),
    };
    let current = state.focus.map(|(_, index)| index);
    let step = |forward: bool| -> Option<usize> {
        let count = pane.len();
        (1..=count)
            .map(|offset| match current {
                None if forward => offset - 1,
                None => count - offset,
                Some(at) if forward => (at + offset) % count,
                Some(at) => (at + count - offset % count) % count,
            })
            .find(|&index| pane[index])
    };
    match named {
        NamedKey::ArrowDown | NamedKey::ArrowUp => {
            if let Some(index) = step(named == NamedKey::ArrowDown) {
                state.focus = Some((in_sub, index));
            }
        }
        NamedKey::Home | NamedKey::End => {
            let found = if named == NamedKey::Home {
                pane.iter().position(|&enabled| enabled)
            } else {
                pane.iter().rposition(|&enabled| enabled)
            };
            if let Some(index) = found {
                state.focus = Some((in_sub, index));
            }
        }
        NamedKey::ArrowRight if !in_sub => {
            if let Some((_, index)) = state.focus
                && matches!(
                    entries.get(index).map(|entry| &entry.kind),
                    Some(Kind::Branch(_))
                )
            {
                activate(window, false, index);
            }
        }
        NamedKey::ArrowLeft | NamedKey::Escape | NamedKey::GoBack | NamedKey::BrowserBack => {
            if in_sub || named != NamedKey::ArrowLeft {
                back(window);
            }
        }
        NamedKey::Enter if !key.repeat => {
            if let Some((sub, index)) = state.focus {
                activate(window, sub, index);
            }
        }
        _ => {}
    }
    true
}
