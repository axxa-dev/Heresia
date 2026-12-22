//! The window's own frame: the four discs of the header, the batch that brings them on approach, the resize grip.
use super::{
    Action, Cx, Window,
    glyph::Glyph,
    paint::{Palette, Rgb, ink},
    ui::{self, Presence, TipSide},
};
use crate::config::{ToolbarPosition, WindowButtons};
use crate::locale::Message;
use std::{
    cell::RefCell,
    collections::HashMap,
    time::{Duration, Instant},
};
use xen::{Description, Event, Outline, Rect, Role, Shape, Stroke, WindowCommand};

pub(super) fn minimum_size(scale: f32) -> (f32, f32) {
    ((410. * scale).max(620.), (260. * scale).max(400.))
}

/// Match the 32 logical px desktop discs used by Peersus at the same interface scale.
pub(super) const WINDOW_DISC: f32 = 32.;
/// Keep two logical pixels of hit area beyond the disc on each side.
pub(super) const WINDOW_DISC_HIT: f32 = WINDOW_DISC + 4.;
/// The visual gap between two discs.
pub(super) const WINDOW_DISC_GAP: f32 = 8.;
/// The gap left between two hit boxes so the visible discs keep `WINDOW_DISC_GAP` between them.
pub(super) const WINDOW_DISC_STEP: f32 = WINDOW_DISC_GAP - (WINDOW_DISC_HIT - WINDOW_DISC);
/// How far the batch travels as it comes out of the bar.
pub(super) const BATCH_GAP: f32 = 8.;
/// From the edge of the Window controls button to the batch: the 10 px the 54 px bar keeps around
/// its 34 px buttons, then 6 px of page, so the batch covers nothing that belongs to the bar.
const BATCH_DROP: f32 = 16.;
/// The panel around the discs, which makes them readable over whatever page is under them.
const BATCH_PADDING: f32 = 4.;
/// The button at the far right of the header that summons the batch on approach.
pub(super) const ANCHOR_NAME: &str = "Window controls";
/// The whole batch: four hit boxes and the gaps between them.
pub(super) const CONTROLS_WIDTH: f32 = WINDOW_DISC_HIT * 4. + WINDOW_DISC_STEP * 3.;
/// How far around the Window controls button a pointer may be and still summon the batch.
const APPROACH_MARGIN: f32 = 14.;
/// How far around the button and the batch together a pointer may be and keep the batch open.
const KEEP_MARGIN: f32 = 6.;
/// The marks of the window buttons were drawn on a 26 px disc; they scale with the disc.
const MARK_GRID: f32 = 26.;
const GEAR_SIZE: f32 = WINDOW_DISC * 0.6;
/// The disc the marks, the ring and the gear were proportioned on.
const DISC_GRID: f32 = 30.;
/// How long an open batch survives after the pointer has left it.
const BATCH_CLOSE_GRACE: Duration = Duration::from_millis(420);
/// A press this soon after the batch appeared was aimed at whatever was there before it.
const BATCH_PRESS_GUARD: Duration = Duration::from_millis(250);
/// The resize border the window keeps at its edges, in logical units.
pub(super) const RESIZE_BORDER: f32 = 6.;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Disc {
    Settings,
    Minimize,
    Maximize,
    Restore,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Disc(Disc),
    /// The Window controls button that summons the batch on approach.
    Trigger,
    /// The area around the button and the batch, where the pointer is followed.
    Approach,
}

/// How the batch stands: open, pinned by a press, when it appeared, when it is due to close.
#[derive(Default)]
pub(super) struct State {
    open: bool,
    pinned: bool,
    shown_at: Option<Instant>,
    close_at: Option<Instant>,
    /// The disc the keyboard is on, by its place in the batch, after Down on the Window controls button took it
    /// there. While it is there the batch stays out.
    keyboard: Option<usize>,
    presence: Presence,
    /// The Window controls button and the batch, as last composed.
    trigger: Option<Rect>,
    batch: Option<Rect>,
    /// When a pointer last went down anywhere, so a press can be told from a key.
    pointer_down: Option<Instant>,
}

