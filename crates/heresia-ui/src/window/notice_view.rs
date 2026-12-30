//! Notifications in the window: the button in the corner of the page with its count, the newest announcements under
//! it, the whole list while it is open, the newest notice in the Settings footer where the stack would cover the
//! dialog, and Settings → Diagnostics.
use super::{
    Action, Cx, Window, flow,
    glyph::Glyph,
    paint::{Faces, Palette, Rgb, Text, ink, tone},
    settings_view::{
        DIALOG_MAX_WIDTH,
        rows::{Button, Card, Ink},
    },
    ui,
};
use crate::app::{Workbench, notifications::Notice};
use crate::config::ToolbarPosition;
use crate::diagnostics::crash_watch::{self, Status};
use crate::locale::{t, tr};
use heresia_api::api::{Severity, Tone};
use languages::title;
use std::collections::HashMap;
use std::time::{Duration, Instant};
use xen::{Description, Event, Rect, Role, Scene};

/// The notification button is a square like the header's icon buttons.
pub(super) const FLOATING_BUTTON: f32 = ui::ICON_BUTTON_SIZE;
/// Its distance from the corner it floats in; the outermost pixels are the window's resize border.
pub(super) const FLOATING_MARGIN: f32 = 10.;
/// Between the button and what opens from it.
const GAP: f32 = 6.;
pub(super) const TOAST_WIDTH: f32 = 330.;
/// Announcements shown at once.
const STACK: usize = 3;
/// What the panel leaves of the window's height to the bars, the button and their margins.
const PANEL_RESERVE: f32 = 232.;
const PANEL_MIN: f32 = 120.;
const CLOSE: f32 = 25.;
/// How long a card takes to fade in.
const FADE_MS: u64 = 140;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Button,
    Dismiss(u64),
    Clear,
    /// Everything outside the open list: a press closes it.
    Shade,
    Panel,
    List,
    ListBar,
}

fn act(act: Act) -> Action {
    Action::Notices(act)
}

#[derive(Default)]
pub(super) struct State {
    pub(super) open: bool,
    /// The area the button floats in the corner of, as the page last laid it.
    pub(super) area: Option<Rect>,
    list: flow::Page,
    /// When each card was first shown, for its fade.
    seen: HashMap<u64, Instant>,
}

impl State {
    pub(super) fn begin_frame(&mut self) {
        self.area = None;
    }
}

/// Whether the button is on screen: while the list has entries, except where Settings covers the corner and the
/// newest announcement rides in its footer instead.
pub(super) fn floating_visible(app: &Workbench, width: f32) -> bool {
    !app.notifications.entries().is_empty() && !settings_covers(app, width)
}

/// Settings covers the middle of the window: notices float beside it only where they cannot hide its controls;
/// otherwise the newest one is shown inside the dialog's footer by [`settings_strip`].
fn settings_covers(app: &Workbench, width: f32) -> bool {
    app.settings_open && {
        let dialog = (width - 24.).min(DIALOG_MAX_WIDTH);
        (width - dialog) / 2. < TOAST_WIDTH + 24.
    }
}

fn severity_color(theme: Palette, severity: Severity) -> Rgb {
    match severity {
        Severity::Info => theme.accent,
        Severity::Success => tone(theme, Tone::Good),
        Severity::Warning => tone(theme, Tone::Warn),
        Severity::Error => tone(theme, Tone::Bad),
    }
}

/// What a notification card says, wherever it is drawn: in the window's stack and list, and in the panel outside
/// the window.
pub(super) struct Words<'a> {
    pub source: &'a str,
    pub message: &'a str,
    pub severity: Severity,
    pub count: u32,
}

impl<'a> Words<'a> {
    fn of(notice: &'a Notice) -> Self {
        Self {
            source: tr(notice.source.label()),
            message: &notice.message,
            severity: notice.severity,
            count: notice.count,
        }
    }
}

