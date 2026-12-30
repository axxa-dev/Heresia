//! Everything about one installed application, in cards: what it is, what it takes up, how it was used, what it may do and
//! where it keeps its files. A card is there only where the system told something for it.
use super::{
    Cx,
    field::{self, Field},
    flow::{self, Flow},
    installed_view::{Act, act, icon, source},
    notice_view::age_words,
    paint::{Rgb, Text, ink},
    profile_mark::Mark,
    ui,
};
use crate::app::installed::Tag;
use crate::locale::{t, tr};
use crate::view::bytes;
use heresia_core::installed::{Detail, InstalledAction, InstalledApp, Permission, Usage};
use std::time::{SystemTime, UNIX_EPOCH};
use xen::{Description, Rect, Role};

const PAD: f32 = 14.;
const NAME: f32 = 118.;
/// So many permissions are shown before the rest is asked for.
const FEW: usize = 6;

pub(super) fn paint(cx: &mut Cx, area: Rect, app: &InstalledApp, alone: bool) {
    if cx.ui.installed.sheet_of.as_deref() != Some(&app.id) {
        cx.ui.installed.sheet_of = Some(app.id.clone());
        cx.ui.installed.sheet.top();
        cx.ui.installed.all_permissions = false;
        cx.ui.installed.files = false;
    }
    let detail = (cx.app.installed.detail.as_ref())
        .filter(|(id, _)| *id == app.id)
        .and_then(|(_, detail)| detail.clone());
    let mut page = std::mem::take(&mut cx.ui.installed.sheet);
    flow::page(
        cx,
        area,
        &mut page,
        (act(Act::Sheet), act(Act::SheetBar)),
        |cx, flow| {
            flow.x += 12.;
            flow.w = (flow.w - 14.).max(0.);
            flow.gap(8.);
            head(cx, flow, app, alone);
            tags(cx, flow, app);
            buttons(cx, flow, app);
            services(cx, flow, app);
            // One that does not run has nothing but its information.
            let runs = cx.app.running(&app.id).is_some();
            if runs {
                parts(cx, flow);
            }
            if runs && cx.app.installed.processes {
                processes(cx, flow, app);
                flow.gap(12.);
                return;
            }
            details(cx, flow, app, detail.as_ref());
            storage(cx, flow, app);
            let usage = detail.as_ref().and_then(|detail| detail.usage.as_ref());
            if let Some(usage) = usage {
                screen_time(cx, flow, usage);
                network(cx, flow, usage);
            } else if cfg!(target_os = "android") && !cx.app.installed.rights {
                let words = t!(
                    "Start Athena or Shizuku, and allow Heresia there, to see its screen time and traffic, and to manage it."
                );
                words_card(cx, flow, t!("Screen time"), words);
            }
            if let Some(detail) = &detail {
                permissions(cx, flow, &detail.permissions);
                files(cx, flow, detail);
            }
            flow.gap(12.);
        },
    );
    cx.ui.installed.sheet = page;
}

fn head(cx: &mut Cx, flow: &mut Flow, app: &InstalledApp, alone: bool) {
    let theme = cx.t;
    let close = if alone {
        t!("Back to the list")
    } else {
        t!("Close")
    };
    let line = flow.take(32.);
    let width = ui::button_width(cx.f, close, 13.);
    ui::button(
        cx,
        act(Act::Close),
        Rect::new(line.x, line.y, width, 32.),
        close,
        false,
        true,
        theme.background,
    );
    flow.gap(14.);
    let line = flow.take(64.);
    icon(cx, app, Rect::new(line.x, line.y, 60., 60.));
    let text = Rect::new(line.x + 74., line.y + 6., (line.w - 74.).max(0.), 26.);
    let name = Text::new(&app.name, 21., theme.text).title();
    let mut room = text;
    if let Some(profile) = Mark::of_application(theme, &app.id, app.profile.as_deref()) {
        let chip = profile.width(cx, text.w * 0.45);
        let x = text.x + (name.width(cx.f).ceil() + 10.).min(text.w - chip);
        profile.paint(cx, Rect::new(x, text.y, chip, text.h), theme.background);
        room.w = (text.w - chip - 8.).max(0.);
    }
    name.paint(cx.s, cx.f, room);
    let working = (cx.app.installed.acting.as_ref())
        .filter(|(id, _)| *id == app.id)
        .map(|(_, action)| t!("{action}…", action = tr(action.label())));
    // One line under the name, always there: a button must never move from under a finger.
    let under = working.unwrap_or_else(|| match &app.version {
        Some(version) => t!("Version {version}", version = version),
        None => app.package.clone(),
    });
    Text::new(&under, 13., theme.muted).paint(
        cx.s,
        cx.f,
        Rect::new(text.x, text.y + 28., text.w, 18.),
    );
    flow.gap(10.);
}

