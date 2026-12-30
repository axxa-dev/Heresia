//! Every application of this device, whether it runs or not. What runs has a page of its own; from an application there
//! the person comes to its sheet here, and back to its processes. The sheet stands beside the list, or takes its place
//! where the window is narrow.
use super::profile_mark::Mark;
use super::{
    Action, Cx, Window,
    field::{self, Edit},
    flow,
    glyph::Glyph,
    installed_sheet,
    paint::{Text, ink},
    processes::RowIcon,
    shell::identity,
    ui,
};
use crate::app::installed::{Filter, Order, Tag};
use crate::locale::t;
use crate::view::bytes;
use heresia_core::{
    ProcessKey,
    installed::{InstalledAction, InstalledApp, Source},
};
use xen::{Description, Element, Event, InputKind, Key, ListState, Rect, Role};
use xen_kit::{Scrollbar, ScrollbarState};

/// The strip with the filters.
const STRIP: f32 = 46.;
const ROW: f32 = 58.;
/// From this width on the sheet stands beside the list.
const WIDE: f32 = 720.;
const SHEET: f32 = 340.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    /// By its place in `Filter::ALL`.
    Filter(u8),
    /// Shows one profile of a phone besides those that are shown, or no longer.
    Profile(u32),
    AllProfiles,
    Order,
    Refresh,
    Caches,
    List,
    Bar,
    /// By the identity of its id.
    Row(u64),
    /// One half of the Apps page: what is installed, or what runs.
    Half(bool),
    /// The part of an application's page: its processes, or what is told of it.
    Part(bool),
    /// The properties of one of its processes.
    Process(ProcessKey),
    Sheet,
    SheetBar,
    /// Shows only what has this tag, by the key of it; again, everything.
    Tag(u64),
    MoreTags,
    AddTag,
    NewTag,
    KeepTag,
    Untag(u64),
    /// How far back the traffic is counted: today, seven days, thirty.
    Span(u8),
    AllPermissions,
    Files,
    Do(InstalledAction),
    /// One of the ways to end it, by its place among them.
    End(u8),
    /// Stops one of its services, by its identity.
    StopService(u64),
    /// Stops every service that keeps it running.
    StopServices,
    /// The processes of the application in the sheet.
    Processes,
    Close,
}

pub(super) fn act(act: Act) -> Action {
    Action::Installed(act)
}

#[derive(Default)]
pub(super) struct State {
    list: ListState,
    bar: ScrollbarState,
    pub(super) sheet: flow::Page,
    /// Whose sheet was drawn last: another one starts at the top.
    pub(super) sheet_of: Option<String>,
    pub(super) span: u8,
    pub(super) all_permissions: bool,
    pub(super) files: bool,
    /// All tags are shown, not only the first line of them.
    more_tags: bool,
}

pub(super) fn screen(cx: &mut Cx, area: Rect) {
    let theme = cx.t;
    cx.s.quad(area, 0., ink(theme.background));
    let area = super::apps_heads::strip(cx, area);
    let sheet = cx.app.installed.selected().cloned();
    let wide = area.w >= WIDE;
    match sheet {
        Some(app) if !wide => {
            cx.s.on_key(Key::Back, act(Act::Close));
            installed_sheet::paint(cx, area, &app, true);
        }
        Some(app) => {
            let list = Rect::new(area.x, area.y, area.w - SHEET, area.h);
            paint_list(cx, list);
            let side = Rect::new(area.x + area.w - SHEET, area.y, SHEET, area.h);
            cx.s.quad(
                Rect::new(side.x, side.y, 1., side.h),
                0.,
                ink(theme.line(theme.background)),
            );
            installed_sheet::paint(cx, side, &app, false);
        }
        None => paint_list(cx, area),
    }
    // The pictures of the rows that were just drawn.
    cx.app.read_installed();
}