impl Disc {
    fn message(self) -> Message {
        match self {
            Self::Settings => Message::Settings,
            Self::Minimize => Message::Minimize,
            Self::Maximize => Message::Maximize,
            Self::Restore => Message::Restore,
            Self::Close => Message::CloseWindow,
        }
    }

    /// The theme accent for Settings, then amber to shrink, green to enlarge, coral red to close; the same discs
    /// as Peersus.
    fn color(self, theme: Palette, dark: bool) -> Rgb {
        if self == Self::Settings {
            return theme.accent;
        }
        match (self, dark) {
            (Self::Minimize, true) => (0xe3, 0xa8, 0x3c),
            (Self::Maximize | Self::Restore, true) => (0x4f, 0xa3, 0x7c),
            (Self::Close, true) => (0xe0, 0x6a, 0x6a),
            (Self::Minimize, false) => (0xc9, 0x8a, 0x1d),
            (Self::Maximize | Self::Restore, false) => (0x3f, 0x93, 0x69),
            (Self::Close, false) => (0xd0, 0x4a, 0x47),
            (Self::Settings, _) => theme.accent,
        }
    }
}

/// The mark colour that reads best on a disc: midnight or white, whichever contrasts more.
fn mark_ink(disc: Rgb) -> Rgb {
    const MIDNIGHT: Rgb = (0x15, 0x1a, 0x3a);
    let (disc, midnight) = (ui::luminance(disc), ui::luminance(MIDNIGHT));
    if (disc + 0.05) / (midnight + 0.05) >= 1.05 / (disc + 0.05) {
        MIDNIGHT
    } else {
        (255, 255, 255)
    }
}

fn hovered_disc((r, g, b): Rgb) -> Rgb {
    let darker = |c: u8| (u16::from(c) * 4 / 5) as u8;
    (darker(r), darker(g), darker(b))
}

/// The marks of the discs and the ring of an open Settings, made once and drawn at any size.
fn mark(disc: Disc) -> Option<Shape> {
    thread_local! {
        static MARKS: RefCell<HashMap<(Disc, bool), Option<Shape>>> = RefCell::default();
    }
    MARKS.with_borrow_mut(|marks| {
        marks
            .entry((disc, false))
            .or_insert_with(|| {
                let grid = Rect::new(0., 0., MARK_GRID, MARK_GRID);
                let line = |o: Outline, x, y, to_x, to_y| o.move_to(x, y).line_to(to_x, to_y);
                let outline = match disc {
                    Disc::Minimize => line(Outline::new(), 8.5, 13., 17.5, 13.),
                    Disc::Maximize => Outline::new().rect(Rect::new(8.5, 8.5, 9., 9.), 0.),
                    Disc::Restore => line(Outline::new(), 10.5, 8., 18., 8.)
                        .line_to(18., 15.5)
                        .rect(Rect::new(8., 10.5, 7.5, 7.5), 0.),
                    Disc::Close => line(line(Outline::new(), 9., 9., 17., 17.), 17., 9., 9., 17.),
                    Disc::Settings => return None,
                };
                Some(
                    Shape::builder(grid)
                        .stroke(&outline, Stroke::round(1.9))
                        .build(),
                )
            })
            .clone()
    })
}

fn ring() -> Shape {
    thread_local! {
        static RING: Shape = {
            let grid = Rect::new(0., 0., DISC_GRID, DISC_GRID);
            let outline = Outline::new().circle(DISC_GRID / 2., DISC_GRID / 2., DISC_GRID / 2. - 2.4);
            Shape::builder(grid).stroke(&outline, Stroke::new(2.)).build()
        };
    }
    RING.with(Clone::clone)
}