/// Buttons left to right, onto the next line where one does not fit.
fn lay(widths: &[f32], room: f32, height: f32) -> (Vec<(f32, f32)>, f32) {
    let (mut x, mut y) = (0., 0.);
    let places = widths
        .iter()
        .map(|&width| {
            if x > 0. && x + width > room {
                (x, y) = (0., y + height + 8.);
            }
            let place = (x, y);
            x += width + 8.;
            place
        })
        .collect();
    (
        places,
        if widths.is_empty() {
            0.
        } else {
            y + height + 8.
        },
    )
}

/// The kind it says it is, the person's own tags, and the way to add one.
fn tags(cx: &mut Cx, flow: &mut Flow, app: &InstalledApp) {
    let ground = cx.t.background;
    let own: Vec<String> = cx.app.own_tags(&app.id).cloned().collect();
    let mut titles: Vec<(Act, String, bool)> = Vec::new();
    if let Some(category) = app.category {
        titles.push((
            Act::Tag(Tag::Category(category).key()),
            tr(category.label()).to_owned(),
            true,
        ));
    }
    for tag in own {
        titles.push((
            Act::Untag(Tag::Own(tag.clone()).key()),
            format!("{tag}  ×"),
            true,
        ));
    }
    if !cx.app.installed.tagging {
        titles.push((Act::AddTag, t!("+ Tag").into(), false));
    }
    let widths: Vec<f32> = (titles.iter())
        .map(|(_, title, _)| ui::button_width(cx.f, title, 13.).min(flow.w))
        .collect();
    let (places, height) = lay(&widths, flow.w, 30.);
    let rect = flow.take(height);
    for (((what, title, chosen), (x, y)), width) in titles.iter().zip(places).zip(widths) {
        ui::button(
            cx,
            act(*what),
            Rect::new(rect.x + x, rect.y + y, width, 30.),
            title,
            *chosen,
            true,
            ground,
        );
    }
    if cx.app.installed.tagging {
        let line = flow.take(36.);
        let title = t!("Add");
        let width = ui::button_width(cx.f, title, 13.);
        let value = cx.app.installed.new_tag.clone();
        let room = Rect::new(line.x, line.y, (line.w - width - 8.).max(0.), 34.);
        field::paint(
            cx,
            room,
            Field::new(act(Act::NewTag), &value).placeholder(t!("Name of the tag")),
        );
        ui::button(
            cx,
            act(Act::KeepTag),
            Rect::new(line.x + line.w - width, line.y, width, 34.),
            title,
            false,
            !value.trim().is_empty(),
            ground,
        );
        flow.gap(8.);
    }
    flow.gap(4.);
}

