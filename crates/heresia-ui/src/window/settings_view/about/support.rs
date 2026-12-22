//! An optional outbound link. Showing About never contacts a payment provider.
//!
//! The button is a heart monitor: a pen crosses it left to right in [`SWEEP_SECONDS`], writing a heartbeat trace at
//! about 75 a minute that never repeats exactly, fading what it wrote as it ages. The trace is drawn column by column
//! in plain rectangles, so a moving frame leaves nothing behind in the renderer's caches. With reduced motion one
//! stretch of the same trace stands still.
use super::super::super::{
    Cx,
    paint::{Rgb, Text, ink, mixed},
};
use super::super::rows::{Card, Ink, target};
use std::time::Duration;
use xen::{Description, Gradient, GradientStop, Rect, Role, Shadow};

const BUTTON_HEIGHT: f32 = 44.;
const SWEEP_SECONDS: f32 = 3.;
const BEAT_PERIOD: f32 = 0.8;
/// The band cleared ahead of the pen (logical units), the lit trail behind it and how faint the oldest trace gets
/// as it ages (fractions).
const ERASE: f32 = 14.;
const TAIL: f32 = 0.26;
const OLDEST: f32 = 0.38;
/// How far the spotlight on the label reaches behind and ahead of the pen (fractions of the width).
const SPOT_BEHIND: f32 = 0.15;
const SPOT_AHEAD: f32 = 0.09;
/// The width of one column of the trace.
const COLUMN: f32 = 1.5;

pub(in crate::window) const KO_FI_URL: &str = "https://ko-fi.com/DarkPhilosophy";
pub(in crate::window) const SUPPORT_LABEL: &str = "Support on Ko-fi (opens browser)";
const TITLE: &str = "Support Heresia (entirely optional)";
const TIP: &str = "If Heresia is useful to you, you can leave a voluntary tip. All app functions remain free, with no ads, paid features or priority access.";
const PAYMENT: &str = "Available payment methods vary. Heresia never handles your card details; payments are handled by the provider.";
const TERMS: &str = "A tip buys no product, service, access or reward. Processor fees may apply. This is not a tax-deductible charitable donation.";
pub(super) const SEARCH_TERMS: [&str; 6] = [TITLE, TIP, PAYMENT, TERMS, SUPPORT_LABEL, KO_FI_URL];

pub(super) fn card(cx: &mut Cx) -> Card {
    let palette = Palette::for_theme(cx.app.config.dark);
    let reduced = super::super::super::ui::instant(cx.app);
    let failed = cx.ui.settings.browser_failed() == Some(KO_FI_URL);
    let mut card = Card::new("support");
    let key = card.key("ko-fi");
    card.heading(TITLE)
        .text(TIP)
        .paint(BUTTON_HEIGHT, move |cx, rect| {
            cx.ui
                .settings
                .controls
                .on_press(key, |window| window.open_url(KO_FI_URL));
            let id = target(key);
            let focused = cx.s.feedback.focused == Some(id);
            // Out of sight, the page still lays the button out: it is drawn still and asks for no frames.
            let shown = cx.s.visible(rect);
            let seen = shown.w > 0. && shown.h > 0.;
            let pen = (!reduced && seen).then(|| {
                // The monitor keeps time from when the page was first shown.
                let seconds = cx.ui.settings.pulse_seconds(cx.s.now());
                cx.s.request_frame_in(Duration::from_millis(16));
                Pen {
                    seconds,
                    seed: cx.ui.settings.pulse_seed,
                }
            });
            let faces = cx.f;
            cx.s.describe(
                Description::new(Role::Button, rect)
                    .target(id)
                    .name(SUPPORT_LABEL),
                |s| {
                    if focused {
                        s.quad(rect, 7., ink(cx.t.accent));
                    }
                    let face = rect.inset(2., 2.);
                    s.quad(face, 5., ink(palette.surface));
                    s.clip(face, |s| {
                        lifeline(s, face, palette, pen);
                        label(s, faces, face, palette, pen);
                    });
                    s.control(rect, id);
                    s.cursor(rect, xen::Cursor::Pointer);
                },
            );
        });
    if failed {
        card.text(format!(
            "Could not open a browser. You can open {KO_FI_URL} manually."
        ));
    }
    card.styled(PAYMENT, Ink::Muted, 13.)
        .styled(TERMS, Ink::Muted, 13.);
    card
}

