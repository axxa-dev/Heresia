//! The interface and text scale, motion, the renderer and the space between panels.
use super::super::{Cx, Window};
use super::rows::{Button, Card, Ink, Inline};
use crate::locale::t;
use crate::{config::Renderer, locale::tr};

/// Smallest and largest size the sliders reach, as the configuration accepts them.
const SMALLEST: f32 = 0.75;
const LARGEST: f32 = 2.5;
const STEP: f32 = 0.05;
const PRESETS: [u16; 6] = [75, 100, 125, 150, 175, 200];

/// Which saved size a slider or preset row changes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Target {
    Interface,
    Text,
}

impl Target {
    fn name(self) -> &'static str {
        match self {
            Self::Interface => t!("Interface scale"),
            Self::Text => t!("Text scale"),
        }
    }

    fn draft(self, window: &mut Window) -> &mut Option<f32> {
        match self {
            Self::Interface => &mut window.ui.scale_draft,
            Self::Text => &mut window.ui.text_scale_draft,
        }
    }

    fn saved(self, window: &mut Window) -> &mut f32 {
        match self {
            Self::Interface => &mut window.app.config.scale,
            Self::Text => &mut window.app.config.text_scale,
        }
    }

    /// Save `value`; while the slider is held it is only shown.
    fn set(self, window: &mut Window, value: f32, done: bool) {
        if done {
            *self.draft(window) = None;
            *self.saved(window) = value;
        } else {
            *self.draft(window) = Some(value);
        }
    }
}

pub(super) fn cards(cx: &mut Cx) -> Vec<Card> {
    let mut cards = Vec::new();

    let app = &*cx.app;

    let separate = app.config.scale_text_separately;
    let draft = cx.ui.scale_draft.unwrap_or(app.config.scale);
    let text_draft = cx.ui.text_scale_draft.unwrap_or(app.config.text_scale);
    let mut scale = Card::new("scale");
    scale.heading(t!("Interface scaling"));
    let interface_title = if separate {
        t!("Interface")
    } else {
        t!("Interface and text")
    };
    scale_rows(
        &mut scale,
        Target::Interface,
        interface_title,
        draft,
        t!("Reset"),
    );
    scale.toggle(
        t!("Scale text separately"),
        t!("Give text its own size; the rest of the interface keeps the size above."),
        separate,
        true,
        |window, value| {
            window.app.config.scale_text_separately = value;
            // Start from what is on screen, so switching it on changes nothing yet.
            if value {
                window.app.config.text_scale = window.app.config.scale;
            }
        },
    );
    if separate {
        scale_rows(
            &mut scale,
            Target::Text,
            t!("Text"),
            text_draft,
            t!("Reset"),
        );
    }
    cards.push(scale);

    let mut motion = Card::new("motion");
    motion.heading(t!("Reduce motion")).toggle(
        t!("Reduce motion"),
        t!("Switch workspaces, open docks and search without transitions."),
        app.config.reduce_motion,
        true,
        |window, value| window.app.config.reduce_motion = value,
    );
    cards.push(motion);

    let mut renderer = Card::new("renderer");
    let renderers: Vec<_> = Renderer::CHOICES
        .iter()
        .map(|&renderer| (renderer, tr(renderer.label())))
        .collect();
    renderer
        .heading(t!("Graphics renderer"))
        .muted(t!(
            "A renderer change takes effect after restarting the application."
        ))
        .choice(
            t!("Graphics renderer"),
            &renderers,
            app.config.renderer,
            |window, renderer| {
                window.app.config.renderer = renderer;
            },
        );
    cards.push(renderer);

    let mut panels = Card::new("panels");
    let salt = panels.salt();
    panels
        .heading(t!("Panels"))
        .line(
            t!("Space between panels"),
            Ink::Text,
            vec![Inline::pixels(
                salt,
                t!("Space between panels"),
                app.config.panel_gap.into(),
                |window, value| {
                    window.app.config.panel_gap =
                        value.min(crate::config::PANEL_GAP_MAX.into()) as u8;
                },
            )],
        )
        .muted(t!("Every panel has a fine border. At 0 the panels touch and the borders read as lines; the most is 24."));
    cards.push(panels);
    cards
}

/// The value of a scale, its slider, and the presets with Reset.
fn scale_rows(card: &mut Card, target: Target, title: &str, value: f32, reset: &str) {
    card.styled(format!("{title} · {:.0}%", 100. * value), Ink::Text, 13.)
        .slider(
            target.name(),
            value,
            (SMALLEST, LARGEST),
            STEP,
            280.,
            move |window, value, done| {
                target.set(window, value, done);
            },
        );
    // Both scales share a card: the target keeps their preset buttons apart.
    let salt = super::rows::key((card.salt(), target.name()));
    let mut buttons: Vec<Button> = PRESETS
        .into_iter()
        .map(|percent| {
            let scale = f32::from(percent) / 100.;
            Button::new(salt, format!("{percent}%"), move |window| {
                target.set(window, scale, true)
            })
            .selected((value - scale).abs() < 0.001)
        })
        .collect();
    buttons.push(Button::new(salt, reset, move |window| {
        target.set(window, 1., true)
    }));
    card.buttons(buttons);
}
