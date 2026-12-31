//! Her before the ring, as on the first page of the site, but alive: the ring is filled as far as the processor is busy and
//! its heart beats once for every sample. On a phone she stands at the head of a page, before a ring that holds the memory
//! in use and the processor as two waters, each as high as it is used, and goes when the page is read on;
//! the ring alone marks a page that has nothing to show.
use super::{
    Action, Cx, glyph,
    paint::{Rgb, Text, ink, mixed},
    ui,
    water::{self, Water},
};
use crate::locale::{t, tr};
use heresia_core::performance::{Metric, Unit};
use std::{
    f32::consts::{PI, TAU},
    sync::LazyLock,
    time::{Duration, Instant},
};
use xen::{Description, Outline, Rect, Role, Shape, Stroke};

/// How tall she is with the bar of the page over her.
pub(super) const HEIGHT: f32 = 196.;
/// How long the ring takes to a new value, and its heart to beat.
const BEAT: Duration = Duration::from_millis(420);
/// The parts of the picture, measured on the board of the paintings (site/tools/make-art.py): one unit here is this many there.
const BOARD: f32 = 4.575;
/// From the middle of the ring to the corner of her picture, and the size of that.
const HER: Rect = Rect {
    x: -379. / BOARD,
    y: -318. / BOARD,
    w: 932. / BOARD,
    h: 675. / BOARD,
};
const RING: f32 = 98.;

/// A circle of radius 50 in a square of 104.
static CIRCLE: LazyLock<Shape> = LazyLock::new(|| {
    let mut outline = Outline::new().move_to(102., 52.);
    for step in 1..180 {
        let (sin, cos) = (step as f32 / 180. * TAU).sin_cos();
        outline = outline.line_to(52. + 50. * cos, 52. + 50. * sin);
    }
    Shape::builder(Rect::new(0., 0., 104., 104.))
        .stroke(&outline.close(), Stroke::round(1.3))
        .build()
});

/// One heartbeat, 40 wide and 40 tall around its line.
static PULSE: LazyLock<Shape> = LazyLock::new(|| {
    let mut outline = Outline::new().move_to(1., 20.);
    for (x, y) in [
        (9., 20.),
        (12., 15.),
        (15., 24.),
        (19., 2.),
        (24., 38.),
        (27., 14.),
        (30., 22.),
        (32., 20.),
        (39., 20.),
    ] {
        outline = outline.line_to(x, y);
    }
    Shape::builder(Rect::new(0., 0., 40., 40.))
        .stroke(&outline, Stroke::round(1.7))
        .build()
});

/// A blade of her sign, its long side at the left, in a box of 10 by 100 stretched to where it stands.
static BLADE: LazyLock<Shape> = LazyLock::new(|| {
    let outline = Outline::new()
        .move_to(0., 0.)
        .line_to(10., 9.)
        .line_to(10., 91.)
        .line_to(0., 100.)
        .close();
    Shape::builder(Rect::new(0., 0., 10., 100.))
        .fill(&outline, xen::Fill::NonZero)
        .build()
});

/// The same with its long side at the right.
static BLADE_RIGHT: LazyLock<Shape> = LazyLock::new(|| {
    let outline = Outline::new()
        .move_to(10., 0.)
        .line_to(0., 9.)
        .line_to(0., 91.)
        .line_to(10., 100.)
        .close();
    Shape::builder(Rect::new(0., 0., 10., 100.))
        .fill(&outline, xen::Fill::NonZero)
        .build()
});

/// A blade at the left of `rect`, for what is said on it.
pub(super) fn blade<A: Copy>(s: &mut xen::Scene<A>, rect: Rect, color: Rgb) {
    s.shape(rect, &BLADE, ink(color));
}

/// Two blades that hold a question between them, just inside the edges of its `card`. They are drawn from their middle
/// as the card comes in: `drawn` is 0 to 1.
pub(super) fn held<A: Copy>(s: &mut xen::Scene<A>, card: Rect, color: Rgb, drawn: f32) {
    let tall = (card.h - 24.).max(0.) * drawn.clamp(0., 1.);
    let top = card.y + (card.h - tall) / 2.;
    s.shape(Rect::new(card.x + 4., top, 5., tall), &BLADE, ink(color));
    let right = Rect::new(card.x + card.w - 9., top, 5., tall);
    s.shape(right, &BLADE_RIGHT, ink(color));
}