/// The height of a card with `words` at `width`.
pub(super) fn card_height(faces: &Faces, words: &Words, width: f32) -> f32 {
    5. + CLOSE
        + 3.
        + Text::new(words.message, 13., (0, 0, 0))
            .wrapped()
            .height(faces, width - 23.)
        + 6.
}

/// One notification card. `dismiss` is the target of its cross; `open`, where the card opens something, that of
/// its words. The words and the cross stand side by side, so a press on one is never a press on the other.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_card<A: Copy + PartialEq>(
    s: &mut Scene<A>,
    faces: &Faces,
    theme: Palette,
    rect: Rect,
    words: &Words,
    dismiss: A,
    open: Option<A>,
    drawn: f32,
) {
    let color = severity_color(theme, words.severity);
    s.quad(rect, 12., ink(theme.accent_at(43, theme.background)));
    s.quad(rect.inset(1., 1.), 11., ink(theme.panel));
    // Drawn from its middle as the card comes in.
    let tall = (rect.h - 14.).max(0.) * drawn;
    super::hero::blade(
        s,
        Rect::new(rect.x + 3., rect.y + (rect.h - tall) / 2., 5., tall),
        color,
    );
    let inner = Rect::new(rect.x + 14., rect.y + 5., rect.w - 23., rect.h - 10.);
    if let Some(open) = open {
        let words_area = Rect::new(inner.x, inner.y, inner.w - CLOSE - 4., inner.h);
        s.hit(words_area, open);
        s.cursor(words_area, xen::Cursor::Pointer);
    }
    let count_w = if words.count > 1 {
        Text::new(&format!("×{}", words.count), 11., theme.muted)
            .width(faces)
            .ceil()
            + 6.
    } else {
        0.
    };
    let head = Rect::new(inner.x, inner.y, (inner.w - CLOSE - count_w).max(0.), CLOSE);
    Text::new(words.source, 11., theme.muted).paint(s, faces, head);
    if words.count > 1 {
        Text::new(&format!("×{}", words.count), 11., theme.muted).paint(
            s,
            faces,
            Rect::new(head.x + head.w, inner.y, count_w, CLOSE),
        );
    }
    let close = Rect::new(inner.x + inner.w - CLOSE, inner.y, CLOSE, CLOSE);
    let hovered = s.feedback.hovered == Some(dismiss);
    let focused = s.feedback.focused == Some(dismiss);
    s.describe(
        Description::new(Role::Button, close)
            .target(dismiss)
            .name(t!("Dismiss notification")),
        |s| {
            if focused {
                s.quad(close, 6., ink(theme.accent));
                s.quad(close.inset(1., 1.), 5., ink(theme.fill));
            } else if hovered {
                s.quad(close, 6., ink(theme.fill));
            }
            let size = 14.;
            let glyph = Rect::new(
                close.x + (CLOSE - size) / 2.,
                close.y + (CLOSE - size) / 2.,
                size,
                size,
            );
            Glyph::Close.paint(s, glyph, theme, theme.text, theme.panel);
            s.control(close, dismiss);
            s.cursor(close, xen::Cursor::Pointer);
        },
    );
    let message = Rect::new(
        inner.x,
        inner.y + CLOSE + 3.,
        inner.w,
        (inner.h - CLOSE - 3.).max(0.),
    );
    Text::new(words.message, 13., theme.text)
        .wrapped()
        .paint(s, faces, message);
}

/// The fade of the card `id`: it comes in once when first shown.
fn fade(cx: &mut Cx, id: u64) -> f32 {
    if ui::instant(cx.app) {
        return 1.;
    }
    let now = cx.s.now();
    let seen = *cx.ui.notices.seen.entry(id).or_insert(now);
    let linear = now.saturating_duration_since(seen).as_secs_f32() / (FADE_MS as f32 / 1000.);
    if linear < 1. {
        cx.s.request_frame_in(Duration::from_millis(16));
    }
    linear.min(1.)
}

