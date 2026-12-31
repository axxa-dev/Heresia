//! The choice of language: the one of the device, English, and every language there is a file of, here or on GitHub.
use super::{
    super::{
        Cx, Window, file_pick,
        paint::{Text, ink},
        ui::{self, TipSide},
    },
    rows::{self, Button, Card, Ink},
};
use crate::locale::t;
use heresia_app::languages::{Choice, Language, Languages};
use std::sync::Arc;
use xen::{Description, Rect, Role, Shape};

/// What English calls itself, whatever the window is written in.
const NAME: &str = "English";
const ROW: f32 = 44.;
/// The mark of a translation by a machine.
const MARK: f32 = 16.;

/// One language as its row says it.
struct Row {
    /// What choosing it writes in the settings: `None` follows the device.
    chooses: Option<Language>,
    title: String,
    detail: String,
    chosen: bool,
    machine: bool,
    /// Its file can be let go of.
    removes: Option<Language>,
}

pub(super) fn card(cx: &mut Cx) -> Card {
    let app = &*cx.app;
    let chosen = app.config.language;
    let mut card = Card::new("language");
    let salt = card.salt();
    card.muted(t!(
        "English comes with Heresia. Every other language is a file from GitHub; what it does not say stays in English."
    ));
    let Some(languages) = app.languages.clone() else {
        return card;
    };
    // Looking at the choice is what asks for it.
    let whole = cx.ui.settings.all_languages;
    if whole {
        languages.look();
    }
    let state = languages.state();
    let device = state.device.unwrap_or(Language::ENGLISH);
    let name_of = |language: Language| {
        state
            .choices
            .iter()
            .find(|choice| choice.about.language == language.primary())
            .map_or_else(
                || {
                    if language.is_english() {
                        NAME.to_owned()
                    } else {
                        language.tag().to_owned()
                    }
                },
                |choice| choice.about.name.clone(),
            )
    };
    let mut all = vec![
        Row {
            chooses: None,
            title: t!("Same as this device").into(),
            detail: name_of(device),
            chosen: chosen.is_none(),
            machine: false,
            removes: None,
        },
        Row {
            chooses: Some(Language::ENGLISH),
            title: NAME.into(),
            detail: String::new(),
            chosen: chosen == Some(Language::ENGLISH),
            machine: false,
            removes: None,
        },
    ];
    // Until all of them are asked for, those that are here.
    let shown = (state.choices.iter())
        .filter(|choice| whole || choice.here || chosen == Some(choice.about.language));
    all.extend(shown.map(|choice| Row {
        chooses: Some(choice.about.language),
        title: choice.about.name.clone(),
        detail: detail(choice, state.sentences),
        chosen: chosen == Some(choice.about.language),
        machine: choice.about.machine,
        removes: choice.here.then_some(choice.about.language),
    }));
    for row in all {
        card.paint(ROW, move |cx, rect| paint(cx, rect, salt, row));
    }
    if !whole {
        card.buttons(vec![Button::action(salt, t!("All languages"), |window| {
            window.ui.settings.all_languages = true;
        })]);
        return card;
    }
    if state.fetching {
        card.muted(t!("Looking for languages…"));
    } else if let Some(why) = &state.failed {
        card.styled(why.clone(), Ink::Bad, 13.);
    }
    let again = Arc::clone(&languages);
    card.buttons(vec![
        Button::action(salt, t!("Look again"), move |_| again.look_again())
            .enabled(!state.fetching),
        Button::action(salt, t!("Add a file…"), |window| {
            file_pick::pick(window, file_pick::For::Language);
        }),
        Button::link(salt, t!("Translate Heresia (opens browser)"), |window| {
            window.open_url(Languages::share());
        }),
    ]);
    card
}

/// How much of the language there is, and where its file is.
fn detail(choice: &Choice, sentences: u32) -> String {
    let place = if choice.added {
        t!("Added by you")
    } else if choice.here {
        t!("Downloaded")
    } else {
        t!("On GitHub")
    };
    if sentences == 0 {
        return place.into();
    }
    // Rounded down: nothing that lacks a sentence is whole.
    let percent = u64::from(choice.about.translated.min(sentences)) * 100 / u64::from(sentences);
    t!("{percent}% · {place}", percent = percent, place = place)
}