/// One disc in the colour of what it does, with the mark of that action on it. A hovered disc darkens a little and
/// the disc of an open Settings shows a ring.
fn paint_disc(
    cx: &mut Cx,
    hit: Rect,
    disc: Disc,
    side: TipSide,
    enabled: bool,
    selected: bool,
    keyboard: bool,
) {
    let id = Action::Frame(Act::Disc(disc));
    let base = disc.color(cx.t, cx.t.dark);
    let hovered = enabled && cx.s.feedback.hovered == Some(id);
    let shown = if hovered { hovered_disc(base) } else { base };
    let mark_color = mark_ink(base);
    let focused = keyboard || cx.s.feedback.focused == Some(id);
    let face = Rect::new(
        hit.x + (hit.w - WINDOW_DISC) / 2.,
        hit.y + (hit.h - WINDOW_DISC) / 2.,
        WINDOW_DISC,
        WINDOW_DISC,
    );
    let title = cx.app.text(disc.message());
    let theme = cx.t;
    cx.s.describe(
        Description::new(Role::Button, hit)
            .target(id)
            .value(xen::Value::Selected(selected))
            .name(title),
        |s| {
            if focused {
                s.quad(face, WINDOW_DISC / 2., ink(theme.text));
                s.quad(face.inset(1.5, 1.5), WINDOW_DISC / 2. - 1.5, ink(shown));
            } else {
                s.quad(face, WINDOW_DISC / 2., ink(shown));
            }
            if selected {
                s.shape(face, &ring(), ink(mark_color));
            }
            if disc == Disc::Settings {
                let gear = Rect::new(
                    face.x + (face.w - GEAR_SIZE) / 2.,
                    face.y + (face.h - GEAR_SIZE) / 2.,
                    GEAR_SIZE,
                    GEAR_SIZE,
                );
                Glyph::Settings.paint_mono(s, gear, mark_color);
            } else if let Some(mark) = mark(disc) {
                s.shape(face, &mark, ink(mark_color));
            }
            if enabled {
                s.control(hit, id);
                s.cursor(hit, xen::Cursor::Pointer);
            }
        },
    );
    ui::tip(cx, id, hit, title, side);
}

/// The discs of the header, always in this order: Settings, Minimize, Maximize/Restore, Close. `rect` is
/// [`CONTROLS_WIDTH`] wide.
pub(super) fn controls(cx: &mut Cx, rect: Rect, enabled: bool, selected: bool) {
    let along = if cx.app.config.header_position == ToolbarPosition::Bottom {
        TipSide::Above
    } else {
        TipSide::Below
    };
    let resize = if cx.ui.maximized {
        Disc::Restore
    } else {
        Disc::Maximize
    };
    let y = rect.y + (rect.h - WINDOW_DISC_HIT) / 2.;
    let keyboard = cx.ui.frame.keyboard;
    for (index, (disc, side, enabled, selected)) in [
        (Disc::Settings, along, enabled, selected),
        (Disc::Minimize, along, true, false),
        (resize, along, true, false),
        // A centred tip under the rightmost disc would run off the window; it opens to its left.
        (Disc::Close, TipSide::Left, true, false),
    ]
    .into_iter()
    .enumerate()
    {
        let x = rect.x + index as f32 * (WINDOW_DISC_HIT + WINDOW_DISC_STEP);
        let hit = Rect::new(x, y, WINDOW_DISC_HIT, WINDOW_DISC_HIT);
        paint_disc(
            cx,
            hit,
            disc,
            side,
            enabled,
            selected,
            keyboard == Some(index),
        );
    }
}

/// The Window controls button at the far right of the header, which summons the batch on approach.
pub(super) fn trigger(cx: &mut Cx, rect: Rect, ground: Rgb) {
    let open = cx.ui.frame.open;
    cx.ui.frame.trigger = Some(rect);
    let name = ANCHOR_NAME;
    let side = if cx.app.config.header_position == ToolbarPosition::Bottom {
        TipSide::Above
    } else {
        TipSide::Below
    };
    ui::icon_button(
        cx,
        Action::Frame(Act::Trigger),
        rect,
        Glyph::Window,
        name,
        open,
        true,
        side,
        ground,
    );
}

