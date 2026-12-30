//! Settings: one sheet with everything that is set, already open, one chapter under the other, built each frame from
//! the cards a section makes (see [`rows`]).
//! A column of sections beside it, or on a phone a rail under the thumb, goes to any of them with one press, and
//! says which chapter is being read. It fades in and out; a window left on the Extensions workspace shows the
//! Extensions section as its page, without the fade.
use super::{
    Action, Cx, Window, flow,
    glyph::Glyph,
    paint::{Text, ink, tone},
    ui,
};
use crate::locale::{t, tr};
use crate::{
    app::{
        contextual_search::{Scope, matches_text},
        preferences::Section,
    },
    config::Workspace,
};
use languages::title;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use xen::{Description, Event, Rect, Role};

mod about;
mod appearance;
mod display;
mod language;
mod mirror;
mod overview;
pub(super) mod rows;
mod system;
mod tables;

#[cfg(test)]
pub(super) use about::support::{KO_FI_URL, SUPPORT_LABEL};
pub(super) use appearance::add as add_themes;

/// Widest and tallest the Settings dialog grows; the window around it stays free for notices.
pub(super) const DIALOG_MAX_WIDTH: f32 = 980.;
const DIALOG_MAX_HEIGHT: f32 = 680.;
/// How wide the navigation column may be: enough for a 22 unit picture and a section name.
const NAV_MIN_WIDTH: f32 = 148.;
const NAV_MAX_WIDTH: f32 = 234.;
/// One navigation row: a mark, the picture, the name.
const NAV_ROW_HEIGHT: f32 = 40.;
const NAV_GAP: f32 = 4.;
/// The rail of sections on a phone, and the name of a chapter in the sheet.
const RAIL: f32 = 52.;
const CHAPTER: f32 = 40.;
const NAV_ICON: f32 = 22.;
/// How long the page takes to fade in when another section is chosen.
const SECTION_FADE_MS: u64 = 145;

const SECTIONS: [(Section, &str); 12] = [
    (Section::Overview, title!("Overview")),
    (Section::Language, title!("Language")),
    (Section::Appearance, title!("Appearance")),
    (Section::Display, title!("Display")),
    (Section::Tables, title!("Tables & columns")),
    (Section::Navigation, title!("Navigation layout")),
    (Section::Monitoring, title!("Monitoring")),
    (Section::Keyboard, title!("Binds")),
    (Section::Plugins, title!("Extensions")),
    (Section::Permissions, title!("Permissions")),
    (Section::Diagnostics, title!("Diagnostics")),
    (Section::About, title!("About")),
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
    /// The rail of a phone.
    Rail,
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
    /// The chapter to go to once it is known where it stands.
    jump: Option<Section>,
    /// How far down the sheet was when its chapter was last looked for.
    landed: f32,
    /// How far the rail of a phone is moved, and how far it can be.
    rail: (f32, f32),
    /// The section the rail last made room for.
    railed: Option<Section>,
    pub(super) all_languages: bool,
    themes: appearance::State,
    /// Whether the notice of risks is unfolded while Settings are open; none before it was looked at.
    risks: Option<bool>,
    /// How tall each section was when it was last painted, and in how much room: one out of sight is only passed over.
    tall: (f32, Vec<(Section, f32)>),
    page: flow::Page,
    nav: flow::Page,
    revealed: Option<std::ops::Range<f32>>,
    pub(super) controls: rows::Controls,
    /// The device groups of the toolbar graphs that are open.
    pub(super) open_groups: HashSet<String>,
    /// The address a browser could not be started for, set from the thread that tried.
    browser: Arc<Mutex<Option<String>>>,
    /// When the support button's monitor started, and the seed of the trace it writes.
    pulse_started: Option<Instant>,
    pub(super) pulse_seed: u64,
    /// Addresses a test window was asked to open, instead of starting a browser.
    #[cfg(test)]
    pub(super) opened: Vec<String>,
}

impl State {
    /// Draws the rail back to its first section, as a finger does.
    #[cfg(test)]
    pub(super) fn rail_to_start(&mut self) {
        self.rail.0 = 0.;
    }

    pub(super) fn browser_failed(&self) -> Option<String> {
        self.browser.lock().ok().and_then(|failed| failed.clone())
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
    pub(super) fn open_url(&mut self, url: impl Into<String>) {
        let url = url.into();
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
                    if !open_browser(&url) {
                        if let Ok(mut slot) = failed.lock() {
                            *slot = Some(url);
                        }
                        wake.general();
                    }
                });
        }
    }
}

