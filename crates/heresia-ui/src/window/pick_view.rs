//! What the window shows from the moment a window is to be picked (`crate::app::window_target`): that the screen is a
//! target, what to press, how long that is waited for, and how to call it off. It covers the whole window, so that
//! nobody has to guess whether a press is still an ordinary one.
//!
//! Where a press goes to the window that is pressed, this one gets the presses on itself: they call the pick off. Where
//! the desktop takes the press, wherever it is, this window hears nothing of it and offers no button for it.
use super::{
    Action, Cx, Window,
    glyph::Glyph,
    paint::{Text, ink, tone},
    ui,
};
use crate::app::{
    Workbench,
    window_target::{State, Target},
};
use crate::locale::t;
use heresia_core::window_target::{LIMIT, Purpose, Reach};
use std::time::{Duration, Instant};
use xen::{Cursor, Event, Rect};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    Shade,
    Card,
    Cancel,
}

/// What the view keeps between frames.
#[derive(Default)]
pub(super) struct View {
    presence: ui::Presence,
}

/// Whether a window is being picked, which is all the window shows then.
pub(super) fn showing(app: &Workbench) -> bool {
    app.window_target.picking.is_some()
}

/// Whether a press on this window reaches it, and calls the pick off.
fn heard(reach: Reach) -> bool {
    matches!(reach, Reach::Focus | Reach::X11)
}

/// What to press, and what comes of it. `reach` is `None` until the desktop said which windows a press can name.
fn words(purpose: Purpose, reach: Option<Reach>) -> (&'static str, String) {
    let title = match (purpose, reach) {
        (Purpose::Identify, Some(Reach::X11)) => t!("Click the window of an X11 program"),
        (Purpose::Identify, _) => t!("Click the window to identify"),
        (Purpose::End, Some(Reach::X11)) => t!("Click the X11 window to end"),
        (Purpose::End, _) => t!("Click the window to end"),
    };
    let before = match reach {
        None => {
            return (
                title,
                t!("Asking the desktop which windows it can name…").into(),
            );
        }
        Some(Reach::Desktop) => "",
        Some(Reach::Focus) => t!("It comes forward. "),
        Some(Reach::X11) => t!("This desktop keeps its other windows to itself. "),
    };
    let after = match purpose {
        Purpose::Identify => t!("Its process is named here and shown in Apps."),
        Purpose::End => t!("Heresia asks before its process is ended."),
    };
    (title, format!("{before}{after}"))
}

/// How long a press is still waited for, in whole seconds begun, and until the next of them ends.
fn left(target: Target, now: Instant) -> (u64, Duration) {
    let left = LIMIT.saturating_sub(now.saturating_duration_since(target.since));
    let whole = Duration::from_secs(left.as_secs());
    match left.saturating_sub(whole) {
        Duration::ZERO => (left.as_secs(), Duration::from_secs(1)),
        part => (left.as_secs() + 1, part),
    }
}

const WIDTH: f32 = 400.;
const PADDING: f32 = 22.;
const MARK: f32 = 52.;
const GAP: f32 = 12.;
const FOOT: f32 = 18.;
const BAR: f32 = 3.;
const BUTTON: f32 = 32.;