fn paint_bar(cx: &mut Cx, bar: Rect) {
    let ground = cx.t.background;
    let mut x = bar.x + 12.;
    let y = bar.y + (bar.h - 32.) / 2.;
    for (index, filter) in Filter::ALL.into_iter().enumerate() {
        let title = filter.label();
        let width = ui::button_width(cx.f, title, 13.);
        let chosen = cx.app.installed.filter == filter;
        ui::button(
            cx,
            act(Act::Filter(index as u8)),
            Rect::new(x, y, width, 32.),
            title,
            chosen,
            true,
            ground,
        );
        x += width + 6.;
    }
    let title = cx.app.installed.order.label();
    let width = ui::button_width(cx.f, title, 13.);
    let right = bar.x + bar.w - 12. - width;
    ui::button(
        cx,
        act(Act::Order),
        Rect::new(right.max(x), y, width, 32.),
        title,
        false,
        true,
        ground,
    );
    // Where there is room for it; a phone reads the list again when the page is opened.
    let title = t!("Refresh");
    let refresh = ui::button_width(cx.f, title, 13.);
    if right - 6. - refresh > x {
        let enabled = !cx.app.installed.busy;
        ui::button(
            cx,
            act(Act::Refresh),
            Rect::new(right - 6. - refresh, y, refresh, 32.),
            title,
            false,
            enabled,
            ground,
        );
    }
}

/// The profiles of a phone, any of them at once; how much room they took. One alone is nothing to choose from.
fn paint_profiles(cx: &mut Cx, area: Rect) -> f32 {
    const HIGH: f32 = 34.;
    let ground = cx.t.background;
    let shown = cx.app.installed.profiles.clone();
    let all: Vec<(u32, String, bool)> = (cx.app.installed.all_profiles().into_iter())
        .map(|(number, name)| match name {
            Some(name) => (number, name.to_owned(), false),
            None if number == 0 => (number, t!("Personal").to_owned(), true),
            None => (number, t!("This profile").to_owned(), true),
        })
        .collect();
    if all.len() < 2 {
        return 0.;
    }
    let every = t!("All profiles");
    let width = ui::button_width(cx.f, every, 13.);
    let rect = Rect::new(area.x, area.y, width, HIGH);
    ui::button(
        cx,
        act(Act::AllProfiles),
        rect,
        every,
        shown.is_empty(),
        true,
        ground,
    );
    let (mut x, mut y) = (width + 6., 0.);
    for (number, name, own) in all {
        // The colour its applications are marked with.
        let dot = if own { 0. } else { 14. };
        let width = (ui::button_width(cx.f, &name, 13.) + dot).min(area.w);
        if x > 0. && x + width > area.w {
            (x, y) = (0., y + HIGH + 6.);
        }
        let rect = Rect::new(area.x + x, area.y + y, width, HIGH);
        ui::button(
            cx,
            act(Act::Profile(number)),
            rect,
            &name,
            shown.contains(&number),
            true,
            ground,
        );
        if !own {
            let color = super::profile_mark::color(cx.t, number);
            let at = Rect::new(rect.x + 7., rect.y + (HIGH - 7.) / 2., 7., 7.);
            cx.s.quad(at, 3.5, ink(color));
        }
        x += width + 6.;
    }
    y + HIGH + 8.
}

/// The tags in a line that shows only what has one of them, or in several once more are asked for; how much room they took.
fn paint_tags(cx: &mut Cx, area: Rect) -> f32 {
    const HIGH: f32 = 30.;
    let ground = cx.t.background;
    let tags = cx.app.installed_tags();
    if tags.is_empty() {
        return 0.;
    }
    let chosen = cx.app.installed.tag.clone();
    let more = t!("More tags");
    let more_width = ui::button_width(cx.f, more, 13.);
    let open = cx.ui.installed.more_tags;
    // The chosen one is always in sight.
    let (first, rest): (Vec<_>, Vec<_>) =
        (tags.into_iter()).partition(|(tag, _)| Some(tag) == chosen.as_ref());
    let all: Vec<(Tag, String, f32)> = (first.into_iter().chain(rest))
        .map(|(tag, count)| {
            let title = format!("{} · {count}", tag.title());
            let width = ui::button_width(cx.f, &title, 13.).min(area.w);
            (tag, title, width)
        })
        .collect();
    let (mut x, mut y) = (0., 0.);
    let count = all.len();
    for (index, (tag, title, width)) in all.into_iter().enumerate() {
        let room = if open || index + 1 == count {
            area.w
        } else {
            area.w - more_width - 6.
        };
        if x > 0. && x + width > room {
            if !open {
                let rect = Rect::new(area.x + x, area.y, more_width, HIGH);
                ui::button(cx, act(Act::MoreTags), rect, more, false, true, ground);
                break;
            }
            (x, y) = (0., y + HIGH + 6.);
        }
        ui::button(
            cx,
            act(Act::Tag(tag.key())),
            Rect::new(area.x + x, area.y + y, width, HIGH),
            &title,
            chosen.as_ref() == Some(&tag),
            true,
            ground,
        );
        x += width + 6.;
    }
    y + HIGH + 8.
}

