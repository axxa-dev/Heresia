//! The gestures of the glyphs. They are cut as her sign is: blades, and something living between them. When the pointer
//! comes to a control, its picture moves once, as the thing it stands for does: a beat is written while the blades part, a
//! lid lifts, leaves open, a bell swings. The picture of the page one is on stands open for as long.
//!
//! One gesture plays at a time, is never repeated while the pointer rests, and asks for frames only while it plays. With
//! reduced motion there is none.
use super::{Action, glyph::Glyph};
use std::{
    f32::consts::PI,
    fmt::Write as _,
    time::{Duration, Instant},
};
use xen::Scene;

/// How long a gesture takes.
pub(super) const LENGTH: Duration = Duration::from_millis(560);
/// Into how many drawings a gesture is cut: at its length, about one for every frame of a 60 Hz screen.
const STEPS: u8 = 34;
/// From this step on a picture opens instead, and stands open at the last of them.
const OPENING: u8 = 100;

/// The step of the picture of the chosen page: it opens with the gesture its control plays, and stays so.
pub(super) fn open(step: Option<u8>) -> Option<u8> {
    Some(OPENING + step.unwrap_or(STEPS).min(STEPS))
}

/// The one gesture that plays, or has just played under the pointer.
#[derive(Default)]
pub(super) struct Signs {
    over: Option<(Action, Instant)>,
}

impl Signs {
    /// The step of the gesture of control `id` in this frame, or `None` while its glyph is at rest.
    pub(super) fn step(
        &mut self,
        scene: &mut Scene<Action>,
        id: Action,
        still: bool,
    ) -> Option<u8> {
        // A finger does not hover: there the gesture answers the press.
        let here = [scene.feedback.hovered, scene.feedback.pressed].contains(&Some(id));
        let now = scene.now();
        if still {
            // Motion that is allowed again begins with the next visit, not in the middle of this one.
            if here {
                self.over = Some((id, now.checked_sub(LENGTH).unwrap_or(now)));
            }
            return None;
        }
        match self.over {
            Some((over, since)) if over == id => {
                let passed = now.saturating_duration_since(since);
                if passed >= LENGTH {
                    if !here {
                        self.over = None;
                    }
                    return None;
                }
                scene.request_frame_in(Duration::from_millis(16));
                let part = passed.as_secs_f32() / LENGTH.as_secs_f32();
                Some((part * f32::from(STEPS)) as u8)
            }
            _ if here => {
                self.over = Some((id, now));
                scene.request_frame_in(Duration::from_millis(16));
                Some(0)
            }
            _ => None,
        }
    }
}

/// What a part of a glyph does, in the units of its grid.
#[derive(Clone, Copy)]
enum Gesture {
    /// Turns half around a point, small in the middle of the way: for what looks the same turned.
    Turn(f32, f32),
    /// Goes once around a point.
    Round(f32, f32),
    /// Swings from a point, less and less.
    Swing(f32, f32),
    /// Opens from a point, a little too far and back.
    Open(f32, f32),
    /// Widens from an upright at `x`.
    Widen(f32),
    /// Grows up from the level `y`.
    Rise(f32),
    /// Its halves part from an upright at `x` and close again.
    Part(f32),
    /// Goes this far and comes back.
    Go(f32, f32),
    /// Is written from its beginning; the number is at least as long as the line.
    Write(f32),
}

