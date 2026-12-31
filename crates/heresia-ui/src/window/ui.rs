//! Native building blocks shared by workspaces, settings and plugin contributions.
use super::{
    Action, Cx,
    glyph::{self, Glyph},
    paint::{Faces, NIGHT, Palette, Rgb, Text, WHITE, Weight, ink},
};
use crate::locale::tr;
use std::time::{Duration, Instant};
use xen::{Align, Description, Outline, Rect, Role, Scene, Shape, Stroke};

/// The theme of the engine's standard controls in the window's palette and typeface.
pub(super) fn kit_theme(theme: Palette, faces: &Faces) -> xen_kit::Theme {
    let base = if theme.dark {
        xen_kit::Theme::dark()
    } else {
        xen_kit::Theme::light()
    };
    let on_accent = ink(if luminance(theme.accent) > 0.3 {
        NIGHT
    } else {
        WHITE
    });
    xen_kit::Theme {
        background: ink(theme.background),
        surface: ink(theme.panel),
        border: ink(theme.line(theme.panel)),
        control: ink(theme.fill),
        hover: ink(theme.hover),
        pressed: ink(theme.selected),
        text: ink(theme.text),
        muted: ink(theme.muted),
        accent: ink(theme.accent),
        on_accent,
        accent_hover: ink(theme.accent_at(220, theme.background)),
        accent_pressed: ink(theme.accent_at(190, theme.background)),
        selected: ink(theme.selected),
        on_selected: ink(theme.text),
        selection: ink(theme.accent_at(110, theme.background)),
        focus: ink(theme.accent),
        disabled: ink(theme.muted_at(120, theme.background)),
        radius: 6.,
        regular: Some(faces.of(Weight::Normal).clone()),
        strong: Some(faces.of(Weight::SemiBold).clone()),
        ..base
    }
}

/// The preview of where a release would put what is carried, such as a frame or a widget.
pub(super) fn cue(cx: &mut Cx, rect: Rect, name: &str) {
    let theme = cx.t;
    // Translucent, so what is under it stays in sight: a faint fill and the accent's edge.
    let local = Rect::new(0., 0., rect.w, rect.h);
    let edge = Shape::builder(local)
        .stroke(
            &Outline::new().rect(local.inset(1., 1.), 9.),
            Stroke::new(2.),
        )
        .build();
    cx.s.describe(Description::new(Role::Group, rect).name(name), |s| {
        s.opacity(34. / 255., |s| s.quad(rect, 10., ink(theme.accent)));
        s.opacity(210. / 255., |s| s.shape(rect, &edge, ink(theme.accent)));
    });
}