/// How many there are, and what is known of what they take up together.
fn summary(cx: &Cx, shown: &[usize]) -> String {
    let state = &cx.app.installed;
    let total = |of: &dyn Fn(&InstalledApp) -> Option<u64>| {
        shown
            .iter()
            .filter_map(|&index| of(&state.rows[index]))
            .reduce(u64::saturating_add)
    };
    let mut words = vec![t!(
        "{count} application",
        "{count} applications",
        count = shown.len()
    )];
    if state.measuring() {
        words.push(t!("reading sizes…").into());
    } else {
        if let Some(size) = total(&|app| app.sizes.total()) {
            words.push(bytes(size));
        }
        if let Some(cache) = total(&|app| app.sizes.cache).filter(|cache| *cache > 0) {
            words.push(t!("cache {size}", size = bytes(cache)));
        }
    }
    words.join(" · ")
}

fn paint_list(cx: &mut Cx, area: Rect) {
    let theme = cx.t;
    paint_bar(cx, Rect::new(area.x, area.y, area.w, STRIP));
    let shown = cx.app.installed_shown();
    let words = summary(cx, &shown);
    // All at once is what Android offers; for one there is its own page about the application.
    let clears = heresia_core::installed::clears_all_caches() && cx.app.installed.rights;
    let line = if clears { 40. } else { 24. };
    let mut room = area.w - 28.;
    if clears {
        let idle = !cx.app.installed.clearing && cx.app.installed.acting.is_none();
        let title = if cx.app.installed.clearing {
            t!("Clearing…")
        } else {
            t!("Clear all caches")
        };
        let width = ui::action_width(cx.f, title);
        let rect = Rect::new(area.x + area.w - 12. - width, area.y + STRIP, width, 32.);
        ui::action_button(cx, act(Act::Caches), rect, title, idle, false);
        room -= width + 8.;
    }
    let text = Rect::new(
        area.x + 14.,
        area.y + STRIP + (line - 24.) / 2.,
        room.max(0.),
        20.,
    );
    Text::new(&words, 12., theme.muted).paint(cx.s, cx.f, text);
    let head = STRIP + line;
    let place = Rect::new(area.x + 12., area.y + head, area.w - 24., 0.);
    let head = head + paint_profiles(cx, place);
    let head = head + paint_tags(cx, Rect::new(area.x + 12., area.y + head, area.w - 24., 0.));
    let body = Rect::new(area.x, area.y + head, area.w, (area.h - head).max(0.));
    if shown.is_empty() {
        let state = &cx.app.installed;
        let (title, detail) = if state.unavailable {
            (
                t!("Installed applications unavailable"),
                t!("The worker for installed applications is unavailable."),
            )
        } else if !state.known {
            (
                t!("Reading what is installed…"),
                t!("The list appears as soon as the system has answered."),
            )
        } else {
            (
                t!("No matching applications"),
                t!("Edit or clear the search, or choose another filter."),
            )
        };
        return ui::notice(cx, body, title, detail);
    }
    let count = shown.len();
    let mut list = std::mem::take(&mut cx.ui.installed.list);
    if std::mem::take(&mut cx.app.installed.reveal)
        && let Some(selected) = cx.app.installed.selected.as_deref()
        && let Some(at) =
            (shown.iter()).position(|&index| cx.app.installed.rows[index].id == selected)
    {
        list.fit(body.h, count as f32 * ROW, ROW);
        list.scroll_to((at as f32 * ROW - (body.h - ROW) / 2.).max(0.));
    }
    let mut seen = Vec::new();
    list.paint(cx.s, body, count, ROW, act(Act::List), |s, at, bounds| {
        let mut inner = Cx {
            s,
            app: cx.app,
            ui: cx.ui,
            t: cx.t,
            f: cx.f,
            kit: cx.kit,
        };
        seen.push(shown[at]);
        paint_row(&mut inner, bounds, shown[at]);
    });
    let ids: Vec<String> = (seen.iter())
        .map(|&index| cx.app.installed.rows[index].id.clone())
        .collect();
    cx.app.installed.look_at(ids.iter().map(String::as_str));
    let offset = list.offset();
    cx.ui.installed.list = list;
    let lane = Rect::new(body.x + body.w - 14., body.y, 14., body.h);
    let kit = cx.kit;
    Scrollbar::new(
        act(Act::Bar),
        &mut cx.ui.installed.bar,
        body.h,
        count as f32 * ROW,
        offset,
        kit,
    )
    .named(t!("Installed applications position"))
    .line_step(ROW)
    .paint(cx.s, lane);
}