/// The batch when it is not part of the header: it hangs from the Window controls button as an overlay, so the
/// header never reflows. `inset` keeps its right edge clear of what floats in the same corner of the page.
pub(super) fn batch(cx: &mut Cx, enabled: bool, selected: bool, inset: f32) {
    let Some(trigger) = cx.ui.frame.trigger else {
        return;
    };
    let instant = cx.app.config.reduce_motion;
    let open = cx.ui.frame.open;
    let progress = cx.ui.frame.presence.progress(cx.s, open, instant);
    if progress <= 0. {
        cx.ui.frame.batch = None;
        return;
    }
    let width = CONTROLS_WIDTH + 2. * BATCH_PADDING;
    let height = WINDOW_DISC_HIT + 2. * BATCH_PADDING;
    // Outside the bar: under a header at the top, over one at the bottom. It comes out of the bar's edge and never
    // lies over the search or any other control of the header.
    let outside = ui::ICON_BUTTON_SIZE + BATCH_DROP - (1. - progress) * BATCH_GAP;
    let right = trigger.x + trigger.w - inset;
    let y = match cx.app.config.header_position {
        ToolbarPosition::Top => trigger.y + outside,
        ToolbarPosition::Bottom => trigger.y + trigger.h - outside - height,
    };
    let area = Rect::new(right - width, y, width, height);
    cx.ui.frame.batch = Some(area);
    let theme = cx.t;
    let radius = WINDOW_DISC_HIT / 2. + BATCH_PADDING;
    cx.s.opacity(progress, |s| {
        // Opaque: the discs are over the page here, and a press between two of them is not meant for the row or the
        // scroll bar beneath.
        s.quad(area, radius, ink(theme.muted_at(45, theme.panel)));
        s.quad(area.inset(1., 1.), radius - 1., ink(theme.panel));
        s.hit(area, Action::Frame(Act::Approach));
    });
    let inner = Cx {
        s: cx.s,
        app: cx.app,
        ui: cx.ui,
        t: cx.t,
        f: cx.f,
        kit: cx.kit,
    };
    inner.s.opacity(progress, |s| {
        let mut cx = Cx {
            s,
            app: inner.app,
            ui: inner.ui,
            t: inner.t,
            f: inner.f,
            kit: inner.kit,
        };
        controls(
            &mut cx,
            area.inset(BATCH_PADDING, BATCH_PADDING),
            enabled,
            selected,
        );
    });
}

/// Where the pointer is followed on approach: around the Window controls button and the open batch.
pub(super) fn approach_zone(cx: &mut Cx) {
    let Some(trigger) = cx.ui.frame.trigger else {
        return;
    };
    let mut zone = Rect::new(
        trigger.x,
        trigger.y - APPROACH_MARGIN,
        trigger.w + APPROACH_MARGIN,
        trigger.h + 2. * APPROACH_MARGIN,
    );
    if let Some(batch) = cx.ui.frame.batch {
        let left = trigger.x.min(batch.x) - KEEP_MARGIN;
        let top = trigger.y.min(batch.y) - KEEP_MARGIN;
        let right = (trigger.x + trigger.w).max(batch.x + batch.w) + KEEP_MARGIN;
        let bottom = (trigger.y + trigger.h).max(batch.y + batch.h) + KEEP_MARGIN;
        zone = Rect::new(left, top, right - left, bottom - top);
    }
    cx.s.on_hover(zone, Action::Frame(Act::Approach));
    // A batch due to close after the pointer left asks for the frame that closes it.
    if let Some(at) = cx.ui.frame.close_at {
        cx.s.request_frame_in(at.saturating_duration_since(cx.s.now()));
    }
}

