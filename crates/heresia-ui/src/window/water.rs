//! Water in a vessel that is filled to a new height now and then. It is simulated, not drawn as a wave that repeats: the
//! surface is a row of points with a speed each, which pull at their neighbours, run against the walls and come back,
//! and come to rest. How hard it is thrown about grows exponentially with how much is poured in at once: a tenth more
//! hardly moves it, most of the vessel at once is a flood that throws drops. At rest it is flat, and asks for no frames.
//!
//! Lengths are parts of the width of the vessel, as heights are, and up is positive.
use std::time::{Duration, Instant};

/// The points of the surface, wall to wall.
pub(super) const POINTS: usize = 56;
/// How fast a wave runs, in vessels a second: from wall to wall and back in a little over a second.
const RUNS: f32 = 1.75;
/// How much of its speed the surface loses in a second.
const TIRES: f32 = 3.;
/// The whole of the water goes to its new height as on a spring that swings over once.
const PULL: f32 = 60.;
const HOLDS: f32 = 10.;
const GRAVITY: f32 = 2.6;
const STEP: f32 = 1. / 240.;
/// No more than this is caught up with at once: water nobody saw is not worth it.
const LONGEST: f32 = 0.1;
const DROPS: usize = 14;
/// The least change that moves it. Handing a frame to the graphics is what an animation costs, whatever is in it: a
/// processor that only trembles must not keep the water moving.
const LEAST: f32 = 0.04;
/// Less than this of the width nobody sees: half a pixel of a phone's ring.
const SEEN: f32 = 0.0025;

#[derive(Clone, Copy, Debug)]
pub(super) struct Drop {
    pub x: f32,
    pub y: f32,
    speed: (f32, f32),
}

#[derive(Debug)]
pub(super) struct Water {
    level: f32,
    rises: f32,
    target: f32,
    /// Of each point, from the level, and its speed.
    height: [f32; POINTS],
    speed: [f32; POINTS],
    pub drops: Vec<Drop>,
    seen: Option<Instant>,
    /// Makes no two floods alike.
    chance: u32,
}

impl Default for Water {
    fn default() -> Self {
        Self {
            level: 0.,
            rises: 0.,
            target: 0.,
            height: [0.; POINTS],
            speed: [0.; POINTS],
            drops: Vec::new(),
            seen: None,
            chance: 0x9e37_79b9,
        }
    }
}

/// How high the waves of a change by `part` of the vessel go.
fn force(part: f32) -> f32 {
    0.0075 * ((4.4 * part.abs()).exp() - 1.)
}

impl Water {
    fn chance(&mut self) -> f32 {
        self.chance ^= self.chance << 13;
        self.chance ^= self.chance >> 17;
        self.chance ^= self.chance << 5;
        (self.chance >> 8) as f32 / (1 << 24) as f32
    }

    /// Fill it to `level`, 0 to 1. What comes in comes in at the left wall.
    pub fn fill(&mut self, level: f32) {
        let more = level - self.target;
        // So little nobody sees, and every measurement is a little off the one before: it would never come to rest. It
        // is not forgotten, but waits until there is more of it.
        if more.abs() < LEAST {
            return;
        }
        self.target = level;
        let force = force(more);
        // The speed that takes a wave as high as that: the whole of it leans, and a heap runs from where it came in.
        let (lean, heap) = (force * RUNS * 3., force * RUNS * 9.);
        let place = 0.08 + 0.2 * self.chance();
        let second = 0.35 + 0.5 * self.chance();
        for (index, speed) in self.speed.iter_mut().enumerate() {
            let x = index as f32 / (POINTS - 1) as f32;
            let near = |at: f32, wide: f32| (-((x - at) / wide).powi(2)).exp();
            *speed += more.signum()
                * (lean * (std::f32::consts::PI * x).cos() + heap * near(place, 0.07)
                    - heap * 0.55 * near(second, 0.11));
        }
        // Only a flood is strong enough to throw some of it out.
        let thrown = ((force - 0.022) * 130.).clamp(0., DROPS as f32) as usize;
        for _ in 0..if more > 0. { thrown } else { 0 } {
            let x = place + 0.3 * (self.chance() - 0.3);
            let up = 0.75 + (force * 5.).min(1.) * self.chance();
            let speed = (0.7 * (self.chance() - 0.35), up);
            if self.drops.len() < DROPS {
                self.drops.push(Drop {
                    x: x.clamp(0.02, 0.98),
                    y: self.level,
                    speed,
                });
            }
        }
    }