/// Where it came from, in a word.
pub(super) fn source(app: &InstalledApp) -> String {
    match &app.source {
        Source::System => t!("Part of the system").into(),
        Source::Store(name) => name.clone(),
        Source::Flatpak(Some(remote)) => format!("Flatpak · {remote}"),
        Source::Flatpak(None) => "Flatpak".into(),
        Source::AppImage => "AppImage".into(),
        Source::Installer => t!("From an installer").into(),
        Source::Person => t!("Installed by you").into(),
    }
}

pub(super) fn icon(cx: &mut Cx, app: &InstalledApp, rect: Rect) {
    let running = cx.app.running(&app.id).and_then(|one| one.icon.clone());
    let known = cx.app.installed.icons.get(&app.id).cloned().flatten();
    RowIcon::new(running.or(known).as_ref(), Glyph::Program, 1.).paint(cx, rect);
}

fn paint_row(cx: &mut Cx, bounds: Rect, index: usize) {
    let theme = cx.t;
    let app = cx.app.installed.rows[index].clone();
    let id = act(Act::Row(identity(&app.id)));
    let line = Rect::new(
        bounds.x + 6.,
        bounds.y + 1.,
        (bounds.w - 20.).max(0.),
        ROW - 2.,
    );
    let chosen = cx.app.installed.selected.as_deref() == Some(&app.id);
    let hovered = cx.s.feedback.hovered == Some(id);
    let ground = if chosen {
        theme.accent_at(28, theme.background)
    } else if hovered {
        theme.muted_at(16, theme.background)
    } else {
        theme.background
    };
    let faces = cx.f;
    let running = cx.app.running(&app.id).map(|one| {
        one.usage
            .as_ref()
            .and_then(|usage| usage.memory_bytes)
            .map_or_else(
                || t!("running").to_owned(),
                |memory| t!("running · {memory}", memory = bytes(memory)),
            )
    });
    cx.s.describe(
        Description::new(Role::ListItem, line)
            .target(id)
            .name(&app.name),
        |s| {
            s.quad(line, 8., ink(ground));
            s.hit(line, id);
        },
    );
    icon(cx, &app, Rect::new(line.x + 10., line.y + 12., 32., 32.));
    let right = 104_f32.min(line.w * 0.32);
    let text = Rect::new(
        line.x + 54.,
        line.y + 8.,
        (line.w - 54. - right - 18.).max(0.),
        20.,
    );
    let color = if app.enabled { theme.text } else { theme.muted };
    let profile = Mark::of_application(theme, &app.id, app.profile.as_deref());
    let mut text = text;
    let under = Rect::new(text.x, text.y + 22., text.w, 16.);
    if let Some(profile) = &profile {
        profile.edge(cx, line);
        let chip = profile.width(cx, text.w * 0.45);
        let wide = Text::new(&app.name, 15., color).width(faces).ceil();
        let mark = if running.is_some() { 30. } else { 7. };
        let x = text.x + (wide + mark).min(text.w - chip);
        profile.paint(cx, Rect::new(x, text.y, chip, text.h), ground);
        text.w = (text.w - chip - 6.).max(0.);
    }
    let name = Text::new(&app.name, 15., color);
    if running.is_some() && !cx.app.application_services(&app.id).0.is_empty() {
        // It may come back when only its processes are ended.
        let wide = name.width(faces).min((text.w - 24.).max(0.));
        let mark = Rect::new(text.x + wide + 7., text.y + 2., 16., 16.);
        name.paint(cx.s, faces, Rect::new(text.x, text.y, wide, text.h));
        cx.s.describe(
            Description::new(Role::Image, mark).name(t!("Runs a service")),
            |s| super::glyph::Glyph::Services.paint(s, mark, theme, theme.text, ground),
        );
    } else {
        name.paint(cx.s, faces, text);
    }
    let mut second = Vec::new();
    if let Some(running) = &running {
        second.push(running.clone());
    }
    if !app.enabled {
        second.push(t!("disabled").into());
    }
    second.extend(app.version.clone());
    second.push(source(&app));
    Text::new(
        &second.join(" · "),
        12.,
        if running.is_some() {
            theme.accent
        } else {
            theme.muted
        },
    )
    .paint(cx.s, faces, under);
    let side = Rect::new(line.x + line.w - right - 10., text.y, right, 20.);
    // What was not read is not zero.
    let size = app.sizes.total().map_or_else(|| "—".into(), bytes);
    Text::new(&size, 14., theme.text)
        .end()
        .paint(cx.s, faces, side);
    if let Some(cache) = app.sizes.cache.filter(|cache| *cache > 0) {
        Text::new(&t!("cache {size}", size = bytes(cache)), 12., theme.muted)
            .end()
            .paint(cx.s, faces, Rect::new(side.x, side.y + 22., side.w, 16.));
    }
}

