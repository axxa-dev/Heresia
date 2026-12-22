//! Lines of measured history. A drawing is kept while what it draws is unchanged, and dropped once it is no longer
//! painted.
use super::paint::{Rgb, ink};
use heresia_core::performance::Sample;
use std::collections::HashMap;
use xen::{Outline, Rect, Scene, Shape, Stroke};

/// The drawings of the history lines painted in the last frames, by the identity of what they show.
#[derive(Default)]
pub(super) struct Cache {
    lines: HashMap<u64, Line>,
    frame: u64,
}

struct Line {
    key: (u64, u64, usize, u32, u32, u64, u64),
    fill: Option<Shape>,
    stroke: Shape,
    point: Option<(f32, f32)>,
    used: u64,
}

impl Cache {
    /// Forget the drawings that were not painted in the frame just composed.
    pub(super) fn end_frame(&mut self) {
        let frame = self.frame;
        self.lines.retain(|_, line| line.used == frame);
        self.frame += 1;
    }
}

/// Where each sample falls in a box of `width` by `height`, its newest sample at the right edge.
fn points(
    history: &[Sample],
    (minimum, maximum): (f64, f64),
    width: f32,
    height: f32,
) -> Vec<Option<(f32, f32)>> {
    let (Some(first), Some(last)) = (history.first(), history.last()) else {
        return Vec::new();
    };
    let span = (last.time_millis.saturating_sub(first.time_millis)).max(1) as f64;
    history
        .iter()
        .map(|sample| {
            sample.value.filter(|value| value.is_finite()).map(|value| {
                let age = last.time_millis.saturating_sub(sample.time_millis) as f64;
                let x = 1. + (width - 2.) * (1. - age / span) as f32;
                let y = (height - 4.)
                    * (1. - ((value - minimum) / (maximum - minimum)).clamp(0., 1.) as f32)
                    + 2.;
                (x, y)
            })
        })
        .collect()
}

/// The area under the line and the line itself; a gap in the samples breaks both.
fn outlines(points: &[Option<(f32, f32)>], height: f32) -> (Outline, Outline) {
    let mut line = Outline::new();
    let mut area = Outline::new();
    let mut previous: Option<(f32, f32)> = None;
    for point in points.iter().copied().chain(std::iter::once(None)) {
        match (previous, point) {
            (None, Some((x, y))) => {
                line = line.move_to(x, y);
                area = area.move_to(x, height).line_to(x, y);
            }
            (Some(_), Some((x, y))) => {
                line = line.line_to(x, y);
                area = area.line_to(x, y);
            }
            (Some((x, _)), None) => {
                area = area.line_to(x, height).close();
            }
            (None, None) => {}
        }
        previous = point;
    }
    (area, line)
}

/// A drawn line kept by its key: what to fill under it, the line, and the dot of its newest sample.
struct Drawn {
    fill: Option<Shape>,
    stroke: Shape,
    dot: Option<(f32, f32)>,
}

/// Paint a line in `rect`, drawing it again only when `key` changes. `build` gives the area under it, the line
/// and the point of a dot, in the units of `rect`'s size.
fn line(
    cache: &mut Cache,
    rect: Rect,
    id: u64,
    key: [u64; 4],
    width: f32,
    build: impl FnOnce() -> (Option<Outline>, Outline, Option<(f32, f32)>),
) -> Drawn {
    let key = (
        key[0],
        key[1],
        key[2] as usize,
        rect.w.to_bits(),
        rect.h.to_bits(),
        key[3],
        u64::from(width.to_bits()),
    );
    let frame = cache.frame;
    let fresh = cache.lines.get(&id).is_none_or(|line| line.key != key);
    if fresh {
        let local = Rect::new(0., 0., rect.w, rect.h);
        let (area, stroke, point) = build();
        cache.lines.insert(
            id,
            Line {
                key,
                fill: area.map(|area| {
                    Shape::builder(local)
                        .fill(&area, xen::Fill::NonZero)
                        .build()
                }),
                stroke: Shape::builder(local)
                    .stroke(&stroke, Stroke::round(width))
                    .build(),
                point,
                used: frame,
            },
        );
    }
    let line = cache.lines.get_mut(&id).expect("kept above");
    line.used = frame;
    Drawn {
        fill: line.fill.clone(),
        stroke: line.stroke.clone(),
        dot: line.point,
    }
}