fn paint(cx: &mut Cx, rect: Rect, salt: u64, row: Row) {
    let theme = cx.t;
    let key = rows::key((salt, row.chooses.map(|language| language.tag().to_owned())));
    let id = rows::target(key);
    let remove = row.removes.map(|language| {
        let title = t!("Remove");
        let width = ui::button_width(cx.f, title, 13.);
        let place = Rect::new(rect.x + rect.w - width, rect.y + 7., width, ROW - 14.);
        (language, title, place)
    });
    let end = remove.map_or(rect.x + rect.w, |(.., place)| place.x - 8.);
    let row_rect = Rect::new(rect.x, rect.y, end - rect.x, ROW - 2.);
    cx.ui.settings.controls.on_press(key, move |window| {
        window.app.config.language = row.chooses;
    });
    rows::note_focus(cx, id, row_rect);
    let (focused, hovered) = (
        cx.s.feedback.focused == Some(id),
        cx.s.feedback.hovered == Some(id),
    );
    let name = Text::new(&row.title, 14., theme.text);
    let mark_width = if row.machine { MARK + 10. } else { 0. };
    let inside = row_rect.inset(10., 0.);
    let detail = Text::new(&row.detail, 12., theme.muted);
    let room = (inside.w - 26. - mark_width).max(0.);
    let name_width = (name.width(cx.f).ceil() + 1.).min(room);
    let detail_width = (detail.width(cx.f).ceil() + 1.).min((room - name_width - 10.).max(0.));
    let mark = Rect::new(
        inside.x + 26. + name_width + 8.,
        inside.y + (inside.h - MARK) / 2.,
        MARK,
        MARK,
    );
    let said = if row.machine {
        t!("{language}, translated by AI", language = row.title)
    } else {
        row.title.clone()
    };
    cx.s.describe(
        Description::new(Role::Tab, row_rect)
            .target(id)
            .value(xen::Value::Selected(row.chosen))
            .name(&said),
        |s| {
            if focused || row.chosen || hovered {
                let edge = if focused || row.chosen {
                    theme.accent
                } else {
                    theme.fill
                };
                s.quad(row_rect, 8., ink(edge));
                let fill = if hovered { theme.fill } else { theme.panel };
                s.quad(row_rect.inset(1., 1.), 7., ink(fill));
            }
            let dot = Rect::new(inside.x, inside.y + (inside.h - 14.) / 2., 14., 14.);
            s.quad(
                dot,
                7.,
                ink(if row.chosen {
                    theme.accent
                } else {
                    theme.muted
                }),
            );
            s.quad(dot.inset(1.5, 1.5), 5.5, ink(theme.panel));
            if row.chosen {
                s.quad(dot.inset(4., 4.), 3., ink(theme.accent));
            }
            name.paint(
                s,
                cx.f,
                Rect::new(inside.x + 26., inside.y, name_width, inside.h),
            );
            if row.machine {
                s.shape(mark, sparkles(), ink(theme.accent));
            }
            detail.paint(
                s,
                cx.f,
                Rect::new(
                    inside.x + inside.w - detail_width,
                    inside.y,
                    detail_width,
                    inside.h,
                ),
            );
            s.control(row_rect, id);
            s.cursor(row_rect, xen::Cursor::Pointer);
        },
    );
    if row.machine {
        // Over the row: the mark says what it means, and pressing it chooses the language all the same.
        let key = rows::key((key, "machine"));
        let about = rows::target(key);
        cx.ui.settings.controls.on_press(key, move |window| {
            window.app.config.language = row.chooses;
        });
        cx.s.control(mark.inset(-6., -6.), about);
        ui::tip(cx, about, mark, t!("Translated by AI"), TipSide::Below);
    }
    if let Some((language, title, place)) = remove {
        let key = rows::key((key, "remove"));
        cx.ui
            .settings
            .controls
            .on_press(key, move |window| forget(window, language));
        ui::button(
            cx,
            rows::target(key),
            place,
            title,
            false,
            true,
            theme.panel,
        );
    }
}

/// Lets go of the file of `language`; where it was the chosen one, the device decides again.
fn forget(window: &mut Window, language: Language) {
    if window.app.config.language == Some(language) {
        window.app.config.language = None;
    }
    if let Some(languages) = &window.app.languages {
        languages.remove(language);
    }
}

/// Three four-pointed stars: what says "made by AI" everywhere, and in our other applications.
fn sparkles() -> &'static Shape {
    static MARK: std::sync::OnceLock<Shape> = std::sync::OnceLock::new();
    MARK.get_or_init(|| {
        let mut outline = xen::Outline::new();
        for (x, y, radius) in [(7., 9., 7.), (14., 2., 2.), (2., 2., 1.5)] {
            outline = outline
                .move_to(x, y - radius)
                .quad_to(x, y, x + radius, y)
                .quad_to(x, y, x, y + radius)
                .quad_to(x, y, x - radius, y)
                .quad_to(x, y, x, y - radius)
                .close();
        }
        Shape::builder(Rect::new(0., 0., 16., 16.))
            .fill(&outline, xen::Fill::NonZero)
            .build()
    })
}
