//! The application's install consent; package text cannot create or activate controls.
//!
//! A package from outside a verified store first shows a warning that must be read to its end and agreed to by
//! holding a button for [`HOLD`]; then its licence, then its notice, accepted with a press. Moving the pointer away,
//! letting go early, or the window losing the keyboard disarms the hold.
use super::super::{
    Action, Cx, Window, flow,
    paint::{Text, ink, mixed},
    settings_view::rows::{Button, Card, Ink},
};
use std::time::{Duration, Instant};
use xen::{Description, DragPhase, Event, KeyValue, Keystroke, Rect, Role};

const HOLD: Duration = Duration::from_millis(2_500);
const WARNING: &str = "This package did not come through a verified store. Its author and contents have not been reviewed. Install only if you trust the source. Installing records your acceptance of the license and notice for these exact files. It does not grant permissions or start the plugin. You review its permissions separately.";
const TEXT_HEIGHT: f32 = 176.;
const HOLD_SIZE: (f32, f32) = (184., 34.);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::window) enum Act {
    Text,
    TextBar,
    Hold,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
enum Step {
    #[default]
    Warning,
    License,
    Notice,
}

/// A hold of the agree button: when it began and where the pointer took it, `None` from the keyboard.
#[derive(Clone, Copy)]
struct Hold {
    started: Instant,
    origin: Option<(f32, f32)>,
}

/// The consent being given, kept for the ticket it belongs to.
#[derive(Default)]
pub(in crate::window) struct State {
    ticket: Option<u64>,
    step: Step,
    text: flow::Page,
    hold: Option<Hold>,
    /// The warning has been scrolled to its end.
    read: bool,
}

impl State {
    /// The window lost the keyboard: a hold in progress no longer counts.
    pub(in crate::window) fn disarm(&mut self) {
        self.hold = None;
    }
}

/// What is offered for consent.
pub(super) struct Offer {
    pub ticket: u64,
    pub digest: String,
    pub title: String,
    pub license: String,
    pub notice: String,
    pub verified_store: bool,
}

fn act(act: Act) -> Action {
    Action::Catalog(act)
}

pub(super) fn card(cx: &mut Cx, offer: Offer) -> Card {
    let state = &mut cx.ui.catalog;
    if state.ticket != Some(offer.ticket) {
        *state = State {
            ticket: Some(offer.ticket),
            step: if offer.verified_store {
                Step::License
            } else {
                Step::Warning
            },
            ..State::default()
        };
    }
    let step = state.step;
    let (title, position) = match step {
        Step::Warning => ("Install notice · package outside the store", 1),
        Step::License => ("License", 2),
        Step::Notice => ("Package notice", 3),
    };
    let (position, steps) = if offer.verified_store {
        (position - 1, 2)
    } else {
        (position, 3)
    };
    let text = match step {
        Step::Warning => WARNING.to_owned(),
        Step::License => offer.license.clone(),
        Step::Notice => offer.notice.clone(),
    };
    let mut card = Card::new(("agreement", offer.ticket)).gap(8.);
    let salt = card.salt();
    card.heading(title)
        .styled(
            format!("{} · Step {position} of {steps}", offer.title),
            Ink::Muted,
            13.,
        )
        .paint(TEXT_HEIGHT, move |cx, rect| {
            paint_text(cx, rect, &text, step)
        });
    let ticket = offer.ticket;
    let mut buttons = vec![Button::new(salt, "Cancel", move |window| {
        window.dispatch(|app, _| app.cancel_plugin_install(ticket));
    })];
    match step {
        Step::Warning => {}
        Step::License => buttons.push(
            Button::new(salt, "Next", |window| {
                if window.ui.catalog.step == Step::License {
                    window.ui.catalog.step = Step::Notice;
                    window.ui.catalog.text.top();
                }
            })
            .selected(true),
        ),
        Step::Notice => {
            buttons.push(Button::new(salt, "Back", |window| {
                window.ui.catalog.step = Step::License;
                window.ui.catalog.text.top();
            }));
            let digest = offer.digest.clone();
            buttons.push(
                Button::new(salt, "Accept TOS", move |window| {
                    if window.ui.catalog.step == Step::Notice {
                        window.dispatch(|app, _| app.accept_plugin_install(ticket, &digest));
                    }
                })
                .selected(true),
            );
        }
    }
    card.buttons(buttons);
    if step == Step::Warning {
        card.paint(HOLD_SIZE.1, paint_hold);
    }
    card
}

fn paint_text(cx: &mut Cx, rect: Rect, text: &str, step: Step) {
    let theme = cx.t;
    cx.s.quad(rect, 6., ink(theme.line(theme.panel)));
    cx.s.quad(rect.inset(1., 1.), 5., ink(theme.background));
    let view = rect.inset(10., 8.);
    let mut page = std::mem::take(&mut cx.ui.catalog.text);
    flow::page(
        cx,
        view,
        &mut page,
        (act(Act::Text), act(Act::TextBar)),
        |cx, flow| {
            let body = Text::new(text, 13., cx.t.text).wrapped();
            let h = body.height(cx.f, flow.w);
            body.paint(cx.s, cx.f, flow.take(h));
        },
    );
    if step == Step::Warning && page.at_end(view.h) {
        cx.ui.catalog.read = true;
    }
    cx.ui.catalog.text = page;
}

fn paint_hold(cx: &mut Cx, rect: Rect) {
    let theme = cx.t;
    let enabled = cx.ui.catalog.read;
    let id = act(Act::Hold);
    let area = Rect::new(
        rect.x + rect.w - HOLD_SIZE.0,
        rect.y,
        HOLD_SIZE.0,
        HOLD_SIZE.1,
    );
    let mut progress = 0.;
    if let Some(hold) = cx.ui.catalog.hold {
        let elapsed = cx.s.now().saturating_duration_since(hold.started);
        if elapsed >= HOLD {
            cx.ui.catalog.hold = None;
            if cx.ui.catalog.step == Step::Warning && enabled {
                cx.ui.catalog.step = Step::License;
                cx.ui.catalog.text.top();
            }
        } else {
            progress = elapsed.as_secs_f32() / HOLD.as_secs_f32();
            cx.s.request_frame_in(Duration::from_millis(32));
        }
    }
    let title = if !enabled {
        "Read to the end"
    } else if progress > 0. {
        "Keep holding"
    } else {
        "Hold to agree"
    };
    let focused = cx.s.feedback.focused == Some(id);
    cx.s.describe(
        Description::new(Role::Button, area)
            .target(id)
            .name("Hold to agree"),
        |s| {
            let edge = if enabled || focused {
                theme.accent
            } else {
                theme.muted
            };
            s.quad(area, 6., ink(edge));
            s.quad(area.inset(1., 1.), 5., ink(theme.fill));
            if progress > 0. {
                let filled = Rect::new(
                    area.x + 1.,
                    area.y + 1.,
                    (area.w - 2.) * progress,
                    area.h - 2.,
                );
                s.quad(
                    filled,
                    5.,
                    ink(mixed(theme.accent, theme.fill, 100. / 255.)),
                );
            }
            Text::new(title, 13., theme.text)
                .center()
                .paint(s, cx.f, area);
            if enabled {
                s.control(area, id);
                s.cursor(area, xen::Cursor::Pointer);
            }
        },
    );
}

pub(in crate::window) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    match act {
        Act::Text | Act::TextBar => window.ui.catalog.text.event(&event),
        Act::Hold => {
            let state = &mut window.ui.catalog;
            match event {
                Event::Drag(drag) => {
                    let point = drag.point;
                    match drag.phase {
                        DragPhase::Start if state.read && state.hold.is_none() => {
                            state.hold = Some(Hold {
                                started: Instant::now(),
                                origin: Some(point),
                            });
                        }
                        DragPhase::Move => {
                            let scale = window.scale();
                            let state = &mut window.ui.catalog;
                            if state
                                .hold
                                .and_then(|hold| hold.origin)
                                .is_some_and(|(x, y)| {
                                    ((point.0 - x) / scale).hypot((point.1 - y) / scale) > 8.
                                })
                            {
                                state.hold = None;
                            }
                        }
                        DragPhase::End | DragPhase::Cancel => window.ui.catalog.hold = None,
                        DragPhase::Start => {}
                    }
                    true
                }
                _ => true,
            }
        }
    }
}

fn is_space(key: &Keystroke) -> bool {
    key.key == KeyValue::Character(" ")
}

/// Space on the focused agree button starts a hold; it lasts while the key is down.
pub(in crate::window) fn key(window: &mut Window, key: &Keystroke) -> bool {
    if window.ui.focus != Some(act(Act::Hold)) || !is_space(key) {
        return false;
    }
    let state = &mut window.ui.catalog;
    if state.read && state.hold.is_none() && !key.repeat {
        state.hold = Some(Hold {
            started: Instant::now(),
            origin: None,
        });
    }
    true
}

pub(in crate::window) fn key_up(window: &mut Window, key: &Keystroke) -> bool {
    if is_space(key)
        && window
            .ui
            .catalog
            .hold
            .is_some_and(|hold| hold.origin.is_none())
    {
        window.ui.catalog.hold = None;
        return true;
    }
    false
}
