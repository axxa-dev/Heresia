//! The themes: those that come with Heresia, those the person added, and the colours of the one that is worn.
use super::rows::{self, Button, Card, Ink};
use super::{
    super::{
        Cx, Window, file_pick,
        paint::{Palette, Text, ink},
    },
    mirror,
};
use crate::locale::{t, tr};
use heresia_app::themes::{self, Role, Theme};
use std::path::Path;
use xen::{Description, Rect};

/// The least width of a theme's picture, and the space under it for its name.
const TILE: f32 = 136.;
const NAME: f32 = 26.;
const GAP: f32 = 10.;
/// The least width and the height of one colour of the theme.
const SWATCH: (f32, f32) = (136., 44.);

/// What the page keeps between frames.
#[derive(Default)]
pub(super) struct State {
    /// The themes the person added, read when the page is looked at.
    kept: Option<Vec<Theme>>,
    failed: Option<&'static str>,
    role: Role,
}

/// How many tiles at least `least` wide stand side by side in `room`, and the width of each.
fn columns(room: f32, least: f32) -> (usize, f32) {
    let count = (((room + GAP) / (least + GAP)).floor() as usize).max(1);
    (count, (room - GAP * (count - 1) as f32) / count as f32)
}

/// The place of the tile at `index`.
fn tile(rect: Rect, index: usize, (count, wide): (usize, f32), tall: f32) -> Rect {
    let (column, row) = ((index % count) as f32, (index / count) as f32);
    Rect::new(
        rect.x + column * (wide + GAP),
        rect.y + row * (tall + GAP),
        wide,
        tall,
    )
}

fn stack(count: usize, columns: usize, tall: f32) -> f32 {
    let rows = count.div_ceil(columns) as f32;
    rows * tall + (rows - 1.).max(0.) * GAP
}

/// The name of a theme as it is said; `None` where its colours are no longer those of any theme there is.
fn name_of(theme: &Theme, kept: &[Theme]) -> Option<String> {
    if themes::built_in().contains(theme) {
        return Some(tr(&theme.name).to_owned());
    }
    kept.contains(theme).then(|| theme.name.clone())
}

fn kept(cx: &mut Cx) -> Vec<Theme> {
    let settings = &cx.app.config_path;
    (cx.ui.settings.themes.kept)
        .get_or_insert_with(|| themes::kept(settings))
        .clone()
}

/// What the window wears, in words.
pub(super) fn worn(cx: &mut Cx) -> String {
    let theme = cx.app.config.worn();
    let kept = kept(cx);
    name_of(&theme, &kept).unwrap_or_else(|| t!("colors of your own").into())
}

pub(super) fn cards(cx: &mut Cx, room: f32) -> Vec<Card> {
    let kept = kept(cx);
    let worn = cx.app.config.worn();
    let mut gallery = Card::new("themes");
    let salt = gallery.salt();
    let all: Vec<(Theme, String)> = (themes::built_in().into_iter())
        .map(|theme| {
            let name = tr(&theme.name).to_owned();
            (theme, name)
        })
        .chain(kept.iter().map(|theme| (theme.clone(), theme.name.clone())))
        .collect();
    let grid = columns(room, TILE);
    let tall = grid.1.min(190.) * 0.62 + NAME;
    let height = stack(all.len(), grid.0, tall);
    let chosen = worn.clone();
    gallery.heading(t!("Theme")).paint(height, move |cx, rect| {
        for (index, (theme, name)) in all.into_iter().enumerate() {
            let place = tile(rect, index, grid, tall);
            paint_theme(cx, place, rows::key((salt, index)), theme, &name, &chosen);
        }
    });
    if let Some(why) = cx.ui.settings.themes.failed {
        gallery.styled(tr(why), Ink::Bad, 13.);
    }
    let mut buttons = vec![Button::action(salt, t!("Add a theme file…"), |window| {
        file_pick::pick(window, file_pick::For::Theme);
    })];
    if kept.contains(&worn) {
        let name = worn.name.clone();
        buttons.push(Button::action(
            salt,
            t!("Remove this theme"),
            move |window| {
                let done = themes::remove(&window.app.config_path, &name);
                again(window, done);
            },
        ));
    }
    gallery.buttons(buttons);
    vec![gallery, colors(cx, room, &worn, &kept)]
}

fn again(window: &mut Window, done: Result<(), &'static str>) {
    let state = &mut window.ui.settings.themes;
    state.failed = done.err();
    state.kept = None;
}

/// Keeps every theme of a file, and wears the first.
pub(in crate::window) fn add(window: &mut Window, path: &Path) {
    let settings = window.app.config_path.clone();
    let done = themes::read(path).and_then(|all| {
        for theme in &all {
            themes::keep(&settings, theme)?;
        }
        if let Some(first) = all.into_iter().next() {
            window.app.config.wear(first);
        }
        Ok(())
    });
    again(window, done);
}