/// Relative luminance of an sRGB colour.
pub(super) fn luminance((r, g, b): Rgb) -> f32 {
    let linear = |channel: u8| {
        let value = f32::from(channel) / 255.;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// Pointer rest time before a tooltip appears. Short in tests so they can wait for it.
const TIP_DELAY: Duration = if cfg!(test) {
    Duration::from_millis(40)
} else {
    Duration::from_millis(450)
};

/// How far a tooltip keeps from the window's edge: the outer pixels belong to the resize border.
const EDGE: f32 = 8.;

/// Where the tooltip sits relative to its control; a side without room gives way to the opposite.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum TipSide {
    Below,
    Above,
    Left,
    Right,
}

impl TipSide {
    fn opposite(self) -> Self {
        match self {
            Self::Below => Self::Above,
            Self::Above => Self::Below,
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// Where a tooltip of size `tip` hangs from `control` so that it lies inside `window`: on the side asked for while
/// it fits there, else on the side with more room, and centred on the control unless that crosses the window's
/// edge, which it slides back from. Returns the side used and the tooltip's top left corner.
fn place(side: TipSide, control: Rect, tip: (f32, f32), window: Rect) -> (TipSide, f32, f32) {
    let (right, bottom) = (window.x + window.w, window.y + window.h);
    let room = |side: TipSide| match side {
        TipSide::Below => bottom - EDGE - (control.y + control.h),
        TipSide::Above => control.y - window.y - EDGE,
        TipSide::Left => control.x - window.x - EDGE,
        TipSide::Right => right - EDGE - (control.x + control.w),
    };
    let need = match side {
        TipSide::Below | TipSide::Above => tip.1,
        TipSide::Left | TipSide::Right => tip.0,
    };
    let side = if room(side) >= need || room(side) >= room(side.opposite()) {
        side
    } else {
        side.opposite()
    };
    let (cx, cy) = (control.x + control.w / 2., control.y + control.h / 2.);
    let (x, y) = match side {
        TipSide::Below => (cx - tip.0 / 2., control.y + control.h),
        TipSide::Above => (cx - tip.0 / 2., control.y - tip.1),
        TipSide::Left => (control.x - tip.0, cy - tip.1 / 2.),
        TipSide::Right => (control.x + control.w, cy - tip.1 / 2.),
    };
    let x = x.clamp(window.x + EDGE, (right - EDGE - tip.0).max(window.x + EDGE));
    let y = y.clamp(
        window.y + EDGE,
        (bottom - EDGE - tip.1).max(window.y + EDGE),
    );
    (side, x, y)
}

struct TipCandidate {
    id: Action,
    anchor: Rect,
    side: TipSide,
    wrap: bool,
    since: Instant,
    offered: bool,
    dismissed: bool,
}

/// The one tooltip of the window: offered beside each control while composing, shown after a short rest of the
/// pointer, or at once while the control has keyboard focus. A press is the answer to the question it asks.
#[derive(Default)]
pub(super) struct Tips {
    current: Option<TipCandidate>,
    text: String,
    /// The regions with a tooltip that take only the pointer, offered in this frame and in the last one: the engine
    /// reports the mouse over them by their hover, not as a hovered control.
    pointer_only: Vec<Action>,
    offered_pointer_only: Vec<Action>,
    /// The one of them the mouse is over.
    hovering: Option<Action>,
}

impl Tips {
    pub(super) fn dismiss(&mut self) {
        if let Some(tip) = &mut self.current {
            tip.dismissed = true;
        }
    }

    /// The mouse arrived over, moved within or left a pointer-only region with a tooltip. Returns whether `id` is
    /// one; other hovers are the target's own.
    pub(super) fn hover(&mut self, id: Action, phase: xen::HoverPhase) -> bool {
        if !self.offered_pointer_only.contains(&id) && !self.pointer_only.contains(&id) {
            return false;
        }
        match phase {
            xen::HoverPhase::Leave => {
                if self.hovering == Some(id) {
                    self.hovering = None;
                }
            }
            _ => self.hovering = Some(id),
        }
        true
    }

    fn offer(
        &mut self,
        scene: &Scene<Action>,
        id: Action,
        anchor: Rect,
        text: &str,
        side: TipSide,
        wrap: bool,
    ) {
        let feedback = &scene.feedback;
        let over = feedback.focused.or(feedback.hovered) == Some(id) || self.hovering == Some(id);
        if text.is_empty() || !over {
            return;
        }
        let anchor = scene.visible(anchor);
        if anchor.w <= 0. || anchor.h <= 0. {
            return;
        }
        if let Some(tip) = &mut self.current
            && tip.id == id
            && self.text == text
        {
            tip.anchor = anchor;
            tip.side = side;
            tip.offered = true;
            tip.dismissed |= feedback.pressed.is_some();
        } else {
            self.text.clear();
            self.text.push_str(text);
            self.current = Some(TipCandidate {
                id,
                anchor,
                side,
                wrap,
                since: scene.now(),
                offered: true,
                dismissed: feedback.pressed.is_some(),
            });
        }
    }
}

/// Offer the name of the control `id` in `anchor` as its tooltip.
pub(super) fn tip(cx: &mut Cx, id: Action, anchor: Rect, text: &str, side: TipSide) {
    cx.ui
        .shell_tips()
        .offer(cx.s, id, anchor, text, side, false);
}

/// [`tip`] for a longer text, wrapped to a third of the window.
pub(super) fn wrapped_tip(cx: &mut Cx, id: Action, anchor: Rect, text: &str, side: TipSide) {
    cx.ui.shell_tips().offer(cx.s, id, anchor, text, side, true);
}

/// The tooltip of a region that takes only the pointer (`Scene::hit`), answering to `id`: shown after the same rest
/// of the mouse over `anchor` as on a control. `wrap` breaks a longer text as [`wrapped_tip`] does.
pub(super) fn pointer_tip(
    cx: &mut Cx,
    id: Action,
    anchor: Rect,
    text: &str,
    side: TipSide,
    wrap: bool,
) {
    cx.s.on_hover(anchor, id);
    let tips = cx.ui.shell_tips();
    if !tips.pointer_only.contains(&id) {
        tips.pointer_only.push(id);
    }
    tips.offer(cx.s, id, anchor, text, side, wrap);
}

/// Paint the frame's tooltip, if its control asked for one and the pointer rested long enough.
pub(super) fn finish_tips(cx: &mut Cx, window: Rect) {
    let tips = cx.ui.shell_tips();
    tips.offered_pointer_only = std::mem::take(&mut tips.pointer_only);
    if tips
        .hovering
        .is_some_and(|id| !tips.offered_pointer_only.contains(&id))
    {
        tips.hovering = None;
    }
    let Some(tip) = tips.current.as_mut() else {
        return;
    };
    if !std::mem::take(&mut tip.offered) || !cx.s.has_target(tip.id) {
        tips.current = None;
        return;
    }
    if tip.dismissed {
        return;
    }
    let focused = cx.s.feedback.focused == Some(tip.id);
    let delay = if focused { Duration::ZERO } else { TIP_DELAY };
    let left = delay.saturating_sub(cx.s.now().saturating_duration_since(tip.since));
    if !left.is_zero() {
        cx.s.request_frame_in(left);
        return;
    }
    let (anchor, side, wrap) = (tip.anchor, tip.side, tip.wrap);
    let text = tips.text.clone();
    let label = Text::new(&text, 12., cx.t.text);
    let label = if wrap { label.wrapped() } else { label };
    let max = if wrap {
        window.w * 0.34 - 18.
    } else {
        window.w - 2. * EDGE - 18.
    };
    let width = label.width(cx.f).min(max);
    let height = label.height(cx.f, width.max(1.));
    let size = (width + 18., height + 8.);
    let (_, x, y) = place(side, anchor, size, window);
    // Five units between the control and the box, on the side it hangs from.
    let (x, y) = match side {
        TipSide::Below if y >= anchor.y + anchor.h => (x, y + 5.),
        TipSide::Above if y + size.1 <= anchor.y => (x, y - 5.),
        TipSide::Left if x + size.0 <= anchor.x => (x - 5., y),
        TipSide::Right if x >= anchor.x + anchor.w => (x + 5., y),
        _ => (x, y),
    };
    let panel = Rect::new(x, y, size.0, size.1);
    let theme = cx.t;
    let faces = cx.f;
    cx.s.describe(Description::new(Role::Text, panel).name(&text), |s| {
        s.quad(panel, 7., ink(theme.accent_at(110, theme.panel)));
        s.quad(panel.inset(1., 1.), 6., ink(theme.panel));
        label
            .align(if wrap { Align::Center } else { Align::Start })
            .paint(s, faces, panel.inset(9., 4.));
    });
}

/// Something that comes and goes over a short time: a menu that opens, a batch that slides out.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Presence {
    open: bool,
    changed: Option<Instant>,
}

/// How long a menu or a batch takes to come out or go away.
pub(super) const EXIT_MS: u64 = 140;

impl Presence {
    /// Follow `open`, returning how far out it is (0 to 1) at the frame's instant. A frame is asked for while it
    /// moves; reduced motion shows and hides it at once.
    pub(super) fn progress(&mut self, scene: &mut Scene<Action>, open: bool, instant: bool) -> f32 {
        let now = scene.now();
        if open != self.open {
            self.open = open;
            self.changed = Some(now);
        }
        let Some(changed) = self.changed.filter(|_| !instant) else {
            self.changed = None;
            return if open { 1. } else { 0. };
        };
        let elapsed = now.saturating_duration_since(changed).as_secs_f32();
        let linear = (elapsed / (EXIT_MS as f32 / 1000.)).min(1.);
        if linear < 1. {
            scene.request_frame_in(Duration::from_millis(16));
        } else {
            self.changed = None;
        }
        // Eased out: fast at first, settling at the end.
        let eased = 1. - (1. - linear).powi(3);
        if open { eased } else { 1. - eased }
    }
}

/// Whether transitions run at all: not with Reduce motion.
pub(super) fn instant(app: &crate::app::Workbench) -> bool {
    app.config.reduce_motion
}

/// A held resize handle: which, where the pointer took it and the size it had then.
#[derive(Clone, Copy, Debug)]
pub(super) struct Resizing {
    id: Action,
    origin: f32,
    value: f32,
}

/// A handle that resizes what it ends: a thin line, brighter while it is held or has the keyboard.
pub(super) fn splitter(cx: &mut Cx, rect: Rect, id: Action, name: &str, color: Rgb) {
    let held = is_resizing(cx, id);
    let lit = held || cx.s.feedback.focused == Some(id);
    let alpha: u8 = if lit { 220 } else { 65 };
    let background = cx.t.background;
    cx.s.describe(
        Description::new(Role::Slider, rect).target(id).name(name),
        |s| {
            let line_h = (rect.h * 0.61).round();
            let line = Rect::new(
                rect.x + (rect.w / 2.).floor(),
                rect.y + (rect.h - line_h) / 2.,
                1.,
                line_h,
            );
            s.quad(
                line,
                0.,
                ink(super::paint::mixed(
                    color,
                    background,
                    f32::from(alpha) / 255.,
                )),
            );
            s.control(rect, id);
            s.cursor(rect, xen::Cursor::ResizeHorizontal);
        },
    );
}

/// Whether the handle `id` is held now.
pub(super) fn is_resizing(cx: &Cx, id: Action) -> bool {
    cx.ui.resizing.is_some_and(|resizing| resizing.id == id)
}

/// Follow the drag of a [`splitter`]: the new size while it moves, `direction` -1 for a handle on the left edge.
pub(super) fn resize_drag(
    window: &mut super::Window,
    id: Action,
    drag: xen::Drag,
    value: f32,
    direction: f32,
) -> Option<f32> {
    let along = drag.point.0 / window.scale();
    resize_along(window, id, drag.phase, along, value, direction)
}

/// The same for a handle that resizes by moving up and down: `direction` -1 for a handle on the top edge.
pub(super) fn resize_drag_vertical(
    window: &mut super::Window,
    id: Action,
    drag: xen::Drag,
    value: f32,
    direction: f32,
) -> Option<f32> {
    let along = drag.point.1 / window.scale();
    resize_along(window, id, drag.phase, along, value, direction)
}

fn resize_along(
    window: &mut super::Window,
    id: Action,
    phase: xen::DragPhase,
    x: f32,
    value: f32,
    direction: f32,
) -> Option<f32> {
    match phase {
        xen::DragPhase::Start => {
            window.ui.resizing = Some(Resizing {
                id,
                origin: x,
                value,
            });
            None
        }
        xen::DragPhase::Move => {
            let resizing = window.ui.resizing.filter(|resizing| resizing.id == id)?;
            Some(resizing.value + (x - resizing.origin) * direction)
        }
        xen::DragPhase::End | xen::DragPhase::Cancel => {
            window.ui.resizing = None;
            None
        }
    }
}

/// The arrow keys on a focused [`splitter`]: 4 units a press, 24 with Shift.
pub(super) fn resize_key(key: &xen::Keystroke, value: f32, direction: f32) -> Option<f32> {
    let sign = match key.key {
        xen::KeyValue::Named(xen::NamedKey::ArrowLeft) => -1.,
        xen::KeyValue::Named(xen::NamedKey::ArrowRight) => 1.,
        _ => return None,
    };
    let modifiers = key.modifiers;
    if modifiers.control() || modifiers.alt() || modifiers.meta() {
        return None;
    }
    let step = if modifiers.shift() { 24. } else { 4. };
    Some(value + sign * step * direction)
}

pub(super) const ICON_BUTTON_SIZE: f32 = 34.;

/// The look of a flat control: a fill on hover and when selected, the accent's edge when selected or focused.
pub(super) fn control_face(
    cx: &mut Cx,
    id: Action,
    rect: Rect,
    selected: bool,
    enabled: bool,
    ground: Rgb,
) {
    let t = cx.t;
    let hovered = enabled && cx.s.feedback.hovered == Some(id);
    let focused = cx.s.feedback.focused == Some(id);
    let pressed = enabled && cx.s.feedback.pressed == Some(id);
    let fill = if selected || hovered || pressed {
        Some(t.fill)
    } else {
        None
    };
    let edge = if focused {
        Some(t.accent)
    } else if selected {
        Some(t.accent_at(150, fill.unwrap_or(ground)))
    } else {
        None
    };
    if let Some(edge) = edge {
        cx.s.quad(rect, 6., ink(edge));
        cx.s.quad(rect.inset(1., 1.), 5., ink(fill.unwrap_or(ground)));
    } else if let Some(fill) = fill {
        cx.s.quad(rect, 6., ink(fill));
    }
}

/// A flat text button: the title on one line at its own width, `id` pressed when enabled.
pub(super) fn button(
    cx: &mut Cx,
    id: Action,
    rect: Rect,
    title: &str,
    selected: bool,
    enabled: bool,
    ground: Rgb,
) {
    sized_button(cx, id, rect, title, selected, enabled, 13., ground);
}

/// [`button`] with its title at `size`.
#[allow(clippy::too_many_arguments)]
pub(super) fn sized_button(
    cx: &mut Cx,
    id: Action,
    rect: Rect,
    title: &str,
    selected: bool,
    enabled: bool,
    size: f32,
    ground: Rgb,
) {
    cx.s.describe(
        Description::new(Role::Button, rect)
            .target(id)
            .value(xen::Value::Selected(selected))
            .name(title),
        |s| {
            let mut inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            control_face(&mut inner, id, rect, selected, enabled, ground);
            let color = if enabled { inner.t.text } else { inner.t.muted };
            Text::new(title, size, color)
                .center()
                .paint(inner.s, inner.f, rect.inset(8., 0.));
            if enabled {
                inner.s.control(rect, id);
                inner.s.cursor(rect, xen::Cursor::Pointer);
            }
        },
    );
}

/// The natural width of a [`button`] with `title`.
pub(super) fn button_width(faces: &Faces, title: &str, size: f32) -> f32 {
    // Whole units and a little room: a title measured to the fraction would be cut with an ellipsis.
    faces.width(title, size, Weight::Normal).ceil() + 18.
}

/// A square icon button with its name as tooltip and accessible name.
#[allow(clippy::too_many_arguments)]
pub(super) fn icon_button(
    cx: &mut Cx,
    id: Action,
    rect: Rect,
    icon: Glyph,
    name: &str,
    selected: bool,
    enabled: bool,
    side: TipSide,
    ground: Rgb,
) {
    icon_button_in(
        cx, id, rect, rect, icon, name, selected, enabled, side, ground,
    );
}

/// An [`icon_button`] whose hover, press and focus face is `face`, inside the `rect` it takes presses in.
#[allow(clippy::too_many_arguments)]
pub(super) fn icon_button_in(
    cx: &mut Cx,
    id: Action,
    rect: Rect,
    face: Rect,
    icon: Glyph,
    name: &str,
    selected: bool,
    enabled: bool,
    side: TipSide,
    ground: Rgb,
) {
    let theme = cx.t;
    cx.s.describe(
        Description::new(Role::Button, rect)
            .target(id)
            .value(xen::Value::Selected(selected))
            .name(name),
        |s| {
            let mut inner = Cx {
                s,
                app: cx.app,
                ui: cx.ui,
                t: cx.t,
                f: cx.f,
                kit: cx.kit,
            };
            control_face(&mut inner, id, face, selected, enabled, ground);
            let still = !enabled || inner.app.config.reduce_motion;
            let step = inner.ui.signs.step(inner.s, id, still);
            let size = glyph::CONTROL_SIZE;
            let glyph_rect = Rect::new(
                rect.x + (rect.w - size) / 2.,
                rect.y + (rect.h - size) / 2.,
                size,
                size,
            );
            icon.paint_at(
                inner.s,
                glyph_rect,
                theme,
                if enabled { theme.text } else { theme.muted },
                ground,
                step,
            );
            if enabled {
                inner.s.control(rect, id);
                inner.s.cursor(rect, xen::Cursor::Pointer);
            }
        },
    );
    tip(cx, id, rect, name, side);
}

/// A bordered action button: `primary` is filled and edged in the accent.
pub(super) fn action_button(
    cx: &mut Cx,
    id: Action,
    rect: Rect,
    title: &str,
    enabled: bool,
    primary: bool,
) {
    let t = cx.t;
    let hovered = enabled && cx.s.feedback.hovered == Some(id);
    let focused = cx.s.feedback.focused == Some(id);
    let fill = if primary || hovered { t.fill } else { t.panel };
    let edge = if focused {
        t.accent
    } else {
        t.accent_at(if primary { 155 } else { 76 }, fill)
    };
    cx.s.describe(
        Description::new(Role::Button, rect).target(id).name(title),
        |s| {
            s.quad(rect, 6., ink(edge));
            s.quad(rect.inset(1., 1.), 5., ink(fill));
            Text::new(title, 13., if enabled { t.text } else { t.muted })
                .center()
                .paint(s, cx.f, rect.inset(12., 0.));
            if enabled {
                s.control(rect, id);
                s.cursor(rect, xen::Cursor::Pointer);
            }
        },
    );
}

/// The natural width of an [`action_button`].
pub(super) fn action_width(faces: &Faces, title: &str) -> f32 {
    faces.width(title, 13., Weight::Normal) + 26.
}

/// A heading: one line, semibold, cut with an ellipsis.
pub(super) fn heading(cx: &mut Cx, rect: Rect, title: &str) {
    Text::new(title, 18., cx.t.text)
        .title()
        .paint(cx.s, cx.f, rect);
}

/// A notice centred in `rect`: a heading and a paragraph under it, no wider than 460 units.
pub(super) fn notice(cx: &mut Cx, rect: Rect, title: &str, detail: &str) {
    let inner = rect.inset(14., 14.);
    let width = inner.w.min(460.);
    let (title, detail) = (tr(title), tr(detail));
    let body = Text::new(detail, 14., cx.t.muted).wrapped();
    let body_height = body.height(cx.f, width);
    let height = 22. + 7. + body_height;
    let x = inner.x + (inner.w - width) / 2.;
    let y = inner.y + ((inner.h - height) / 2.).max(0.);
    super::hero::emblem(cx, Rect::new(x, inner.y, width, inner.h), y - 8.);
    heading(cx, Rect::new(x, y, width, 22.), title);
    body.paint(cx.s, cx.f, Rect::new(x, y + 29., width, body_height));
}

/// A panel background with a hairline in the accent under it.
pub(super) fn surface(cx: &mut Cx, rect: Rect) {
    cx.s.quad(rect, 0., ink(cx.t.panel));
    let line = Rect::new(rect.x, rect.y + rect.h - 1., rect.w, 1.);
    cx.s.quad(line, 0., ink(cx.t.accent_at(48, cx.t.panel)));
}

/// A rounded card with the accent's hairline around it.
pub(super) fn card(cx: &mut Cx, rect: Rect) {
    cx.s.quad(rect, 12., ink(cx.t.accent_at(43, cx.t.background)));
    cx.s.quad(rect.inset(1., 1.), 11., ink(cx.t.panel));
}

/// A dialog over the whole window: a shade that takes every press outside the card (`shade`), and the card
/// (`card`, which takes the presses between its controls) centred on it,
/// at most `size` and 12 units from the edges. Everything painted before it stops taking input, and its controls
/// alone are in the keyboard order. `progress` fades and grows it in.
#[allow(clippy::too_many_arguments)]
pub(super) fn modal(
    cx: &mut Cx,
    window: Rect,
    (shade, card_id): (Action, Action),
    name: &str,
    (width, height): (f32, f32),
    progress: f32,
    paint: impl FnOnce(&mut Cx, Rect),
) {
    let theme = cx.t;
    let w = width.min(window.w - 24.).max(0.);
    let h = height.min(window.h - 24.).max(0.);
    let grow = 0.97 + 0.03 * progress;
    let (gw, gh) = (w * grow, h * grow);
    let card = Rect::new(
        window.x + (window.w - gw) / 2.,
        window.y + (window.h - gh) / 2.,
        gw,
        gh,
    );
    let shade_alpha = if theme.dark { 122. } else { 92. } / 255.;
    cx.s.modal(|s| {
        s.opacity(shade_alpha * progress, |s| {
            s.quad(window, 0., ink(super::paint::BLACK))
        });
        s.hit(window, shade);
        s.opacity(progress, |s| {
            s.describe(Description::new(Role::Dialog, card).name(name), |s| {
                s.quad(
                    card,
                    12.,
                    ink(super::paint::mixed(theme.muted, theme.panel, 108. / 255.)),
                );
                s.quad(card.inset(1., 1.), 11., ink(theme.panel));
                s.hit(card, card_id);
                let mut inner = Cx {
                    s,
                    app: cx.app,
                    ui: cx.ui,
                    t: cx.t,
                    f: cx.f,
                    kit: cx.kit,
                };
                paint(&mut inner, card);
            });
        });
    });
}

/// A one-unit line.
pub(super) fn hairline(cx: &mut Cx, rect: Rect, color: Rgb) {
    cx.s.quad(rect, 0., ink(color));
}

impl super::Ui {
    pub(super) fn shell_tips(&mut self) -> &mut Tips {
        &mut self.tip
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tip_keeps_its_side_while_it_fits_and_slides_back_from_the_edge() {
        let window = Rect::new(0., 0., 800., 400.);
        let control = Rect::new(300., 40., 28., 18.);
        let (side, x, y) = place(TipSide::Below, control, (120., 30.), window);
        assert_eq!(side, TipSide::Below);
        assert_eq!((x, y), (254., 58.));
        let corner = Rect::new(780., 380., 16., 16.);
        let (side, x, _) = place(TipSide::Below, corner, (120., 30.), window);
        assert_eq!(side, TipSide::Above, "no room below");
        assert_eq!(x, 800. - EDGE - 120.);
    }
}
