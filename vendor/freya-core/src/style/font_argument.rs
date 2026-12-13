use freya_engine::prelude::{
    FontArguments,
    SkFontPalette,
    SkFontPaletteOverride,
    TextStyle,
    VariationPosition,
};

use crate::style::{
    font_palette::FontPalette,
    font_variation::FontVariation,
};

/// A setting applied to the selected typeface.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FontArgument {
    /// A coordinate on a variable font axis.
    Variation(FontVariation),
    /// A palette for a color font.
    Palette(FontPalette),
}

impl FontArgument {
    pub(crate) fn apply_all(arguments: &[Self], text_style: &mut TextStyle) {
        if arguments.is_empty() {
            return;
        }

        let mut coordinates = Vec::new();
        let mut palette = None;
        for argument in arguments {
            match argument {
                Self::Variation(variation) => coordinates.push(variation.coordinate()),
                Self::Palette(selection) => palette = Some(selection),
            }
        }

        coordinates.sort_unstable_by_key(|coordinate| *coordinate.axis);

        let overrides;
        let arguments = FontArguments::new().set_variation_design_position(VariationPosition {
            coordinates: &coordinates,
        });
        let arguments = if let Some(palette) = palette {
            overrides = palette
                .overrides
                .iter()
                .map(|&(index, color)| SkFontPaletteOverride {
                    index,
                    color: color.into(),
                })
                .collect::<Vec<_>>();
            arguments.set_palette(SkFontPalette {
                index: palette.index as i32,
                overrides: &overrides,
            })
        } else {
            arguments
        };
        text_style.set_font_arguments(&arguments);
    }

    pub(crate) fn overrides(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Variation(current), Self::Variation(previous)) => {
                current.tag() == previous.tag()
            }
            (Self::Palette(_), Self::Palette(_)) => true,
            _ => false,
        }
    }
}
