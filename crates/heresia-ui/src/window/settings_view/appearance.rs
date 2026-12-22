//! Language, theme, motion, accent, the interface and text scale, and the renderer.
use super::super::{Cx, Window, paint::Text};
use super::rows::{Button, Card, Ink, Inline};
use crate::{config::Renderer, locale, locale::Message};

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
            Self::Interface => "Interface scale",
            Self::Text => "Text scale",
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
    let app = &*cx.app;
    let mut cards = Vec::new();

    let mut language = Card::new("language");
    let languages: Vec<_> = locale::choices().collect();
    language
        .heading(app.text(Message::Language))
        .muted(app.text(Message::LanguageHelp))
        .choice(
            app.text(Message::Language),
            &languages,
            app.config.language,
            |window, tag| {
                window.app.config.language = tag;
            },
        );
    cards.push(language);

    let mut theme = Card::new("theme");
    theme.heading(app.text(Message::Theme)).toggle(
        app.text(Message::DarkTheme),
        app.text(Message::DarkThemeHelp),
        app.config.dark,
        true,
        |window, value| window.app.config.dark = value,
    );
    cards.push(theme);

    let mut motion = Card::new("motion");
    motion.heading(app.text(Message::ReduceMotion)).toggle(
        app.text(Message::ReduceMotion),
        app.text(Message::ReduceMotionHelp),
        app.config.reduce_motion,
        true,
        |window, value| window.app.config.reduce_motion = value,
    );
    cards.push(motion);

    let mut accent = Card::new("accent");
    let [r, g, b] = app.config.accent;
    let title = app.text(Message::AccentColor);
    let hex = format!("#{r:02X}{g:02X}{b:02X}");
    accent.paint(22., move |cx, rect| {
        let swatch = xen::Rect::new(rect.x, rect.y + 3., 16., 16.);
        cx.s.quad(swatch, 4., super::super::paint::ink(cx.t.accent));
        let width = Text::new(title, 16., cx.t.text)
            .semibold()
            .width(cx.f)
            .ceil();
        Text::new(title, 16., cx.t.text).semibold().paint(
            cx.s,
            cx.f,
            xen::Rect::new(rect.x + 24., rect.y, width, rect.h),
        );
        Text::new(&hex, 12., cx.t.muted).paint(
            cx.s,
            cx.f,
            xen::Rect::new(
                rect.x + 32. + width,
                rect.y,
                (rect.w - 32. - width).max(0.),
                rect.h,
            ),
        );
    });
    for (channel, (value, message)) in app
        .config
        .accent
        .into_iter()
        .zip([Message::Red, Message::Green, Message::Blue])
        .enumerate()
    {
        let name = app.text(message);
        accent
            .styled(format!("{name}: {value}"), Ink::Muted, 13.)
            .slider(
                name,
                f32::from(value),
                (0., 255.),
                1.,
                490.,
                move |window, value, _| {
                    window.app.config.accent[channel] = value.round().clamp(0., 255.) as u8
                },
            );
    }
    cards.push(accent);

    let separate = app.config.scale_text_separately;
    let draft = cx.ui.scale_draft.unwrap_or(app.config.scale);
    let text_draft = cx.ui.text_scale_draft.unwrap_or(app.config.text_scale);
    let mut scale = Card::new("scale");
    scale.heading(app.text(Message::InterfaceScaling));
    let interface_title = if separate {
        app.text(Message::Interface)
    } else {
        app.text(Message::InterfaceAndText)
    };
    scale_rows(
        &mut scale,
        Target::Interface,
        interface_title,
        draft,
        app.text(Message::Reset),
    );
    scale.toggle(
        app.text(Message::ScaleTextSeparately),
        app.text(Message::ScaleTextHelp),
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
            app.text(Message::Text),
            text_draft,
            app.text(Message::Reset),
        );
    }
    cards.push(scale);

    let mut renderer = Card::new("renderer");
    let renderers: Vec<_> = Renderer::CHOICES
        .iter()
        .map(|&renderer| (renderer, renderer.label()))
        .collect();
    renderer
        .heading(app.text(Message::GraphicsRenderer))
        .muted(app.text(Message::GraphicsRestart))
        .choice(
            app.text(Message::GraphicsRenderer),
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
        .heading(app.text(Message::Panels))
        .line(
            app.text(Message::PanelGap),
            Ink::Text,
            vec![Inline::pixels(
                salt,
                app.text(Message::PanelGap),
                app.config.panel_gap.into(),
                |window, value| {
                    window.app.config.panel_gap =
                        value.min(crate::config::PANEL_GAP_MAX.into()) as u8;
                },
            )],
        )
        .muted(app.text(Message::PanelGapHelp));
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