/// A history line in `rect`: a faint area under a line in `color`, between the bounds of its axis. `id` names what
/// the line shows, so its drawing is kept while the samples are unchanged.
pub(super) fn sparkline<A: Copy>(
    s: &mut Scene<A>,
    cache: &mut Cache,
    rect: Rect,
    id: u64,
    history: &[Sample],
    bounds: Option<(f64, f64)>,
    color: Rgb,
) {
    let Some(bounds) = bounds else {
        return;
    };
    let (Some(first), Some(last)) = (history.first(), history.last()) else {
        return;
    };
    if rect.w <= 2. || rect.h <= 4. {
        return;
    }
    // Samples are only appended and dropped from the front: the ends and the count name the history.
    let key = [
        first.time_millis,
        last.time_millis,
        history.len() as u64,
        bounds.0.to_bits() ^ bounds.1.to_bits().rotate_left(17),
    ];
    let drawn = line(cache, rect, id, key, 1.25, || {
        let points = points(history, bounds, rect.w, rect.h);
        let (area, stroke) = outlines(&points, rect.h);
        let single = (history.len() == 1)
            .then(|| points.last().copied().flatten())
            .flatten();
        (Some(area), stroke, single.map(|(_, y)| (rect.w - 3., y)))
    });
    if let Some(fill) = &drawn.fill {
        s.opacity(29. / 255., |s| s.shape(rect, fill, ink(color)));
    }
    s.opacity(165. / 255., |s| {
        s.shape(rect, &drawn.stroke, ink(color));
        if let Some((x, y)) = drawn.dot {
            s.quad(
                Rect::new(rect.x + x - 1.8, rect.y + y - 1.8, 3.6, 3.6),
                1.8,
                ink(color),
            );
        }
    });
}

/// One series of a plot: its line in `color` against the window of time that ends at `end` and spans `span`
/// milliseconds, with a dot on its newest sample.
#[allow(clippy::too_many_arguments)]
pub(super) fn series<A: Copy>(
    s: &mut Scene<A>,
    cache: &mut Cache,
    rect: Rect,
    id: u64,
    history: &[Sample],
    (minimum, maximum): (f64, f64),
    (end, span): (f64, f64),
    color: Rgb,
    dot: f32,
) {
    let (Some(first), Some(last)) = (history.first(), history.last()) else {
        return;
    };
    if rect.w <= 2. || rect.h <= 2. {
        return;
    }
    let key = [
        first.time_millis ^ end.to_bits(),
        last.time_millis ^ span.to_bits().rotate_left(9),
        history.len() as u64,
        minimum.to_bits() ^ maximum.to_bits().rotate_left(17),
    ];
    let (width, height) = (rect.w, rect.h);
    let drawn = line(cache, rect, id, key, 1.5, || {
        let mut outline = Outline::new();
        let mut previous: Option<(f32, f32)> = None;
        let mut newest = None;
        for point in history
            .iter()
            .map(|sample| {
                sample.value.filter(|value| value.is_finite()).map(|value| {
                    (
                        1. + (width - 2.)
                            * (1. - (end - sample.time_millis as f64) / span).clamp(0., 1.) as f32,
                        1. + (height - 2.)
                            * (1. - ((value - minimum) / (maximum - minimum)).clamp(0., 1.) as f32),
                    )
                })
            })
            .chain(std::iter::once(None))
        {
            match (previous, point) {
                (None, Some((x, y))) => outline = outline.move_to(x, y),
                (Some(_), Some((x, y))) => outline = outline.line_to(x, y),
                (_, None) => {}
            }
            newest = previous;
            previous = point;
        }
        (None, outline, newest)
    });
    s.shape(rect, &drawn.stroke, ink(color));
    if let Some((x, y)) = drawn.dot {
        s.quad(
            Rect::new(rect.x + x - dot, rect.y + y - dot, dot * 2., dot * 2.),
            dot,
            ink(color),
        );
    }
}