    /// Let the time pass until `now`; whether anything still moves.
    pub fn flow(&mut self, now: Instant) -> bool {
        let passed = self
            .seen
            .replace(now)
            .map_or(0., |seen| now.saturating_duration_since(seen).as_secs_f32())
            .min(LONGEST);
        for _ in 0..(passed / STEP).round() as usize {
            self.step();
        }
        let moves = (self.target - self.level).abs() > SEEN
            || self.rises.abs() > 8. * SEEN
            || !self.drops.is_empty()
            || (self.height.iter().zip(&self.speed))
                .any(|(height, speed)| height.abs() > SEEN || speed.abs() > 8. * SEEN);
        if !moves {
            self.rest();
        }
        moves
    }

    /// Let it stand as it is: the time until it flows again does not count.
    pub fn hold(&mut self) {
        self.seen = None;
    }

    /// Everything where it would come to rest.
    pub fn rest(&mut self) {
        self.level = self.target;
        self.rises = 0.;
        self.height = [0.; POINTS];
        self.speed = [0.; POINTS];
        self.drops.clear();
        self.seen = None;
    }

    fn step(&mut self) {
        self.rises += (PULL * (self.target - self.level) - HOLDS * self.rises) * STEP;
        self.level += self.rises * STEP;
        let pull = (RUNS * (POINTS - 1) as f32).powi(2);
        for index in 0..POINTS {
            let here = self.height[index];
            // A wall gives back what runs against it.
            let left = self.height[index.saturating_sub(1)];
            let right = self.height[(index + 1).min(POINTS - 1)];
            self.speed[index] +=
                (pull * (left + right - 2. * here) - TIRES * self.speed[index]) * STEP;
        }
        for (height, speed) in self.height.iter_mut().zip(&self.speed) {
            *height += speed * STEP;
        }
        // Waves neither add water nor take any away.
        let mean = |of: &[f32; POINTS]| of.iter().sum::<f32>() / POINTS as f32;
        let (more, faster) = (mean(&self.height), mean(&self.speed));
        for (height, speed) in self.height.iter_mut().zip(&mut self.speed) {
            *height -= more;
            *speed -= faster;
        }
        let mut drops = std::mem::take(&mut self.drops);
        drops.retain_mut(|drop| {
            drop.speed.1 -= GRAVITY * STEP;
            drop.x += drop.speed.0 * STEP;
            drop.y += drop.speed.1 * STEP;
            let falls_in = drop.speed.1 < 0. && drop.y <= self.surface(drop.x);
            if falls_in {
                let at = (drop.x.clamp(0., 1.) * (POINTS - 1) as f32) as usize;
                self.speed[at] -= 0.25;
            }
            !falls_in && (0. ..=1.).contains(&drop.x)
        });
        self.drops = drops;
    }

    /// How full the vessel is, without the waves.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// How high the water stands at `x`, from the left wall at 0 to the right one at 1.
    pub fn surface(&self, x: f32) -> f32 {
        let place = x.clamp(0., 1.) * (POINTS - 1) as f32;
        let index = (place as usize).min(POINTS - 2);
        let part = place - index as f32;
        self.level + self.height[index] * (1. - part) + self.height[index + 1] * part
    }
}

/// How soon what moves around her is drawn again. Water and heart have the same, so that one frame shows both.
pub(super) const FRAME: Duration = Duration::from_millis(40);

#[cfg(test)]
mod tests {
    use super::*;

    /// The highest wave after filling from `from` to `to`, whether drops flew, and the seconds until it was at rest.
    fn poured(from: f32, to: f32) -> (f32, bool, f32) {
        let mut water = Water::default();
        water.fill(from);
        water.rest();
        let start = Instant::now();
        water.flow(start);
        water.fill(to);
        let flew = !water.drops.is_empty();
        let mut highest = 0_f32;
        for frame in 1..2000 {
            let seconds = frame as f32 / 60.;
            let moves = water.flow(start + Duration::from_secs_f32(seconds));
            let mean = water.height.iter().sum::<f32>() / POINTS as f32;
            assert!(mean.abs() < 0.0001, "the waves keep the amount of water");
            for height in water.height {
                assert!(height.is_finite());
                highest = highest.max(height.abs());
            }
            if !moves {
                assert_eq!(water.surface(0.3), to);
                return (highest, flew, seconds);
            }
        }
        panic!("the water never came to rest");
    }

    #[test]
    fn a_flood_throws_the_water_about_far_more_than_its_share() {
        let (little, dropped, soon) = poured(0.2, 0.3);
        let (flood, flew, later) = poured(0.01, 0.7);
        // Seven times as much water.
        assert!(flood > 14. * little, "{little} and {flood}");
        assert!(little > 0.002 && flood < 0.6, "{little} and {flood}");
        assert!(flew && !dropped);
        assert!(
            soon < 1.6 && soon < later && later < 4.,
            "{soon} and {later}"
        );
        let (falling, flew, _) = poured(0.7, 0.01);
        assert!(falling > 14. * little && !flew);
    }
}
