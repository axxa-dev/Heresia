use super::*;
use freya_engine::prelude::{
    BlendMode, Canvas, Paint, PaintCap, PaintJoin, PaintStyle, RRect, Rect as SkiaRect,
};
use freya_winit::{WindowDragExt, config::CLIENT_RESIZE_GRIP, winit::dpi::LogicalSize};

pub(super) fn minimum_size(scale: f64) -> LogicalSize<f64> {
    LogicalSize::new((410. * scale).max(620.), (260. * scale).max(400.))
}

pub(super) fn mask_corners(canvas: &Canvas, width: u32, height: u32, radius: f32) {
    if width == 0 || height == 0 || radius <= 0. {
        return;
    }
    // Apply the alpha mask once after painting, not as an antialiased
    // clip inherited by every node and every scrollable surface.
    let bounds = SkiaRect::from_wh(width as f32, height as f32);
    let outside = RRect::new_rect(bounds);
    let inside = RRect::new_rect_xy(bounds, radius, radius);
    let mut paint = Paint::default();
    paint.set_anti_alias(true).set_blend_mode(BlendMode::Clear);
    let saved = canvas.save();
    canvas.reset_matrix();
    canvas.draw_drrect(outside, inside, &paint);
    canvas.restore_to_count(saved);
}

pub(super) fn resize_grip(theme: Palette, scale: f32) -> Element {
    let size = CLIENT_RESIZE_GRIP as f32 / scale;
    rect()
        .position(Position::new_global().right(0.).bottom(0.))
        .layer(Layer::Overlay)
        .interactive(false)
        .width(Size::px(size))
        .height(Size::px(size))
        .background(RenderCallback::new(move |context| {
            let RenderTarget::Background { canvas, .. } = context.target else {
                return;
            };
            let size = context.size.width;
            let end = size * 0.78;
            let mut pen = Paint::default();
            pen.set_anti_alias(true)
                .set_color(theme.muted)
                .set_stroke_width((size / 15.).max(1.));
            for start in [0.32, 0.52, 0.70] {
                canvas.draw_line((size * start, end), (end, size * start), &pen);
            }
        }))
        .into_element()
}

