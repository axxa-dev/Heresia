//! The application's install consent; package text cannot create or activate controls.
//!
//! A package from outside a verified store first shows a warning that must be read to its end and agreed to by
//! holding a button for [`HOLD`] and letting it go, or by pressing it twice with the keyboard; then its licence, then
//! its notice, accepted with a press. Moving the pointer away, letting go early, or the window losing the keyboard
//! takes the hold back.
use super::super::{
    Action, Cx, Window, flow,
    paint::{Text, ink},
    settings_view::rows::{Button, Card, Ink},
};
use crate::locale::{t, tr};
use languages::title;
use std::time::Duration;
use xen::{Align, Element, Event, Rect};
use xen_kit::{EndSeen, Held, HoldState};

const HOLD: Duration = Duration::from_millis(2_500);
const WARNING: &str = title!(
    "This package did not come through a verified store. Its author and contents have not been reviewed. Install only if you trust the source. Installing records your acceptance of the license and notice for these exact files. It does not grant permissions or start the plugin. You review its permissions separately."
);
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

/// The consent being given, kept for the ticket it belongs to.
pub(in crate::window) struct State {
    ticket: Option<u64>,
    step: Step,
    text: flow::Page,
    hold: HoldState,
    /// The warning of this ticket has been scrolled to its end.
    read: EndSeen<u64>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            ticket: None,
            step: Step::default(),
            text: flow::Page::default(),
            hold: HoldState::new(HOLD),
            read: EndSeen::default(),
        }
    }
}

impl State {
    /// The window lost the keyboard: a hold in progress no longer counts.
    pub(in crate::window) fn disarm(&mut self) {
        self.hold.reset();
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
    let (step, ticket) = (state.step, offer.ticket);
    let (title, position) = match step {
        Step::Warning => (t!("Install notice · package outside the store"), 1),
        Step::License => (t!("License"), 2),
        Step::Notice => (t!("Package notice"), 3),
    };
    let (position, steps) = if offer.verified_store {
        (position - 1, 2)
    } else {
        (position, 3)
    };
    let text = match step {
        Step::Warning => tr(WARNING).to_owned(),
        Step::License => offer.license.clone(),
        Step::Notice => offer.notice.clone(),
    };
    let mut card = Card::new(("agreement", offer.ticket)).gap(8.);
    let salt = card.salt();
    card.heading(title)
        .styled(
            t!(
                "{title} · Step {position} of {steps}",
                title = offer.title,
                position = position,
                steps = steps
            ),
            Ink::Muted,
            13.,
        )
        .paint(TEXT_HEIGHT, move |cx, rect| {
            paint_text(cx, rect, &text, step, ticket)
        });
    let mut buttons = vec![Button::new(salt, t!("Cancel"), move |window| {
        window.dispatch(|app, _| app.cancel_plugin_install(ticket));
    })];
    match step {
        Step::Warning => {}
        Step::License => buttons.push(
            Button::new(salt, t!("Next"), |window| {
                if window.ui.catalog.step == Step::License {
                    window.ui.catalog.step = Step::Notice;
                    window.ui.catalog.text.top();
                }
            })
            .selected(true),
        ),
        Step::Notice => {
            buttons.push(Button::new(salt, t!("Back"), |window| {
                window.ui.catalog.step = Step::License;
                window.ui.catalog.text.top();
            }));
            let digest = offer.digest.clone();
            buttons.push(
                Button::new(salt, t!("Accept TOS"), move |window| {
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

fn paint_text(cx: &mut Cx, rect: Rect, text: &str, step: Step, ticket: u64) {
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
    if step == Step::Warning {
        let (offset, height) = page.reading();
        let whole = (height > 0.).then_some(height);
        cx.ui.catalog.read.look(ticket, offset + view.h, whole);
    }
    cx.ui.catalog.text = page;
}

fn paint_hold(cx: &mut Cx, rect: Rect) {
    let read = cx.ui.catalog.read.end();
    let mut hold = std::mem::take(&mut cx.ui.catalog.hold);
    let progress = hold.progress(cx.s.now());
    let title = if !read {
        t!("Read to the end")
    } else if hold.asks() {
        t!("Press again to agree")
    } else if progress >= 1. {
        t!("Let go to agree")
    } else if progress > 0. {
        t!("Keep holding")
    } else {
        t!("Hold to agree")
    };
    let area = Rect::new(
        rect.x + rect.w - HOLD_SIZE.0,
        rect.y,
        HOLD_SIZE.0,
        HOLD_SIZE.1,
    );
    let color = if read { cx.kit.text } else { cx.kit.muted };
    xen_kit::Button::new(
        act(Act::Hold),
        cx.kit.label(title, color).align(Align::Center),
        cx.kit,
    )
    .locked(!read)
    .held(&mut hold)
    .paint(cx.s, area);
    cx.ui.catalog.hold = hold;
}

pub(in crate::window) fn event(window: &mut Window, act: Act, event: Event) -> bool {
    let state = &mut window.ui.catalog;
    match act {
        Act::Text | Act::TextBar => state.text.event(&event),
        // The button itself says what is missing until the warning was read.
        Act::Hold if state.step != Step::Warning || !state.read.end() => false,
        Act::Hold => {
            let Some(held) = state.hold.read(&event) else {
                return false;
            };
            if held == Held::Done {
                state.step = Step::License;
                state.text.top();
            }
            true
        }
    }
}
