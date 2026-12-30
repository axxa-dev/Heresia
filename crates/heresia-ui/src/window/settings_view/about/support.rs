//! An optional outbound link. Showing About never contacts a payment provider.
//!
//! The button is a scene of its own, drawn in plain shapes: the heretic. The blades of the sign stand in one row, all of
//! one height, heads bowed. One refuses: it rises out of the row, lit, and embers go up from it. Its light passes from
//! neighbour to neighbour, and each blade it reaches raises its head toward it and stands at a height of its own. Then
//! the row is ordered again from its ends inward, the heretic last, and the next time it is another one. With reduced
//! motion the row stands still, lit. The website plays the same (site/src/app.js).
use super::super::super::{
    Cx, hero,
    paint::{Rgb, Text, ink, mixed},
};
use super::super::rows::{Card, Ink, target};
use crate::locale::{t, tr};
use languages::title;
use std::{sync::LazyLock, time::Duration};
use xen::{Description, Outline, Rect, Role, Shape};

const BUTTON_HEIGHT: f32 = 100.;
/// One round, in seconds: when one refuses, how long its light takes from a blade to the next, when the row begins to be
/// ordered again and when the heretic itself is.
const ROUND: f32 = 7.6;
const REFUSES: f32 = 0.7;
const PASSES: f32 = 0.11;
const ORDERED: f32 = 5.2;
const LAST: f32 = 6.5;
/// From a blade to the next, how wide one is and how far its head rises.
const PITCH: f32 = 13.;
const WIDE: f32 = 6.;
const HEAD: f32 = 11.;
const EMBERS: usize = 14;

pub(in crate::window) const KO_FI_URL: &str = "https://ko-fi.com/DarkPhilosophy";
pub(in crate::window) const SUPPORT_LABEL: &str = title!("Support on Ko-fi (opens browser)");
const TITLE: &str = title!("Support Heresia (entirely optional)");
const TIP: &str = title!(
    "If Heresia is useful to you, you can leave a voluntary tip. All app functions remain free, with no ads, paid features or priority access."
);
const PAYMENT: &str = title!(
    "Available payment methods vary. Heresia never handles your card details; payments are handled by the provider."
);
const TERMS: &str = title!(
    "A tip buys no product, service, access or reward. Processor fees may apply. This is not a tax-deductible charitable donation."
);
pub(super) const SEARCH_TERMS: [&str; 6] = [TITLE, TIP, PAYMENT, TERMS, SUPPORT_LABEL, KO_FI_URL];

pub(super) fn card(cx: &mut Cx) -> Card {
    let reduced = super::super::super::ui::instant(cx.app);
    let failed = cx.ui.settings.browser_failed().as_deref() == Some(KO_FI_URL);
    let mut card = Card::new("support");
    let key = card.key("ko-fi");
    card.heading(tr(TITLE))
        .text(tr(TIP))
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
            let moment = if !reduced && seen {
                cx.s.request_frame_in(Duration::from_millis(16));
                // It begins when the page is first shown.
                Moment::at(
                    cx.ui.settings.pulse_seconds(cx.s.now()),
                    cx.ui.settings.pulse_seed,
                )
            } else {
                Moment::STILL
            };
            let (faces, theme) = (cx.f, cx.t);
            let palette = Palette::of(theme);
            let hot = focused || cx.s.feedback.hovered == Some(id);
            cx.s.describe(
                Description::new(Role::Button, rect)
                    .target(id)
                    .name(tr(SUPPORT_LABEL)),
                |s| {
                    let edge = if hot {
                        theme.accent
                    } else {
                        theme.accent_at(80, theme.background)
                    };
                    let line = if hot { 2. } else { 1. };
                    s.quad(rect, 12., ink(edge));
                    let face = rect.inset(line, line);
                    s.quad(face, 12. - line, ink(palette.surface));
                    s.clip(face, |s| scene(s, faces, rect, palette, moment));
                    hero::held(s, rect, theme.accent, 1.);
                    s.control(rect, id);
                    s.cursor(rect, xen::Cursor::Pointer);
                },
            );
        });
    if failed {
        card.text(t!(
            "Could not open a browser. You can open {KO_FI_URL} manually.",
            KO_FI_URL = KO_FI_URL
        ));
    }
    card.styled(tr(PAYMENT), Ink::Muted, 13.)
        .styled(tr(TERMS), Ink::Muted, 13.);
    card
}