/// The ring between frames.
#[derive(Default)]
pub(super) struct State {
    /// The sample shown, since when, and what the ring showed before it.
    sample: u64,
    since: Option<Instant>,
    from: f32,
    to: f32,
    /// The memory and the processor as water in the ring of a phone.
    waters: [Water; 2],
    /// Read on: the page below has been moved up, and she has given it her place.
    gone: bool,
    leaving: ui::Presence,
    /// Where the choice of what the circle shows opens.
    pub(super) choice: [f32; 2],
}

impl State {
    /// How full the ring is and how strong its beat, both 0 to 1.
    fn follow(
        &mut self,
        cx_now: Instant,
        sample: u64,
        share: f32,
        still: bool,
    ) -> (f32, f32, bool) {
        let part = |state: &Self| {
            state.since.map_or(1., |since| {
                cx_now.saturating_duration_since(since).as_secs_f32() / BEAT.as_secs_f32()
            })
        };
        let level = |state: &Self, part: f32| {
            let eased = 1. - (1. - part.clamp(0., 1.)).powi(3);
            state.from + (state.to - state.from) * eased
        };
        if sample != self.sample {
            self.from = level(self, part(self));
            self.to = share;
            self.sample = sample;
            self.since = Some(cx_now);
        }
        let part = part(self);
        if still || part >= 1. {
            return (self.to, 0., false);
        }
        (level(self, part), (part * PI).sin(), true)
    }

    /// Whether she gives her place to the page, which is `offset` down in a list `extent` tall that has `room` with her there.
    /// She goes only for a list that is still longer than the screen without her, or she would come back at once.
    pub(super) fn read_on(&mut self, offset: f32, extent: f32, room: f32) {
        self.gone = if self.gone {
            offset > 0.5
        } else {
            offset > 12. && extent > room + HEIGHT
        };
    }

    /// How much of her place she takes in this frame, 0 to 1.
    pub(super) fn share(&mut self, scene: &mut xen::Scene<super::Action>, still: bool) -> f32 {
        1. - self.leaving.progress(scene, self.gone, still)
    }
}

/// Samples after which a processor that was never read is taken as one the system does not show, as Android without the
/// person's permission: the first sample has nothing to compare with on any system.
const PATIENCE: u64 = 3;

fn processor_hidden(snapshot: &heresia_core::Snapshot) -> bool {
    !snapshot.cpu_ready && snapshot.sequence >= PATIENCE && snapshot.memory_total > 0
}

fn memory_share(snapshot: &heresia_core::Snapshot) -> f32 {
    (snapshot.memory_used as f32 / snapshot.memory_total.max(1) as f32).clamp(0., 1.)
}

/// What one of the two waters of the circle shows.
struct Shown {
    /// How full it is, `None` where it was not read.
    share: Option<f32>,
    words: String,
}

/// How much of what there can be a measure shows: of its own limit, or of a hundred for a percentage.
pub(super) fn share_of(metric: &Metric) -> Option<f32> {
    let most = (metric.maximum.filter(|most| *most > 0.))
        .or((metric.unit == Unit::Percent).then_some(100.))?;
    Some((metric.value? / most).clamp(0., 1.) as f32)
}

/// Whether a measure has a limit, so that it can fill a circle.
pub(super) fn fills(metric: &Metric) -> bool {
    metric.unit == Unit::Percent || metric.maximum.is_some_and(|most| most > 0.)
}

/// A measure in a few words: a part of a whole beside the whole, anything else after the name of its device.
fn words_of(app: &crate::app::Workbench, metric: &Metric) -> String {
    let unit = app.config.performance.byte_unit;
    let value = metric.unit.format(metric.value, unit);
    match metric.maximum {
        Some(most) if metric.unit == Unit::Bytes => {
            format!("{value} / {}", metric.unit.format(Some(most), unit))
        }
        _ => {
            let catalog = app.performance_state.model.catalog();
            let device = (catalog.devices.iter()).find(|device| device.id == metric.device_id);
            let name = device.map_or(metric.name.as_str(), |device| device.name.as_str());
            // The value first: a long name is cut, never the number.
            format!("{value} · {}", tr(name))
        }
    }
}

