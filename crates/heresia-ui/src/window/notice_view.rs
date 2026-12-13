use super::*;
use crate::app::notifications::Notice;
use crate::diagnostics::crash_watch::{self, Status};
use heresia_api::api::{Severity, Tone};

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

/// Whether the button is on screen: while the list has entries, except where Settings covers the
/// corner and the newest announcement rides in its footer instead.
pub(super) fn floating_visible(app: &Workbench) -> bool {
    !app.notifications.entries().is_empty() && !settings_covers(app)
}

/// A place beside the bar's right end, `offset` from the corner on the bar's side.
fn corner(bottom: bool, offset: f32) -> Position {
    let place = Position::new_absolute().right(FLOATING_MARGIN);
    if bottom {
        place.bottom(offset)
    } else {
        place.top(offset)
    }
}

/// What fits between the margins of the area an element floats in.
fn within_margins() -> Size {
    Size::func(|area| Some((area.parent - 2. * FLOATING_MARGIN).max(0.)))
}

fn panel_open(link: &Link) -> bool {
    matches!(
        &*link.0.workspace_menu.borrow(),
        Some((workspace_menu::Target::Notifications, _))
    )
}

/// The notification button in the corner beside the bar, and what comes out of it: the newest
/// announcements, or the whole list while it is open. A layer over the area it is added to, so
/// it takes the area's corner; nothing else of it takes part in the page's layout or events.
pub(super) fn floating(link: &Link, app: &Workbench, theme: Palette) -> Option<Element> {
    if !floating_visible(app) {
        return None;
    }
    let bottom = app.config.header_position == ToolbarPosition::Bottom;
    let can_navigate = !confirmation::showing(app)
        && app.plugin_permissions.review.is_none()
        && app.launch_process.is_none();
    let open = can_navigate && panel_open(link);
    Some(
        rect()
            .position(Position::new_absolute().top(0.).left(0.))
            .width(Size::percent(100.))
            .height(Size::percent(100.))
            .child(FloatingButton {
                link: link.clone(),
                theme,
                count: app.notifications.entries().len(),
                open,
                enabled: can_navigate,
                bottom,
                instant: ui::instant(app),
            })
            .maybe_child(announcements(link, app, theme, bottom, open))
            .maybe_child(open.then(|| panel(link, app, theme, bottom)))
            .into_element(),
    )
}

/// The newest announcements below the button, or above it with the bar at the bottom, so the
/// stack grows away from the bar and never covers the button.
fn announcements(
    link: &Link,
    app: &Workbench,
    theme: Palette,
    bottom: bool,
    open: bool,
) -> Option<Element> {
    let instant = ui::instant(app);
    let mut cards: Vec<Element> = app
        .notifications
        .announced()
        .rev()
        .take(STACK)
        .map(|notice| card(link, theme, notice, instant))
        .collect();
    if cards.is_empty() || open || confirmation::showing(app) {
        return None;
    }
    if bottom {
        // Newest nearest the button, which sits at the bottom.
        cards.reverse();
    }
    Some(
        rect()
            .position(corner(bottom, FLOATING_MARGIN + FLOATING_BUTTON + GAP))
            // An absolute level, so a nested overlay such as Settings cannot cover the stack.
            .layer(Layer::OverlayLevel(2))
            .width(Size::px(TOAST_WIDTH))
            .max_width(within_margins())
            .spacing(6.)
            .children(cards)
            .into_element(),
    )
}

#[derive(PartialEq)]
struct FloatingButton {
    link: Link,
    theme: Palette,
    count: usize,
    open: bool,
    enabled: bool,
    bottom: bool,
    instant: bool,
}