#[derive(Clone, Copy)]
struct Palette {
    surface: Rgb,
    text: Rgb,
    accent: Rgb,
}

impl Palette {
    /// The colours of the theme the person chose, whatever they are.
    fn of(theme: super::super::super::paint::Palette) -> Self {
        Self {
            surface: theme.background,
            text: theme.text,
            accent: theme.accent,
        }
    }

    /// A blade as lit as `light` (0 to 1): from what is hardly there, over the accent, toward the brightest there is.
    fn lit(self, light: f32) -> Rgb {
        let blade = mixed(
            self.accent,
            self.surface,
            0.24 + 0.76 * (light / 0.7).min(1.),
        );
        mixed(self.text, blade, ((light - 0.7) / 0.3).clamp(0., 1.) * 0.7)
    }
}

/// Where the scene is: how far into which round, and what makes the rounds of this button others than those of the last.
#[derive(Clone, Copy)]
struct Moment {
    seconds: f32,
    round: u32,
}

impl Moment {
    /// The picture without motion: every head raised.
    const STILL: Self = Self {
        seconds: 4.2,
        round: 3,
    };

    fn at(seconds: f32, seed: u64) -> Self {
        Self {
            seconds: seconds.rem_euclid(ROUND),
            round: (seconds / ROUND) as u32 + (seed % 997) as u32,
        }
    }

    /// A number of this round's own for `index`, from 0 to 1.
    fn chance(self, index: usize) -> f32 {
        ((index as f32 * 12.99 + self.round as f32 * 7.23).sin() * 437.58).rem_euclid(1.)
    }

    /// Which of `count` refuses: never one near an end.
    fn heretic(self, count: usize) -> usize {
        let place = 0.22 + 0.56 * self.chance(977);
        (place * count as f32) as usize
    }

    fn blade(self, index: usize, count: usize) -> Blade {
        let heretic = self.heretic(count);
        let far = index.abs_diff(heretic);
        let since = self.seconds - REFUSES - far as f32 * PASSES;
        let ends = if far == 0 {
            LAST
        } else {
            LAST - 0.3 - (LAST - 0.3 - ORDERED) * far as f32 / count as f32
        };
        let bows = 1. - eased((self.seconds - ends) / 0.6);
        let raised = eased(since / 0.35) * bows;
        // It springs up past its height and settles.
        let sprung = if since > 0. {
            1. - (-4.5 * since).exp() * (8. * since).cos()
        } else {
            0.
        };
        let own = if far == 0 {
            1.
        } else {
            0.44 + 0.38 * self.chance(index)
                + 0.05 * (self.seconds * (1.6 + 2.4 * self.chance(index + 100))).sin()
        };
        let ranks = 0.34;
        Blade {
            height: ranks + (own - ranks) * sprung * bows,
            raised,
            // Bright as the light arrives, then its own; the heretic stays the brightest.
            light: raised
                * if far == 0 {
                    1.
                } else {
                    0.5 + 0.5 * (-2.2 * since.max(0.)).exp()
                },
            point: match index.cmp(&heretic) {
                std::cmp::Ordering::Less => 1.,
                std::cmp::Ordering::Equal => 0.5,
                std::cmp::Ordering::Greater => 0.,
            },
        }
    }
}

/// How one blade stands.
struct Blade {
    /// Of the tallest there is.
    height: f32,
    /// How far its head is up, and where along its width the point of it is.
    raised: f32,
    point: f32,
    light: f32,
}

fn eased(part: f32) -> f32 {
    let part = part.clamp(0., 1.);
    part * part * (3. - 2. * part)
}

/// The two halves of a head: one rises to the right, the other falls from there.
static RISING: LazyLock<Shape> = LazyLock::new(|| half(1.));
static FALLING: LazyLock<Shape> = LazyLock::new(|| half(0.));

fn half(tall: f32) -> Shape {
    let outline = Outline::new()
        .move_to(0., 10.)
        .line_to(10. * tall, 0.)
        .line_to(10., 10.)
        .close();
    Shape::builder(Rect::new(0., 0., 10., 10.))
        .fill(&outline, xen::Fill::NonZero)
        .build()
}