/// What stands in the circle, in front and behind: what the person chose, or the processor and the memory.
fn shown(app: &crate::app::Workbench) -> [Option<Shown>; 2] {
    let chosen = |id: &Option<String>| {
        id.as_ref().map(|id| {
            let metric = app.performance_state.model.metric(id)?;
            Some(Shown {
                share: share_of(metric),
                words: words_of(app, metric),
            })
        })
    };
    let snapshot = &app.snapshot;
    let front = chosen(&app.config.circle_front).unwrap_or_else(|| {
        // Where the system shows nobody the processor there is only what stands behind it.
        (!processor_hidden(snapshot)).then(|| Shown {
            share: snapshot.cpu_ready.then(|| filled(snapshot)),
            words: if snapshot.cpu_ready {
                t!(
                    "CPU {cpu_percent}%",
                    cpu_percent = format_args!("{:.0}", snapshot.cpu_percent)
                )
            } else {
                t!("CPU —").to_owned()
            },
        })
    });
    let behind = chosen(&app.config.circle_behind).unwrap_or_else(|| {
        Some(Shown {
            share: Some(memory_share(snapshot)),
            words: format!(
                "{} / {}",
                crate::view::bytes(snapshot.memory_used),
                crate::view::bytes(snapshot.memory_total)
            ),
        })
    });
    [front, behind]
}

/// How full the ring is: the processor, or the memory where the processor is not shown.
fn filled(snapshot: &heresia_core::Snapshot) -> f32 {
    let share = if snapshot.cpu_ready {
        snapshot.cpu_percent / 100.
    } else if processor_hidden(snapshot) {
        memory_share(snapshot)
    } else {
        0.
    };
    share.clamp(0., 1.)
}

/// The ring around (`x`, `y`) with its heart at the left, filled as far as the processor is busy.
/// With a `floor` it holds the waters instead, which stand on it where the ring reaches lower.
/// Whether the ring goes to each new value at once, without a beat or a wave.
fn still(cx: &mut Cx) -> bool {
    ui::instant(cx.app) || !cx.ui.phone.lively(cx.s.now())
}

fn ring(cx: &mut Cx, x: f32, y: f32, radius: f32, faint: f32, floor: Option<f32>) {
    let theme = cx.t;
    let snapshot = &cx.app.snapshot;
    let [front, behind] = shown(cx.app);
    let share = (front.or(behind)).and_then(|one| one.share).unwrap_or(0.);
    let (sample, still) = (snapshot.sequence, still(cx));
    let (level, beat, moving) = cx.ui.hero.follow(cx.s.now(), sample, share, still);
    if moving {
        cx.s.request_frame_in(water::FRAME);
    }
    let side = radius * 104. / 50.;
    let square = Rect::new(x - side / 2., y - side / 2., side, side);
    cx.s.shape(
        square,
        &CIRCLE,
        ink(mixed(theme.accent, theme.background, faint)),
    );
    if let Some(floor) = floor {
        waters(cx, (x, y), radius, floor.min(y + radius));
        cx.s.shape(square, &CIRCLE, ink(theme.accent));
    } else {
        // From the heart, clockwise.
        cx.s.shape_arc(square, &CIRCLE, ink(theme.accent), 50., PI, level * TAU);
    }
    let wide = radius * 0.46;
    let tall = wide * (0.62 + 0.38 * beat);
    let heart = Rect::new(x - radius - wide / 2., y - tall / 2., wide, tall);
    // The ring is open where its heart is.
    cx.s.quad(
        Rect::new(x - radius - 3., y - tall / 3., 6., tall / 1.5),
        0.,
        ink(theme.background),
    );
    let bright: Rgb = mixed(theme.text, theme.accent, 0.55 * beat);
    cx.s.shape(heart, &PULSE, ink(bright));
}