fn buttons(cx: &mut Cx, flow: &mut Flow, app: &InstalledApp) {
    let idle = cx.app.installed.acting.is_none();
    let mut all: Vec<(Act, &str, bool)> = Vec::new();
    let own = |action| (Act::Do(action), tr(InstalledAction::label(action)), idle);
    let (first, rest): (Vec<_>, Vec<_>) =
        (app.actions.iter().copied()).partition(|action| *action == InstalledAction::Open);
    all.extend(first.into_iter().map(own));
    if let Some(one) = cx.app.running(&app.id) {
        let ways = super::processes::app_menu::endings(cx.app, one);
        all.extend(
            (ways.into_iter().enumerate())
                .map(|(place, (title, can, _))| (Act::End(place as u8), title, can)),
        );
        // Those that are only used end with their user: there is nothing to stop, and the card under it says so.
        let (standing, used) = cx.app.application_services(&app.id);
        if standing.len() + used > 0 {
            let title = if standing.len() > 1 {
                t!("Stop services")
            } else {
                t!("Stop service")
            };
            let can = !cx.app.busy && !standing.is_empty();
            all.push((Act::StopServices, title, can));
        }
    }
    all.extend(rest.into_iter().map(own));
    let widths: Vec<f32> = (all.iter())
        .map(|(_, title, _)| ui::action_width(cx.f, title).min(flow.w))
        .collect();
    let (places, height) = lay(&widths, flow.w, 36.);
    let rect = flow.take(height);
    for (((what, title, enabled), (x, y)), width) in all.into_iter().zip(places).zip(widths) {
        ui::action_button(
            cx,
            act(what),
            Rect::new(rect.x + x, rect.y + y, width, 36.),
            title,
            enabled,
            what == Act::Do(InstalledAction::Open),
        );
    }
    flow.gap(4.);
}

/// The services of an application that runs: they decide whether ending its processes is enough.
fn services(cx: &mut Cx, flow: &mut Flow, app: &InstalledApp) {
    let theme = cx.t;
    let (standing, used) = cx.app.application_services(&app.id);
    if standing.is_empty() && used == 0 {
        return;
    }
    const ROW: f32 = 46.;
    let mut words = String::new();
    if !standing.is_empty() {
        words.push_str(if cfg!(target_os = "android") {
            t!("A service keeps this application running in the background. Kill stops the application together with its services, until it is opened again.")
        } else {
            t!("A service can start this application again after its processes are ended. Stop the service first.")
        });
    }
    if used > 0 {
        if !words.is_empty() {
            words.push(' ');
        }
        words.push_str(&t!(
            "Services that run only while they are used, and end with it: {count}.",
            count = used
        ));
    }
    let room = (flow.w - PAD * 2.).max(0.);
    let foot = Text::new(&words, 13., theme.muted)
        .wrapped()
        .height(cx.f, room);
    let rows = standing.len() as f32 * ROW;
    let count = (standing.len() + used).to_string();
    let idle = !cx.app.busy;
    card(
        cx,
        flow,
        t!("Services"),
        Some(&count),
        rows + foot,
        |cx, inner| {
            let stop = tr(heresia_core::ServiceAction::Stop.label());
            let wide = ui::action_width(cx.f, stop);
            for (index, (id, told)) in standing.iter().enumerate() {
                let y = inner.y + index as f32 * ROW;
                let mark = Rect::new(inner.x, y + 9., 20., 20.);
                super::glyph::Glyph::Services.paint(cx.s, mark, theme, theme.text, theme.panel);
                let text = Rect::new(inner.x + 30., y + 2., (inner.w - 38. - wide).max(0.), 19.);
                // The class alone: the package is the application of this page.
                let name = match id.name.split_once('/') {
                    Some((_, class)) => {
                        let class = class.split('@').next().unwrap_or(class);
                        class.rsplit('.').next().unwrap_or(class)
                    }
                    None => &id.name,
                };
                let (s, f) = (&mut *cx.s, cx.f);
                s.describe(Description::new(Role::Text, text).name(name), |s| {
                    Text::new(name, 14., theme.text).paint(s, f, text);
                });
                let under = Rect::new(text.x, text.y + 20., text.w, 16.);
                Text::new(tr(told), 12., theme.muted).paint(cx.s, cx.f, under);
                ui::action_button(
                    cx,
                    act(Act::StopService(super::shell::identity(&id.name))),
                    Rect::new(inner.x + inner.w - wide, y + 2., wide, 34.),
                    stop,
                    idle,
                    false,
                );
            }
            let rect = Rect::new(inner.x, inner.y + rows, inner.w, foot);
            Text::new(&words, 13., theme.muted)
                .wrapped()
                .paint(cx.s, cx.f, rect);
        },
    );
}

