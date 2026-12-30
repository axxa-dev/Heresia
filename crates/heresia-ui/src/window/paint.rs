//! What every part of the window paints with: the palette, the typeface and the measured text.
use crate::config::Config;
use crate::locale::t;
use heresia_app::themes::Colors;
use std::borrow::Cow;
use xen::{Align, Element, Rect, Scene, Typeface};

pub(super) type Rgb = (u8, u8, u8);

/// A colour as the engine takes it.
pub(super) const fn ink((r, g, b): Rgb) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}

/// `over` laid on `under` at `alpha` (0 to 1): a translucent tint on a ground that is known.
pub(super) fn mixed(over: Rgb, under: Rgb, alpha: f32) -> Rgb {
    let alpha = alpha.clamp(0., 1.);
    let channel = |o: u8, u: u8| (f32::from(o) * alpha + f32::from(u) * (1. - alpha)).round() as u8;
    (
        channel(over.0, under.0),
        channel(over.1, under.1),
        channel(over.2, under.2),
    )
}

/// The opacity of a byte alpha, as the old colours were written.
pub(super) fn a(byte: u8) -> f32 {
    f32::from(byte) / 255.
}

pub(super) const BLACK: Rgb = (0, 0, 0);
pub(super) const WHITE: Rgb = (255, 255, 255);
/// What is written on an accent that is light: the darkest green, never plain black.
pub(super) const NIGHT: Rgb = (18, 28, 7);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Palette {
    pub(super) dark: bool,
    pub(super) background: Rgb,
    pub(super) panel: Rgb,
    pub(super) text: Rgb,
    /// Secondary text, opaque on the page.
    pub(super) muted: Rgb,
    pub(super) fill: Rgb,
    pub(super) accent: Rgb,
    /// The background of a selected row: the accent laid over the page, visible on black.
    pub(super) selected: Rgb,
    /// The background of a hovered row, one step subtler than a selection.
    pub(super) hover: Rgb,
}

impl Palette {
    pub(super) fn of(config: &Config) -> Self {
        let colors = config.theme.as_ref().map(|theme| theme.colors);
        Self::worn(config.dark, config.accent, colors)
    }

    /// The colours of the dark or the light look of Heresia around the person's accent.
    #[cfg(test)]
    pub(super) fn with(dark: bool, accent: [u8; 3]) -> Self {
        Self::worn(dark, accent, None)
    }

    /// The colours of a theme, or of Heresia's own look where there is none.
    pub(super) fn worn(dark: bool, accent: [u8; 3], colors: Option<Colors>) -> Self {
        let own = if dark { Colors::NIGHT } else { Colors::DAY };
        Self::from(Colors {
            accent,
            ..colors.unwrap_or(own)
        })
    }

    /// Words are always readable: a colour too near its ground is moved away from it until it is not.
    pub(super) fn from(colors: Colors) -> Self {
        let rgb = |[r, g, b]: [u8; 3]| (r, g, b);
        let dark = colors.dark();
        let (background, panel) = (rgb(colors.background), rgb(colors.surface));
        let readable = |color: [u8; 3], grounds: &[Rgb]| {
            let far = if dark { WHITE } else { BLACK };
            let mut color = rgb(color);
            let ratio = |color: Rgb, ground: Rgb| {
                let (a, b) = (super::ui::luminance(color), super::ui::luminance(ground));
                (a.max(b) + 0.05) / (a.min(b) + 0.05)
            };
            for _ in 0..48 {
                if grounds.iter().all(|ground| ratio(color, *ground) >= 4.5) {
                    break;
                }
                color = mixed(color, far, 0.94);
            }
            color
        };
        let accent = readable(colors.accent, &[panel]);
        let text = readable(colors.text, &[background, panel]);
        let muted = readable(colors.muted, &[background, panel]);
        Self {
            dark,
            background,
            panel,
            fill: rgb(colors.raised),
            text,
            muted,
            accent,
            selected: mixed(accent, background, a(if dark { 46 } else { 64 })),
            hover: if dark {
                mixed(text, background, a(16))
            } else {
                mixed(muted, background, a(20))
            },
        }
    }