fn card(cx: &mut Cx, rect: Rect, notice: &Notice) {
    let progress = fade(cx, notice.id);
    let words = Words::of(notice);
    let (theme, faces) = (cx.t, cx.f);
    cx.s.opacity(progress, |s| {
        paint_card(
            s,
            faces,
            theme,
            rect,
            &words,
            act(Act::Dismiss(notice.id)),
            None,
            progress,
        )
    });
}

/// The button in the corner of the page and what comes out of it: the newest announcements, or the whole list while
/// it is open. Painted over everything but the dialogs that are answered first.
pub(super) fn floating(cx: &mut Cx, window: Rect) {
    let seen: Vec<u64> = cx
        .app
        .notifications
        .entries()
        .iter()
        .map(|notice| notice.id)
        .collect();
    cx.ui.notices.seen.retain(|id, _| seen.contains(id));
    if !floating_visible(cx.app, window.w) {
        cx.ui.notices.open = false;
        return;
    }
    let Some(area) = cx.ui.notices.area else {
        return;
    };
    let theme = cx.t;
    let bottom = cx.app.config.header_position == ToolbarPosition::Bottom;
    let can_navigate = !super::confirmation::showing(cx.app)
        && cx.app.plugin_permissions.review.is_none()
        && cx.app.launch_process.is_none();
    if !can_navigate {
        cx.ui.notices.open = false;
    }
    let open = cx.ui.notices.open;
    let right = area.x + area.w - FLOATING_MARGIN;
    let button = Rect::new(
        right - FLOATING_BUTTON,
        if bottom {
            area.y + area.h - FLOATING_MARGIN - FLOATING_BUTTON
        } else {
            area.y + FLOATING_MARGIN
        },
        FLOATING_BUTTON,
        FLOATING_BUTTON,
    );
    let width = TOAST_WIDTH.min(area.w - 2. * FLOATING_MARGIN).max(0.);
    let x = right - width;
    // The stack grows away from the bar and never covers the button.
    if !open && !super::confirmation::showing(cx.app) {
        let notices: Vec<Notice> = cx
            .app
            .notifications
            .announced()
            .rev()
            .take(STACK)
            .cloned()
            .collect();
        let mut y = if bottom {
            button.y - GAP
        } else {
            button.y + button.h + GAP
        };
        for notice in &notices {
            let h = card_height(cx.f, &Words::of(notice), width);
            let rect = if bottom {
                y -= h;
                let rect = Rect::new(x, y, width, h);
                y -= 6.;
                rect
            } else {
                let rect = Rect::new(x, y, width, h);
                y += h + 6.;
                rect
            };
            card(cx, rect, notice);
        }
    }
    if open {
        panel(cx, window, x, width, button, bottom);
    }
    ui::control_face(
        cx,
        act(Act::Button),
        button,
        open,
        can_navigate,
        theme.panel,
    );
    cx.s.describe(
        Description::new(Role::Button, button)
            .target(act(Act::Button))
            .name(t!("Notifications"))
            .value(xen::Value::Selected(open)),
        |s| {
            let ground = if open { theme.fill } else { theme.panel };
            s.quad(
                button,
                6.,
                ink(theme.accent_at(if open { 150 } else { 76 }, ground)),
            );
            s.quad(button.inset(1., 1.), 5., ink(ground));
            let size = super::glyph::CONTROL_SIZE;
            let glyph = Rect::new(
                button.x + (button.w - size) / 2.,
                button.y + (button.h - size) / 2.,
                size,
                size,
            );
            Glyph::Bell.paint(s, glyph, theme, theme.text, ground);
            if can_navigate {
                s.control(button, act(Act::Button));
                s.cursor(button, xen::Cursor::Pointer);
            }
        },
    );
    // The count, above the button's fill.
    let count = cx.app.notifications.entries().len();
    let count = if count > 9 {
        "9+".to_owned()
    } else {
        count.to_string()
    };
    let text = Text::new(&count, 10., theme.background).semibold().center();
    let badge_w = (text.width(cx.f).ceil() + 8.).max(16.);
    let badge = Rect::new(
        button.x + button.w + 5. - badge_w,
        button.y - 5.,
        badge_w,
        16.,
    );
    cx.s.quad(badge, 8., ink(theme.accent));
    text.paint(cx.s, cx.f, badge);
    // Left of the button: a tip centred under a control this close to the edge is cut off.
    ui::tip(
        cx,
        act(Act::Button),
        button,
        t!("Notifications"),
        ui::TipSide::Left,
    );
}