/// The two parts of the page of an application that runs.
fn parts(cx: &mut Cx, flow: &mut Flow) {
    let line = flow.take(38.);
    let theme = cx.t;
    let half = (line.w - 6.) / 2.;
    for (index, (title, part)) in [(t!("Processes"), true), (t!("Information"), false)]
        .into_iter()
        .enumerate()
    {
        ui::button(
            cx,
            act(Act::Part(part)),
            Rect::new(line.x + index as f32 * (half + 6.), line.y, half, 38.),
            title,
            cx.app.installed.processes == part,
            true,
            theme.background,
        );
    }
    flow.gap(10.);
}

/// What it uses now, and each of its processes; one that is pressed shows its properties.
fn processes(cx: &mut Cx, flow: &mut Flow, app: &InstalledApp) {
    let theme = cx.t;
    let Some(one) = cx.app.running(&app.id).cloned() else {
        return;
    };
    let unread = || "—".to_owned();
    let usage = one.usage.as_ref();
    let facts = vec![
        (
            t!("Processor"),
            usage.map_or_else(unread, |usage| format!("{:.1}%", usage.cpu_percent)),
        ),
        (
            t!("Memory"),
            (usage.and_then(|usage| usage.memory_bytes)).map_or_else(unread, bytes),
        ),
    ];
    let height = facts_height(cx, &facts, (flow.w - PAD * 2.).max(0.));
    card(cx, flow, t!("Now"), None, height, |cx, inner| {
        paint_facts(cx, inner, &facts);
    });
    const ROW: f32 = 46.;
    // The largest first.
    let mut rows: Vec<_> = (cx.app.snapshot.processes.iter())
        .filter(|row| one.root == row.key || one.members.contains(&row.key))
        .map(|row| {
            let words = format!("PID {} · {:.1}%", row.key.pid, row.cpu_percent);
            (row.key, row.name.clone(), words, row.memory_bytes)
        })
        .collect();
    rows.sort_by_key(|(key, .., memory)| (std::cmp::Reverse(*memory), key.pid));
    let count = rows.len().to_string();
    let height = rows.len() as f32 * ROW;
    card(
        cx,
        flow,
        t!("Processes"),
        Some(&count),
        height,
        |cx, inner| {
            for (index, (key, name, words, memory)) in rows.iter().enumerate() {
                let line = Rect::new(inner.x, inner.y + index as f32 * ROW, inner.w, ROW);
                let target = act(Act::Process(*key));
                let memory = memory.map_or_else(unread, bytes);
                let (s, f) = (&mut *cx.s, cx.f);
                s.describe(
                    Description::new(Role::ListItem, line)
                        .target(target)
                        .name(name),
                    |s| {
                        let side = 92_f32.min(line.w / 3.);
                        let text = Rect::new(line.x, line.y + 4., line.w - side - 8., 19.);
                        Text::new(name, 14., theme.text).paint(s, f, text);
                        let under = Rect::new(text.x, text.y + 20., text.w, 16.);
                        Text::new(words, 12., theme.muted).paint(s, f, under);
                        let value = Rect::new(line.x + line.w - side, line.y + 4., side, 19.);
                        Text::new(&memory, 14., theme.text).end().paint(s, f, value);
                        s.control(line, target);
                    },
                );
            }
        },
    );
    let title = t!("Show among what runs");
    let width = ui::button_width(cx.f, title, 13.).min(flow.w);
    let line = flow.take(34.);
    let place = Rect::new(line.x, line.y, width, 32.);
    ui::button(
        cx,
        act(Act::Processes),
        place,
        title,
        false,
        true,
        theme.background,
    );
}