fn paint_theme(cx: &mut Cx, rect: Rect, key: u64, theme: Theme, name: &str, worn: &Theme) {
    let id = rows::target(key);
    let chosen = theme == *worn;
    let palette = Palette::from(theme.colors);
    let foot = mirror::foot(cx);
    cx.ui.settings.controls.on_press(key, move |window| {
        window.app.config.wear(theme.clone());
        window.ui.settings.themes.failed = None;
    });
    rows::note_focus(cx, id, rect);
    let feedback = &cx.s.feedback;
    let lit = chosen || feedback.focused == Some(id) || feedback.hovered == Some(id);
    let (own, faces) = (cx.t, cx.f);
    cx.s.describe(
        Description::new(xen::Role::Tab, rect)
            .target(id)
            .value(xen::Value::Selected(chosen))
            .name(name),
        |s| {
            let picture = Rect::new(rect.x, rect.y, rect.w, rect.h - NAME);
            let edge = if lit { own.accent } else { own.line(own.panel) };
            let wide = if chosen { 2. } else { 1. };
            s.quad(picture, 10., ink(edge));
            mirror::paint(s, picture.inset(wide, wide), palette, foot);
            let color = if chosen { own.accent } else { own.text };
            Text::new(name, 13., color).paint(
                s,
                faces,
                Rect::new(rect.x + 2., rect.y + rect.h - NAME, rect.w - 4., NAME),
            );
            s.control(rect, id);
            s.cursor(rect, xen::Cursor::Pointer);
        },
    );
}

/// The colours of the theme that is worn: one is pressed, and the sliders change it at once.
fn colors(cx: &mut Cx, room: f32, worn: &Theme, kept: &[Theme]) -> Card {
    let mut card = Card::new("accent");
    let salt = card.salt();
    let role = cx.ui.settings.themes.role;
    card.heading(t!("Colors")).muted(t!(
        "Press a color to change it. Words that would not be readable are made lighter or darker by themselves."
    ));
    let grid = columns(room, SWATCH.0);
    let shown = worn.colors;
    card.paint(stack(Role::ALL.len(), grid.0, SWATCH.1), move |cx, rect| {
        for (index, one) in Role::ALL.into_iter().enumerate() {
            let place = tile(rect, index, grid, SWATCH.1);
            paint_swatch(
                cx,
                place,
                rows::key((salt, one)),
                one,
                shown.get(one),
                one == role,
            );
        }
    });
    let color = shown.get(role);
    for (channel, name) in [t!("Red"), t!("Green"), t!("Blue")].into_iter().enumerate() {
        let value = color[channel];
        card.styled(format!("{name}: {value}"), Ink::Muted, 13.)
            .slider(
                name,
                f32::from(value),
                (0., 255.),
                1.,
                490.,
                move |window, value, _| {
                    let mut theme = window.app.config.worn();
                    let mut color = theme.colors.get(role);
                    color[channel] = value.round().clamp(0., 255.) as u8;
                    theme.colors.set(role, color);
                    window.app.config.wear(theme);
                },
            );
    }
    if name_of(worn, kept).is_some() {
        return card;
    }
    let from = (themes::built_in().into_iter())
        .chain(kept.iter().cloned())
        .find(|theme| theme.name == worn.name);
    if let Some(from) = from {
        card.buttons(vec![Button::new(salt, t!("Reset"), move |window| {
            window.app.config.wear(from.clone());
        })]);
    }
    let key = card.field_key(t!("Name of the theme"));
    let keep = move |window: &mut Window, name: String| {
        let Some(name) = themes::named(&name) else {
            return;
        };
        let mut theme = window.app.config.worn();
        theme.name = name;
        let done = themes::keep(&window.app.config_path, &theme);
        if done.is_ok() {
            window.app.config.wear(theme);
            window.ui.settings.controls.clear_draft(key);
        }
        again(window, done);
    };
    let typed = cx.ui.settings.controls.draft(key).unwrap_or_default();
    let button = Button::new(salt, t!("Keep"), move |window| {
        if let Some(name) = window.ui.settings.controls.draft(key).map(str::to_owned) {
            keep(window, name);
        }
    })
    .enabled(themes::named(typed).is_some());
    card.text(t!("Keep these colors as a theme")).field(
        t!("Name of the theme"),
        "",
        t!("Name"),
        xen::InputKind::Text,
        true,
        Some(button),
        keep,
    );
    card
}

fn paint_swatch(cx: &mut Cx, rect: Rect, key: u64, role: Role, color: [u8; 3], chosen: bool) {
    let id = rows::target(key);
    cx.ui.settings.controls.on_press(key, move |window| {
        window.ui.settings.themes.role = role;
    });
    rows::note_focus(cx, id, rect);
    let feedback = &cx.s.feedback;
    let lit = chosen || feedback.focused == Some(id);
    let hovered = feedback.hovered == Some(id);
    let (theme, faces) = (cx.t, cx.f);
    let name = tr(role.label());
    let [r, g, b] = color;
    cx.s.describe(
        Description::new(xen::Role::Tab, rect)
            .target(id)
            .value(xen::Value::Selected(chosen))
            .name(name),
        |s| {
            let edge = if lit {
                theme.accent
            } else {
                theme.line(theme.panel)
            };
            s.quad(rect, 8., ink(edge));
            let ground = if hovered { theme.fill } else { theme.panel };
            s.quad(rect.inset(1., 1.), 7., ink(ground));
            let dot = Rect::new(rect.x + 9., rect.y + (rect.h - 24.) / 2., 24., 24.);
            s.quad(dot, 7., ink(theme.muted));
            s.quad(dot.inset(1., 1.), 6., ink((r, g, b)));
            let x = dot.x + 34.;
            let wide = (rect.x + rect.w - 6. - x).max(0.);
            Text::new(name, 13., theme.text).paint(s, faces, Rect::new(x, rect.y + 5., wide, 18.));
            Text::new(&format!("#{r:02X}{g:02X}{b:02X}"), 11., theme.muted).paint(
                s,
                faces,
                Rect::new(x, rect.y + 23., wide, 15.),
            );
            s.control(rect, id);
            s.cursor(rect, xen::Cursor::Pointer);
        },
    );
}
