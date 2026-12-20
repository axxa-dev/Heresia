//! The Settings dialog: a column of sections and the page of the section shown, built each frame from the cards
//! its section makes (see [`rows`]). It fades in and out; a window left on the Extensions workspace shows the
//! Extensions section as its page, without the fade.
use super::{
    Action, Cx, Window, flow,
    glyph::Glyph,
    paint::{Text, ink, tone},
    ui,
};
use crate::{
    app::{
        contextual_search::{Scope, matches_text},
        preferences::Section,
    },
    config::Workspace,
    locale::Message,
};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use xen::{Description, Event, Rect, Role};

mod about;
mod appearance;
pub(super) mod rows;
mod system;
mod tables;

#[cfg(test)]
pub(super) use about::support::{KO_FI_URL, SUPPORT_LABEL};

/// Widest and tallest the Settings dialog grows; the window around it stays free for notices.
pub(super) const DIALOG_MAX_WIDTH: f32 = 980.;
const DIALOG_MAX_HEIGHT: f32 = 680.;
/// How wide the navigation column may be: enough for a 22 unit picture and a section name.
const NAV_MIN_WIDTH: f32 = 148.;
const NAV_MAX_WIDTH: f32 = 218.;
/// One navigation row, as Peersus draws its sidebar: a mark, the picture, the name.
const NAV_ROW_HEIGHT: f32 = 44.;
const NAV_ICON: f32 = 22.;
/// How long the page takes to fade in when another section is chosen.
const SECTION_FADE_MS: u64 = 145;

const SECTIONS: [(Section, Message); 9] = [
    (Section::Appearance, Message::Appearance),
    (Section::Tables, Message::Tables),
    (Section::Navigation, Message::Navigation),
    (Section::Monitoring, Message::Monitoring),
    (Section::Keyboard, Message::Binds),
    (Section::Plugins, Message::Extensions),
    (Section::Permissions, Message::Permissions),
    (Section::Diagnostics, Message::Diagnostics),
    (Section::About, Message::About),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Shade,
    Card,
    Close,
    Save,
    Section(Section),
    Nav,
    NavBar,
    Page,
    PageBar,
    /// A control of the page, by its key (see [`rows`]).
    Control(u64),
    /// A cell of a choice, by the choice's key and the cell's place.
    Choice(u64, u8),
}

fn act(act: Act) -> Action {
    Action::Settings(act)
}

/// What the dialog keeps between frames.
#[derive(Default)]
pub(super) struct State {
    presence: ui::Presence,
    /// The section last shown, kept while the dialog fades out so closing never flashes another page.
    shown: Option<Section>,
    /// When the section on screen was chosen and the window size then, for the cross-fade.
    changed: Option<(Instant, (f32, f32))>,
    page: flow::Page,
    nav: flow::Page,
    revealed: Option<std::ops::Range<f32>>,
    pub(super) controls: rows::Controls,
    /// The device groups of the toolbar graphs that are open.
    pub(super) open_groups: HashSet<String>,
    /// The address a browser could not be started for, set from the thread that tried.
    browser: Arc<Mutex<Option<&'static str>>>,
    /// When the support button's monitor started, and the seed of the trace it writes.
    pulse_started: Option<Instant>,
    pub(super) pulse_seed: u64,
    /// Addresses a test window was asked to open, instead of starting a browser.
    #[cfg(test)]
    pub(super) opened: Vec<&'static str>,
}

impl State {
    pub(super) fn browser_failed(&self) -> Option<&'static str> {
        self.browser.lock().ok().and_then(|failed| *failed)
    }

    /// How long the support button's monitor has been writing, wrapping every ten minutes.
    pub(super) fn pulse_seconds(&mut self, now: Instant) -> f32 {
        let started = *self.pulse_started.get_or_insert_with(|| {
            // Each showing writes a different trace.
            self.pulse_seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |since| u64::from(since.subsec_nanos()) | 1);
            now
        });
        now.saturating_duration_since(started).as_secs_f32() % 600.
    }
}

impl Window {
    /// Open `url` in the person's browser, on a thread of its own; a failure is told on the page.
    pub(super) fn open_url(&mut self, url: &'static str) {
        if let Ok(mut failed) = self.ui.settings.browser.lock() {
            *failed = None;
        }
        #[cfg(test)]
        {
            self.ui.settings.opened.push(url);
        }
        #[cfg(not(test))]
        {
            let failed = Arc::clone(&self.ui.settings.browser);
            let wake = Arc::clone(&self.wake);
            let _ = std::thread::Builder::new()
                .name("heresia-browser".into())
                .spawn(move || {
                    if !open_browser(url) {
                        if let Ok(mut slot) = failed.lock() {
                            *slot = Some(url);
                        }
                        wake.general();
                    }
                });
        }
    }
}