/// A card of a known height under its title; `paint` gets what is inside.
fn card(
    cx: &mut Cx,
    flow: &mut Flow,
    title: &str,
    value: Option<&str>,
    height: f32,
    paint: impl FnOnce(&mut Cx, Rect),
) {
    let rect = flow.take(PAD * 2. + 28. + height);
    ui::card(cx, rect);
    let inner = Rect::new(rect.x + PAD, rect.y + PAD, (rect.w - PAD * 2.).max(0.), 22.);
    let theme = cx.t;
    let taken = value.map_or(0., |value| {
        let text = Text::new(value, 15., theme.text).semibold();
        let width = text.width(cx.f).min(inner.w / 2.);
        text.end().paint(cx.s, cx.f, inner);
        width + 8.
    });
    let head = Rect::new(inner.x, inner.y, (inner.w - taken).max(0.), inner.h);
    let (s, f) = (&mut *cx.s, cx.f);
    s.describe(Description::new(Role::Text, head).name(title), |s| {
        Text::new(title, 16., theme.text)
            .semibold()
            .paint(s, f, head);
    });
    paint(
        cx,
        Rect::new(inner.x, inner.y + 28., inner.w, height.max(0.)),
    );
    flow.gap(10.);
}

fn words_card(cx: &mut Cx, flow: &mut Flow, title: &str, words: &str) {
    let theme = cx.t;
    let room = (flow.w - PAD * 2.).max(0.);
    let height = Text::new(words, 13., theme.muted)
        .wrapped()
        .height(cx.f, room);
    card(cx, flow, title, None, height, |cx, inner| {
        Text::new(words, 13., theme.muted)
            .wrapped()
            .paint(cx.s, cx.f, inner);
    });
}

/// Names beside values; a value too long for its place goes on under itself.
fn facts_height(cx: &Cx, facts: &[(&str, String)], room: f32) -> f32 {
    facts
        .iter()
        .map(|(_, value)| fact_height(cx, value, room))
        .sum()
}

fn fact_height(cx: &Cx, value: &str, room: f32) -> f32 {
    let text = Text::new(value, 14., cx.t.text).wrapped();
    text.height(cx.f, (room - NAME).max(40.)).max(18.) + 10.
}

fn paint_facts(cx: &mut Cx, inner: Rect, facts: &[(&str, String)]) {
    let theme = cx.t;
    let mut y = inner.y;
    for (name, value) in facts {
        let height = fact_height(cx, value, inner.w);
        Text::new(name, 13., theme.muted).paint(cx.s, cx.f, Rect::new(inner.x, y, NAME - 8., 18.));
        Text::new(value, 14., theme.text).wrapped().paint(
            cx.s,
            cx.f,
            Rect::new(inner.x + NAME, y, (inner.w - NAME).max(40.), height - 10.),
        );
        y += height;
    }
}

fn details(cx: &mut Cx, flow: &mut Flow, app: &InstalledApp, detail: Option<&Detail>) {
    let unread = || "—".to_owned();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let mut facts: Vec<(&str, String)> = Vec::new();
    if let Some(one) = cx.app.running(&app.id) {
        let mut words = vec![t!("{count} running", count = one.members.len().max(1))];
        if let Some(usage) = &one.usage {
            words.push(format!("CPU {:.1}%", usage.cpu_percent));
            words.push(usage.memory_bytes.map_or_else(unread, bytes));
        }
        facts.push((t!("Processes"), words.join(" · ")));
    } else if heresia_core::installed::tells_running() {
        facts.push((t!("Processes"), t!("Not running").into()));
    }
    facts.push((t!("Package"), app.package.clone()));
    let code = detail.and_then(|detail| detail.code);
    if app.version.is_some() || code.is_some() {
        let version = app.version.clone().unwrap_or_else(unread);
        facts.push((
            t!("Version"),
            code.map_or(version.clone(), |code| format!("{version} ({code})")),
        ));
    }
    facts.push((t!("Source"), source(app)));
    if let Some(profile) = &app.profile {
        facts.push((t!("Profile"), profile.clone()));
    }
    if let Some(at) = app.installed {
        facts.push((t!("First installed"), age_words(at, now)));
    }
    if let Some(at) = app.updated.filter(|at| Some(*at) != app.installed) {
        facts.push((t!("Updated"), age_words(at, now)));
    }
    if let Some(detail) = detail {
        if let Some(target) = detail.target {
            facts.push((
                t!("Made for"),
                match detail.minimum {
                    Some(minimum) => t!(
                        "API {target}, runs from API {minimum}",
                        target = target,
                        minimum = minimum
                    ),
                    None => t!("API {target}", target = target),
                },
            ));
        }
        if let Some(free) = detail.unrestricted {
            facts.push((
                t!("Battery"),
                if free {
                    t!("Not restricted")
                } else {
                    t!("Optimized by the system")
                }
                .into(),
            ));
        }
        if let Some(parts) = detail.components {
            let words = [
                t!(
                    "{count} activity",
                    "{count} activities",
                    count = parts.activities
                ),
                t!(
                    "{count} service",
                    "{count} services",
                    count = parts.services
                ),
                t!(
                    "{count} receiver",
                    "{count} receivers",
                    count = parts.receivers
                ),
                t!(
                    "{count} provider",
                    "{count} providers",
                    count = parts.providers
                ),
            ];
            facts.push((t!("Parts"), words.join(", ")));
        }
    }
    let height = facts_height(cx, &facts, (flow.w - PAD * 2.).max(0.));
    card(cx, flow, t!("Details"), None, height, |cx, inner| {
        paint_facts(cx, inner, &facts);
    });
}