/// The memory in use and before it the processor, as water in the ring: half used is half full. What the processor does
/// changes with every sample and keeps its water moving; a memory that stays as it is lies still.
fn waters(cx: &mut Cx, (x, y): (f32, f32), radius: f32, floor: f32) {
    /// A column of water is this wide.
    const COLUMN: f32 = 2.;
    let theme = cx.t;
    let (still, now) = (still(cx), cx.s.now());
    // Under a finger the page moves, and nobody looks at the water.
    let held = cx.ui.phone.held();
    let [front, behind] = shown(cx.app).map(|one| one.map(|one| one.share.unwrap_or(0.)));
    let wide = 2. * radius;
    let tall = floor - (y - radius);
    let levels = [behind, front];
    let mut moving = false;
    for ((water, level), strength) in cx.ui.hero.waters.iter_mut().zip(levels).zip([0.26, 0.5]) {
        let Some(level) = level else {
            continue;
        };
        water.fill(level);
        if still {
            water.rest();
        } else if held {
            water.hold();
        } else {
            moving |= water.flow(now);
        }
        let body = ink(mixed(theme.accent, theme.background, strength));
        let crest = ink(mixed(theme.accent, theme.background, strength + 0.3));
        // The level is a part of the height there is; waves and drops are measured by the width.
        let surface =
            |at: f32| floor - tall * water.level() - wide * (water.surface(at) - water.level());
        for column in 0..(wide / COLUMN) as usize {
            let across = (column as f32 + 0.5) * COLUMN - radius;
            let half = (radius * radius - across * across).max(0.).sqrt();
            let (roof, bottom) = (y - half, (y + half).min(floor));
            let at = (column as f32 + 0.5) * COLUMN / wide;
            let top = surface(at).max(roof);
            if top >= bottom {
                continue;
            }
            let left = x + across - COLUMN / 2.;
            cx.s.quad(Rect::new(left, top, COLUMN + 0.3, bottom - top), 0., body);
            if top > roof {
                // As thick as the surface is steep, or it would break into steps.
                let next = surface(at + COLUMN / wide);
                let line = ((next - top).abs() + 1.4).min(bottom - top);
                let from = top.min(next).max(roof);
                cx.s.quad(Rect::new(left, from, COLUMN + 0.3, line), 0., crest);
            }
        }
        for drop in &water.drops {
            let across = (drop.x - 0.5) * wide;
            let up = floor - tall * water.level() - wide * (drop.y - water.level());
            let size = 2.6;
            if across.hypot(up - y) < radius - size && up < floor {
                cx.s.quad(
                    Rect::new(x + across - size / 2., up - size / 2., size, size),
                    size / 2.,
                    crest,
                );
            }
        }
    }
    if moving {
        cx.s.request_frame_in(water::FRAME);
    }
}

/// She before the ring whose middle is at (`x`, `y`), and nothing of it outside `area`.
fn figure(cx: &mut Cx, area: Rect, (x, y): (f32, f32), water: bool) {
    cx.s.clip(area, |s| {
        let mut cx = Cx {
            s,
            app: cx.app,
            ui: cx.ui,
            t: cx.t,
            f: cx.f,
            kit: cx.kit,
        };
        let floor = water.then_some(area.y + area.h);
        ring(&mut cx, x, y, RING, 0.3, floor);
        if let Some(her) = glyph::her() {
            let at = Rect::new(x + HER.x, y + HER.y, HER.w, HER.h);
            xen::Element::paint(&her, cx.s, at);
        }
    });
}

/// The head of the page `title` in `area`: she and the ring at the right, at the left the name and what is true now.
pub(super) fn paint(cx: &mut Cx, area: Rect, title: &str) {
    let theme = cx.t;
    figure(
        cx,
        area,
        (area.x + area.w - 112., area.y + HEIGHT - 78.),
        true,
    );
    let left = area.x + 16.;
    let name = Rect::new(left, area.y + 60., 190., 36.);
    cx.s.describe(Description::new(Role::Text, name).name(title), |s| {
        // Clear of the ring, however long the name is.
        let room = area.x + area.w - 112. - RING - left - 10.;
        let wide = Text::new(title, 27., theme.text).title().width(cx.f);
        let size = 27. * (room / wide.max(1.)).clamp(0.6, 1.);
        Text::new(title, size, theme.text)
            .title()
            .paint(s, cx.f, name);
    });
    let words = Rect::new(left - 6., name.y + name.h, 164., 48.);
    let middle = (area.x + area.w - 112., area.y + HEIGHT - 78.);
    choice(cx, middle, area, words);
    // Clear of the heart at the left of the ring.
    let room = (area.w - 112. - RING - 24. - 16.).clamp(100., 150.);
    // What stands in front comes first and in its colour.
    let lines = shown(cx.app).into_iter().flatten().enumerate();
    for (index, one) in lines {
        let color = if index == 0 {
            theme.accent
        } else {
            theme.muted
        };
        let line = Rect::new(left, name.y + name.h + 6. + 19. * index as f32, room, 17.);
        cx.s.describe(Description::new(Role::Text, line).name(&one.words), |s| {
            Text::new(&one.words, 13., color).paint(s, cx.f, line);
        });
    }
}