impl Component for FloatingButton {
    fn render(&self) -> impl IntoElement {
        let progress = ui::use_presence(true, self.instant);
        let theme = self.theme;
        let open = self.open;
        let link = self.link.clone();
        let count = if self.count > 9 {
            "9+".to_owned()
        } else {
            self.count.to_string()
        };
        rect()
            .position(corner(self.bottom, FLOATING_MARGIN))
            .layer(Layer::OverlayLevel(2))
            .width(Size::px(FLOATING_BUTTON))
            .height(Size::px(FLOATING_BUTTON))
            .opacity(progress)
            // Left of the button: a tip centred under a control this close to the edge is cut off.
            .child(ui::tip(
                theme,
                "Notifications",
                ui::TipSide::Left,
                ui::popup_button(
                    theme,
                    Glyph::Bell,
                    "Notifications",
                    open,
                    self.enabled,
                    Some(open),
                )
                .width(Size::px(FLOATING_BUTTON))
                .height(Size::px(FLOATING_BUTTON))
                .background(if open { theme.fill } else { theme.panel })
                .border_fill(theme.accent.with_a(if open { 150 } else { 76 }))
                .on_press(move |_| {
                    if open {
                        link.dispatch(|_, ui| ui.close_popups());
                    } else {
                        workspace_menu::show_at(
                            &link,
                            workspace_menu::Target::Notifications,
                            [0., 0.],
                        );
                    }
                }),
            ))
            .child(
                rect()
                    .interactive(false)
                    // Above every layer of the button: a deeper element paints over a
                    // shallower one, and the badge would lie under the button's fill.
                    .layer(Layer::Relative(8))
                    .position(Position::new_absolute().top(-5.).right(-5.))
                    .min_width(Size::px(16.))
                    .height(Size::px(16.))
                    .padding((0., 4.))
                    .center()
                    .corner_radius(8.)
                    .background(theme.accent)
                    .child(
                        label()
                            .font_size(10.)
                            .font_weight(FontWeight::SEMI_BOLD)
                            .color(theme.background)
                            .max_lines(1)
                            .text(count),
                    ),
            )
    }
}

/// Settings covers the middle of the window: notices float beside it only where they cannot hide its controls; otherwise
/// the newest one is shown inside the dialog's footer by [`settings_strip`].
fn settings_covers(app: &Workbench) -> bool {
    app.settings_open && {
        let width = Platform::get().current_window().root_size.read().width;
        let dialog = (width - 24.).min(settings_view::DIALOG_MAX_WIDTH);
        (width - dialog) / 2. < TOAST_WIDTH + 24.
    }
}

/// The newest notice on one line in the Settings footer, beside Save, while the floating stack would cover the dialog.
pub(super) fn settings_strip(link: &Link, app: &Workbench, theme: Palette) -> Option<Element> {
    let notices: Vec<&Notice> = app.notifications.announced().collect();
    let notice = notices.last().copied().filter(|_| settings_covers(app))?;
    let more = notices.len() - 1;
    let dismiss = link.clone();
    let id = notice.id;
    let text = format!("{} · {}", notice.source.label(), notice.message);
    Some(
        rect()
            .width(Size::flex(1.))
            .height(Size::px(30.))
            .horizontal()
            .content(Content::Flex)
            .cross_align(Alignment::Center)
            .spacing(6.)
            .padding((0., 4., 0., 8.))
            .corner_radius(6.)
            .background(theme.fill)
            .border(Border::left(severity_color(theme, notice.severity), 2.))
            .a11y_role(AccessibilityRole::Status)
            .a11y_alt(text.clone())
            .child(
                label()
                    .width(Size::flex(1.))
                    .font_size(12.)
                    .color(theme.text)
                    .text(text)
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis),
            )
            .maybe_child((more > 0).then(|| {
                label()
                    .font_size(11.)
                    .color(theme.muted)
                    .text(format!("+{more} more"))
            }))
            .child(ui::tip(
                theme,
                "Dismiss notification",
                ui::TipSide::Left,
                ui::icon_button(theme, Glyph::Close, "Dismiss notification", false, true)
                    .width(Size::px(25.))
                    .height(Size::px(25.))
                    .on_press(move |_| {
                        dismiss.dispatch(move |app, _| app.notifications.dismiss(id))
                    }),
            ))
            .into_element(),
    )
}

fn severity_color(theme: Palette, severity: Severity) -> Color {
    match severity {
        Severity::Info => theme.accent,
        Severity::Success => tone(theme, Tone::Good),
        Severity::Warning => tone(theme, Tone::Warn),
        Severity::Error => tone(theme, Tone::Bad),
    }
}