/// What the part in colour `role` of a glyph does: 0 the living part, 1 the gold, 2 the warning, 3 the blades.
fn gesture(glyph: Glyph, role: usize) -> Option<Gesture> {
    use Gesture::{Go, Open, Part, Rise, Round, Swing, Turn, Widen, Write};
    Some(match (glyph, role) {
        (Glyph::Apps, 0) => Go(-1.8, -1.8),
        (Glyph::Apps, 3) => Go(1.1, 1.1),
        (Glyph::Performance, 0) => Write(36.),
        (Glyph::Performance, 3) => Part(12.),
        (Glyph::Services, 0) => Go(-1.6, 0.),
        (Glyph::Services, 3) => Go(1., 0.),
        (Glyph::Containers, 0) => Go(0., -1.7),
        (Glyph::Containers, 3) => Part(12.),
        (Glyph::Extension, 0) => Open(13.4, 12.),
        (Glyph::Settings, 0) => Go(3., 0.),
        (Glyph::Settings, 1) => Go(-3., 0.),
        (Glyph::More, 0) => Turn(12., 12.),
        (Glyph::More, 3) => Part(12.),
        (Glyph::Search, 0) => Round(10., 10.),
        (Glyph::Bell, 3) => Swing(12., 2.),
        (Glyph::Bell, 1) => Swing(12., 2.),
        (Glyph::Target, 0) => Turn(12., 12.),
        (Glyph::Target, 3) => Turn(12., 12.),
        (Glyph::SystemProcess, 0) => Turn(12., 12.),
        (Glyph::SystemWithoutExecutable, 1) => Open(12., 12.),
        (Glyph::Graph, 0) => Rise(16.8),
        (Glyph::Close, 2) => Open(12., 12.),
        (Glyph::Sidebar | Glyph::DockLeft | Glyph::Table | Glyph::Layout, 0) => Widen(2.4),
        (Glyph::DockRight, 0) => Widen(21.6),
        (Glyph::Float, 0) => Go(-1.8, -1.4),
        (Glyph::Attach, 1) => Go(1.6, 0.),
        (Glyph::Program, 0) => Turn(12., 14.9),
        (Glyph::Keyboard, 0) => Widen(12.),
        (Glyph::Contrast | Glyph::Shield, 0) => Go(1.5, 0.),
        (Glyph::Contrast | Glyph::Shield, 3) => Go(-1.5, 0.),
        (Glyph::Diagnostics, 0) => Write(26.),
        (Glyph::Info, 0) => Turn(12., 6.4),
        (Glyph::Moon, 1) => Turn(18., 6.2),
        _ => return None,
    })
}

/// How a part of the picture of a page stands while one is there: moved this far, and this much larger from a point.
fn pose(glyph: Glyph, role: usize) -> Option<([f32; 2], [f32; 2], [f32; 2])> {
    let none = [0., 0.];
    let whole = [1., 1.];
    let middle = [12., 12.];
    Some(match (glyph, role) {
        (Glyph::Performance, 0) => (none, [1.12, 1.4], middle),
        (Glyph::Performance, 3) => (none, [1.12, 1.], middle),
        (Glyph::Apps, 0) => ([-1., -1.], whole, middle),
        (Glyph::Services, 0) => ([1.4, 0.], whole, middle),
        (Glyph::Containers, 0) => ([0., -1.6], whole, middle),
        (Glyph::Extension, 0) => (none, [1.15, 1.15], [13.4, 12.]),
        (Glyph::Contrast | Glyph::Shield, 0) => ([1., 0.], whole, middle),
        (Glyph::Contrast | Glyph::Shield, 3) => ([-0.6, 0.], whole, middle),
        (Glyph::Table | Glyph::Layout, 0) => ([0., -1.4], whole, middle),
        (Glyph::Keyboard, 0) => (none, [1.1, 1.3], [12., 14.5]),
        (Glyph::Diagnostics, 0) => (none, [1., 1.2], [12., 14.]),
        (Glyph::Info, 0) => (none, [1.3, 1.3], [12., 6.4]),
        _ => return None,
    })
}