#[cfg(all(not(test), target_os = "android"))]
fn open_browser(url: &str) -> bool {
    heresia_app::phone::around().is_some_and(|around| (around.browse)(url))
}

#[cfg(all(not(test), not(target_os = "android")))]
fn open_browser(url: &str) -> bool {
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
        .stderr(Stdio::null());
    heresia_app::diagnostics::system_copy::as_before(|| command.spawn())
        .and_then(|mut opener| opener.wait())
        .is_ok_and(|status| status.success())
}

/// Whether the dialog covers the window: open, or the Extensions workspace showing its page.
pub(super) fn showing(app: &crate::app::Workbench) -> bool {
    app.settings_open || app.config.last_workspace == Workspace::Plugins
}

/// Whether what is shown is the sheet with every section, and not the Extensions workspace of an older profile.
fn is_sheet(app: &crate::app::Workbench) -> bool {
    app.settings_open || app.config.last_workspace != Workspace::Plugins
}

/// Goes to a section, from wherever Settings are.
fn go(window: &mut Window, section: Section) {
    window.ui.settings.jump = Some(section);
    window.ui.settings.all_languages |= section == Section::Language;
    window.dispatch(|app, fx| {
        app.open_settings(fx);
        app.settings_section = section;
        if section != Section::Permissions {
            app.plugin_permissions.review = None;
        }
        app.recording_shortcut = None;
    });
}