/// The whole list under the button, or above it with the bar at the bottom, right-aligned with
/// it and as high as the window allows before it scrolls. A press anywhere else closes it, like
/// any popup; Escape does too, through the same open state.
fn panel(link: &Link, app: &Workbench, theme: Palette, bottom: bool) -> Element {
    let list =
        (Platform::get().current_window().root_size.read().height - PANEL_RESERVE).max(PANEL_MIN);
    let instant = ui::instant(app);
    let outside = link.clone();
    let clear = link.clone();
    rect()
        // The level every popup has, above the announcements and the button.
        .layer(Layer::OverlayLevel(3))
        .position(Position::new_absolute().top(0.).left(0.))
        .width(Size::percent(100.))
        .height(Size::percent(100.))
        .child(
            rect()
                .position(Position::new_global().top(0.).left(0.))
                .width(Size::window_percent(100.))
                .height(Size::window_percent(100.))
                .background(Color::BLACK.with_a(1))
                .on_press(move |event: Event<PressEventData>| {
                    event.stop_propagation();
                    outside.dispatch(|_, ui| ui.close_popups());
                }),
        )
        .child(
            ui::menu(theme)
                .position(corner(bottom, FLOATING_MARGIN + FLOATING_BUTTON + GAP))
                .width(Size::px(TOAST_WIDTH))
                .max_width(within_margins())
                .a11y_role(AccessibilityRole::Dialog)
                .a11y_alt("Notification list")
                .child(
                    rect()
                        .width(Size::fill())
                        .horizontal()
                        .content(Content::Flex)
                        .cross_align(Alignment::Center)
                        .child(ui::heading(theme, "Notifications").width(Size::flex(1.)))
                        .child(button("Clear all", theme, false, true, move || {
                            clear.dispatch(|app, ui| {
                                app.notifications.clear();
                                ui.close_popups();
                            });
                        })),
                )
                .child(
                    ScrollView::new()
                        .width(Size::fill())
                        .height(Size::auto())
                        .max_height(Size::px(list))
                        .spacing(4.)
                        .children(
                            app.notifications
                                .entries()
                                .iter()
                                .rev()
                                .map(|notice| card(link, theme, notice, instant)),
                        ),
                ),
        )
        .into_element()
}

fn card(link: &Link, theme: Palette, notice: &Notice, instant: bool) -> Element {
    let dismiss = link.clone();
    let id = notice.id;
    let words = Words {
        id,
        source: notice.source.label(),
        message: &notice.message,
        severity: notice.severity,
        count: notice.count,
    };
    let dismissed = move || {
        dismiss.dispatch(move |app, ui| {
            app.notifications.dismiss(id);
            // A list that has run out of entries has nothing left to show.
            if app.notifications.entries().is_empty() {
                ui.close_popups();
            }
        })
    };
    card_of(theme, words, instant, dismissed, None)
}

/// What a notification card says, wherever it is drawn: in the window's stack and list, and in
/// the panel outside the window.
pub(super) struct Words<'a> {
    pub id: u64,
    pub source: &'a str,
    pub message: &'a str,
    pub severity: Severity,
    pub count: u32,
}

/// One notification card. `dismiss` is what its cross does. `open`, where the card opens
/// something, is what a press on its words does: the words and the cross stand side by side, so
/// a press on one is never a press on the other.
pub(super) fn card_of(
    theme: Palette,
    words: Words<'_>,
    instant: bool,
    dismiss: impl Fn() + 'static,
    open: Option<Rc<dyn Fn()>>,
) -> Element {
    let id = words.id;
    let color = severity_color(theme, words.severity);
    let pressed = |part: Rect| match open.clone() {
        Some(open) => part.on_press(move |_: Event<PressEventData>| open()),
        None => part,
    };
    let content = ui::card(theme)
        .key(id)
        .padding((5., 9.))
        .spacing(3.)
        .border(Border::left(color, 2.))
        .child(
            rect()
                .width(Size::fill())
                .horizontal()
                .content(Content::Flex)
                .cross_align(Alignment::Center)
                .child(pressed(
                    rect()
                        .width(Size::flex(1.))
                        .horizontal()
                        .content(Content::Flex)
                        .cross_align(Alignment::Center)
                        .child(
                            label()
                                .width(Size::flex(1.))
                                .font_size(11.)
                                .color(theme.muted)
                                .text(words.source.to_owned())
                                .max_lines(1)
                                .text_overflow(TextOverflow::Ellipsis),
                        )
                        .maybe_child((words.count > 1).then(|| {
                            label()
                                .font_size(11.)
                                .color(theme.muted)
                                .text(format!("×{}", words.count))
                        })),
                ))
                .child(ui::tip(
                    theme,
                    "Dismiss notification",
                    ui::TipSide::Left,
                    ui::icon_button(theme, Glyph::Close, "Dismiss notification", false, true)
                        .width(Size::px(25.))
                        .height(Size::px(25.))
                        .on_press(move |event: Event<PressEventData>| {
                            event.stop_propagation();
                            dismiss();
                        }),
                )),
        )
        .child(pressed(
            rect().width(Size::fill()).child(
                paragraph()
                    .width(Size::fill())
                    .color(theme.text)
                    .font_size(13.)
                    .span(words.message.to_owned()),
            ),
        ))
        .into_element();
    super::settings_view::FadeIn::new(format!("notice-{id}"), instant, content).into_element()
}