/// Slanted lines over `rect`: a time nothing was recorded in. `id` names the place, so the drawing is kept while
/// its size is unchanged.
pub(super) fn hatch<A: Copy>(s: &mut Scene<A>, cache: &mut Cache, rect: Rect, id: u64, color: Rgb) {
    if rect.w < 1. || rect.h < 1. {
        return;
    }
    let (width, height) = (rect.w, rect.h);
    let drawn = line(cache, rect, id, [0; 4], 1., || {
        let mut outline = Outline::new();
        let mut start = -height;
        while start < width {
            outline = outline.move_to(start, height).line_to(start + height, 0.);
            start += 7.;
        }
        (None, outline, None)
    });
    s.clip(rect, |s| {
        s.opacity(0.07, |s| s.quad(rect, 0., ink(color)));
        s.opacity(0.4, |s| s.shape(rect, &drawn.stroke, ink(color)));
    });
}

/// A measure's last samples as a card: a rounded surface with `edge` around `ground` and the history line in
/// `color` across it. What it reads (a value, a name) is painted over it by whoever shows the card: the tile of a
/// pinned measurement, a card of the detached graphs, a cell of the process list.
#[allow(clippy::too_many_arguments)]
pub(super) fn card<A: Copy>(
    s: &mut Scene<A>,
    cache: &mut Cache,
    rect: Rect,
    radius: f32,
    (edge, ground): (Rgb, Rgb),
    id: u64,
    history: &[Sample],
    bounds: Option<(f64, f64)>,
    color: Rgb,
) {
    s.quad(rect, radius, ink(edge));
    let inner = rect.inset(1., 1.);
    s.quad(inner, (radius - 1.).max(0.), ink(ground));
    s.clip(inner, |s| {
        sparkline(s, cache, inner, id, history, bounds, color);
    });
}

/// The bounds of a history: `max` when the measure has one, else the highest sample, never below one.
pub(super) fn bounds(
    history: &[Sample],
    current: Option<f64>,
    max: Option<f64>,
) -> Option<(f64, f64)> {
    max.or_else(|| {
        history
            .iter()
            .filter_map(|sample| sample.value)
            .chain(current)
            .reduce(f64::max)
    })
    .map(|max| (0., max.max(1.)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(time_millis: u64, value: Option<f64>) -> Sample {
        Sample { time_millis, value }
    }

    #[test]
    fn the_newest_sample_is_at_the_right_edge_and_the_bounds_map_to_the_box() {
        let history = [
            sample(0, Some(0.)),
            sample(500, Some(50.)),
            sample(1000, Some(100.)),
        ];
        let points = points(&history, (0., 100.), 102., 24.);
        assert_eq!(points[0], Some((1., 22.)));
        assert_eq!(points[1], Some((51., 12.)));
        assert_eq!(points[2], Some((101., 2.)));
    }

    #[test]
    fn a_missing_sample_breaks_the_line() {
        let history = [sample(0, Some(1.)), sample(1, None), sample(2, Some(1.))];
        let points = points(&history, (0., 2.), 10., 10.);
        let (area, line) = outlines(&points, 10.);
        let moves = |outline: &Outline| {
            outline
                .segments()
                .iter()
                .filter(|segment| matches!(segment, xen::Segment::Move(..)))
                .count()
        };
        assert_eq!(moves(&line), 2);
        assert_eq!(moves(&area), 2);
    }
}