/// The SVG `source` of one part of a glyph as it is at `step` of its gesture; `None` when the part does not move.
pub(super) fn moved(glyph: Glyph, role: usize, step: u8, source: &str) -> Option<String> {
    if step >= OPENING {
        let ([x, y], [wide, tall], [from_x, from_y]) = pose(glyph, role)?;
        let t = (f32::from(step - OPENING) / f32::from(STEPS)).clamp(0., 1.);
        let part = 1. - (1. - t).powi(3);
        let along = |rest: f32, open: f32| rest + (open - rest) * part;
        let group = format!(
            r#"<g transform="translate({:.3} {:.3}) scale({:.3} {:.3}) translate(-{from_x} -{from_y})">"#,
            from_x + x * part,
            from_y + y * part,
            along(1., wide),
            along(1., tall),
        );
        return within(source, &group);
    }
    let gesture = gesture(glyph, role)?;
    let t = (f32::from(step) / f32::from(STEPS)).clamp(0., 1.);
    // Quick to start and slow to arrive; `swing` leaves and returns.
    let eased = 1. - (1. - t).powi(3);
    let swing = (PI * eased).sin();
    let mut group = String::from("<g ");
    let written = match gesture {
        Gesture::Turn(x, y) => {
            let size = 1. - 0.4 * swing;
            let turn = 180. * eased;
            write!(
                group,
                r#"transform="translate({x} {y}) rotate({turn:.2}) scale({size:.3}) translate(-{x} -{y})">"#
            )
        }
        Gesture::Round(x, y) => {
            let turn = 360. * eased;
            write!(group, r#"transform="rotate({turn:.2} {x} {y})">"#)
        }
        Gesture::Swing(x, y) => {
            let turn = 16. * (3. * PI * t).sin() * (1. - t);
            write!(group, r#"transform="rotate({turn:.2} {x} {y})">"#)
        }
        Gesture::Rise(y) => {
            let size = 0.12 + 0.88 * eased;
            write!(
                group,
                r#"transform="translate(0 {y}) scale(1 {size:.3}) translate(0 -{y})">"#
            )
        }
        Gesture::Part(x) => {
            let size = 1. + 0.14 * swing;
            write!(
                group,
                r#"transform="translate({x} 0) scale({size:.3} 1) translate(-{x} 0)">"#
            )
        }
        Gesture::Open(x, y) => {
            // Past its size by a tenth, then back to it.
            let size = 0.3 + 0.7 * eased + 0.22 * swing * t;
            write!(
                group,
                r#"transform="translate({x} {y}) scale({size:.3}) translate(-{x} -{y})">"#
            )
        }
        Gesture::Widen(x) => {
            let size = 0.15 + 0.85 * eased;
            write!(
                group,
                r#"transform="translate({x} 0) scale({size:.3} 1) translate(-{x} 0)">"#
            )
        }
        Gesture::Go(x, y) => {
            let (x, y) = (x * swing, y * swing);
            write!(group, r#"transform="translate({x:.3} {y:.3})">"#)
        }
        Gesture::Write(length) => {
            let hidden = length * (1. - eased);
            write!(
                group,
                r#"stroke-dasharray="{length} {length}" stroke-dashoffset="{hidden:.2}">"#
            )
        }
    };
    written.ok()?;
    within(source, &group)
}

/// The SVG `source` with all it draws inside `group`.
fn within(source: &str, group: &str) -> Option<String> {
    let start = source.find('>')? + 1;
    let end = source.rfind("</svg>")?;
    Some(format!(
        "{}{group}{}</g>{}",
        &source[..start],
        &source[start..end],
        &source[end..]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gesture_ends_where_the_glyph_rests() {
        let source = r#"<svg viewBox="0 0 24 24"><path d="M0 0"/></svg>"#;
        let last = |glyph, role| moved(glyph, role, STEPS, source).unwrap();
        assert!(last(Glyph::More, 0).contains("rotate(180.00) scale(1.000)"));
        assert!(last(Glyph::Extension, 0).contains("scale(1.000)"));
        assert!(last(Glyph::Table, 0).contains("scale(1.000 1)"));
        assert!(last(Glyph::Performance, 0).contains(r#"stroke-dashoffset="0.00""#));
        // Whatever goes comes back; the sign of a nought says nothing.
        let back = last(Glyph::Containers, 0).replace('-', "");
        assert!(back.contains("translate(0.000 0.000)"), "{back}");
        assert_eq!(moved(Glyph::Search, 1, 3, source), None, "it has no gold");
        // What is open begins where the glyph rests.
        let opens = moved(Glyph::Containers, 0, OPENING, source).unwrap();
        assert!(
            opens.contains("translate(12.000 12.000) scale(1.000 1.000)"),
            "{opens}"
        );
        let stays = moved(Glyph::Containers, 0, open(None).unwrap(), source).unwrap();
        assert!(stays.contains("translate(12.000 10.400)"), "{stays}");
    }
}