#[cfg(not(test))]
fn open_browser(url: &'static str) -> bool {
    use std::process::{Command, Stdio};
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new("rundll32.exe");
        command.args(["url.dll,FileProtocolHandler", url]);
        command
    };
    #[cfg(not(windows))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(url);
        command
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Whether the dialog covers the window: open, or the Extensions workspace showing its page.
pub(super) fn showing(app: &crate::app::Workbench) -> bool {
    app.settings_open || app.config.last_workspace == Workspace::Plugins
}

fn section_matches(section: Section, name: &str, query: &str) -> bool {
    let terms = match section {
        Section::Appearance => {
            "dark theme color interface scaling scale text size separately reduce motion transitions graphics renderer vulkan opengl software language locale limbă"
        }
        Section::Tables => {
            "row density compact standard spacious parent process tree properties selecting open columns visible name pid state status badges description image engine services containers linked service links confirmed dismissed unlink applications"
        }
        Section::Navigation => {
            "navigation bar position tab gap spacing order width layout quick graphs toolbar status summary selection segments top bottom hidden window buttons always shown on approach minimize maximize close"
        }
        Section::Monitoring => "refresh interval sampling update rate",
        Section::Keyboard => "keyboard shortcuts key bindings hotkeys",
        Section::Plugins => "extensions plugins store catalog install uninstall manifest",
        Section::Permissions => "permissions grant revoke enable approval capability access",
        Section::About => return matches_text(name, query) || about::matches(query),
        Section::Diagnostics => "diagnostics startup timing reports logs",
    };
    matches_text(name, query) || query.split_whitespace().all(|part| terms.contains(part))
}

/// The sections the search leaves.
fn sections(cx: &Cx) -> Vec<(Section, Message)> {
    let app = &*cx.app;
    let query = app.search_query(&Scope::Settings).trim().to_lowercase();
    SECTIONS
        .into_iter()
        .filter(|&(item, name)| {
            section_matches(item, name.english(), &query)
                || matches_text(app.text(name), &query)
                || (item == Section::Plugins && super::catalog::contains(app, &query))
        })
        .collect()
}

/// The cards of `section`.
fn cards(cx: &mut Cx, section: Section) -> Vec<rows::Card> {
    match section {
        Section::Appearance => appearance::cards(cx),
        Section::Tables => tables::tables(cx),
        Section::Navigation => tables::navigation(cx),
        Section::Monitoring => system::monitoring(cx),
        Section::Keyboard => system::keyboard(cx),
        Section::Plugins => super::catalog::cards(cx),
        Section::Permissions => super::permissions::cards(cx),
        Section::Diagnostics => super::notice_view::diagnostics(cx),
        Section::About => about::cards(cx),
    }
}

pub(super) fn paint(cx: &mut Cx, window: Rect) {
    let page = !cx.app.settings_open && cx.app.config.last_workspace == Workspace::Plugins;
    let open = cx.app.settings_open || page;
    let instant = ui::instant(cx.app) || page;
    let progress = cx.ui.settings.presence.progress(cx.s, open, instant);
    cx.ui.settings.controls.begin_frame();
    if progress <= 0. {
        if cx.ui.settings.shown.take().is_some() {
            cx.ui.settings.controls.reset();
            cx.ui.settings.page.top();
            cx.ui.settings.pulse_started = None;
        }
        return;
    }
    let requested = if cx.app.settings_open {
        cx.app.settings_section
    } else if page {
        Section::Plugins
    } else {
        cx.ui.settings.shown.unwrap_or(Section::Plugins)
    };
    let sections = sections(cx);
    let section = sections
        .iter()
        .find(|(item, _)| *item == requested)
        .or_else(|| sections.first())
        .map(|&(item, _)| item);
    if section != cx.ui.settings.shown {
        let moved = cx.ui.settings.shown.is_some();
        cx.ui.settings.shown = section;
        cx.ui.settings.page.top();
        cx.ui.settings.revealed = None;
        // Only a change of section fades the page in; a resize does not.
        cx.ui.settings.changed = (moved && !ui::instant(cx.app)).then(|| (cx.s.now(), cx.ui.size));
    }
    let name = cx.app.text(Message::SettingsDialog);
    ui::modal(
        cx,
        window.inset(12., 8.),
        (act(Act::Shade), act(Act::Card)),
        name,
        (DIALOG_MAX_WIDTH, DIALOG_MAX_HEIGHT),
        progress,
        |cx, card| dialog(cx, card, &sections, section),
    );
    // A slider held while the interface scale moves the page keeps its drag wherever the page put it.
    if let Some((key, ..)) = &cx.ui.settings.controls.held {
        let key = *key;
        cx.s.control(window, rows::target(key));
    }
}