fn storage(cx: &mut Cx, flow: &mut Flow, app: &InstalledApp) {
    let theme = cx.t;
    let total = app.sizes.total();
    let shades: [Rgb; 3] = [
        theme.accent,
        theme.accent_at(150, theme.panel),
        theme.accent_at(80, theme.panel),
    ];
    let parts = [
        (t!("Application"), app.sizes.app),
        (t!("Data"), app.sizes.data),
        (t!("Cache"), app.sizes.cache),
    ];
    let sum = total.map_or_else(|| "—".into(), bytes);
    let title = t!("Storage");
    card(cx, flow, title, Some(&sum), 24. + 3. * 26., |cx, inner| {
        let bar = Rect::new(inner.x, inner.y, inner.w, 12.);
        cx.s.quad(bar, 6., ink(theme.background));
        let mut x = bar.x;
        for ((_, size), shade) in parts.iter().zip(shades) {
            let share = size.unwrap_or(0) as f32 / total.unwrap_or(0).max(1) as f32;
            let width = bar.w * share;
            if width >= 1. {
                cx.s.quad(
                    Rect::new(x, bar.y, width, bar.h),
                    6_f32.min(width / 2.),
                    ink(shade),
                );
            }
            x += width;
        }
        let mut y = bar.y + 24.;
        for ((name, size), shade) in parts.iter().zip(shades) {
            cx.s.quad(Rect::new(inner.x, y + 4., 10., 10.), 5., ink(shade));
            let line = Rect::new(inner.x + 18., y, (inner.w - 18.).max(0.), 18.);
            Text::new(name, 14., theme.muted).paint(cx.s, cx.f, line);
            // What was not read is not zero.
            let size = size.map_or_else(|| "—".into(), bytes);
            Text::new(&size, 14., theme.text)
                .end()
                .paint(cx.s, cx.f, line);
            y += 26.;
        }
    });
}

/// A length of time in its two largest units.
fn lasting(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60) {
        (0, 0) => t!("{seconds} s", seconds = seconds),
        (0, minutes) => t!("{minutes} min", minutes = minutes),
        (hours, minutes) => t!("{hours} h {minutes} min", hours = hours, minutes = minutes),
    }
}

/// The names of the days as Android numbers them, Sunday being 1.
fn weekday(number: u8) -> &'static str {
    match number {
        1 => t!("Sun"),
        2 => t!("Mon"),
        3 => t!("Tue"),
        4 => t!("Wed"),
        5 => t!("Thu"),
        6 => t!("Fri"),
        7 => t!("Sat"),
        _ => "",
    }
}