    /// The muted tone at a byte opacity on `ground`. In the dark look muted text is the light text at 174, so
    /// its tints are taken from that, the colour it was a translucent coat of.
    pub(super) fn muted_at(self, alpha: u8, ground: Rgb) -> Rgb {
        if self.dark {
            mixed(self.text, ground, a(174) * a(alpha))
        } else {
            mixed(self.muted, ground, a(alpha))
        }
    }

    /// The accent at a byte opacity on `ground`.
    pub(super) fn accent_at(self, alpha: u8, ground: Rgb) -> Rgb {
        mixed(self.accent, ground, a(alpha))
    }

    /// A thin divider or border on `ground`.
    pub(super) fn line(self, ground: Rgb) -> Rgb {
        self.muted_at(if self.dark { 62 } else { 90 }, ground)
    }

    pub(super) fn navigation_ink(self, selected: bool) -> Rgb {
        if selected { self.accent } else { self.muted }
    }
}

/// The weights of the application's typeface that the window writes in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Weight {
    #[default]
    Normal,
    SemiBold,
    /// The letters of the site's headings, for the name of a page, a device or a question.
    Title,
}

/// The application's typeface (`crate::font`) at each weight it is written in. One per process: every
/// window shares its bytes and identity, so a line shaped once is not shaped again.
pub(super) struct Faces {
    normal: Typeface,
    semibold: Typeface,
    title: Typeface,
}

impl Faces {
    pub(super) fn load() -> Result<Self, String> {
        let face = Typeface::embedded(crate::font::BYTES).map_err(str::to_owned)?;
        Ok(Self {
            normal: face.clone().weight(400),
            semibold: face.clone().weight(600),
            title: Typeface::embedded(crate::font::TITLE).map_err(str::to_owned)?,
        })
    }

    pub(super) fn of(&self, weight: Weight) -> &Typeface {
        match weight {
            Weight::Normal => &self.normal,
            Weight::SemiBold => &self.semibold,
            Weight::Title => &self.title,
        }
    }

    /// The advance of one line of `text`.
    pub(super) fn width(&self, text: &str, size: f32, weight: Weight) -> f32 {
        self.of(weight).width(text, size)
    }

    /// The height one line takes at `size`.
    pub(super) fn line_height(&self, size: f32) -> f32 {
        self.normal.measure(t!("Ag"), size).height
    }

    /// `text` cut with an ellipsis to fit `width` on `lines` lines.
    pub(super) fn clamp<'t>(
        &self,
        text: &'t str,
        size: f32,
        weight: Weight,
        width: f32,
        lines: usize,
    ) -> Cow<'t, str> {
        self.of(weight)
            .clamp(text, size, width.max(1.), lines.max(1))
    }
}

/// One run of text as it is written into a rectangle.
#[derive(Clone, Copy)]
pub(super) struct Text<'a> {
    pub(super) text: &'a str,
    pub(super) size: f32,
    pub(super) weight: Weight,
    pub(super) color: Rgb,
    pub(super) align: Align,
    /// How many lines it may take before it is cut with an ellipsis; zero for no limit.
    pub(super) lines: usize,
    /// Written in the system's monospace face, when there is one.
    pub(super) mono: bool,
}