fn dialog(cx: &mut Cx, card: Rect, sections: &[(Section, Message)], section: Option<Section>) {
    let theme = cx.t;
    let inner = card.inset(10., 10.);
    // The header: the title and the close button.
    ui::heading(
        cx,
        Rect::new(inner.x, inner.y, inner.w - 39., 29.),
        cx.app.text(Message::Settings),
    );
    let close = cx.app.text(Message::CloseSettings);
    ui::icon_button(
        cx,
        act(Act::Close),
        Rect::new(inner.x + inner.w - 29., inner.y, 29., 29.),
        Glyph::Close,
        close,
        false,
        true,
        ui::TipSide::Left,
        theme.panel,
    );
    // The footer: what the notices say, and Save.
    let footer = Rect::new(inner.x, inner.y + inner.h - 34., inner.w, 34.);
    let saving = cx.app.settings_saving;
    let save = if saving {
        cx.app.text(Message::Saving)
    } else {
        cx.app.text(Message::SavePreferences)
    };
    let save_w = ui::action_width(cx.f, save).ceil();
    let save_rect = Rect::new(footer.x + footer.w - save_w, footer.y + 2., save_w, 30.);
    ui::action_button(
        cx,
        act(Act::Save),
        save_rect,
        save,
        !saving && !cx.app.demo,
        true,
    );
    super::notice_view::settings_strip(
        cx,
        Rect::new(
            footer.x,
            footer.y,
            (footer.w - save_w - 10.).max(0.),
            footer.h,
        ),
    );
    let mut bottom = footer.y - 10.;
    if let Some(error) = cx.app.preferences_control.error.clone()
        && section != Some(Section::Diagnostics)
    {
        let text = Text::new(&error, 13., tone(theme, heresia_api::api::Tone::Bad)).wrapped();
        let h = text.height(cx.f, inner.w);
        bottom -= h;
        text.paint(cx.s, cx.f, Rect::new(inner.x, bottom, inner.w, h));
        bottom -= 10.;
    }
    let body = Rect::new(
        inner.x,
        inner.y + 39.,
        inner.w,
        (bottom - inner.y - 39.).max(0.),
    );
    let nav_w = (body.w * 0.28).clamp(NAV_MIN_WIDTH, NAV_MAX_WIDTH);
    let nav = Rect::new(body.x, body.y, nav_w, body.h);
    navigation(cx, nav, sections, section);
    let page = Rect::new(
        nav.x + nav.w + 14.,
        body.y,
        (body.w - nav.w - 14.).max(0.),
        body.h,
    );
    let Some(section) = section else {
        ui::notice(
            cx,
            page,
            cx.app.text(Message::NoSettings),
            cx.app.text(Message::EditSearch),
        );
        return;
    };
    let fade = match cx.ui.settings.changed {
        Some((at, size)) if size == cx.ui.size => {
            let linear = cx.s.now().saturating_duration_since(at).as_secs_f32()
                / (SECTION_FADE_MS as f32 / 1000.);
            if linear < 1. {
                cx.s.request_frame_in(Duration::from_millis(16));
                1. - (1. - linear).powi(3)
            } else {
                cx.ui.settings.changed = None;
                1.
            }
        }
        _ => {
            cx.ui.settings.changed = None;
            1.
        }
    };
    let cards = cards(cx, section);
    let mut state = std::mem::take(&mut cx.ui.settings.page);
    cx.s.opacity(fade, |s| {
        let mut cx = Cx {
            s,
            app: cx.app,
            ui: cx.ui,
            t: cx.t,
            f: cx.f,
            kit: cx.kit,
        };
        flow::page(
            &mut cx,
            page,
            &mut state,
            (act(Act::Page), act(Act::PageBar)),
            |cx, flow| {
                cx.ui.settings.controls.page_top = flow.y;
                flow.gap(2.);
                for card in cards {
                    let height = rows::card_height(cx, &card, flow.w - 6.);
                    let rect = flow.take(height);
                    rows::paint_card(cx, card, Rect::new(rect.x, rect.y, rect.w - 6., rect.h));
                    flow.gap(12.);
                }
            },
        );
    });
    // Tab brings the control it reaches into view.
    let span = cx.ui.settings.controls.focus_span.clone();
    if span.is_some() && span != cx.ui.settings.revealed {
        if let Some(span) = span.clone() {
            state.reveal(span.start - 8.0..span.end + 8.);
            cx.s.request_frame_in(Duration::ZERO);
        }
        cx.ui.settings.revealed = span;
    }
    cx.ui.settings.page = state;
}