/// The marks of the corner a person drags to resize the window: three short strokes.
pub(super) fn resize_grip(cx: &mut Cx, view: Rect) {
    thread_local! {
        static GRIP: Shape = {
            let grid = Rect::new(0., 0., 15., 15.);
            let end = 15. * 0.78;
            let mut outline = Outline::new();
            for start in [0.32_f32, 0.52, 0.70] {
                outline = outline.move_to(15. * start, end).line_to(end, 15. * start);
            }
            Shape::builder(grid).stroke(&outline, Stroke::new(1.)).build()
        };
    }
    let size = 15.;
    let corner = Rect::new(view.x + view.w - size, view.y + view.h - size, size, size);
    let muted = cx.t.muted;
    GRIP.with(|grip| cx.s.shape(corner, grip, ink(muted)));
}

/// Whether a pointer at the given window position is near enough the Window controls button to summon the batch.
/// The button's left neighbour is another control: reaching for that one summons nothing.
pub(super) fn near_trigger(trigger: Rect, x: f32, y: f32) -> bool {
    x >= trigger.x
        && x <= trigger.x + trigger.w + APPROACH_MARGIN
        && y >= trigger.y - APPROACH_MARGIN
        && y <= trigger.y + trigger.h + APPROACH_MARGIN
}

/// Whether a pointer at the given window position may keep an open batch open: anywhere in the box that holds the
/// button and the batch, so the way from one to the other is inside it.
pub(super) fn keeps_batch_open(trigger: Rect, batch: Rect, x: f32, y: f32) -> bool {
    let left = trigger.x.min(batch.x) - KEEP_MARGIN;
    let top = trigger.y.min(batch.y) - KEEP_MARGIN;
    let right = (trigger.x + trigger.w).max(batch.x + batch.w) + KEEP_MARGIN;
    let bottom = (trigger.y + trigger.h).max(batch.y + batch.h) + KEEP_MARGIN;
    (left..=right).contains(&x) && (top..=bottom).contains(&y)
}

impl Window {
    fn window_buttons_on_approach(&self) -> bool {
        self.app.config.window_buttons == WindowButtons::OnApproach
    }

    /// Whether a disc may act yet: on approach, the batch ignores pointer presses for a moment after it appears.
    fn batch_press_allowed(&self) -> bool {
        !self.window_buttons_on_approach()
            || self
                .ui
                .frame
                .shown_at
                .is_none_or(|at| self.now().saturating_duration_since(at) >= BATCH_PRESS_GUARD)
    }

    pub(super) fn batch_open(&self) -> bool {
        self.ui.frame.open
    }

    pub(super) fn set_batch_open(&mut self, open: bool) {
        let now = self.now();
        let frame = &mut self.ui.frame;
        if frame.open == open {
            return;
        }
        frame.open = open;
        frame.close_at = None;
        if open {
            frame.shown_at = Some(now);
        } else {
            frame.shown_at = None;
            frame.pinned = false;
            frame.keyboard = None;
            frame.batch = None;
        }
    }

    /// A dialog covers the header: the batch would come out behind it and take the first Escape.
    fn batch_modal(&self) -> bool {
        self.app.settings_open
            || self.app.plugin_permissions.review.is_some()
            || super::confirmation::showing(&self.app)
    }

    /// The pointer moved over the window: near the Window controls button the batch comes out; away from it (and
    /// from the batch) it closes after a short grace.
    fn batch_pointer_moved(&mut self, x: f32, y: f32) {
        if !self.window_buttons_on_approach() {
            return;
        }
        if self.batch_modal() {
            if self.batch_open() {
                self.set_batch_open(false);
            }
            return;
        }
        let Some(trigger) = self.ui.frame.trigger else {
            return;
        };
        if near_trigger(trigger, x, y) {
            self.ui.frame.close_at = None;
            if !self.batch_open() {
                self.set_batch_open(true);
            }
        } else if self.batch_open() {
            let keeps = self
                .ui
                .frame
                .batch
                .is_some_and(|batch| keeps_batch_open(trigger, batch, x, y));
            if keeps || self.ui.frame.pinned || self.ui.frame.keyboard.is_some() {
                self.ui.frame.close_at = None;
            } else if self.ui.frame.close_at.is_none() {
                self.ui.frame.close_at = Some(self.now() + BATCH_CLOSE_GRACE);
            }
        }
    }