#[derive(Clone, Copy)]
struct Palette {
    surface: Rgb,
    text: Rgb,
    spot: Rgb,
    trace: Rgb,
    tail: Rgb,
    head: Rgb,
    core: Rgb,
}

impl Palette {
    fn for_theme(dark: bool) -> Self {
        const MIDNIGHT: Rgb = (0x15, 0x1a, 0x3a);
        const CREAM: Rgb = (0xf7, 0xf1, 0xe3);
        const MINT: Rgb = (0x7a, 0xd6, 0xc5);
        const AMBER: Rgb = (0xf2, 0xa6, 0x5a);
        if dark {
            Self {
                surface: MIDNIGHT,
                text: CREAM,
                spot: (255, 222, 150),
                trace: (70, 150, 152),
                tail: MINT,
                head: AMBER,
                core: CREAM,
            }
        } else {
            Self {
                surface: CREAM,
                text: (0x1f, 0x2a, 0x44),
                spot: (158, 36, 20),
                trace: (52, 130, 118),
                tail: (10, 122, 104),
                head: (214, 80, 56),
                core: (255, 244, 232),
            }
        }
    }
}

/// Where the monitor is: the time its pen has been writing and the seed of the beats it writes.
#[derive(Clone, Copy)]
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

/// The label, centred over the trace; with a pen the glyphs under it light up.
fn label<A: Copy>(
    s: &mut xen::Scene<A>,
    faces: &super::super::super::paint::Faces,
    rect: Rect,
    palette: Palette,
    pen: Option<Pen>,
) {
    let text = |color: Rgb| Text::new(SUPPORT_LABEL, 15., color).bold().center();
    text(palette.text).paint(s, faces, rect);
    let Some(pen) = pen else {
        return;
    };
    let head = pen.at();
    if head <= -SPOT_BEHIND || head >= 1. + SPOT_AHEAD {
        return;
    }
    // The spotlight in narrow bands, each in the mix of the text and the spot it gets.
    let bands = 16;
    for band in 0..bands {
        let t = (band as f32 + 0.5) / bands as f32 * 2. - 1.;
        let reach = if t < 0. { SPOT_BEHIND } else { SPOT_AHEAD };
        let from = head + (band as f32 / bands as f32 * 2. - 1.) * reach;
        let to = head + ((band + 1) as f32 / bands as f32 * 2. - 1.) * reach;
        let u = 1. - t.abs();
        let weight = u * u * (3. - 2. * u);
        let band_rect = Rect::new(rect.x + from * rect.w, rect.y, (to - from) * rect.w, rect.h);
        s.clip(band_rect, |s| {
            text(mixed(palette.spot, palette.text, weight)).paint(s, faces, rect)
        });
    }
}

/// One heartbeat, laid out like the website's trace: x in the button's pixels at 640 wide around the beat's centre,
/// y in units of the amplitude (up is negative). P wave, QRS, T wave.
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

/// The k-th beat of a trace: when it comes (about every BEAT_PERIOD, drifting and a little irregular, like a resting
/// heart) and how its waves are sized.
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

/// The heartbeat at a moment, in units of the amplitude: a baseline that wanders a little and the beat whose span
/// covers that moment, if any. Consecutive beats never overlap.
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