/// The name, and beside it the row and the one that refuses.
fn scene<A: Copy>(
    s: &mut xen::Scene<A>,
    faces: &super::super::super::paint::Faces,
    rect: Rect,
    palette: Palette,
    moment: Moment,
) {
    let left = rect.x + 26.;
    let name = Text::new("HERESIA", 25., palette.text).title();
    let open = Text::new(t!("Open Ko-fi"), 14., palette.accent).semibold();
    let wide = name.width(faces).max(open.width(faces)).ceil() + 1.;
    let top = rect.y + rect.h / 2. - 28.;
    name.paint(s, faces, Rect::new(left, top, wide, 32.));
    open.paint(s, faces, Rect::new(left, top + 34., wide, 22.));

    let from = left + wide + 22.;
    let room = rect.x + rect.w - 24. - from;
    let count = (room / PITCH) as usize;
    if count < 5 {
        return;
    }
    let from = from + (room - count as f32 * PITCH + PITCH - WIDE) / 2.;
    let floor = rect.y + rect.h - 20.;
    let tallest = rect.h - 36.;
    let heretic = moment.heretic(count);
    for index in 0..count {
        let blade = moment.blade(index, count);
        let x = from + index as f32 * PITCH;
        let height = blade.height * tallest;
        let head = (HEAD * blade.raised).min(height);
        let color = ink(palette.lit(blade.light));
        let shoulder = floor - height + head;
        s.quad(Rect::new(x, shoulder, WIDE, floor - shoulder), 0., color);
        if head > 0.5 {
            let point = WIDE * blade.point;
            if point > 0. {
                s.shape(Rect::new(x, shoulder - head, point, head), &RISING, color);
            }
            if point < WIDE {
                let rest = Rect::new(x + point, shoulder - head, WIDE - point, head);
                s.shape(rest, &FALLING, color);
            }
        }
        // What the floor gives back of it.
        let below = mixed(palette.lit(blade.light), palette.surface, 0.22);
        s.quad(
            Rect::new(x, floor + 2., WIDE, height * 0.16),
            0.,
            ink(below),
        );
    }
    embers(
        s,
        palette,
        moment,
        (from + heretic as f32 * PITCH + WIDE / 2., floor - tallest),
    );
}

/// What goes up from the heretic while it stands, from its point at (`x`, `y`).
fn embers<A: Copy>(s: &mut xen::Scene<A>, palette: Palette, moment: Moment, (x, y): (f32, f32)) {
    for index in 0..EMBERS {
        let lasts = 1.1 + 0.9 * moment.chance(index + 200);
        let first = REFUSES + 0.15 + lasts * moment.chance(index + 300);
        let age = moment.seconds - first;
        // One that would begin after the heretic is bent does not.
        if age < 0. || first + (age / lasts).floor() * lasts > LAST {
            continue;
        }
        let part = (age / lasts).fract();
        let side = moment.chance(index + 400) - 0.5;
        let across = side * 58. * part + 3. * (age * 5. + index as f32).sin();
        let up = 8. - 26. * part - 20. * side.abs() * part;
        let size = 3.2 * (1. - part) + 0.6;
        let color = mixed(palette.lit(1. - 0.4 * part), palette.surface, 1. - part);
        s.quad(
            Rect::new(x + across - size / 2., y + up - size / 2., size, size),
            size / 2.,
            ink(color),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_refuses_all_follow_and_the_row_is_ordered_again() {
        let count = 30;
        for round in 0..40 {
            let at = |seconds| Moment { seconds, round };
            let heretic = at(0.).heretic(count);
            assert!(
                (3..count - 3).contains(&heretic),
                "round {round}: {heretic}"
            );
            let raised = |seconds: f32| {
                (0..count)
                    .filter(|index| at(seconds).blade(*index, count).raised > 0.5)
                    .collect::<Vec<_>>()
            };
            assert!(raised(0.).is_empty());
            assert_eq!(raised(REFUSES + 0.2), [heretic]);
            assert_eq!(raised(ORDERED - 0.1).len(), count);
            assert_eq!(raised(LAST + 0.1), [heretic]);
            // The end of a round is the beginning of the next.
            for index in 0..count {
                let (last, first) = (at(ROUND).blade(index, count), at(0.).blade(index, count));
                assert!((last.height - first.height).abs() < 0.001);
                assert!(last.light < 0.001 && first.light < 0.001);
            }
        }
    }
}