    fn batch_pointer_left(&mut self) {
        let held = self.ui.frame.pinned || self.ui.frame.keyboard.is_some();
        if self.batch_open() && !held && self.ui.frame.close_at.is_none() {
            self.ui.frame.close_at = Some(self.now() + BATCH_CLOSE_GRACE);
        }
    }

    /// A press anywhere outside the Window controls button and the batch closes it.
    pub(super) fn batch_pointer_pressed(&mut self, x: f32, y: f32) {
        self.ui.frame.pointer_down = Some(self.now());
        if !self.batch_open() || !self.window_buttons_on_approach() {
            return;
        }
        let Some(trigger) = self.ui.frame.trigger else {
            return;
        };
        let keeps = near_trigger(trigger, x, y)
            || self
                .ui
                .frame
                .batch
                .is_some_and(|batch| keeps_batch_open(trigger, batch, x, y));
        if !keeps {
            self.set_batch_open(false);
        }
    }

    /// A press on the Window controls button: pin the batch out, or close a pinned one.
    fn toggle_batch(&mut self) {
        if self.batch_open() {
            if self.ui.frame.pinned {
                self.set_batch_open(false);
            } else {
                self.ui.frame.pinned = true;
                self.ui.frame.close_at = None;
            }
        } else {
            self.set_batch_open(true);
            self.ui.frame.pinned = true;
        }
    }

    /// Close a batch whose grace ran out. Called at the start of every frame.
    pub(super) fn batch_tick(&mut self) {
        if let Some(at) = self.ui.frame.close_at
            && at <= self.now()
        {
            self.ui.frame.close_at = None;
            if !self.ui.frame.pinned {
                self.set_batch_open(false);
            }
        }
    }

    fn pointer_press(&self) -> bool {
        self.ui
            .frame
            .pointer_down
            .is_some_and(|at| self.now().saturating_duration_since(at) < Duration::from_secs(2))
    }
}

/// The discs of the batch in their order.
fn discs(window: &Window) -> [Disc; 4] {
    let resize = if window.ui.maximized {
        Disc::Restore
    } else {
        Disc::Maximize
    };
    [Disc::Settings, Disc::Minimize, resize, Disc::Close]
}

/// The keyboard on the batch: Down on the Window controls button brings the batch out with the keyboard on its first
/// disc; Tab, Shift+Tab and the arrows then move along the discs, Enter and Space press one, Escape puts it away.
pub(super) fn key(window: &mut Window, key: &xen::Keystroke) -> bool {
    use xen::{KeyValue, NamedKey};
    let Some(at) = window.ui.frame.keyboard else {
        let on_trigger = window.ui.focus == Some(Action::Frame(Act::Trigger));
        if on_trigger
            && key.key == KeyValue::Named(NamedKey::ArrowDown)
            && window.window_buttons_on_approach()
        {
            window.set_batch_open(true);
            window.ui.frame.keyboard = Some(0);
            return true;
        }
        return false;
    };
    let count = discs(window).len();
    let back = key.modifiers.shift();
    window.ui.frame.keyboard = Some(match key.key {
        KeyValue::Named(NamedKey::Tab) if back => (at + count - 1) % count,
        KeyValue::Named(NamedKey::Tab | NamedKey::ArrowRight | NamedKey::ArrowDown) => {
            (at + 1) % count
        }
        KeyValue::Named(NamedKey::ArrowLeft | NamedKey::ArrowUp) => (at + count - 1) % count,
        KeyValue::Named(NamedKey::Enter) | KeyValue::Character(" ") if !key.repeat => {
            let disc = discs(window)[at];
            window.ui.frame.keyboard = None;
            return event(window, Act::Disc(disc), Event::Press);
        }
        KeyValue::Named(NamedKey::Escape) => {
            window.set_batch_open(false);
            return true;
        }
        _ => return false,
    });
    true
}