/// The whole list under the button, or above it with the bar at the bottom, as high as the window allows before it
/// scrolls. A press anywhere else closes it, like any popup; Escape does too.
fn panel(cx: &mut Cx, window: Rect, x: f32, width: f32, button: Rect, bottom: bool) {
    let theme = cx.t;
    cx.s.hit(window, act(Act::Shade));
    let notices: Vec<Notice> = cx
        .app
        .notifications
        .entries()
        .iter()
        .rev()
        .cloned()
        .collect();
    let inner_w = width - 16.;
    let content: f32 = notices
        .iter()
        .map(|notice| card_height(cx.f, &Words::of(notice), inner_w) + 4.)
        .sum::<f32>();
    let list_h = content.min((window.h - PANEL_RESERVE).max(PANEL_MIN));
    let h = 8. + 30. + 8. + list_h + 8.;
    let y = if bottom {
        button.y - GAP - h
    } else {
        button.y + button.h + GAP
    };
    let rect = Rect::new(x, y, width, h);
    cx.s.describe(
        Description::new(Role::Dialog, rect).name(t!("Notification list")),
        |s| {
            s.shadow(
                rect,
                12.,
                xen::Shadow {
                    offset: (0., 4.),
                    blur: 18.,
                    spread: 0.,
                    color: 0,
                    opacity: 0.25,
                    inset: false,
                },
            );
            s.quad(rect, 12., ink(theme.accent_at(60, theme.panel)));
            s.quad(rect.inset(1., 1.), 11., ink(theme.panel));
            s.hit(rect, act(Act::Panel));
        },
    );
    let inner = rect.inset(8., 8.);
    ui::heading(
        cx,
        Rect::new(inner.x, inner.y, inner.w - 90., 30.),
        t!("Notifications"),
    );
    let clear_w = ui::button_width(cx.f, t!("Clear all"), 13.);
    ui::button(
        cx,
        act(Act::Clear),
        Rect::new(inner.x + inner.w - clear_w, inner.y, clear_w, 30.),
        t!("Clear all"),
        false,
        true,
        theme.panel,
    );
    let list = Rect::new(inner.x, inner.y + 38., inner.w + 4., list_h);
    let mut page = std::mem::take(&mut cx.ui.notices.list);
    flow::page(
        cx,
        list,
        &mut page,
        (act(Act::List), act(Act::ListBar)),
        |cx, flow| {
            for notice in &notices {
                let h = card_height(cx.f, &Words::of(notice), flow.w);
                let rect = flow.take(h);
                card(cx, rect, notice);
                flow.gap(4.);
            }
        },
    );
    cx.ui.notices.list = page;
}