const NO_NATIVE_RENDERER: &str = "This window does not report a native renderer.";

/// What the window draws with, as it reported when it was created, and the saved preference
/// beside it when the two differ (a changed preference applies when the window starts again).
fn renderer_line(app: &Workbench) -> String {
    let saved = app.config.renderer.label();
    match app.renderer_backend {
        None => NO_NATIVE_RENDERER.to_owned(),
        Some(active) if active != saved => format!("Renderer: {active} (preference: {saved})"),
        Some(active) => format!("Renderer: {active}"),
    }
}

/// The graphics device the window reported, when it named one.
fn graphics_device(app: &Workbench) -> Option<String> {
    let backend = app.renderer_backend?;
    app.renderer
        .strip_prefix(backend)
        .and_then(|rest| rest.strip_prefix(" · "))
        .map(|device| format!("Graphics device: {device}"))
}

pub(super) fn diagnostics(link: &Link, app: &Workbench, theme: Palette) -> Element {
    let controls = link.clone();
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
        (_, true) => Some("Updating reports…"),
        (Some(Ok(reports)), false) if reports.is_empty() => Some("No crash reports."),
        (Some(Ok(_)), false) => None,
        (Some(Err(error)), false) => Some(error.as_str()),
        (None, false) => Some("Reports are not loaded."),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let note = |text: &str| {
        label()
            .font_size(12.)
            .color(theme.muted)
            .text(text.to_owned())
    };
    rect().width(Size::fill()).spacing(14.)
        .child(ui::card(theme)
            .child(ui::heading(theme, "Crash capture"))
            .child(super::settings_view::toggle(
                link,
                theme,
                "Capture crashes",
                "On Linux, capture writes local minidumps when the desktop backend or this window crashes, or when the window stops answering during a frame. Minidumps contain process memory; share them only with someone you trust. Nothing is sent automatically. Text incident reports are separate from this switch.",
                app.config.crash_capture,
                capture,
                |app, value| {
                    app.config.crash_capture = value;
                    if let Some(capture) = &app.crash_capture {
                        capture.set(value);
                    }
                    if let Some(owner) = &app.monitor {
                        owner.set_crash_capture(value);
                    }
                },
            ))
            .child(fact(theme, "Desktop backend", backend.map_or("Not running", Status::words).into()))
            .child(fact(theme, "This window", status.words().into()))
            .child(ui::heading(theme, "Crash reports").font_size(14.))
            .maybe_child(report_status.map(|text| label().font_size(13.).color(theme.muted).text(text.to_owned())))
            .children(reports.iter().map(|report| {
                rect().width(Size::fill()).horizontal().content(Content::Flex).spacing(12.)
                    .child(
                        label()
                            .width(Size::flex(1.))
                            .font_size(13.)
                            .color(theme.text)
                            .max_lines(1)
                            .text_overflow(TextOverflow::Ellipsis)
                            .text(report.file.clone()),
                    )
                    .child(
                        label()
                            .font_size(13.)
                            .color(theme.muted)
                            .text(format!(
                                "{} · {}",
                                age_words(report.unix_seconds, now),
                                size_words(report.bytes)
                            )),
                    )
                    .into_element()
            }))
            .child(note("Reports stay on this device. Older reports are removed automatically."))
            .child(rect().width(Size::fill()).horizontal().content(Content::wrap_spacing(8.)).spacing(8.)
                .child(ui::action("Open folder", theme, !app.demo && app.settings_jobs.is_some(), false, move || {
                    let _ = crate::app::process_actions::open_external(folder.as_os_str());
                }))
                .child({
                    let refresh = controls.clone();
                    ui::action("Refresh reports", theme, can_request, false, move || {
                        refresh.dispatch(|app, _| app.request_diagnostic_reports(false));
                    })
                })
                .child({
                    let delete = controls.clone();
                    ui::action("Delete reports", theme, can_request && !reports.is_empty(), false, move || {
                        delete.dispatch(|app, _| app.request_diagnostic_reports(true));
                    })
                })))
        .child(ui::card(theme)
            .child(ui::heading(theme, "Local diagnostics"))
            .child(label().font_size(14.).color(theme.text).text(renderer_line(app)))
            .maybe_child(graphics_device(app).map(|device| label().font_size(13.).color(theme.muted).text(device)))
            .child(note("The summary includes build and renderer details, capture states, report and extension counts, and the session timeline. It excludes names, paths, PIDs and credentials. Nothing is sent automatically."))
            .child(ui::action("Copy diagnostic summary", theme, !app.demo, false, move || {
                controls.dispatch(|app, ui| ui.copy_text(diagnostic_summary(app)));
            })))
        .child(ui::card(theme)
            .child(ui::heading(theme, "Session timeline"))
            .child(note("The timeline contains application event types and elapsed times only. It does not include extension messages, process names, paths or credentials. Nothing is sent automatically."))
            .maybe_child(app.debug_trail.entries().next().is_none().then(|| {
                label().font_size(13.).color(theme.muted).text("No session events yet.")
            }))
            .children(app.debug_trail.entries().rev().map(|(millis, event)| {
                rect().width(Size::fill()).horizontal().spacing(12.).cross_align(Alignment::Center)
                    .child(label().width(Size::px(96.)).font_family("monospace").font_size(11.)
                        .color(theme.muted).text(format!("{millis} ms")))
                    .child(label().font_size(13.).text(event.title()).color(theme.text))
                    .into_element()
            })))
        .into_element()
}