pub(super) fn drag_area() -> Rect {
    rect()
        .width(Size::flex(1.))
        .height(Size::fill())
        .window_drag()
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
/// Identify the disc independently of its translated accessible name.
pub(super) const DISC_CLASS: &str = "HeresiaWindowControl";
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

/// The discs of the header, always in this order: Settings, Minimize, Maximize/Restore, Close.
pub(super) fn controls(
    link: &Link,
    theme: Palette,
    enabled: bool,
    selected: bool,
    focus: bool,
) -> Element {
    let maximized = link.0.maximized.get();
    // A centred tip under the rightmost disc would run off the window; it opens to its left.
    let along = if link.0.app.borrow().config.header_position == ToolbarPosition::Bottom {
        ui::TipSide::Above
    } else {
        ui::TipSide::Below
    };
    rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(WINDOW_DISC_STEP)
        .child(window_button(
            link,
            theme,
            Action::Settings,
            along,
            enabled,
            selected,
            focus,
        ))
        .child(window_button(
            link,
            theme,
            Action::Minimize,
            along,
            true,
            false,
            false,
        ))
        .child(window_button(
            link,
            theme,
            if maximized {
                Action::Restore
            } else {
                Action::Maximize
            },
            along,
            true,
            false,
            false,
        ))
        .child(window_button(
            link,
            theme,
            Action::Close,
            ui::TipSide::Left,
            true,
            false,
            false,
        ))
        .into_element()
}

/// The batch when it is not part of the header: it hangs to the left of the actions button as
/// an overlay, so the header never reflows. `instant` replaces the slide with a plain show/hide.
#[derive(PartialEq)]
pub(super) struct WindowBatch {
    pub link: Link,
    pub theme: Palette,
    pub enabled: bool,
    pub selected: bool,
    pub open: bool,
    pub focus: bool,
    pub instant: bool,
    /// The edge of the window the header is on: the batch opens on the page side of it.
    pub edge: ToolbarPosition,
    /// Distance of the batch's right edge from the button's, to keep clear of what floats in
    /// the same corner of the page.
    pub inset: f32,
}

impl Component for WindowBatch {
    fn render(&self) -> impl IntoElement {
        let open = self.open;
        let progress = ui::use_presence(open, self.instant);
        let shown = open || progress > 0.;
        // Outside the bar: under a header at the top, over one at the bottom. It comes out of
        // the bar's edge and never lies over the search or any other control of the header.
        let outside = ui::ICON_BUTTON_SIZE + BATCH_DROP - (1. - progress) * BATCH_GAP;
        let corner = Position::new_absolute().right(self.inset);
        // Absolute even when closed, so the hidden batch is no flex item of the header.
        let mut layer = rect()
            .position(match self.edge {
                ToolbarPosition::Top => corner.top(outside),
                ToolbarPosition::Bottom => corner.bottom(outside),
            })
            .layer(Layer::Overlay)
            .width(Size::px(if shown {
                CONTROLS_WIDTH + 2. * BATCH_PADDING
            } else {
                0.
            }))
            .height(Size::px(WINDOW_DISC_HIT + 2. * BATCH_PADDING));
        if progress > 0. {
            let measured = self.link.clone();
            layer = layer
                .opacity(progress)
                .padding(BATCH_PADDING)
                .corner_radius(WINDOW_DISC_HIT / 2. + BATCH_PADDING)
                // Opaque: the discs are over the page here, and a press between two of them is
                // not meant for the row or the scroll bar beneath.
                .background(self.theme.panel)
                .border(
                    Border::new()
                        .fill(self.theme.muted.with_a(45))
                        .width(1.)
                        .alignment(BorderAlignment::Inner),
                )
                .on_sized(move |event: Event<SizedEventData>| {
                    let area = event.area;
                    measured.0.batch_area.set(Some([
                        area.min_x(),
                        area.min_y(),
                        area.width(),
                        area.height(),
                    ]));
                })
                .child(controls(
                    &self.link,
                    self.theme,
                    self.enabled,
                    self.selected,
                    self.focus,
                ));
        }
        layer.into_element()
    }
}

fn window_button(
    link: &Link,
    theme: Palette,
    action: Action,
    side: ui::TipSide,
    enabled: bool,
    selected: bool,
    focus: bool,
) -> Element {
    let title = link.0.app.borrow().text(action.message());
    ui::tip(
        theme,
        title,
        side,
        Disc {
            link: link.clone(),
            theme,
            action,
            title,
            enabled,
            selected,
            focus,
        },
    )
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    Settings,
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl Action {
    fn message(self) -> crate::locale::Message {
        use crate::locale::Message;
        match self {
            Self::Settings => Message::Settings,
            Self::Minimize => Message::Minimize,
            Self::Maximize => Message::Maximize,
            Self::Restore => Message::Restore,
            Self::Close => Message::CloseWindow,
        }
    }

    /// The theme accent for Settings, then amber to shrink, green to enlarge, coral red to close;
    /// the same discs as Peersus.
    fn disc(self, theme: Palette, dark: bool) -> Color {
        if self == Self::Settings {
            return theme.accent;
        }
        let (r, g, b) = match (self, dark) {
            (Self::Minimize, true) => (0xe3, 0xa8, 0x3c),
            (Self::Maximize | Self::Restore, true) => (0x4f, 0xa3, 0x7c),
            (Self::Close, true) => (0xe0, 0x6a, 0x6a),
            (Self::Minimize, false) => (0xc9, 0x8a, 0x1d),
            (Self::Maximize | Self::Restore, false) => (0x3f, 0x93, 0x69),
            (Self::Close, false) => (0xd0, 0x4a, 0x47),
            (Self::Settings, _) => unreachable!("Settings is drawn in the theme accent"),
        };
        Color::from_rgb(r, g, b)
    }
}

fn luminance(color: Color) -> f32 {
    let linear = |channel: u8| {
        let value = f32::from(channel) / 255.;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
}

/// The mark colour that reads best on a disc: midnight or white, whichever contrasts more.
fn mark_ink(disc: Color) -> Color {
    const MIDNIGHT: Color = Color::from_rgb(0x15, 0x1a, 0x3a);
    let (disc_luminance, midnight) = (luminance(disc), luminance(MIDNIGHT));
    if (disc_luminance + 0.05) / (midnight + 0.05) >= 1.05 / (disc_luminance + 0.05) {
        MIDNIGHT
    } else {
        Color::WHITE
    }
}

fn hovered_disc(base: Color) -> Color {
    Color::from_rgb(
        (u16::from(base.r()) * 4 / 5) as u8,
        (u16::from(base.g()) * 4 / 5) as u8,
        (u16::from(base.b()) * 4 / 5) as u8,
    )
}

/// A disc in the colour of what it does, with the mark of that action on it. A hovered disc
/// darkens a little and the disc of an open Settings shows a ring.
#[derive(PartialEq)]
struct Disc {
    link: Link,
    theme: Palette,
    action: Action,
    title: &'static str,
    enabled: bool,
    selected: bool,
    focus: bool,
}

impl Component for Disc {
    fn render(&self) -> impl IntoElement {
        let id = use_a11y();
        let focus = use_focus(id);
        let mut hovered = use_state(|| false);
        let theme = self.theme;
        let action = self.action;
        let enabled = self.enabled;
        let dark = self.link.0.app.borrow().config.dark;
        let base = action.disc(theme, dark);
        let shown = if hovered() && enabled {
            hovered_disc(base)
        } else {
            base
        };
        let ink = mark_ink(base);
        // Down on the actions button asks the next render to put focus on the first disc.
        let wanted = action == Action::Settings && self.focus;
        let take = self.link.clone();
        use_side_effect_with_deps(&wanted, move |wanted| {
            if *wanted {
                take.0.window_batch_focus.set(false);
                id.request_focus();
            }
        });
        let press = self.link.clone();
        rect()
            .width(Size::px(WINDOW_DISC_HIT))
            .height(Size::px(WINDOW_DISC_HIT))
            .a11y_id(id)
            .a11y_focusable(enabled)
            .a11y_enabled(enabled)
            .a11y_role(AccessibilityRole::Button)
            .a11y_alt(self.title)
            .a11y_builder({
                let selected = self.selected;
                move |node| {
                    node.set_class_name(DISC_CLASS);
                    node.set_selected(selected);
                }
            })
            .on_pointer_enter(move |_| hovered.set_if_modified(true))
            .on_pointer_leave(move |_| hovered.set_if_modified(false))
            .on_pointer_down(move |_| id.request_focus())
            .on_press(move |event: Event<PressEventData>| {
                // The discs appear under a pointer already on its way: a press that lands in the
                // first moments after the batch opened is not meant for it. Keys are deliberate.
                let pointer =
                    matches!(&*event, PressEventData::Mouse(_) | PressEventData::Touch(_));
                if !enabled || (pointer && !press.window_batch_press_allowed()) {
                    return;
                }
                match action {
                    Action::Settings => press.dispatch(|app, ui| {
                        if app.settings_open {
                            app.close_settings(ui);
                        } else {
                            app.open_settings(ui);
                        }
                    }),
                    Action::Minimize => {
                        press.0.minimize_requested.set(Some(Instant::now()));
                        Platform::get().with_window(Platform::window_id(), |window| {
                            window.set_minimized(true);
                        });
                    }
                    Action::Maximize | Action::Restore => {
                        Platform::get().with_window(Platform::window_id(), |window| {
                            window.set_maximized(!window.is_maximized());
                        });
                    }
                    Action::Close => {
                        if press.close_decision() == CloseDecision::Close {
                            Platform::get().close_window(Platform::window_id());
                        }
                    }
                }
            })
            .center()
            .child(
                rect()
                    .width(Size::px(WINDOW_DISC))
                    .height(Size::px(WINDOW_DISC))
                    .corner_radius(WINDOW_DISC / 2.)
                    .background(shown)
                    .maybe(focus() == Focus::Keyboard, |el| {
                        el.border(
                            Border::new()
                                .fill(theme.text)
                                .width(1.5)
                                .alignment(BorderAlignment::Inner),
                        )
                    })
                    .center()
                    .maybe_child(self.selected.then(|| ring(ink)))
                    .child(match action {
                        Action::Settings => {
                            Glyph::Settings.draw_mono(GEAR_SIZE, ink).into_element()
                        }
                        _ => marks(action, ink),
                    }),
            )
    }
}

/// A ring just inside the edge of the disc: the Settings button is open.
fn ring(ink: Color) -> Element {
    rect()
        // Over the disc, not stacked above the mark in the disc's flow.
        .position(Position::new_absolute().top(0.).left(0.))
        .width(Size::px(WINDOW_DISC))
        .height(Size::px(WINDOW_DISC))
        .interactive(false)
        .background(RenderCallback::new(move |context| {
            let RenderTarget::Background { canvas, .. } = context.target else {
                return;
            };
            let size = context.size.width;
            let mut paint = Paint::default();
            let scale = WINDOW_DISC / DISC_GRID;
            paint
                .set_anti_alias(true)
                .set_style(PaintStyle::Stroke)
                .set_stroke_width(2. * scale)
                .set_color(ink);
            canvas.draw_circle((size / 2., size / 2.), size / 2. - 2.4 * scale, &paint);
        }))
        .into_element()
}

/// The minimize, maximize, restore and close marks on one grid that scales with the disc.
fn marks(action: Action, ink: Color) -> Element {
    rect()
        .width(Size::px(WINDOW_DISC))
        .height(Size::px(WINDOW_DISC))
        .interactive(false)
        .background(RenderCallback::new(move |context| {
            let RenderTarget::Background { canvas, .. } = context.target else {
                return;
            };
            let size = context.size.width;
            let scale = size / MARK_GRID;
            let mut paint = Paint::default();
            paint
                .set_anti_alias(true)
                .set_style(PaintStyle::Stroke)
                .set_stroke_cap(PaintCap::Round)
                .set_stroke_join(PaintJoin::Round)
                .set_stroke_width(1.9 * scale)
                .set_color(ink);
            let line = |x: f32, y: f32, to_x: f32, to_y: f32| {
                canvas.draw_line((x * scale, y * scale), (to_x * scale, to_y * scale), &paint);
            };
            match action {
                Action::Minimize => line(8.5, 13., 17.5, 13.),
                Action::Maximize => {
                    canvas.draw_rect(
                        SkiaRect::new(8.5 * scale, 8.5 * scale, 17.5 * scale, 17.5 * scale),
                        &paint,
                    );
                }
                Action::Restore => {
                    line(10.5, 8., 18., 8.);
                    line(18., 8., 18., 15.5);
                    canvas.draw_rect(
                        SkiaRect::new(8. * scale, 10.5 * scale, 15.5 * scale, 18. * scale),
                        &paint,
                    );
                }
                Action::Close => {
                    line(9., 9., 17., 17.);
                    line(17., 9., 9., 17.);
                }
                Action::Settings => {}
            }
        }))
        .into_element()
}

/// Whether a pointer at the given window position is near enough the Window controls button to
/// summon the batch, using the area measured by the header. The button's left neighbour is
/// another control: reaching for that one summons nothing.
pub(super) fn near_trigger(trigger: [f32; 4], x: f32, y: f32) -> bool {
    let [left, top, width, height] = trigger;
    x >= left
        && x <= left + width + APPROACH_MARGIN
        && y >= top - APPROACH_MARGIN
        && y <= top + height + APPROACH_MARGIN
}

/// Whether a pointer at the given window position may keep an open batch open: anywhere in the
/// box that holds the button and the batch, so the way from one to the other is inside it.
pub(super) fn keeps_batch_open(trigger: [f32; 4], batch: [f32; 4], x: f32, y: f32) -> bool {
    let left = trigger[0].min(batch[0]) - KEEP_MARGIN;
    let top = trigger[1].min(batch[1]) - KEEP_MARGIN;
    let right = (trigger[0] + trigger[2]).max(batch[0] + batch[2]) + KEEP_MARGIN;
    let bottom = (trigger[1] + trigger[3]).max(batch[1] + batch[3]) + KEEP_MARGIN;
    (left..=right).contains(&x) && (top..=bottom).contains(&y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_mark_reads_on_its_disc_and_the_discs_tell_actions_apart() {
        let theme = Palette::of(&Config::default());
        for dark in [true, false] {
            let discs = [Action::Minimize, Action::Maximize, Action::Close]
                .map(|action| action.disc(theme, dark));
            assert!(discs[0] != discs[1] && discs[1] != discs[2] && discs[0] != discs[2]);
            for action in [
                Action::Settings,
                Action::Minimize,
                Action::Maximize,
                Action::Restore,
                Action::Close,
            ] {
                let disc = action.disc(theme, dark);
                let (a, b) = (luminance(disc), luminance(mark_ink(disc)));
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(ratio >= 3., "{action:?} dark={dark}: {ratio}");
            }
        }
        assert_eq!(
            Action::Maximize.disc(theme, true),
            Action::Restore.disc(theme, true)
        );
        assert_eq!(Action::Settings.disc(theme, true), theme.accent);
    }

    #[test]
    fn the_batch_is_four_equal_discs_outside_the_bar_and_a_pointer_reaches_it_from_its_button() {
        assert!(
            (CONTROLS_WIDTH - (WINDOW_DISC_HIT * 4. + WINDOW_DISC_STEP * 3.)).abs() < f32::EPSILON
        );
        assert_eq!(
            WINDOW_DISC_STEP,
            WINDOW_DISC_GAP - (WINDOW_DISC_HIT - WINDOW_DISC)
        );
        // The button of a 54 px header at the top of a 1180 px window, and the batch under it.
        let trigger = [1138., 10., 34., 34.];
        let width = CONTROLS_WIDTH + 2. * BATCH_PADDING;
        let batch = [
            1172. - width,
            10. + ui::ICON_BUTTON_SIZE + BATCH_DROP,
            width,
            WINDOW_DISC_HIT + 2. * BATCH_PADDING,
        ];
        assert!(batch[1] >= 54., "the batch is outside the bar");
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
