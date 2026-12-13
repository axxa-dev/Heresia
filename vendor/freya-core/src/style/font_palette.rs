use crate::style::color::Color;

/// A color font palette and its optional entry overrides.
///
/// Use `From<u16>` to select a palette by index.
///
/// ```
/// # use freya_core::prelude::*;
/// let palette = FontPalette::new(1).with_override(0, Color::RED);
/// label().font_palette(palette).text("Hello");
/// ```
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FontPalette {
    pub index: u16,
    pub overrides: Vec<(u16, Color)>,
}

impl FontPalette {
    /// Select a palette by index.
    pub fn new(index: u16) -> Self {
        Self {
            index,
            overrides: Vec::new(),
        }
    }

    /// Override a palette entry by index.
    pub fn with_override(mut self, index: u16, color: impl Into<Color>) -> Self {
        self.overrides.push((index, color.into()));
        self
    }
}

impl From<u16> for FontPalette {
    fn from(index: u16) -> Self {
        Self::new(index)
    }
}
