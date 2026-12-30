//! How Heresia is set now, said in sentences: the word that can be changed is lit, and pressing its sentence goes to
//! where it is changed.
use super::{
    super::{
        Cx,
        glyph::Glyph,
        paint::{Text, ink},
    },
    Section, appearance, go, mirror,
    rows::{self, Card},
};
use crate::{
    config::{FirstPage, RowDensity},
    locale::t,
};
use xen::{Description, Rect, Role};

const ROW: f32 = 44.;
const MIRROR: (f32, f32) = (300., 187.);

/// One sentence, with the place of the word it is about.
struct Sentence {
    section: Section,
    words: String,
    value: String,
}

fn sentences(cx: &mut Cx) -> Vec<Sentence> {
    let theme = appearance::worn(cx);
    let app = &*cx.app;
    let config = &app.config;
    let language = {
        let state = app.languages.as_ref().map(|languages| languages.state());
        let chosen = (config.language).or_else(|| state.as_ref().and_then(|state| state.device));
        let known = chosen.and_then(|language| {
            let state = state.as_ref()?;
            let is = |choice: &&heresia_app::languages::Choice| {
                choice.here && choice.about.language == language.primary()
            };
            Some(state.choices.iter().find(is)?.about.name.clone())
        });
        // What is not here yet is said in English.
        known.unwrap_or_else(|| "English".into())
    };
    let page = match config.first_page {
        FirstPage::Performance => t!("Performance"),
        FirstPage::Apps => t!("Apps"),
        FirstPage::Last => t!("the last page open"),
    };
    let rows = match config.row_density {
        RowDensity::Compact => t!("close together"),
        RowDensity::Standard => t!("evenly spaced"),
        RowDensity::Spacious => t!("far apart"),
    };
    let every = match config.interval_ms {
        long @ 1000.. => format!("{} s", (long as f32 / 100.).round() / 10.),
        short => format!("{short} ms"),
    };
    let size = format!("{:.0}%", config.scale * 100.);
    let extensions = config.plugins.len().to_string();
    // The value is put in afterwards, wherever the language has its place.
    macro_rules! say {
        ($section:ident, $words:literal, $value:expr) => {
            Sentence {
                section: Section::$section,
                words: t!($words, value = "\u{1}"),
                value: $value.to_string(),
            }
        };
    }
    vec![
        say!(Language, "It speaks {value}.", language),
        say!(Appearance, "It wears {value}.", theme),
        say!(Display, "Everything is drawn at {value}.", size),
        say!(Navigation, "It opens on {value}.", page),
        say!(Tables, "Its rows are {value}.", rows),
        say!(Monitoring, "It measures every {value}.", every),
        say!(Plugins, "Extensions added: {value}.", extensions),
    ]
}

pub(super) fn cards(cx: &mut Cx, room: f32) -> Vec<Card> {
    let mut card = Card::new("overview");
    let salt = card.salt();
    let sentences = sentences(cx);
    let height = sentences.len() as f32 * ROW;
    let beside = room >= 560.;
    let small = move |cx: &mut Cx, rect: Rect| {
        let (theme, foot) = (cx.t, mirror::foot(cx));
        cx.s.quad(rect, 10., ink(theme.line(theme.panel)));
        mirror::paint(cx.s, rect.inset(1., 1.), theme, foot);
    };
    if !beside {
        let wide = room.min(MIRROR.0);
        card.paint(wide * 0.5, move |cx, rect| {
            small(
                cx,
                Rect::new(rect.x + (rect.w - wide) / 2., rect.y, wide, rect.h),
            );
        });
    }
    card.paint(height, move |cx, rect| {
        let mut wide = rect.w;
        if beside {
            wide -= MIRROR.0 + 20.;
            let y = rect.y + (rect.h - MIRROR.1) / 2.;
            small(cx, Rect::new(rect.x + wide + 20., y, MIRROR.0, MIRROR.1));
        }
        for (index, sentence) in sentences.iter().enumerate() {
            let place = Rect::new(rect.x, rect.y + index as f32 * ROW, wide, ROW - 2.);
            paint(cx, place, rows::key((salt, index)), sentence);
        }
    });
    vec![card]
}

fn paint(cx: &mut Cx, rect: Rect, key: u64, sentence: &Sentence) {
    let id = rows::target(key);
    let section = sentence.section;
    cx.ui
        .settings
        .controls
        .on_press(key, move |window| go(window, section));
    rows::note_focus(cx, id, rect);
    let feedback = &cx.s.feedback;
    let (hovered, focused) = (feedback.hovered == Some(id), feedback.focused == Some(id));
    let (theme, faces) = (cx.t, cx.f);
    let said = sentence.words.replace('\u{1}', &sentence.value);
    let (before, after) = sentence.words.split_once('\u{1}').unwrap_or((&said, ""));
    cx.s.describe(
        Description::new(Role::Button, rect).target(id).name(&said),
        |s| {
            let ground = if hovered { theme.fill } else { theme.panel };
            if focused {
                s.quad(rect, 9., ink(theme.accent));
            }
            if focused || hovered {
                s.quad(rect.inset(1., 1.), 8., ink(ground));
            }
            let icon = Rect::new(rect.x + 8., rect.y + (rect.h - 20.) / 2., 20., 20.);
            Glyph::section(section).paint(s, icon, theme, theme.muted, ground);
            let mut x = icon.x + 32.;
            let end = rect.x + rect.w - 8.;
            for (part, lit) in [(before, false), (&sentence.value, true), (after, false)] {
                let color = if lit { theme.accent } else { theme.text };
                let text = Text::new(part, 15., color);
                let text = if lit { text.semibold() } else { text };
                let wide = text.width(faces).ceil().min((end - x).max(0.));
                text.paint(s, faces, Rect::new(x, rect.y, wide + 1., rect.h));
                x += wide;
            }
            s.control(rect, id);
            s.cursor(rect, xen::Cursor::Pointer);
        },
    );
}