/// The monitor behind the label. Moving, the pen writes from left to right and starts again at the left, clearing
/// a narrow band ahead of it: what it wrote fades as it ages, a lit trail follows it and a bright point marks it.
fn lifeline<A: Copy>(s: &mut xen::Scene<A>, rect: Rect, palette: Palette, pen: Option<Pen>) {
    let (width, height) = (rect.w, rect.h);
    if width <= 1. || height <= 1. {
        return;
    }
    let middle = rect.y + height * 0.5;
    let amplitude = height * 0.36;
    let columns = (width / COLUMN).ceil() as usize;
    // One column of the line: from the height of its left edge to that of its right edge, `thick` units across.
    let column = |s: &mut xen::Scene<A>, x: f32, y0: f32, y1: f32, thick: f32, color: Rgb| {
        let (top, bottom) = (y0.min(y1) - thick / 2., y0.max(y1) + thick / 2.);
        s.quad(
            Rect::new(rect.x + x, top, COLUMN + 0.5, bottom - top),
            0.,
            ink(color),
        );
    };
    let Some(pen) = pen else {
        let still = |x: f32| STILL_START + x / width * SWEEP_SECONDS;
        for i in 0..columns {
            let x = i as f32 * COLUMN;
            let y0 = middle + trace(still(x), STILL_SEED) * amplitude;
            let y1 = middle + trace(still(x + COLUMN), STILL_SEED) * amplitude;
            column(s, x, y0, y1, 2., palette.trace);
        }
        lane(s, rect, palette);
        return;
    };
    let at = pen.at();
    let pen_x = at * width;
    let erase = ERASE.min(width * 0.2);
    let tail = TAIL * width;
    let faded = mixed(palette.trace, palette.surface, OLDEST);
    let moment = |x: f32| pen.seconds - (at - x / width).rem_euclid(1.) * SWEEP_SECONDS;
    for i in 0..columns {
        let x = i as f32 * COLUMN;
        // How far behind the pen this column was written, in units: right of the pen it is the pass before.
        let behind = (pen_x - x).rem_euclid(width);
        if behind > width - erase {
            continue;
        }
        let y0 = middle + trace(moment(x), pen.seed) * amplitude;
        let y1 = middle + trace(moment(x + COLUMN), pen.seed) * amplitude;
        if behind < tail {
            let lit = 1. - behind / tail;
            column(
                s,
                x,
                y0,
                y1,
                3.4,
                mixed(
                    palette.tail,
                    mixed(palette.trace, palette.surface, 1. - behind / width),
                    lit,
                ),
            );
        } else {
            column(
                s,
                x,
                y0,
                y1,
                2.,
                mixed(palette.trace, faded, 1. - behind / width),
            );
        }
    }
    lane(s, rect, palette);
    // The bright point, sized like the website's (whose button is 52 tall), fading out at the right edge and in again
    // at the left.
    let edge = (at.min(1. - at) / 0.04).clamp(0., 1.);
    if edge > 0. {
        let (px, py) = (
            rect.x + pen_x,
            middle + trace(pen.seconds, pen.seed) * amplitude,
        );
        let size = (height / 52.).clamp(0.6, 1.2);
        let dot = |radius: f32| Rect::new(px - radius, py - radius, 2. * radius, 2. * radius);
        s.shadow(
            dot(6. * size),
            6. * size,
            Shadow {
                offset: (0., 0.),
                blur: 10. * size,
                spread: 2. * size,
                color: ink(palette.head),
                opacity: 0.55 * edge,
                inset: false,
            },
        );
        s.quad(
            dot(7.52 * size),
            7.52 * size,
            ink(mixed(palette.head, palette.surface, 0.55 * edge)),
        );
        s.quad(
            dot(4. * size),
            4. * size,
            ink(mixed(palette.core, palette.surface, edge)),
        );
    }
}

/// A soft lane of the surface colour behind the letters, so the trace calms where it crosses them.
fn lane<A: Copy>(s: &mut xen::Scene<A>, rect: Rect, palette: Palette) {
    let rx = (rect.w * 0.46).min(184.);
    let ry = rect.h * 0.26;
    let area = Rect::new(
        rect.x + rect.w / 2. - rx,
        rect.y + rect.h / 2. - ry,
        2. * rx,
        2. * ry,
    );
    let color = ink(palette.surface);
    let stops = [
        GradientStop::new(0., color, 140. / 255.),
        GradientStop::new(0.55, color, 140. / 255.),
        GradientStop::new(1., color, 0.),
    ];
    s.quad(area, ry, Gradient::radial((rx, ry), rx, &stops));
}