fn screen_time(cx: &mut Cx, flow: &mut Flow, usage: &Usage) {
    let Some(today) = usage.days.last() else {
        return;
    };
    let theme = cx.t;
    const GRAPH: f32 = 96.;
    let days = usage.days.clone();
    let most = days.iter().map(|day| day.seconds).max().unwrap_or(0).max(1);
    let average = days.iter().map(|day| day.seconds).sum::<u64>() / days.len() as u64;
    let mut facts = vec![(t!("Today"), lasting(today.seconds))];
    if let Some(launches) = usage.launches {
        facts.push((
            t!("Opened today"),
            t!("{count} time", "{count} times", count = launches),
        ));
    }
    facts.push((t!("Daily average"), lasting(average)));
    let height = GRAPH + 28. + facts_height(cx, &facts, (flow.w - PAD * 2.).max(0.));
    card(cx, flow, t!("Screen time"), None, height, |cx, inner| {
        let step = inner.w / days.len() as f32;
        let last = days.len() - 1;
        for (index, day) in days.iter().enumerate() {
            let tall = (GRAPH * day.seconds as f32 / most as f32).max(2.);
            let column = Rect::new(
                inner.x + step * index as f32 + step * 0.14,
                inner.y + GRAPH - tall,
                step * 0.72,
                tall,
            );
            let shade = if index == last {
                theme.accent
            } else {
                theme.accent_at(110, theme.panel)
            };
            let name = weekday(day.weekday);
            let said = format!("{name} {}", lasting(day.seconds));
            cx.s.describe(Description::new(Role::Image, column).name(&said), |s| {
                s.quad(column, 5_f32.min(tall / 2.), ink(shade));
            });
            Text::new(name, 11., theme.muted).center().paint(
                cx.s,
                cx.f,
                Rect::new(
                    inner.x + step * index as f32,
                    inner.y + GRAPH + 4.,
                    step,
                    14.,
                ),
            );
        }
        let under = GRAPH + 28.;
        let rest = Rect::new(inner.x, inner.y + under, inner.w, inner.h - under);
        paint_facts(cx, rest, &facts);
    });
}

fn network(cx: &mut Cx, flow: &mut Flow, usage: &Usage) {
    if usage.wifi.is_none() && usage.mobile.is_none() {
        return;
    }
    let theme = cx.t;
    let span = usize::from(cx.ui.installed.span).min(2);
    let of = |all: &Option<[(u64, u64); 3]>| all.as_ref().map(|all| all[span]);
    let rows = [
        (t!("Wi-Fi"), of(&usage.wifi)),
        (t!("Mobile"), of(&usage.mobile)),
    ];
    let total = (rows.iter())
        .filter_map(|(_, both)| both.map(|(sent, received)| sent.saturating_add(received)))
        .reduce(u64::saturating_add)
        .map_or_else(|| "—".into(), bytes);
    let title = t!("Network");
    card(
        cx,
        flow,
        title,
        Some(&total),
        42. + 24. + 2. * 28.,
        |cx, inner| {
            let mut x = inner.x;
            for (index, title) in [t!("Today"), t!("7 days"), t!("30 days")]
                .into_iter()
                .enumerate()
            {
                let width = ui::button_width(cx.f, title, 13.);
                ui::button(
                    cx,
                    act(Act::Span(index as u8)),
                    Rect::new(x, inner.y, width, 30.),
                    title,
                    index == span,
                    true,
                    theme.panel,
                );
                x += width + 6.;
            }
            let mut y = inner.y + 44.;
            let third = (inner.w - 70.).max(0.) / 2.;
            for (index, title) in [t!("Sent"), t!("Received")].into_iter().enumerate() {
                Text::new(title, 12., theme.muted).end().paint(
                    cx.s,
                    cx.f,
                    Rect::new(inner.x + 70. + third * index as f32, y, third, 16.),
                );
            }
            y += 24.;
            for (name, both) in rows {
                Text::new(name, 14., theme.muted).paint(
                    cx.s,
                    cx.f,
                    Rect::new(inner.x, y, 70., 18.),
                );
                let words = both.map_or_else(
                    || ["—".to_owned(), String::new()],
                    |(sent, received)| [bytes(sent), bytes(received)],
                );
                for (index, text) in words.iter().enumerate() {
                    Text::new(text, 14., theme.text).end().paint(
                        cx.s,
                        cx.f,
                        Rect::new(inner.x + 70. + third * index as f32, y, third, 18.),
                    );
                }
                y += 28.;
            }
        },
    );
}

/// A permission as a person would say it: its words from the system, or the last part of its name.
fn permission_words(permission: &Permission) -> String {
    permission.label.clone().unwrap_or_else(|| {
        let name = permission.name.rsplit('.').next().unwrap_or_default();
        let mut words = name.replace('_', " ").to_lowercase();
        if let Some(first) = words.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        words
    })
}