impl<'a> Text<'a> {
    pub(super) fn new(text: &'a str, size: f32, color: Rgb) -> Self {
        Self {
            text,
            size,
            weight: Weight::Normal,
            color,
            align: Align::Start,
            lines: 1,
            mono: false,
        }
    }
    pub(super) fn mono(mut self) -> Self {
        self.mono = true;
        self
    }
    fn face<'f>(&self, faces: &'f Faces) -> &'f Typeface {
        if self.mono
            && let Some(mono) = super::fonts::system().and_then(|system| system.mono.as_ref())
        {
            return mono;
        }
        faces.of(self.weight)
    }
    pub(super) fn weight(mut self, weight: Weight) -> Self {
        self.weight = weight;
        self
    }
    /// The name of a page, a device or a question.
    pub(super) fn title(self) -> Self {
        self.weight(Weight::Title)
    }
    pub(super) fn semibold(self) -> Self {
        self.weight(Weight::SemiBold)
    }
    pub(super) fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }
    pub(super) fn center(self) -> Self {
        self.align(Align::Center)
    }
    pub(super) fn end(self) -> Self {
        self.align(Align::End)
    }
    pub(super) fn lines(mut self, lines: usize) -> Self {
        self.lines = lines;
        self
    }
    /// Wrapped to the width it is painted in, as many lines as it needs.
    pub(super) fn wrapped(self) -> Self {
        self.lines(0)
    }

    /// The text as it is written into `width`: wrapped, then cut to its lines.
    pub(super) fn fitted(&self, faces: &Faces, width: f32) -> Cow<'a, str> {
        let face = self.face(faces);
        let width = width.max(1.);
        // These letters have the Romanian s and t with a cedilla only, which is how they were drawn for long.
        if self.weight == Weight::Title && self.text.contains(['ș', 'ț', 'Ș', 'Ț']) {
            let text: String = self
                .text
                .chars()
                .map(|letter| match letter {
                    'ș' => 'ş',
                    'ț' => 'ţ',
                    'Ș' => 'Ş',
                    'Ț' => 'Ţ',
                    other => other,
                })
                .collect();
            let fitted = if self.lines == 0 {
                face.wrap(&text, self.size, width)
            } else {
                face.clamp(&text, self.size, width, self.lines)
            };
            return Cow::Owned(fitted.into_owned());
        }
        if self.lines == 0 {
            return face.wrap(self.text, self.size, width);
        }
        face.clamp(self.text, self.size, width, self.lines)
    }

    /// The height the text takes when written into `width`.
    pub(super) fn height(&self, faces: &Faces, width: f32) -> f32 {
        let fitted = self.fitted(faces, width);
        self.face(faces).measure(&fitted, self.size).height
    }

    /// The natural width of the text on one line.
    pub(super) fn width(&self, faces: &Faces) -> f32 {
        self.face(faces).width(self.text, self.size)
    }

    /// Write the text into `rect`, centred vertically.
    pub(super) fn paint<A: Copy>(self, scene: &mut Scene<A>, faces: &Faces, rect: Rect) {
        if self.text.is_empty() || rect.w <= 0. || rect.h <= 0. {
            return;
        }
        if self.lines == 1
            && let Some((arrow, points, rest, before)) = arrow_of(self.text)
        {
            return self.paint_with_arrow(scene, faces, rect, (arrow, points, rest, before));
        }
        let fitted = self.fitted(faces, rect.w);
        self.face(faces)
            .label(&fitted, self.size, ink(self.color))
            .align(self.align)
            .paint(scene, rect);
    }

    /// The arrow is drawn, as large as it would be written: the typeface has none, and the system's faces that do
    /// are read only after the window is on the screen.
    fn paint_with_arrow<A: Copy>(
        mut self,
        scene: &mut Scene<A>,
        faces: &Faces,
        rect: Rect,
        (arrow, points, rest, before): (&str, Points, &'a str, bool),
    ) {
        let own = self.face(faces).width(arrow, self.size);
        let gap = if rest.is_empty() {
            0.
        } else {
            self.face(faces).width(" ", self.size)
        };
        let words = self.face(faces).width(rest, self.size);
        // Half a unit over what was measured, or rounding would cut words that fit.
        let words = words.min((rect.w - own - gap).max(0.)) + 0.5;
        let all = own + gap + if rest.is_empty() { 0. } else { words };
        let x = match self.align {
            Align::Start => rect.x,
            Align::Center => rect.x + (rect.w - all) / 2.,
            Align::End => rect.x + rect.w - all,
        };
        let (arrow_x, words_x) = if before {
            (x, x + own + gap)
        } else {
            (x + words + gap, x)
        };
        let side = (self.size * 0.62).min(rect.h);
        let mark = Rect::new(
            arrow_x + (own - side) / 2.,
            rect.y + (rect.h - side) / 2.,
            side,
            side,
        );
        scene.shape(mark, points.shape(), ink(self.color));
        self.text = rest;
        self.align = Align::Start;
        self.paint(scene, faces, Rect::new(words_x, rect.y, words, rect.h));
    }
}