fn section_matches(section: Section, name: &str, query: &str) -> bool {
    let terms = match section {
        Section::Appearance => {
            "dark light theme color accent background palette file red green blue"
        }
        // It repeats what the others say.
        Section::Overview => "",
        Section::Language => "language locale translation limbă",
        Section::Display => {
            "interface scaling scale text size separately reduce motion transitions graphics renderer vulkan opengl software panels space"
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

/// The sections there are here, less those the search hides.
fn sections(cx: &Cx) -> Vec<(Section, &'static str)> {
    let app = &*cx.app;
    // Nobody binds keys on a phone.
    let here = |item: Section| item != Section::Keyboard || !cx.ui.phone.on;
    let query = app.search_query(&Scope::Settings).trim().to_lowercase();
    let mut sections: Vec<_> = SECTIONS
        .into_iter()
        .filter(|&(item, name)| {
            here(item)
                && (section_matches(item, name, &query)
                    || matches_text(tr(name), &query)
                    || (item == Section::Plugins && super::catalog::contains(app, &query)))
        })
        .collect();
    // On the rail the place gone to most stands where no finger has to look for it.
    if cx.ui.phone.on
        && let Some(at) = sections
            .iter()
            .position(|(item, _)| *item == Section::Plugins)
    {
        let extensions = sections.remove(at);
        let first = sections
            .iter()
            .position(|(item, _)| *item == Section::Overview);
        sections.insert(first.map_or(0, |at| at + 1), extensions);
    }
    sections
}

/// The cards of `section`.
/// `room` is how wide a card is inside.
fn cards(cx: &mut Cx, section: Section, room: f32) -> Vec<rows::Card> {
    match section {
        Section::Overview => overview::cards(cx, room),
        Section::Language => vec![language::card(cx)],
        Section::Appearance => appearance::cards(cx, room),
        Section::Display => display::cards(cx),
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
            cx.ui.settings.all_languages = false;
            cx.ui.settings.themes = appearance::State::default();
            cx.ui.settings.risks = None;
            cx.ui.settings.railed = None;
            cx.ui.settings.tall = Default::default();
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
        let before = cx.ui.settings.shown;
        let moved = before.is_some();
        cx.ui.settings.shown = section;
        cx.ui.settings.jump = section.filter(|_| !page);
        cx.ui.settings.revealed = None;
        // From chapter to chapter it is the same page.
        if before.is_none() || page {
            cx.ui.settings.page.top();
            cx.ui.settings.landed = 0.;
        }
        // Only a change of section fades the page in; a resize does not.
        cx.ui.settings.changed = (moved && !ui::instant(cx.app)).then(|| (cx.s.now(), cx.ui.size));
    }
    let name = t!("Settings dialog");
    if cx.ui.phone.on {
        return screen(cx, window, name, &sections, section, progress);
    }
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

/// Settings on a phone: the whole page, over the rail that goes to any section. The bar has the title and the way
/// back, which leaves Settings from any of them.
fn screen(
    cx: &mut Cx,
    window: Rect,
    name: &str,
    sections: &[(Section, &'static str)],
    section: Option<Section>,
    progress: f32,
) {
    let (app, ui_state, theme, faces, kit) = (&mut *cx.app, &mut *cx.ui, cx.t, cx.f, cx.kit);
    cx.s.modal(|s| {
        s.hit(window, act(Act::Card));
        s.opacity(progress, |s| {
            s.quad(window, 0., ink(theme.background));
            s.describe(Description::new(Role::Dialog, window).name(name), |s| {
                let mut cx = Cx {
                    s,
                    app,
                    ui: ui_state,
                    t: theme,
                    f: faces,
                    kit,
                };
                let body = window.inset(10., 10.);
                let body = failure(&mut cx, body, section);
                let page = Rect::new(body.x, body.y, body.w, (body.h - RAIL).max(0.));
                section_page(&mut cx, page, sections, section);
                let rail = Rect::new(window.x, window.y + window.h - RAIL, window.w, RAIL);
                paint_rail(&mut cx, rail, sections, section);
            });
        });
    });
    if let Some((key, ..)) = &cx.ui.settings.controls.held {
        let key = *key;
        cx.s.control(window, rows::target(key));
    }
}

/// What the bar of a phone says over Settings: the section being read.
pub(super) fn section_title(cx: &Cx) -> Option<&'static str> {
    let shown = cx.ui.settings.shown?;
    let (_, name) = SECTIONS.into_iter().find(|(item, _)| *item == shown)?;
    Some(tr(name))
}

/// A save that failed, at the foot of `inner`; returns what it leaves.
fn failure(cx: &mut Cx, mut inner: Rect, section: Option<Section>) -> Rect {
    if let Some(error) = cx.app.preferences_control.error.clone()
        && section != Some(Section::Diagnostics)
    {
        let text = Text::new(&error, 13., tone(cx.t, heresia_api::api::Tone::Bad)).wrapped();
        let height = text.height(cx.f, inner.w);
        let y = inner.y + inner.h - height;
        text.paint(cx.s, cx.f, Rect::new(inner.x, y, inner.w, height));
        inner.h = (inner.h - height - 10.).max(0.);
    }
    inner
}

fn dialog(cx: &mut Cx, card: Rect, sections: &[(Section, &'static str)], section: Option<Section>) {
    let theme = cx.t;
    let inner = card.inset(10., 10.);
    // The header: the title and the close button.
    ui::heading(
        cx,
        Rect::new(inner.x, inner.y, inner.w - 39., 29.),
        t!("Settings"),
    );
    let close = t!("Close settings");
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
    // The footer: what the notices say. Preferences save themselves, so the button is here only to
    // retry at once a save that failed.
    let footer = Rect::new(inner.x, inner.y + inner.h - 34., inner.w, 34.);
    let mut strip_w = footer.w;
    if cx.app.preferences_control.error.is_some() {
        let save = t!("Save preferences");
        let save_w = ui::action_width(cx.f, save).ceil();
        let save_rect = Rect::new(footer.x + footer.w - save_w, footer.y + 2., save_w, 30.);
        ui::action_button(cx, act(Act::Save), save_rect, save, !cx.app.demo, true);
        strip_w = (footer.w - save_w - 10.).max(0.);
    }
    super::notice_view::settings_strip(cx, Rect::new(footer.x, footer.y, strip_w, footer.h));
    let body = Rect::new(
        inner.x,
        inner.y + 39.,
        inner.w,
        (footer.y - 10. - inner.y - 39.).max(0.),
    );
    let body = failure(cx, body, section);
    let nav_w = (body.w * 0.28).clamp(NAV_MIN_WIDTH, NAV_MAX_WIDTH);
    let nav = Rect::new(body.x, body.y, nav_w, body.h);
    navigation(cx, nav, sections, section);
    let page = Rect::new(
        nav.x + nav.w + 14.,
        body.y,
        (body.w - nav.w - 14.).max(0.),
        body.h,
    );
    section_page(cx, page, sections, section);
}

/// The sheet with every chapter, or the page of a section that is none, scrolled.
fn section_page(
    cx: &mut Cx,
    page: Rect,
    sections: &[(Section, &'static str)],
    section: Option<Section>,
) {
    let Some(section) = section else {
        ui::notice(
            cx,
            page,
            t!("No matching settings"),
            t!("Edit or clear the search to see other settings."),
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
    // The lane of the scrollbar, the edge of a card and what it keeps clear inside.
    let room = (page.w - 16. - 2. * rows::PADDING).max(1.);
    let sheet = is_sheet(cx.app);
    if !sheet || cx.ui.settings.tall.0 != room {
        cx.ui.settings.tall = (room, Vec::new());
    }
    let offset = cx.ui.settings.page.reading().0;
    let sight = offset + 1.0..offset + page.h;
    let mut starts: Vec<(Section, f32)> = Vec::new();
    let measured = cx.ui.settings.page.reading().1;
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
                for &(item, name) in sections {
                    if !sheet && item != section {
                        continue;
                    }
                    let start = flow.height();
                    starts.push((item, start));
                    let known = cx
                        .ui
                        .settings
                        .tall
                        .1
                        .iter()
                        .position(|(one, _)| *one == item);
                    if let Some(known) = known {
                        let (_, tall) = cx.ui.settings.tall.1[known];
                        if start + tall < sight.start || start > sight.end {
                            flow.gap(tall);
                            continue;
                        }
                    }
                    if sheet && item != Section::Overview {
                        flow.gap(6.);
                        chapter_name(cx, flow.take(CHAPTER), item, tr(name));
                    }
                    for card in cards(cx, item, room) {
                        let height = rows::card_height(cx, &card, flow.w - 6.);
                        let rect = flow.take(height);
                        rows::paint_card(cx, card, Rect::new(rect.x, rect.y, rect.w - 6., rect.h));
                        flow.gap(12.);
                    }
                    let tall = flow.height() - start;
                    match known {
                        Some(known) => cx.ui.settings.tall.1[known].1 = tall,
                        None => cx.ui.settings.tall.1.push((item, tall)),
                    }
                }
            },
        );
    });
    if sheet {
        follow(cx, &mut state, &starts, measured, page.h);
    }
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

/// Goes to the chapter that was asked for; otherwise the chapter being read is the one that is shown as chosen.
fn follow(cx: &mut Cx, page: &mut flow::Page, starts: &[(Section, f32)], measured: f32, view: f32) {
    let (offset, height) = page.reading();
    let last = (height - view).max(0.);
    if let Some(wanted) = cx.ui.settings.jump {
        let start = starts.iter().find(|(item, _)| *item == wanted);
        let to = start.map_or(0., |(_, start)| start.min(last));
        page.go_to(to);
        cx.ui.settings.landed = to;
        // A sheet painted for the first time does not know yet how long it is.
        if (measured - height).abs() < 0.5 {
            cx.ui.settings.jump = None;
        }
        if (offset - to).abs() > 0.5 || cx.ui.settings.jump.is_some() {
            cx.s.request_frame_in(Duration::ZERO);
        }
        return;
    }
    if (offset - cx.ui.settings.landed).abs() <= 1. || !cx.app.settings_open {
        return;
    }
    cx.ui.settings.landed = offset;
    let read = if offset >= last - 1. {
        starts.last()
    } else {
        starts
            .iter()
            .rev()
            .find(|(_, start)| *start <= offset + view / 4.)
    };
    if let Some(&(item, _)) = read
        && cx.ui.settings.shown != Some(item)
    {
        cx.ui.settings.shown = Some(item);
        cx.app.settings_section = item;
        cx.s.request_frame_in(Duration::ZERO);
    }
}

/// The name of a chapter, over its cards.
fn chapter_name(cx: &mut Cx, rect: Rect, section: Section, name: &str) {
    let theme = cx.t;
    let icon = Rect::new(rect.x + 2., rect.y + (rect.h - 22.) / 2., 22., 22.);
    Glyph::section(section).paint(cx.s, icon, theme, theme.muted, theme.background);
    let text = Rect::new(rect.x + 34., rect.y, (rect.w - 40.).max(0.), rect.h);
    let faces = cx.f;
    cx.s.describe(Description::new(Role::Text, text).name(name), |s| {
        Text::new(name, 21., theme.text)
            .title()
            .paint(s, faces, text);
    });
}

/// The sections of a phone, in one row that a finger draws sideways: from any of them to any other with one touch.
fn paint_rail(
    cx: &mut Cx,
    rect: Rect,
    sections: &[(Section, &'static str)],
    shown: Option<Section>,
) {
    let (theme, faces) = (cx.t, cx.f);
    cx.s.quad(rect, 0., ink(theme.panel));
    ui::hairline(
        cx,
        Rect::new(rect.x, rect.y, rect.w, 1.),
        theme.muted_at(45, theme.panel),
    );
    const EDGE: f32 = 8.;
    let mut x = EDGE;
    let mut places = Vec::with_capacity(sections.len());
    for &(item, name) in sections {
        let name = tr(name);
        let wide = 46.
            + Text::new(name, 14., theme.text)
                .semibold()
                .width(faces)
                .ceil();
        places.push((item, name, x, wide));
        x += wide + 4.;
    }
    let hidden = (x + EDGE - 4. - rect.w).max(0.);
    let (mut offset, _) = cx.ui.settings.rail;
    if cx.ui.settings.railed != shown {
        cx.ui.settings.railed = shown;
        // The one being read stands in the middle, so that its neighbours are there too.
        if let Some((.., x, wide)) = places.iter().find(|(item, ..)| Some(*item) == shown) {
            offset = x + wide / 2. - rect.w / 2.;
        }
    }
    let offset = offset.clamp(0., hidden);
    cx.ui.settings.rail = (offset, hidden);
    if hidden > 0. {
        cx.s.on_scroll_axis(rect, act(Act::Rail), xen::ScrollAxis::Horizontal);
    }
    cx.s.clip(rect, |s| {
        for (item, name, x, wide) in places {
            let place = Rect::new(rect.x + x - offset, rect.y + 1., wide, rect.h - 1.);
            let id = act(Act::Section(item));
            let selected = shown == Some(item);
            s.describe(
                Description::new(Role::Tab, place)
                    .target(id)
                    .value(xen::Value::Selected(selected))
                    .name(name),
                |s| {
                    let pill = Rect::new(place.x, place.y + 7., place.w, place.h - 14.);
                    let ground = if selected || s.feedback.pressed == Some(id) {
                        theme.selected
                    } else {
                        theme.panel
                    };
                    if ground != theme.panel {
                        s.quad(pill, pill.h / 2., ink(ground));
                    }
                    let icon = Rect::new(pill.x + 10., pill.y + (pill.h - 20.) / 2., 20., 20.);
                    Glyph::section(item).paint(s, icon, theme, theme.muted, ground);
                    let color = if selected { theme.text } else { theme.muted };
                    let text = Text::new(name, 14., color);
                    let text = if selected { text.semibold() } else { text };
                    let start = icon.x + 26.;
                    let room = pill.x + pill.w - start - 4.;
                    text.paint(s, faces, Rect::new(start, pill.y, room, pill.h));
                    s.control(place, id);
                },
            );
        }
    });
}

/// The column of sections: every section but About, which stays at its foot.
fn navigation(
    cx: &mut Cx,
    rect: Rect,
    sections: &[(Section, &'static str)],
    shown: Option<Section>,
) {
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
                section_button(cx, row, item, name, shown == Some(item));
                flow.gap(NAV_GAP);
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

/// One row of the navigation: the mark of the section shown, its picture and its name.
fn section_button(cx: &mut Cx, rect: Rect, section: Section, name: &'static str, selected: bool) {
    let theme = cx.t;
    let id = act(Act::Section(section));
    let title = tr(name);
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
            let still = inner.app.config.reduce_motion;
            let step = inner.ui.signs.step(inner.s, id, still);
            let step = if selected {
                super::signs::open(step)
            } else {
                step
            };
            // On the same ground whether or not its section is the one shown, so that the picture never pales.
            Glyph::section(section).paint_at(inner.s, icon, theme, theme.muted, theme.panel, step);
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
        Act::Rail => {
            let Event::Scroll(by) = event else {
                return false;
            };
            let (before, hidden) = window.ui.settings.rail;
            let after = match by {
                xen::Scroll::Lines(lines) => before + lines * 48.,
                xen::Scroll::Pixels(pixels) => before + pixels,
                xen::Scroll::Pages(pages) => before + pages * 240.,
                xen::Scroll::Home => 0.,
                xen::Scroll::End => hidden,
            }
            .clamp(0., hidden);
            window.ui.settings.rail.0 = after;
            before != after
        }
        Act::PageBar => window.ui.settings.page.event(&event),
        Act::NavBar => window.ui.settings.nav.event(&event),
        Act::Section(section) if matches!(event, Event::Press) => {
            go(window, section);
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
