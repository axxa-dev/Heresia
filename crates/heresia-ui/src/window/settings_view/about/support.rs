//! An optional outbound link. Showing About never contacts a payment provider.
use super::*;
use freya_animation::prelude::{
    AnimNum, Function, OnCreation, OnFinish, use_animation_with_dependencies,
};
use freya_engine::prelude::{
    BlurStyle, ClipOp, Colors, Gradient, Interpolation, MaskFilter, Paint, PaintCap, PaintJoin,
    PaintStyle, PathBuilder, RRect, SkColor4f, SkRect, TileMode, shaders,
};

const BUTTON_HEIGHT: f32 = 44.;
/// The pen crosses the button in this time, like the paper speed of a monitor; the trace it
/// leaves is a heartbeat at about 75 a minute that never repeats exactly.
const SWEEP_SECONDS: f32 = 3.;
const BEAT_PERIOD: f32 = 0.8;
/// The animation's clock runs this long before it starts over (the pen then starts at the left).
const CLOCK_SECONDS: f32 = 600.;
/// The band cleared ahead of the pen (logical pixels), the lit trail behind it and how faint
/// the oldest trace gets as it ages (fractions).
const ERASE: f32 = 14.;
const TAIL: f32 = 0.26;
const OLDEST: f32 = 0.38;
/// How far the spotlight on the label reaches behind and ahead of the pen (fractions of the width).
const SPOT_BEHIND: f32 = 0.15;
const SPOT_AHEAD: f32 = 0.09;

pub(in crate::window) const KO_FI_URL: &str = "https://ko-fi.com/DarkPhilosophy";
pub(in crate::window) const SUPPORT_LABEL: &str = "Support on Ko-fi (opens browser)";
const TITLE: &str = "Support Heresia (entirely optional)";
const TIP: &str = "If Heresia is useful to you, you can leave a voluntary tip. All app functions remain free, with no ads, paid features or priority access.";
const PAYMENT: &str = "Available payment methods vary. Heresia never handles your card details; payments are handled by the provider.";
const TERMS: &str = "A tip buys no product, service, access or reward. Processor fees may apply. This is not a tax-deductible charitable donation.";
pub(super) const SEARCH_TERMS: [&str; 6] = [TITLE, TIP, PAYMENT, TERMS, SUPPORT_LABEL, KO_FI_URL];