/// Where an arrow points.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Points {
    Up,
    Down,
    Right,
}

impl Points {
    /// A blade's end in a box of 10 by 10.
    fn shape(self) -> &'static xen::Shape {
        use std::sync::LazyLock;
        fn drawn(points: [(f32, f32); 3]) -> xen::Shape {
            let [first, second, third] = points;
            let outline = xen::Outline::new()
                .move_to(first.0, first.1)
                .line_to(second.0, second.1)
                .line_to(third.0, third.1)
                .close();
            xen::Shape::builder(Rect::new(0., 0., 10., 10.))
                .fill(&outline, xen::Fill::NonZero)
                .build()
        }
        static UP: LazyLock<xen::Shape> = LazyLock::new(|| drawn([(0.5, 8.), (5., 2.), (9.5, 8.)]));
        static DOWN: LazyLock<xen::Shape> =
            LazyLock::new(|| drawn([(0.5, 2.), (9.5, 2.), (5., 8.)]));
        static RIGHT: LazyLock<xen::Shape> =
            LazyLock::new(|| drawn([(2., 0.5), (8., 5.), (2., 9.5)]));
        match self {
            Self::Up => &UP,
            Self::Down => &DOWN,
            Self::Right => &RIGHT,
        }
    }
}

/// The arrow `text` begins or ends with, where it points, the words beside it, and whether it stands before them.
fn arrow_of(text: &str) -> Option<(&str, Points, &str, bool)> {
    let points = |letter| match letter {
        '▴' | '▲' => Some(Points::Up),
        '▾' | '▼' => Some(Points::Down),
        '▸' => Some(Points::Right),
        _ => None,
    };
    let (first, last) = (text.chars().next()?, text.chars().next_back()?);
    if let Some(points) = points(first) {
        let (arrow, rest) = text.split_at(first.len_utf8());
        if rest.is_empty() || rest.starts_with(' ') {
            return Some((arrow, points, rest.trim_start(), true));
        }
    }
    let points = points(last)?;
    let (words, arrow) = text.split_at(text.len() - last.len_utf8());
    let words = words.strip_suffix(' ')?;
    Some((arrow, points, words, false))
}

/// The colour of an extension's tone.
pub(super) fn tone(theme: Palette, tone: heresia_api::api::Tone) -> Rgb {
    use heresia_api::api::Tone;
    match tone {
        Tone::Good => (127, 214, 168),
        Tone::Warn => (238, 192, 120),
        Tone::Bad => (236, 120, 108),
        Tone::Accent => theme.accent,
    }
}

#[cfg(test)]
mod tests {
    use super::{Points, arrow_of};

    #[test]
    fn an_arrow_is_told_from_the_words_beside_it() {
        assert_eq!(arrow_of("▸"), Some(("▸", Points::Right, "", true)));
        assert_eq!(
            arrow_of("▾ Apps · 1"),
            Some(("▾", Points::Down, "Apps · 1", true))
        );
        assert_eq!(arrow_of("Time ▴"), Some(("▴", Points::Up, "Time", false)));
        assert_eq!(arrow_of("▸x"), None, "part of a word");
        assert_eq!(arrow_of("Apps"), None);
        assert_eq!(arrow_of(""), None);
    }
}
