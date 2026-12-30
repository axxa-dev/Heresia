//! Where this window stands on the desktop, for what is carried to it from outside: a graph widget that is a window of
//! the desktop's own knows only the desktop's coordinates.
//!
//! X11, Windows and macOS tell a window where it is. A Wayland desktop does not, and is asked by the way Heresia finds
//! windows on it (`heresia_core::window_target::standing`). Where nobody says, nothing can be carried in from outside,
//! and the button of the widget's strip does the same.
//!
//! The same answer says what lies over this window while the person works in another one: what is carried from outside
//! can only be let go where this window is seen.
use heresia_core::window_target::{Place, Standing, standing};
use std::{
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::{Duration, Instant},
};
use xen::WindowState;

/// How long an answer of the desktop is good for. A window is moved while the person holds it, not while they hold
/// something else.
const AGAIN: Duration = Duration::from_secs(2);
/// The same for what lies over this window, while something is carried to it.
const AGAIN_CARRIED: Duration = Duration::from_millis(300);

#[derive(Default)]
pub(super) struct State {
    /// The corner of the window as its own state says it, in the desktop's logical units.
    told: Option<(f32, f32)>,
    /// The window's size in the same units.
    size: (f32, f32),
    asked: Option<Receiver<Option<Standing>>>,
    when: Option<Instant>,
    found: Option<(f32, f32)>,
    /// The windows over this one, in the desktop's logical units, and when the desktop said so.
    over: Option<(Instant, Vec<Place>)>,
}

impl State {
    pub(super) fn window_changed(&mut self, state: &WindowState) {
        self.size = state.size;
        self.told = state
            .position
            .map(|(x, y)| (x as f32 / state.scale, y as f32 / state.scale));
    }

    /// The window's corner on the desktop, if somebody said it.
    pub(super) fn corner(&self) -> Option<(f32, f32)> {
        self.told.or(self.found)
    }

    /// Whether this window is seen at a point of the desktop, given in its logical units, while another one has the
    /// keyboard: `false` where one lies over it there, and where nobody says.
    pub(super) fn seen_at(&self, now: Instant, (x, y): (f32, f32)) -> bool {
        self.over.as_ref().is_some_and(|(said, over)| {
            now.saturating_duration_since(*said) < AGAIN
                && !over.iter().any(|place| place.holds(x.into(), y.into()))
        })
    }

    /// Whether the desktop was asked and has not answered yet.
    pub(super) fn asking(&self) -> bool {
        self.asked.is_some()
    }

    /// Asks the desktop again when its last answer is old, on a thread of its own: `wake` is called when it answered.
    /// `carried` is whether something is carried to this window from outside.
    pub(super) fn look(&mut self, now: Instant, carried: bool, wake: Arc<dyn Fn() + Send + Sync>) {
        match self.asked.as_ref().map(Receiver::try_recv) {
            Some(Err(TryRecvError::Empty)) => return,
            Some(Ok(answer)) => {
                self.asked = None;
                self.take(now, answer);
            }
            Some(Err(TryRecvError::Disconnected)) => self.asked = None,
            None => {}
        }
        let good_for = if carried { AGAIN_CARRIED } else { AGAIN };
        let old = self
            .when
            .is_none_or(|when| now.saturating_duration_since(when) >= good_for);
        if self.told.is_some() || !old {
            return;
        }
        self.when = Some(now);
        let (answer, asked) = channel();
        let started = std::thread::Builder::new()
            .name("heresia-whereabouts".into())
            .spawn(move || {
                let _ = answer.send(standing());
                wake();
            });
        self.asked = started.is_ok().then_some(asked);
    }

    /// What the desktop said. Where it does not say where this window stands, where it stood last is still the best
    /// there is.
    fn take(&mut self, now: Instant, answer: Option<Standing>) {
        let Some(Standing { own, over }) = answer else {
            self.over = None;
            return;
        };
        if let Some(own) = own {
            self.found = Some(self.corner_of(own));
        }
        self.over = Some((now, over));
    }

    /// The corner of the window's content in a place of the desktop's: one that counts a shadow around the window is
    /// larger by it on every side.
    fn corner_of(&self, place: Place) -> (f32, f32) {
        let shadow = |whole: f64, own: f32| ((whole as f32 - own) / 2.).max(0.);
        (
            place.x as f32 + shadow(place.width, self.size.0),
            place.y as f32 + shadow(place.height, self.size.1),
        )
    }

    /// The window stands here, for a test: no desktop is asked.
    #[cfg(test)]
    pub(super) fn stand_at(&mut self, corner: (f32, f32)) {
        self.told = Some(corner);
    }

    /// These windows lie over it from `now` on, for a test.
    #[cfg(test)]
    pub(super) fn lie_over(&mut self, now: Instant, over: Vec<Place>) {
        self.over = Some((now, over));
    }

    /// The desktop is asked, and answers when the test does.
    #[cfg(test)]
    pub(super) fn ask(&mut self, now: Instant) -> std::sync::mpsc::Sender<Option<Standing>> {
        let (answer, asked) = channel();
        (self.asked, self.when, self.over) = (Some(asked), Some(now), None);
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_told_where_it_is_asks_nobody_and_says_it_in_the_desktop_s_units() {
        let mut state = State::default();
        let mut window = WindowState::new((900., 600.), 2.);
        window.position = Some((300, 100));
        state.window_changed(&window);
        assert_eq!(state.corner(), Some((150., 50.)));
        state.look(Instant::now(), true, Arc::new(|| panic!("asked")));
        assert!(state.asked.is_none());
    }

    #[test]
    fn a_shadow_the_desktop_counts_is_not_the_window() {
        let mut state = State::default();
        state.window_changed(&WindowState::new((900., 600.), 1.));
        let place = |x, y, width, height| Place::new(x, y, width, height).unwrap();
        assert_eq!(state.corner_of(place(40., 30., 900., 600.)), (40., 30.));
        assert_eq!(state.corner_of(place(40., 30., 940., 640.)), (60., 50.));
        assert_eq!(state.corner(), None, "nobody has said it yet");
    }

    #[test]
    fn behind_another_window_it_is_seen_beside_that_one_and_where_nobody_says_not_at_all() {
        let mut state = State::default();
        state.window_changed(&WindowState::new((900., 600.), 1.));
        let place = |x, y, width, height| Place::new(x, y, width, height).unwrap();
        let now = Instant::now();
        assert!(!state.seen_at(now, (1000., 300.)), "nobody has said it yet");
        state.take(
            now,
            Some(Standing {
                own: Some(place(500., 100., 900., 600.)),
                over: Vec::new(),
            }),
        );
        assert!(state.seen_at(now, (1000., 300.)));
        // The person works in a window over its left half: that is all the shell says, and where it stood holds.
        let answer = Standing {
            own: None,
            over: vec![place(100., 50., 800., 700.)],
        };
        state.take(now, Some(answer));
        assert_eq!(state.corner(), Some((500., 100.)));
        assert!(!state.seen_at(now, (700., 300.)));
        assert!(state.seen_at(now, (1390., 300.)));
        // What was said a while ago says nothing of now, and a desktop that says nothing any more even less.
        assert!(!state.seen_at(now + AGAIN, (1390., 300.)));
        state.take(now, None);
        assert!(!state.seen_at(now, (1390., 300.)));
        assert_eq!(state.corner(), Some((500., 100.)));
    }
}