/// The newest notice on one line in the Settings footer, beside Save, while the floating stack would cover the
/// dialog.
pub(super) fn settings_strip(cx: &mut Cx, rect: Rect) {
    let width = cx.ui.size.0;
    if !settings_covers(cx.app, width) {
        return;
    }
    let notices: Vec<&Notice> = cx.app.notifications.announced().collect();
    let Some(notice) = notices.last().copied() else {
        return;
    };
    let more = notices.len() - 1;
    let id = notice.id;
    let theme = cx.t;
    let text = format!("{} · {}", tr(notice.source.label()), notice.message);
    let color = severity_color(theme, notice.severity);
    let strip = Rect::new(rect.x, rect.y + (rect.h - 30.) / 2., rect.w, 30.);
    cx.s.describe(Description::new(Role::Text, strip).name(&text), |s| {
        s.quad(strip, 6., ink(theme.fill));
        s.quad(
            Rect::new(strip.x, strip.y + 4., 2., strip.h - 8.),
            1.,
            ink(color),
        );
    });
    let more_text = (more > 0).then(|| t!("+{more} more", more = more));
    let more_w = more_text.as_ref().map_or(0., |more| {
        Text::new(more, 11., theme.muted).width(cx.f).ceil() + 6.
    });
    let close = Rect::new(strip.x + strip.w - 4. - CLOSE, strip.y + 2.5, CLOSE, CLOSE);
    Text::new(&text, 12., theme.text).paint(
        cx.s,
        cx.f,
        Rect::new(
            strip.x + 8.,
            strip.y,
            (close.x - more_w - strip.x - 14.).max(0.),
            strip.h,
        ),
    );
    if let Some(more) = more_text {
        Text::new(&more, 11., theme.muted).paint(
            cx.s,
            cx.f,
            Rect::new(close.x - more_w, strip.y, more_w, strip.h),
        );
    }
    ui::icon_button(
        cx,
        act(Act::Dismiss(id)),
        close,
        Glyph::Close,
        t!("Dismiss notification"),
        false,
        true,
        ui::TipSide::Left,
        theme.fill,
    );
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match (act, &event) {
        (Act::Button, Event::Press) => {
            let open = !window.ui.notices.open;
            if open {
                super::workspace_menu::close(window);
                super::menu::dismiss(window);
                window.ui.notices.list.top();
            }
            window.ui.notices.open = open;
            true
        }
        (Act::Dismiss(id), Event::Press) => {
            window.app.notifications.dismiss(id);
            // A list that has run out of entries has nothing left to show.
            if window.app.notifications.entries().is_empty() {
                window.ui.notices.open = false;
            }
            true
        }
        (Act::Clear, Event::Press) => {
            window.app.notifications.clear();
            window.ui.notices.open = false;
            true
        }
        (Act::Shade, Event::Press | Event::Secondary { .. }) => {
            window.ui.notices.open = false;
            true
        }
        (Act::List | Act::ListBar, _) => window.ui.notices.list.event(&event),
        (Act::Panel | Act::Shade, _) => !matches!(event, Event::Drag(_)),
        _ => false,
    }
}

const NO_NATIVE_RENDERER: &str = title!("This window does not report a native renderer.");

/// What the window draws with, as it reported when it was created, and the saved preference beside it when the two
/// differ (a changed preference applies when the window starts again).
fn renderer_line(app: &Workbench) -> String {
    let saved = tr(app.config.renderer.label());
    match app.renderer_backend {
        None => tr(NO_NATIVE_RENDERER).to_owned(),
        Some(active) if active != saved => t!(
            "Renderer: {active} (preference: {saved})",
            active = active,
            saved = saved
        ),
        Some(active) => t!("Renderer: {active}", active = active),
    }
}

/// The graphics device the window reported, when it named one.
fn graphics_device(app: &Workbench) -> Option<String> {
    let backend = app.renderer_backend?;
    app.renderer
        .strip_prefix(backend)
        .and_then(|rest| rest.strip_prefix(" · "))
        .map(|device| t!("Graphics device: {device}", device = device))
}

/// A name and its value on one line.
fn fact(card: &mut Card, name: &str, value: &str) {
    let (name, value) = (name.to_owned(), value.to_owned());
    card.paint(20., move |cx, rect| {
        let value_w = Text::new(&value, 14., cx.t.text)
            .width(cx.f)
            .ceil()
            .min(rect.w * 0.6);
        Text::new(&name, 14., cx.t.muted).paint(
            cx.s,
            cx.f,
            Rect::new(rect.x, rect.y, rect.w - value_w - 12., rect.h),
        );
        Text::new(&value, 14., cx.t.text).paint(
            cx.s,
            cx.f,
            Rect::new(rect.x + rect.w - value_w, rect.y, value_w, rect.h),
        );
    });
}