/// Pressed, the circle and the words about it open the choice of what it shows.
fn choice(cx: &mut Cx, (x, y): (f32, f32), area: Rect, words: Rect) {
    let target = Action::Phone(super::phone::Act::Circle);
    cx.ui.hero.choice = [words.x, words.y + words.h];
    let top = (y - RING).max(area.y);
    let circle = Rect::new(x - RING, top, 2. * RING, area.y + area.h - top);
    let name = t!("What the circle shows");
    cx.s.describe(
        Description::new(Role::Button, words)
            .target(target)
            .name(name),
        |s| {
            s.hit(circle, target);
            s.hit(words, target);
        },
    );
}

/// How tall she is in a window, with the words under her.
pub(super) const HEAD: f32 = HEIGHT + 30.;

/// She at the head of a column of a window, with what the circle shows in a line under her.
pub(super) fn head(cx: &mut Cx, area: Rect) {
    let theme = cx.t;
    let place = Rect::new(area.x, area.y, area.w, HEIGHT);
    let middle = (area.x + area.w - 122., area.y + HEIGHT - 78.);
    figure(cx, place, middle, true);
    let line = Rect::new(area.x, area.y + HEIGHT + 4., area.w, 20.);
    choice(cx, middle, place, line);
    let mut x = line.x;
    for (index, one) in shown(cx.app).into_iter().flatten().enumerate() {
        let color = if index == 0 {
            theme.accent
        } else {
            theme.muted
        };
        let text = Text::new(&one.words, 14., color);
        let width = text.width(cx.f).min((line.x + line.w - x).max(0.));
        let at = Rect::new(x, line.y, width + 1., line.h);
        cx.s.describe(Description::new(Role::Text, at).name(&one.words), |s| {
            text.paint(s, cx.f, at);
        });
        x += width + 18.;
    }
}

/// The ring alone above the middle of `area`, for a page with nothing to show. How far down it reaches from there.
pub(super) fn emblem(cx: &mut Cx, area: Rect, bottom: f32) {
    let radius = 34.;
    if bottom - area.y > 3. * radius {
        ring(
            cx,
            area.x + area.w / 2.,
            bottom - radius - 6.,
            radius,
            0.3,
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{BEAT, HEIGHT, State, filled};
    use std::time::Instant;

    #[test]
    fn the_ring_goes_to_each_new_value_beats_once_and_rests() {
        let (mut state, start) = (State::default(), Instant::now());
        assert_eq!(state.follow(start, 1, 0.5, false).0, 0.);
        let (level, beat, moving) = state.follow(start + BEAT / 2, 1, 0.5, false);
        assert!(level > 0.3 && level < 0.5 && beat > 0.9 && moving);
        assert_eq!(state.follow(start + BEAT, 1, 0.5, false), (0.5, 0., false));
        // Without motion the value is there at once.
        assert_eq!(state.follow(start + BEAT, 2, 0.8, true), (0.8, 0., false));
    }

    #[test]
    fn she_goes_only_for_a_list_that_stays_long_without_her() {
        let mut state = State::default();
        state.read_on(40., 500., 480.);
        assert!(!state.gone, "the list would fit and bring her back");
        state.read_on(40., 480. + HEIGHT + 1., 480.);
        assert!(state.gone);
        state.read_on(3., 900., 480. + HEIGHT);
        assert!(state.gone, "not before the top is reached again");
        state.read_on(0., 900., 480. + HEIGHT);
        assert!(!state.gone);
    }

    #[test]
    fn a_processor_the_system_does_not_show_gives_the_ring_to_the_memory() {
        let mut snapshot = crate::view::synthetic(1);
        (snapshot.memory_used, snapshot.memory_total) = (3, 4);
        (snapshot.cpu_ready, snapshot.cpu_percent) = (true, 50.);
        snapshot.sequence = 9;
        assert_eq!(filled(&snapshot), 0.5);
        snapshot.cpu_ready = false;
        assert_eq!(filled(&snapshot), 0.75);
        snapshot.sequence = 1;
        assert_eq!(filled(&snapshot), 0., "not yet compared");
    }
}