fn fact(theme: Palette, name: &str, value: String) -> Element {
    rect()
        .width(Size::fill())
        .horizontal()
        .content(Content::Flex)
        .spacing(12.)
        .child(
            label()
                .width(Size::flex(1.))
                .font_size(14.)
                .color(theme.muted)
                .text(name.to_owned()),
        )
        .child(
            label()
                .font_size(14.)
                .color(theme.text)
                .max_width(Size::percent(60.))
                .text(value),
        )
        .into_element()
}

/// How long ago a report was written, in the largest unit that is at least one: "just now", "5 minutes ago",
/// "3 days ago". Both times are Unix seconds; a report from the future (the clock moved) reads "just now".
pub(super) fn age_words(unix_seconds: u64, now: u64) -> String {
    let elapsed = now.saturating_sub(unix_seconds);
    let ago =
        |count: u64, unit: &str| format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" });
    match elapsed {
        0..=59 => "just now".to_owned(),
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
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else {
        format!("{} KiB", bytes.div_ceil(KIB))
    }
}

pub(super) fn diagnostic_summary(app: &Workbench) -> String {
    let window = app
        .crash_capture
        .as_ref()
        .map_or(Status::Off, |capture| capture.status());
    let backend = app
        .monitor
        .as_ref()
        .map_or("Not running", |owner| owner.crash_capture_status().words());
    let mut facts = vec![
        format!("Heresia {}", env!("CARGO_PKG_VERSION")),
        format!(
            "Platform: {} {}",
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
        app.renderer_backend.map_or_else(
            || NO_NATIVE_RENDERER.to_owned(),
            |active| format!("Renderer: {active}"),
        ),
        format!("Saved preference: {}", app.config.renderer.label()),
        format!("Desktop backend: {backend}"),
        format!("This window: {}", window.words()),
        format!(
            "Extension workers: {}",
            app.extension_view().workers().len()
        ),
        app.diagnostic_reports
            .as_ref()
            .and_then(|result| result.as_ref().ok())
            .map_or_else(
                || "Crash reports: not loaded".to_owned(),
                |reports| format!("Crash reports: {}", reports.len()),
            ),
    ];
    if let Some((_, millis)) = app.slowest_extension_start() {
        facts.push(format!("Slowest extension start: {millis} ms"));
    }
    app.debug_trail.summary(&facts)
}