/// The column of sections: every section but About, which stays at its foot.
fn navigation(cx: &mut Cx, rect: Rect, sections: &[(Section, Message)], shown: Option<Section>) {
    ui::card(cx, rect);
    let inner = rect.inset(6., 6.);
    let about = sections
        .iter()
        .find(|(item, _)| *item == Section::About)
        .copied();
    let list_h = if about.is_some() {
        inner.h - NAV_ROW_HEIGHT - 6.
    } else {
        inner.h
    };
    let list = Rect::new(inner.x, inner.y, inner.w, list_h.max(0.));
    let mut state = std::mem::take(&mut cx.ui.settings.nav);
    let entries: Vec<_> = sections
        .iter()
        .filter(|(item, _)| *item != Section::About)
        .copied()
        .collect();
    flow::page(
        cx,
        list,
        &mut state,
        (act(Act::Nav), act(Act::NavBar)),
        |cx, flow| {
            for (item, name) in entries {
                let row = flow.take(NAV_ROW_HEIGHT);
                section_button(
                    cx,
                    Rect::new(row.x, row.y, flow.w + 10., row.h),
                    item,
                    name,
                    shown == Some(item),
                );
                flow.gap(6.);
            }
        },
    );
    cx.ui.settings.nav = state;
    if let Some((item, name)) = about {
        let row = Rect::new(
            inner.x,
            inner.y + inner.h - NAV_ROW_HEIGHT,
            inner.w,
            NAV_ROW_HEIGHT,
        );
        section_button(cx, row, item, name, shown == Some(item));
    }
}

/// One row of the navigation: the mark of the section shown, its picture and its name, as Peersus draws its sidebar.
fn section_button(cx: &mut Cx, rect: Rect, section: Section, name: Message, selected: bool) {
    let theme = cx.t;
    let id = act(Act::Section(section));
    let title = cx.app.text(name);
    cx.s.describe(
        Description::new(Role::Tab, rect)
            .target(id)
            .name(title)
            .value(xen::Value::Selected(selected)),
        |s| {
            let inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            let hovered = inner.s.feedback.hovered == Some(id);
            let focused = inner.s.feedback.focused == Some(id);
            let ground = if selected || hovered {
                theme.fill
            } else {
                theme.panel
            };
            if focused {
                inner.s.quad(rect, 12., ink(theme.accent));
                inner.s.quad(rect.inset(1., 1.), 11., ink(ground));
            } else if selected || hovered {
                inner.s.quad(rect, 12., ink(ground));
            }
            let middle = rect.y + rect.h / 2.;
            if selected {
                inner.s.quad(
                    Rect::new(rect.x + 14., middle - 9., 3., 18.),
                    2.,
                    ink(theme.accent),
                );
            }
            let icon = Rect::new(rect.x + 29., middle - NAV_ICON / 2., NAV_ICON, NAV_ICON);
            Glyph::section(section).paint_settings(inner.s, icon, theme, ground);
            let x = icon.x + NAV_ICON + 12.;
            Text::new(title, 15., if selected { theme.text } else { theme.muted }).paint(
                inner.s,
                inner.f,
                Rect::new(x, rect.y, (rect.x + rect.w - 14. - x).max(0.), rect.h),
            );
            inner.s.control(rect, id);
            inner.s.cursor(rect, xen::Cursor::Pointer);
        },
    );
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match act {
        Act::Control(key) => rows::event(window, key, event),
        Act::Choice(key, index) => rows::choice(window, key, index, &event),
        Act::Page => window.ui.settings.page.event(&event),
        Act::Nav => window.ui.settings.nav.event(&event),
        Act::PageBar => window.ui.settings.page.event(&event),
        Act::NavBar => window.ui.settings.nav.event(&event),
        Act::Section(section) if matches!(event, Event::Press) => {
            window.dispatch(|app, fx| {
                app.open_settings(fx);
                app.settings_section = section;
                if section != Section::Permissions {
                    app.plugin_permissions.review = None;
                }
                app.recording_shortcut = None;
            });
            true
        }
        Act::Close if matches!(event, Event::Press) => {
            window.dispatch(|app, fx| {
                app.plugin_permissions.review = None;
                app.recording_shortcut = None;
                if app.settings_open {
                    app.close_settings(fx);
                } else {
                    app.switch_workspace(fx, Workspace::Processes);
                }
            });
            true
        }
        Act::Save if matches!(event, Event::Press) => {
            window.dispatch(|app, fx| app.save_preferences(fx, true));
            true
        }
        // The shade and the card take every other press, so nothing under the dialog answers it.
        Act::Shade | Act::Card => !matches!(event, Event::Drag(_)),
        Act::Section(_) | Act::Close | Act::Save => !matches!(event, Event::Drag(_)),
    }
}

/// The keys of the dialog: the arrows on a slider with the keyboard.
pub(super) fn key(window: &mut Window, key: &xen::Keystroke) -> bool {
    showing(&window.app) && rows::slider_key(window, window.ui.focus, key)
}
