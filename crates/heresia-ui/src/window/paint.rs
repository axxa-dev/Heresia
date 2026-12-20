//! What every part of the window paints with: the palette, the typeface and the measured text.
use crate::config::Config;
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
        Self::with(config.dark, config.accent)
    }

    /// The colours of the dark or the light look around the person's accent.
    pub(super) fn with(dark: bool, [r, g, b]: [u8; 3]) -> Self {
        let accent = (r, g, b);
        if dark {
            Self {
                dark,
                background: BLACK,
                panel: BLACK,
                fill: BLACK,
                text: WHITE,
                muted: mixed(WHITE, BLACK, a(166)),
                accent,
                selected: mixed(accent, BLACK, a(58)),
                hover: mixed(WHITE, BLACK, a(14)),
            }
        } else {
            let background = (242, 248, 255);
            let muted = (81, 92, 106);
            Self {
                dark,
                background,
                panel: WHITE,
                text: (30, 38, 45),
                muted,
                fill: (219, 232, 242),
                accent,
                selected: mixed(accent, background, a(64)),
                hover: mixed(muted, background, a(20)),
            }
        }
    }

    /// The muted tone at a byte opacity on `ground`. In the dark look muted text is white at 166, so
    /// its tints are taken from white, the colour it was a translucent coat of.
    pub(super) fn muted_at(self, alpha: u8, ground: Rgb) -> Rgb {
        if self.dark {
            mixed(WHITE, ground, a(166) * a(alpha))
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
        self.muted_at(if self.dark { 78 } else { 106 }, ground)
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
    Bold,
}

/// The application's typeface (`crate::font`) at each weight it is written in. One per process: every
/// window shares its bytes and identity, so a line shaped once is not shaped again.
pub(super) struct Faces {
    normal: Typeface,
    semibold: Typeface,
    bold: Typeface,
}

impl Faces {
    pub(super) fn load() -> Result<Self, String> {
        let face = Typeface::embedded(crate::font::BYTES).map_err(str::to_owned)?;
        Ok(Self {
            normal: face.clone().weight(400),
            semibold: face.clone().weight(600),
            bold: face.weight(700),
        })
    }

    pub(super) fn of(&self, weight: Weight) -> &Typeface {
        match weight {
            Weight::Normal => &self.normal,
            Weight::SemiBold => &self.semibold,
            Weight::Bold => &self.bold,
        }
    }

    /// The advance of one line of `text`.
    pub(super) fn width(&self, text: &str, size: f32, weight: Weight) -> f32 {
        self.of(weight).width(text, size)
    }

    /// The height one line takes at `size`.
    pub(super) fn line_height(&self, size: f32) -> f32 {
        self.normal.measure("Ag", size).height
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
    pub(super) fn bold(self) -> Self {
        self.weight(Weight::Bold)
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
        let fitted = self.fitted(faces, rect.w);
        self.face(faces)
            .label(&fitted, self.size, ink(self.color))
            .align(self.align)
            .paint(scene, rect);
    }
}

/// The colour of an extension's tone.
pub(super) fn tone(theme: Palette, tone: heresia_api::api::Tone) -> Rgb {
    use heresia_api::api::Tone;
    match tone {
        Tone::Good => (112, 200, 141),
        Tone::Warn => (213, 165, 90),
        Tone::Bad => (231, 107, 102),
        Tone::Accent => theme.accent,
    }
}