pub(super) fn diagnostics(cx: &mut Cx) -> Vec<Card> {
    let app = &*cx.app;
    let status = app
        .crash_capture
        .as_ref()
        .map_or(Status::Off, |capture| capture.status());
    let backend = app
        .monitor
        .as_ref()
        .map(|owner| owner.crash_capture_status());
    let folder = crash_watch::folder(&app.config_path);
    let reports = app
        .diagnostic_reports
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .map_or(&[][..], Vec::as_slice);
    let capture = app.crash_capture.is_some();
    let can_request = !app.demo && app.settings_jobs.is_some() && !app.diagnostic_reports_pending;
    let report_status = match (&app.diagnostic_reports, app.diagnostic_reports_pending) {
        (_, true) => Some(t!("Updating reports…")),
        (Some(Ok(reports)), false) if reports.is_empty() => Some(t!("No crash reports.")),
        (Some(Ok(_)), false) => None,
        (Some(Err(error)), false) => Some(error.as_str()),
        (None, false) => Some(t!("Reports are not loaded.")),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());

    let mut crash = Card::new("crash capture");
    let salt = crash.salt();
    crash.heading(t!("Crash capture")).toggle(
        t!("Capture crashes"),
        t!("On Linux, capture writes local minidumps when the desktop backend or this window crashes, or when the window stops answering during a frame. Minidumps contain process memory; share them only with someone you trust. Nothing is sent automatically. Text incident reports are separate from this switch."),
        app.config.crash_capture,
        capture,
        |window, value| {
            let app = &mut window.app;
            app.config.crash_capture = value;
            if let Some(capture) = &app.crash_capture {
                capture.set(value);
            }
            if let Some(owner) = &app.monitor {
                owner.set_crash_capture(value);
            }
        },
    );
    fact(
        &mut crash,
        t!("Desktop backend"),
        backend.map_or(t!("Not running"), Status::words),
    );
    fact(&mut crash, t!("This window"), tr(status.words()));
    crash.subheading(t!("Crash reports"));
    if let Some(text) = report_status {
        crash.styled(text.to_owned(), Ink::Muted, 13.);
    }
    for report in reports {
        let detail = format!(
            "{} · {}",
            age_words(report.unix_seconds, now),
            size_words(report.bytes)
        );
        fact(&mut crash, &report.file, &detail);
    }
    crash
        .muted(t!(
            "Reports stay on this device. Older reports are removed automatically."
        ))
        .buttons(vec![
            Button::action(salt, t!("Open folder"), move |_| {
                let _ = crate::app::process_actions::open_external(folder.as_os_str());
            })
            .enabled(!app.demo && app.settings_jobs.is_some()),
            Button::action(salt, t!("Refresh reports"), |window| {
                window.dispatch(|app, _| app.request_diagnostic_reports(false));
            })
            .enabled(can_request),
            Button::action(salt, t!("Delete reports"), |window| {
                window.dispatch(|app, _| app.request_diagnostic_reports(true));
            })
            .enabled(can_request && !reports.is_empty()),
        ]);

    let mut local = Card::new("local diagnostics");
    let salt = local.salt();
    local
        .heading(t!("Local diagnostics"))
        .styled(renderer_line(app), Ink::Text, 14.);
    if let Some(device) = graphics_device(app) {
        local.styled(device, Ink::Muted, 13.);
    }
    local
        .muted(t!("The summary includes build and renderer details, capture states, report and extension counts, and the session timeline. It excludes names, paths, PIDs and credentials. Nothing is sent automatically."))
        .buttons(vec![
            Button::action(salt, t!("Copy diagnostic summary"), |window| {
                window.dispatch(|app, fx| {
                    crate::app::lifecycle::UiEffects::copy_text(fx, diagnostic_summary(app));
                });
            })
            .enabled(!app.demo),
        ]);

    let mut timeline = Card::new("session timeline").gap(6.);
    timeline.heading(t!("Session timeline")).muted(
        t!("The timeline contains application event types and elapsed times only. It does not include extension messages, process names, paths or credentials. Nothing is sent automatically."),
    );
    if app.debug_trail.entries().next().is_none() {
        timeline.styled(t!("No session events yet."), Ink::Muted, 13.);
    }
    for (millis, event) in app.debug_trail.entries().rev() {
        let (time, title) = (t!("{millis} ms", millis = millis), event.title());
        timeline.paint(18., move |cx, rect| {
            Text::new(&time, 11., cx.t.muted).mono().paint(
                cx.s,
                cx.f,
                Rect::new(rect.x, rect.y, 96., rect.h),
            );
            Text::new(tr(title), 13., cx.t.text).paint(
                cx.s,
                cx.f,
                Rect::new(rect.x + 108., rect.y, (rect.w - 108.).max(0.), rect.h),
            );
        });
    }
    vec![crash, local, timeline]
}