pub(super) fn paint(cx: &mut Cx, window: Rect) {
    let State {
        picking, target, ..
    } = &cx.app.window_target;
    let (picking, target) = (*picking, *target);
    let instant = ui::instant(cx.app);
    let shown = picking.is_some();
    let progress = cx.ui.pick.presence.progress(cx.s, shown, instant);
    let Some(purpose) = picking else {
        return;
    };
    let theme = cx.t;
    let color = match purpose {
        Purpose::Identify => theme.accent,
        Purpose::End => tone(theme, heresia_api::api::Tone::Bad),
    };
    let reach = target.map(|target| target.reach);
    let (title, detail) = words(purpose, reach);
    let seconds = target.map(|target| {
        let (seconds, next) = left(target, cx.s.now());
        if seconds > 0 {
            cx.s.request_frame_in(next);
        }
        seconds
    });
    let heard = reach.is_none_or(heard);
    let foot = match seconds {
        None => String::new(),
        Some(seconds) if heard => t!("{seconds} s left", seconds = seconds),
        Some(seconds) => t!(
            "Right click or Esc cancels · {seconds} s left",
            seconds = seconds
        ),
    };
    let width = WIDTH.min(window.w - 24.);
    let inner_w = width - 2. * PADDING;
    let faces = cx.f;
    let title_text = Text::new(title, 21., theme.text).title().wrapped().center();
    let title_h = title_text.height(faces, inner_w);
    let detail_text = Text::new(&detail, 14., theme.muted).wrapped().center();
    let detail_h = detail_text.height(faces, inner_w);
    let button_h = if heard { GAP + BUTTON } else { 0. };
    let height =
        2. * PADDING + MARK + GAP + title_h + 6. + detail_h + GAP + BAR + 6. + FOOT + button_h;
    ui::modal(
        cx,
        window,
        (Action::Pick(Act::Shade), Action::Pick(Act::Card)),
        title,
        (width, height),
        progress,
        |cx, card| {
            cx.s.cursor(window, Cursor::Crosshair);
            super::hero::held(cx.s, card, color, progress);
            let inner = card.inset(PADDING, PADDING);
            let row = |y: f32, h: f32| Rect::new(inner.x, y, inner.w, h);
            let mark = Rect::new(inner.x + (inner.w - MARK) / 2., inner.y, MARK, MARK);
            let ground = super::paint::mixed(color, theme.panel, 0.18);
            cx.s.quad(mark, MARK / 2., ink(ground));
            Glyph::Target.paint(cx.s, mark.inset(13., 13.), theme, color, ground);
            let mut y = mark.y + mark.h + GAP;
            title_text.paint(cx.s, faces, row(y, title_h));
            y += title_h + 6.;
            detail_text.paint(cx.s, faces, row(y, detail_h));
            y += detail_h + GAP;
            // What is left of the time, so that the mode is seen to go on and to end.
            let track = row(y, BAR);
            let rest = seconds.map_or(1., |seconds| seconds as f32 / LIMIT.as_secs() as f32);
            cx.s.quad(track, BAR / 2., ink(theme.muted_at(50, theme.panel)));
            let rest = Rect::new(track.x, track.y, track.w * rest.min(1.), track.h);
            cx.s.quad(rest, BAR / 2., ink(color));
            y += BAR + 6.;
            Text::new(&foot, 12., theme.muted)
                .center()
                .paint(cx.s, faces, row(y, FOOT));
            if heard {
                let button = Rect::new(inner.x, y + FOOT + GAP, inner.w, BUTTON);
                let act = Action::Pick(Act::Cancel);
                ui::action_button(cx, act, button, t!("Cancel (Esc)"), true, false);
            }
        },
    );
}

pub(super) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match (act, event) {
        (Act::Shade | Act::Cancel, Event::Press) => {
            window.app.give_up_window();
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_left_counts_down_in_whole_seconds_and_says_when_the_next_one_ends() {
        let since = Instant::now();
        let target = Target {
            purpose: Purpose::Identify,
            reach: Reach::Focus,
            since,
        };
        let at = |millis| left(target, since + Duration::from_millis(millis));
        assert_eq!(at(0), (30, Duration::from_secs(1)));
        assert_eq!(at(400), (30, Duration::from_millis(600)));
        assert_eq!(at(1000), (29, Duration::from_secs(1)));
        assert_eq!(at(29_900), (1, Duration::from_millis(100)));
        assert_eq!(at(30_000).0, 0);
        assert_eq!(at(90_000).0, 0, "a pick that ends late");
    }

    #[test]
    fn only_a_press_this_window_hears_can_call_the_pick_off_here() {
        assert!(heard(Reach::Focus) && heard(Reach::X11));
        assert!(!heard(Reach::Desktop), "the desktop takes the press");
    }
}