fn permissions(cx: &mut Cx, flow: &mut Flow, all: &[Permission]) {
    if all.is_empty() {
        return;
    }
    let theme = cx.t;
    // What the person decides about comes first, then what is allowed.
    let mut sorted: Vec<(&Permission, String)> =
        all.iter().map(|one| (one, permission_words(one))).collect();
    sorted.sort_by(|(a, a_words), (b, b_words)| {
        (!a.asked, !a.granted, a_words).cmp(&(!b.asked, !b.granted, b_words))
    });
    let open = cx.ui.installed.all_permissions || sorted.len() <= FEW + 1;
    let hidden = if open { 0 } else { sorted.len() - FEW };
    sorted.truncate(if open { sorted.len() } else { FEW });
    let room = (flow.w - PAD * 2. - 24.).max(0.);
    let heights: Vec<f32> = (sorted.iter())
        .map(|(_, words)| {
            let text = Text::new(words, 14., theme.text).wrapped();
            text.height(cx.f, room).max(18.) + 8.
        })
        .collect();
    let height = heights.iter().sum::<f32>() + if hidden > 0 { 38. } else { 0. };
    let granted = all.iter().filter(|one| one.granted).count();
    let value = t!(
        "{granted} of {all} allowed",
        granted = granted,
        all = all.len()
    );
    let title = t!("Permissions");
    card(cx, flow, title, Some(&value), height, |cx, inner| {
        let mut y = inner.y;
        for ((permission, words), height) in sorted.iter().zip(heights) {
            // Full for what is allowed, a ring for what is not.
            let dot = Rect::new(inner.x + 2., y + 4., 11., 11.);
            if permission.granted {
                cx.s.quad(dot, 5.5, ink(theme.accent));
            } else {
                cx.s.quad(dot, 5.5, ink(theme.muted));
                cx.s.quad(dot.inset(1.5, 1.5), 4., ink(theme.panel));
            }
            let color = if permission.granted {
                theme.text
            } else {
                theme.muted
            };
            Text::new(words, 14., color).wrapped().paint(
                cx.s,
                cx.f,
                Rect::new(inner.x + 24., y, room, height - 8.),
            );
            y += height;
        }
        if hidden > 0 {
            let title = t!("Show {count} more", count = hidden);
            let width = ui::button_width(cx.f, &title, 13.);
            ui::button(
                cx,
                act(Act::AllPermissions),
                Rect::new(inner.x, y + 4., width, 30.),
                &title,
                false,
                true,
                theme.panel,
            );
        }
    });
}

/// Folders, libraries and the certificate: for who asks.
fn files(cx: &mut Cx, flow: &mut Flow, detail: &Detail) {
    let title = t!("Files and signature");
    if !cx.ui.installed.files {
        let ground = cx.t.background;
        let width = ui::button_width(cx.f, title, 13.).min(flow.w);
        let line = flow.take(34.);
        let rect = Rect::new(line.x, line.y, width, 32.);
        return ui::button(cx, act(Act::Files), rect, title, false, true, ground);
    }
    let mut facts: Vec<(&str, String)> = Vec::new();
    for (key, name) in [
        ("package", t!("Package files")),
        ("data", t!("Data")),
        ("protected", t!("Protected data")),
        ("libraries", t!("Libraries")),
    ] {
        if let Some(folder) = detail.folders.get(key) {
            facts.push((name, folder.clone()));
        }
    }
    if !detail.libraries.is_empty() {
        facts.push(("", detail.libraries.join("\n")));
    }
    if let Some(pieces) = detail.pieces {
        facts.push((t!("APK files"), pieces.to_string()));
    }
    if let Some(certificate) = &detail.certificate {
        facts.push((t!("Certificate"), certificate.clone()));
    }
    let height = facts_height(cx, &facts, (flow.w - PAD * 2.).max(0.));
    card(cx, flow, title, None, height, |cx, inner| {
        paint_facts(cx, inner, &facts);
    });
}