#[derive(Clone)]
pub(in crate::window) struct UrlOpener(pub(in crate::window) Rc<dyn Fn(&'static str) -> bool>);

#[derive(PartialEq)]
pub(super) struct Support {
    pub theme: Palette,
    pub dark: bool,
    pub reduced: bool,
}

impl Component for Support {
    fn render(&self) -> impl IntoElement {
        let theme = self.theme;
        ui::card(theme)
            .padding(16.)
            .child(heading(TITLE, theme))
            .child(copy(theme.text, TIP))
            .child(BrowserLink {
                url: KO_FI_URL,
                title: SUPPORT_LABEL,
                theme,
                pulse: Some(PulsePalette::for_theme(self.dark)),
                reduced: self.reduced,
            })
            .child(copy(theme.muted, PAYMENT))
            .child(copy(theme.muted, TERMS))
    }
}

#[derive(PartialEq)]
pub(super) struct BrowserLink {
    pub url: &'static str,
    pub title: &'static str,
    pub theme: Palette,
    pub pulse: Option<PulsePalette>,
    pub reduced: bool,
}

impl Component for BrowserLink {
    fn render(&self) -> impl IntoElement {
        let theme = self.theme;
        let id = use_a11y();
        let focus = use_focus(id);
        let opener = try_consume_root_context::<UrlOpener>();
        let mut failed = use_state(|| false);
        let mut visible = use_state(|| false);
        let pulse = self.pulse;
        let moving = pulse.is_some() && !self.reduced && visible();
        let url = self.url;
        let title = self.title;
        rect()
            .width(Size::fill())
            .spacing(4.)
            .child(
                rect()
                    .width(if pulse.is_some() {
                        Size::fill()
                    } else {
                        Size::auto()
                    })
                    .maybe(pulse.is_some(), |el| el.height(Size::px(BUTTON_HEIGHT)))
                    .padding(if pulse.is_some() {
                        Gaps::new(2., 2., 2., 2.)
                    } else {
                        Gaps::new(4., 6., 4., 6.)
                    })
                    .corner_radius(7.)
                    .border(
                        Border::new()
                            .width(2.)
                            .alignment(BorderAlignment::Inner)
                            .fill(if focus() == Focus::Keyboard {
                                theme.accent
                            } else {
                                Color::TRANSPARENT
                            }),
                    )
                    .a11y_id(id)
                    .a11y_role(AccessibilityRole::Button)
                    .a11y_focusable(true)
                    .a11y_alt(title)
                    .cursor(CursorIcon::Pointer)
                    .maybe(pulse.is_some(), |el| {
                        el.on_visible(move |_| visible.set_if_modified(true))
                            .on_hidden(move |_| visible.set_if_modified(false))
                    })
                    .on_press(move |event: Event<PressEventData>| {
                        event.stop_propagation();
                        if let Some(opener) = &opener {
                            failed.set_if_modified(!(opener.0)(url));
                        } else {
                            spawn(async move {
                                failed.set_if_modified(!thread(move || open_browser(url)).await);
                            });
                        }
                    })
                    .map(pulse, |el, palette| {
                        // The face sits inside the focus ring, so the ring stays visible.
                        el.background(palette.surface).child(if moving {
                            AnimatedFace { palette, title }.into_element()
                        } else {
                            face(palette, title, None).into_element()
                        })
                    })
                    .maybe(pulse.is_none(), |el| {
                        el.child(
                            label()
                                .text(title)
                                .font_size(12.)
                                .color(theme.accent)
                                .font_weight(FontWeight::SEMI_BOLD),
                        )
                    }),
            )
            .maybe_child(failed().then(|| {
                copy(
                    theme.text,
                    format!("Could not open a browser. You can open {url} manually."),
                )
            }))
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct PulsePalette {
    surface: Color,
    text: Color,
    spot: Color,
    trace: Color,
    tail: Color,
    head: Color,
    core: Color,
}

impl PulsePalette {
    fn for_theme(dark: bool) -> Self {
        const MIDNIGHT: Color = Color::from_rgb(0x15, 0x1a, 0x3a);
        const CREAM: Color = Color::from_rgb(0xf7, 0xf1, 0xe3);
        const MINT: Color = Color::from_rgb(0x7a, 0xd6, 0xc5);
        const AMBER: Color = Color::from_rgb(0xf2, 0xa6, 0x5a);
        if dark {
            Self {
                surface: MIDNIGHT,
                text: CREAM,
                spot: Color::from_rgb(255, 222, 150),
                trace: Color::from_rgb(70, 150, 152),
                tail: MINT,
                head: AMBER,
                core: CREAM,
            }
        } else {
            Self {
                surface: CREAM,
                text: Color::from_rgb(0x1f, 0x2a, 0x44),
                spot: Color::from_rgb(158, 36, 20),
                trace: Color::from_rgb(52, 130, 118),
                tail: Color::from_rgb(10, 122, 104),
                head: Color::from_rgb(214, 80, 56),
                core: Color::from_rgb(255, 244, 232),
            }
        }
    }
}

#[derive(PartialEq)]
struct AnimatedFace {
    palette: PulsePalette,
    title: &'static str,
}

impl Component for AnimatedFace {
    fn render(&self) -> impl IntoElement {
        // Each showing writes a different trace.
        let seed = *use_state(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |since| u64::from(since.subsec_nanos()) | 1)
        })
        .peek();
        // One frame task, owned by this visible-only component: the pen and the trace it leaves
        // are a function of this clock alone.
        let clock = use_animation_with_dependencies(&(), |config, ()| {
            config
                .on_creation(OnCreation::Run)
                .on_finish(OnFinish::restart());
            AnimNum::new(0., CLOCK_SECONDS)
                .time((CLOCK_SECONDS * 1000.) as u64)
                .function(Function::Linear)
        });
        face(
            self.palette,
            self.title,
            Some(Pen {
                seconds: clock.get().value(),
                seed,
            }),
        )
    }
}

/// Where the monitor is: the time its pen has been writing and the seed of the beats it writes.
#[derive(Clone, Copy, PartialEq)]
struct Pen {
    seconds: f32,
    seed: u64,
}

impl Pen {
    /// The pen's place across the button, as a fraction of the width.
    fn at(self) -> f32 {
        (self.seconds / SWEEP_SECONDS).fract()
    }
}

/// The label, centred over a heartbeat trace that runs through the middle of the button. With a
/// pen the trace is being written; without one (reduced motion, off screen) it stands still.
fn face(palette: PulsePalette, title: &'static str, pen: Option<Pen>) -> Rect {
    rect()
        .width(Size::fill())
        .height(Size::fill())
        .corner_radius(5.)
        .center()
        .child(lifeline(palette, pen))
        // Siblings on one layer have no guaranteed painting order, so the label is put one layer
        // up: otherwise the trace and the glow can paint over the letters.
        .child(
            label()
                .text(title)
                .layer(1)
                .width(Size::fill())
                .text_align(TextAlign::Center)
                .font_size(15.)
                .font_weight(FontWeight::BOLD)
                .color(pen.map_or(palette.text.into(), |pen| spotlight(palette, pen.at()))),
        )
}

fn mix(from: Color, to: Color, amount: f32) -> Color {
    let channel =
        |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8;
    Color::from_rgb(
        channel(from.r(), to.r()),
        channel(from.g(), to.g()),
        channel(from.b(), to.b()),
    )
}

/// The text colour: the glyphs under the head light up. The label spans the whole face, so a
/// fraction of the face is a fraction of the label area.
fn spotlight(palette: PulsePalette, head: f32) -> Fill {
    if head <= -SPOT_BEHIND || head >= 1. + SPOT_AHEAD {
        return palette.text.into();
    }
    let points: Vec<(f32, f32)> = (0..=8)
        .map(|i| {
            let t = (i as f32 - 4.) / 4.;
            let u = 1. - t.abs();
            let reach = if t < 0. { SPOT_BEHIND } else { SPOT_AHEAD };
            (head + t * reach, u * u * (3. - 2. * u))
        })
        .collect();
    let weight_at = |x: f32| {
        points
            .windows(2)
            .find(|pair| x >= pair[0].0 && x <= pair[1].0)
            .map_or(0., |pair| {
                pair[0].1 + (pair[1].1 - pair[0].1) * (x - pair[0].0) / (pair[1].0 - pair[0].0)
            })
    };
    let mut stops = vec![(0., weight_at(0.))];
    stops.extend(
        points
            .iter()
            .copied()
            .filter(|&(x, _)| x > 0.001 && x < 0.999),
    );
    stops.push((1., weight_at(1.)));
    stops
        .into_iter()
        .fold(
            LinearGradient::new().angle(270.),
            |gradient, (x, weight)| {
                gradient.stop((mix(palette.text, palette.spot, weight), x * 100.))
            },
        )
        .into()
}

/// One heartbeat, laid out like the website's trace: x in the button's pixels at 640 wide around
/// the beat's centre, y in units of the amplitude (up is negative). P wave, QRS, T wave.
const BEAT: [(f32, f32); 12] = [
    (-34., 0.),
    (-27., -0.22),
    (-20., 0.),
    (-12., 0.),
    (-8., 0.25),
    (-3.5, -1.),
    (1., 0.8),
    (5.5, 0.),
    (14., 0.),
    (21., -0.38),
    (29., 0.),
    (36., 0.),
];
/// The stretch of trace the still picture shows.
const STILL_SEED: u64 = 0x5eed;
const STILL_START: f32 = 0.55;

fn splitmix(mut bits: u64) -> u64 {
    bits = bits.wrapping_add(0x9e37_79b9_7f4a_7c15);
    bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    bits ^ (bits >> 31)
}

/// The k-th beat of a trace: when it comes (about every BEAT_PERIOD, drifting and a little
/// irregular, like a resting heart) and how its waves are sized.
struct Beat {
    at: f32,
    width: f32,
    p: f32,
    r: f32,
    t: f32,
}

impl Beat {
    fn nth(seed: u64, k: i64) -> Self {
        let mut bits = splitmix(seed ^ (k as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut unit = || {
            bits = splitmix(bits);
            (bits >> 40) as f32 / (1u64 << 24) as f32
        };
        let drift = 0.1 * (k as f32 * 0.41).sin();
        Self {
            at: (k as f32 + drift + 0.16 * (unit() - 0.5)) * BEAT_PERIOD,
            width: 0.92 + 0.16 * unit(),
            p: 0.6 + 0.7 * unit(),
            r: 0.82 + 0.23 * unit(),
            t: 0.7 + 0.5 * unit(),
        }
    }

    /// The beat's height at `dx` (BEAT's units), or `None` outside it.
    fn offset(&self, dx: f32) -> Option<f32> {
        if !(BEAT[0].0..=BEAT[BEAT.len() - 1].0).contains(&dx) {
            return None;
        }
        let size = |i: usize| match i {
            1 => self.p,
            4..=6 => self.r,
            9 => self.t,
            _ => 1.,
        };
        BEAT.windows(2)
            .enumerate()
            .find(|(_, pair)| dx <= pair[1].0)
            .map(|(i, pair)| {
                let (y0, y1) = (pair[0].1 * size(i), pair[1].1 * size(i + 1));
                y0 + (y1 - y0) * (dx - pair[0].0) / (pair[1].0 - pair[0].0)
            })
    }
}

/// The heartbeat at a moment, in units of the amplitude: a baseline that wanders a little and
/// the beat whose span covers that moment, if any. Consecutive beats never overlap.
fn trace(seconds: f32, seed: u64) -> f32 {
    let phase = (seed % 628) as f32 / 100.;
    let wander = 0.05 * (seconds * 1.7 + phase).sin() + 0.025 * (seconds * 4.3).sin();
    let nearest = (seconds / BEAT_PERIOD).round() as i64;
    (nearest - 1..=nearest + 1)
        .find_map(|k| {
            let beat = Beat::nth(seed, k);
            beat.offset((seconds - beat.at) / SWEEP_SECONDS * 640. / beat.width)
        })
        .map_or(wander, |beat| wander + beat)
}

/// The monitor behind the label. Moving, a pen writes the trace from left to right and starts
/// again at the left, clearing a narrow band ahead of it: what it wrote fades as it ages, a lit
/// trail follows it and a bright point marks it. Still, one stretch of the same trace stands whole.
/// The line runs through the middle of the button; a soft lane of the surface colour only calms
/// it behind the letters.
fn lifeline(palette: PulsePalette, pen: Option<Pen>) -> Rect {
    rect()
        .position(Position::new_absolute().top(0.).left(0.))
        .width(Size::percent(100.))
        .height(Size::percent(100.))
        .corner_radius(5.)
        .background(RenderCallback::new(move |context| {
            let RenderTarget::Background { canvas, .. } = context.target else {
                return;
            };
            let (width, height) = (context.size.width, context.size.height);
            if width <= 1. || height <= 1. {
                return;
            }
            let middle = height * 0.5;
            let amplitude = height * 0.36;
            canvas.save();
            canvas.clip_rrect(
                RRect::new_rect_xy(SkRect::new(0., 0., width, height), 5., 5.),
                ClipOp::Intersect,
                true,
            );
            let ramp = |from: f32, to: f32, first: Color, last: Color| {
                let colors = [SkColor4f::from(first), SkColor4f::from(last)];
                let gradient = Gradient::new(
                    Colors::new(&colors, None, TileMode::Clamp, None),
                    Interpolation::default(),
                );
                shaders::linear_gradient(((from, middle), (to, middle)), &gradient, None)
            };
            let lane = || {
                let (rx, ry) = ((width * 0.46).min(184.), height * 0.26);
                let colors = [
                    palette.surface.with_a(140),
                    palette.surface.with_a(140),
                    palette.surface.with_a(0),
                ]
                .map(SkColor4f::from);
                let gradient = Gradient::new(
                    Colors::new(&colors, Some(&[0., 0.55, 1.]), TileMode::Clamp, None),
                    Interpolation::default(),
                );
                if let Some(shader) = shaders::radial_gradient(((0., 0.), rx), &gradient, None) {
                    let mut fill = Paint::default();
                    fill.set_anti_alias(true).set_shader(shader);
                    canvas.save();
                    canvas.translate((width * 0.5, middle));
                    canvas.scale((1., ry / rx));
                    canvas.draw_circle((0., 0.), rx, &fill);
                    canvas.restore();
                }
            };
            let mut stroke = Paint::default();
            stroke
                .set_anti_alias(true)
                .set_style(PaintStyle::Stroke)
                .set_stroke_cap(PaintCap::Round)
                .set_stroke_join(PaintJoin::Round)
                .set_stroke_width(2.);
            // A run of the trace between two x positions, `at` giving each x its moment.
            let run = |from: f32, to: f32, at: &dyn Fn(f32) -> f32, seed: u64| {
                if to - from < 0.5 {
                    return None;
                }
                let steps = ((to - from) / 2.).ceil().max(1.) as usize;
                let mut path = PathBuilder::new();
                for i in 0..=steps {
                    let x = from + (to - from) * i as f32 / steps as f32;
                    let point = (x, middle + trace(at(x), seed) * amplitude);
                    if i == 0 {
                        path.move_to(point);
                    } else {
                        path.line_to(point);
                    }
                }
                Some(path.detach())
            };
            let Some(pen) = pen else {
                let still = |x: f32| STILL_START + x / width * SWEEP_SECONDS;
                if let Some(path) = run(0., width, &still, STILL_SEED) {
                    stroke.set_color(palette.trace);
                    canvas.draw_path(&path, &stroke);
                }
                lane();
                canvas.restore();
                return;
            };
            let at = pen.at();
            let pen_x = at * width;
            let erase = ERASE.min(width * 0.2);
            let moment = |x: f32| pen.seconds - (at - x / width).rem_euclid(1.) * SWEEP_SECONDS;
            // Left of the pen is what it wrote this pass, right of the cleared band what it wrote
            // the pass before; when the band reaches past the right edge it wraps to the left.
            let newer = run((pen_x + erase - width).max(0.), pen_x, &moment, pen.seed);
            let older = run(pen_x + erase, width, &moment, pen.seed);
            let faded = palette.trace.with_a((255. * OLDEST) as u8);
            for (path, shader) in [
                (&newer, ramp(pen_x - width, pen_x, faded, palette.trace)),
                (&older, ramp(pen_x, pen_x + width, faded, palette.trace)),
            ] {
                if let (Some(path), Some(shader)) = (path, shader) {
                    stroke.set_shader(shader);
                    canvas.draw_path(path, &stroke);
                }
            }
            lane();
            let tail = TAIL * width;
            let clear = palette.tail.with_a(0);
            let mut glow = stroke.clone();
            glow.set_stroke_width(3.4).set_mask_filter(MaskFilter::blur(
                BlurStyle::Normal,
                2.5,
                None,
            ));
            stroke.set_stroke_width(3.4);
            for (path, shader) in [
                (&newer, ramp(pen_x - tail, pen_x, clear, palette.tail)),
                (
                    &older,
                    ramp(pen_x + width - tail, pen_x + width, clear, palette.tail),
                ),
            ] {
                if let (Some(path), Some(shader)) = (path, shader) {
                    glow.set_shader(shader.clone()).set_alpha(153);
                    canvas.draw_path(path, &glow);
                    stroke.set_shader(shader).set_alpha(255);
                    canvas.draw_path(path, &stroke);
                }
            }
            // The bright point, sized like the website's (whose button is 52 px tall), fading
            // out at the right edge and in again at the left.
            let edge = (at.min(1. - at) / 0.04).clamp(0., 1.);
            if edge > 0. {
                let point = (pen_x, middle + trace(pen.seconds, pen.seed) * amplitude);
                let size = (height / 52.).clamp(0.6, 1.2);
                let mut fill = Paint::default();
                fill.set_anti_alias(true).set_style(PaintStyle::Fill);
                for (radius, sigma, alpha) in [(13.6, 19.2, 0.3), (9.6, 7.2, 0.7)] {
                    fill.set_mask_filter(MaskFilter::blur(BlurStyle::Normal, sigma * size, None))
                        .set_color(palette.head.with_a((255. * alpha * edge) as u8));
                    canvas.draw_circle(point, radius * size, &fill);
                }
                fill.set_mask_filter(None::<MaskFilter>)
                    .set_color(palette.head.with_a((255. * 0.55 * edge) as u8));
                canvas.draw_circle(point, 7.52 * size, &fill);
                fill.set_color(palette.core.with_a((255. * edge) as u8));
                canvas.draw_circle(point, 4. * size, &fill);
            }
            canvas.restore();
        }))
}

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