/// The name of the disc the keyboard is on in the batch.
#[cfg(test)]
pub(super) fn keyboard_disc(window: &Window) -> Option<String> {
    let at = window.ui.frame.keyboard?;
    Some(window.app.text(discs(window)[at].message()).to_owned())
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match (act, event) {
        (Act::Approach, Event::Hover { phase, point }) => {
            match phase {
                xen::HoverPhase::Leave => window.batch_pointer_left(),
                _ => window.batch_pointer_moved(point.0, point.1),
            }
            true
        }
        (Act::Approach, Event::Press) => true,
        (Act::Trigger, Event::Press) => {
            window.toggle_batch();
            true
        }
        (Act::Disc(disc), Event::Press) => {
            // The discs appear under a pointer already on its way: a press that lands in the first moments after the
            // batch opened is not meant for it. Keys are deliberate.
            if window.pointer_press() && !window.batch_press_allowed() {
                return false;
            }
            match disc {
                Disc::Settings => window.dispatch(|app, fx| {
                    if app.settings_open {
                        app.close_settings(fx);
                    } else {
                        app.open_settings(fx);
                    }
                }),
                Disc::Minimize => {
                    window.ui.minimize_requested = Some(window.now());
                    window.ui.command(WindowCommand::Minimize);
                }
                Disc::Maximize | Disc::Restore => window.ui.command(WindowCommand::ToggleMaximize),
                Disc::Close => window.request_close(),
            }
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn every_mark_reads_on_its_disc_and_the_discs_tell_actions_apart() {
        let theme = Palette::of(&Config::default());
        for dark in [true, false] {
            let discs = [Disc::Minimize, Disc::Maximize, Disc::Close].map(|d| d.color(theme, dark));
            assert!(discs[0] != discs[1] && discs[1] != discs[2] && discs[0] != discs[2]);
            for disc in [
                Disc::Settings,
                Disc::Minimize,
                Disc::Maximize,
                Disc::Restore,
                Disc::Close,
            ] {
                let color = disc.color(theme, dark);
                let (a, b) = (ui::luminance(color), ui::luminance(mark_ink(color)));
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(ratio >= 3., "{disc:?} dark={dark}: {ratio}");
            }
        }
        assert_eq!(
            Disc::Maximize.color(theme, true),
            Disc::Restore.color(theme, true)
        );
        assert_eq!(Disc::Settings.color(theme, true), theme.accent);
    }

    #[test]
    fn the_batch_is_four_equal_discs_outside_the_bar_and_a_pointer_reaches_it_from_its_button() {
        assert!(
            (CONTROLS_WIDTH - (WINDOW_DISC_HIT * 4. + WINDOW_DISC_STEP * 3.)).abs() < f32::EPSILON
        );
        // The button of a 54 px header at the top of a 1180 px window, and the batch under it.
        let trigger = Rect::new(1138., 10., 34., 34.);
        let width = CONTROLS_WIDTH + 2. * BATCH_PADDING;
        let batch = Rect::new(
            1172. - width,
            10. + ui::ICON_BUTTON_SIZE + BATCH_DROP,
            width,
            WINDOW_DISC_HIT + 2. * BATCH_PADDING,
        );
        assert!(batch.y >= 54., "the batch is outside the bar");
        assert!(near_trigger(trigger, 1150., 27.));
        assert!(near_trigger(trigger, 1176., 50.), "the zone is larger");
        assert!(
            !near_trigger(trigger, 1130., 27.),
            "the search beside the button summons nothing"
        );
        assert!(keeps_batch_open(trigger, batch, 1040., 80.));
        assert!(
            keeps_batch_open(trigger, batch, 1100., 50.),
            "on the way from the button to the first disc"
        );
        assert!(!keeps_batch_open(trigger, batch, 900., 80.));
        assert!(!keeps_batch_open(trigger, batch, 1100., 130.));
    }
}