/// How long ago a report was written, in the largest unit that is at least one: "just now", "5 minutes ago",
/// "3 days ago". Both times are Unix seconds; a report from the future (the clock moved) reads "just now".
pub(super) fn age_words(unix_seconds: u64, now: u64) -> String {
    let elapsed = now.saturating_sub(unix_seconds);
    let ago = |count: u64, unit: &str| {
        t!(
            "{count} {unit}{value} ago",
            count = count,
            unit = unit,
            value = if count == 1 { "" } else { "s" }
        )
    };
    match elapsed {
        0..=59 => t!("just now").to_owned(),
        60..=3_599 => ago(elapsed / 60, "minute"),
        3_600..=86_399 => ago(elapsed / 3_600, "hour"),
        86_400..=2_591_999 => ago(elapsed / 86_400, "day"),
        2_592_000..=31_535_999 => ago(elapsed / 2_592_000, "month"),
        _ => ago(elapsed / 31_536_000, "year"),
    }
}

/// A file size as a person reads it: whole kibibytes below a mebibyte, one decimal of mebibytes above.
pub(super) fn size_words(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = KIB * 1024;
    if bytes >= MIB {
        t!(
            "{value} MiB",
            value = format_args!("{:.1}", bytes as f64 / MIB as f64)
        )
    } else {
        t!("{div_ceil} KiB", div_ceil = bytes.div_ceil(KIB))
    }
}

pub(super) fn diagnostic_summary(app: &Workbench) -> String {
    let window = app
        .crash_capture
        .as_ref()
        .map_or(Status::Off, |capture| capture.status());
    let backend = app.monitor.as_ref().map_or(t!("Not running"), |owner| {
        tr(owner.crash_capture_status().words())
    });
    let mut facts = vec![
        t!("Heresia {value}", value = env!("CARGO_PKG_VERSION")),
        t!(
            "Platform: {consts} {consts2}",
            consts = std::env::consts::OS,
            consts2 = std::env::consts::ARCH
        ),
        app.renderer_backend.map_or_else(
            || tr(NO_NATIVE_RENDERER).to_owned(),
            |active| t!("Renderer: {active}", active = active),
        ),
        t!(
            "Saved preference: {renderer}",
            renderer = tr(app.config.renderer.label())
        ),
        t!("Desktop backend: {backend}", backend = backend),
        t!("This window: {words}", words = window.words()),
        t!(
            "Extension workers: {workers}",
            workers = app.extension_view().workers().len()
        ),
        app.diagnostic_reports
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .map_or_else(
                || t!("Crash reports: not loaded").to_owned(),
                |reports| t!("Crash reports: {reports}", reports = reports.len()),
            ),
    ];
    if let Some((_, millis)) = app.slowest_extension_start() {
        facts.push(t!("Slowest extension start: {millis} ms", millis = millis));
    }
    app.debug_trail.summary(&facts)
}