pub(super) fn event(window: &mut Window, what: Act, event: Event) -> bool {
    match (what, event) {
        (Act::Filter(index), Event::Press) => {
            let Some(&filter) = Filter::ALL.get(usize::from(index)) else {
                return false;
            };
            window.ui.installed.list.scroll_to(0.);
            window.dispatch(move |app, _| {
                app.installed.filter = filter;
                app.installed.tag = None;
            });
        }
        (Act::Profile(number), Event::Press) => {
            window.ui.installed.list.scroll_to(0.);
            window.dispatch(move |app, _| app.installed.toggle_profile(number));
        }
        (Act::AllProfiles, Event::Press) => {
            window.ui.installed.list.scroll_to(0.);
            window.dispatch(|app, _| app.installed.profiles.clear());
        }
        (Act::Half(installed), Event::Press) => super::apps_heads::open(window, installed),
        (Act::Part(processes), Event::Press) => {
            window.ui.installed.sheet.top();
            window.dispatch(move |app, _| app.installed.processes = processes);
        }
        (Act::Process(key), Event::Press) => window.dispatch(move |app, ui| {
            if app.snapshot.processes.iter().any(|one| one.key == key) {
                app.open_inspector(ui, key, crate::app::details::Tab::Overview, false);
            }
        }),
        (Act::Order, Event::Press) => {
            window.ui.installed.list.scroll_to(0.);
            window.dispatch(|app, _| {
                let order: Order = app.installed.order;
                app.installed.order = order.next();
            });
        }
        (Act::Refresh, Event::Press) => window.dispatch(|app, _| {
            app.installed.refresh();
        }),
        (Act::Caches, Event::Press) => window.dispatch(|app, _| {
            app.installed.pending_caches =
                !app.installed.clearing && app.installed.acting.is_none();
        }),
        (Act::List, Event::Scroll(by)) => return window.ui.installed.list.scroll(by),
        (Act::Sheet | Act::SheetBar, event) => return window.ui.installed.sheet.event(&event),
        (Act::Tag(key), Event::Press) => {
            window.ui.installed.list.scroll_to(0.);
            window.dispatch(move |app, _| {
                let tags = app.installed_tags();
                let tag = (tags.into_iter().map(|(tag, _)| tag)).find(|tag| tag.key() == key);
                app.installed.tag = tag.filter(|tag| app.installed.tag.as_ref() != Some(tag));
                // From the sheet of one application to all that are like it.
                if app.installed.tag.is_some() {
                    app.installed.selected = None;
                }
            });
        }
        (Act::MoreTags, Event::Press) => window.ui.installed.more_tags = true,
        (Act::AddTag, Event::Press) => window.dispatch(|app, _| app.installed.tagging = true),
        (Act::NewTag, event) => {
            let value = window.app.installed.new_tag.clone();
            let id = act(Act::NewTag);
            match field::event(window, id, &event, InputKind::Text, &value) {
                Some(Edit::Changed(text)) => {
                    window.dispatch(move |app, _| app.installed.new_tag = text);
                }
                Some(Edit::Submitted(text)) => window.dispatch(move |app, _| {
                    app.installed.new_tag = text;
                    app.keep_tag();
                }),
                Some(Edit::Ended) | None => {}
            }
        }
        (Act::KeepTag, Event::Press) => window.dispatch(|app, _| app.keep_tag()),
        (Act::Untag(key), Event::Press) => window.dispatch(move |app, _| app.drop_tag(key)),
        (Act::Span(span), Event::Press) => window.ui.installed.span = span,
        (Act::AllPermissions, Event::Press) => window.ui.installed.all_permissions = true,
        (Act::Files, Event::Press) => window.ui.installed.files = true,
        (Act::Bar, event) => {
            let state = &mut window.ui.installed;
            let mut offset = state.list.offset();
            let handled = state.bar.handle(&event, &mut offset);
            state.list.scroll_to(offset);
            return handled;
        }
        (Act::Row(id), Event::Press | Event::Secondary { .. }) => {
            window.dispatch(move |app, _| {
                let found = (app.installed.rows.iter()).find(|one| identity(&one.id) == id);
                if let Some(id) = found.map(|one| one.id.clone()) {
                    app.installed.selected = Some(id);
                    app.installed.processes = false;
                    app.installed.from_running = false;
                    app.installed.tagging = false;
                    app.installed.new_tag.clear();
                }
            });
        }
        (Act::StopServices, Event::Press) => {
            let app = &mut window.app;
            let Some(id) = app.installed.selected.clone() else {
                return false;
            };
            let (services, _) = app.application_services(&id);
            app.stop_services(services.into_iter().map(|(id, _)| id).collect());
        }
        (Act::StopService(which), Event::Press) => {
            let app = &mut window.app;
            let Some(id) = app.installed.selected.clone() else {
                return false;
            };
            let (services, _) = app.application_services(&id);
            let found = services
                .into_iter()
                .find(|(id, _)| identity(&id.name) == which);
            let Some((service, _)) = found else {
                return false;
            };
            app.control_service(service, heresia_core::ServiceAction::Stop);
        }
        (Act::End(place), Event::Press) => {
            use super::processes::app_menu;
            let app = &window.app;
            let one = (app.installed.selected.as_deref()).and_then(|id| app.running(id));
            let Some((id, action)) = one.and_then(|one| {
                let ways = app_menu::endings(app, one);
                let (_, can, action) = ways.into_iter().nth(usize::from(place))?;
                can.then(|| (one.id.clone(), action))
            }) else {
                return false;
            };
            // The same question and the same way as from the menu of the row.
            app_menu::run(window, &id, [0., 0.], action);
        }
        (Act::Do(action), Event::Press) => window.dispatch(move |app, _| {
            if let Some(id) = app.installed.selected.clone() {
                app.request_installed(&id, action);
            }
        }),
        (Act::Processes, Event::Press) => {
            window.dispatch(|app, ui| app.show_running(ui));
            super::processes::reveal_selected(window);
        }
        (Act::Close, Event::Press) => window.dispatch(|app, ui| app.leave_installed(ui)),
        _ => return false,
    }
    true
}

/// What a question about one says it does.
pub(super) fn caution(action: InstalledAction) -> &'static str {
    match action {
        InstalledAction::ClearCache => {
            t!("Only what it can make again is removed. Its data and settings stay.")
        }
        InstalledAction::Disable => {
            t!("It stops, and does not start again until you enable it. Its data stays.")
        }
        InstalledAction::Uninstall if cfg!(target_os = "android") => {
            t!("The application and its data are removed from this profile. This cannot be undone.")
        }
        InstalledAction::Uninstall => {
            t!("The application is removed. What it saved in your home folder stays.")
        }
        InstalledAction::Open
        | InstalledAction::Info
        | InstalledAction::SavePackage
        | InstalledAction::Enable => "",
    }
}
