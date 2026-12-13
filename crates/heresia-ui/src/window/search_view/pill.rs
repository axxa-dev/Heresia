//! The shape of the header's search control as it grows from the magnifier button into its field
//! and shrinks back.
//!
//! It is ONE shape followed from the button to the field: its width, its corners, its outline and
//! the share of the field that shows all move on the one progress of `ui::use_presence`, and the
//! right edge, where the magnifier is, never moves. The field grows out of the button and does not
//! replace it. Pure rules, no toolkit, so that they are tested on their own.
use super::*;

/// Where the shape is at one moment of its move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::window) struct SearchMorph {
    /// How wide the shape is: [`SearchPill::SIZE`] as the button, the width of the field as the
    /// field. The right edge is fixed, so this is also how far the left edge has travelled.
    pub width: f32,
    /// The radius of its corners.
    pub radius: f32,
    /// How much of what the field holds shows, 0 to 1: nothing while the shape is still little more
    /// than the button, so that a word cut in half by its edge is never drawn.
    pub content: f32,
    /// How much of the outline shows, 0 to 1: none as the plain button, all of it as the field.
    pub border: f32,
}

pub(in crate::window) struct SearchPill;

impl SearchPill {
    /// The width and height of the button, and the height of the field: opening only grows the
    /// shape sideways.
    pub const SIZE: f32 = ui::ICON_BUTTON_SIZE;
    /// The widest the field grows: a line that what is typed can be read along.
    pub const FIELD_MAX: f32 = 440.;
    /// The air the field keeps from the left edge of the window, whose outermost pixels are its
    /// resize border.
    pub const MARGIN: f32 = 8.;
    /// The narrowest field that has room for the clear button beside a text that can be read.
    pub const CLEAR_MIN: f32 = 128.;
    /// The corners of the button, as those of every icon button of the header, and of the field.
    pub const BUTTON_RADIUS: f32 = 6.;
    pub const FIELD_RADIUS: f32 = 8.;
    /// The progress from which what the field holds starts to show.
    const CONTENT_FROM: f32 = 0.4;

    /// How wide the field is when its right edge is `room` pixels from the left edge of the window:
    /// all the room that is left after the margin, up to [`SearchPill::FIELD_MAX`], and never less
    /// than the button.
    pub fn field_width(room: f32) -> f32 {
        if room.is_finite() {
            (room - Self::MARGIN).clamp(Self::SIZE, Self::FIELD_MAX)
        } else {
            Self::SIZE
        }
    }

    /// The shape when it is `progress` (0 the button, 1 the field) of the way, for a field
    /// `field_width` wide. The progress is already eased by `ui::use_presence`, so the shape follows
    /// it as it is; it is never beyond either end.
    pub fn at(progress: f32, field_width: f32) -> SearchMorph {
        let progress = if progress.is_finite() {
            progress.clamp(0., 1.)
        } else {
            0.
        };
        let field = if field_width.is_finite() {
            field_width.clamp(Self::SIZE, Self::FIELD_MAX)
        } else {
            Self::SIZE
        };
        // Both ends exactly, not merely to within the rounding of a sum.
        let between = |from: f32, to: f32| from * (1. - progress) + to * progress;
        SearchMorph {
            width: between(Self::SIZE, field),
            radius: between(Self::BUTTON_RADIUS, Self::FIELD_RADIUS),
            content: ((progress - Self::CONTENT_FROM) / (1. - Self::CONTENT_FROM)).clamp(0., 1.),
            border: progress,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_is_the_button_and_open_is_the_field() {
        let field = SearchPill::field_width(1000.);
        assert_eq!(field, SearchPill::FIELD_MAX);
        assert_eq!(
            SearchPill::at(0., field),
            SearchMorph {
                width: SearchPill::SIZE,
                radius: SearchPill::BUTTON_RADIUS,
                content: 0.,
                border: 0.,
            }
        );
        assert_eq!(
            SearchPill::at(1., field),
            SearchMorph {
                width: field,
                radius: SearchPill::FIELD_RADIUS,
                content: 1.,
                border: 1.,
            }
        );
    }

    #[test]
    fn the_shape_grows_on_one_progress_and_never_shrinks_while_it_does() {
        let field = SearchPill::field_width(300.);
        let mut last = SearchPill::at(0., field);
        for step in 1..=100 {
            let morph = SearchPill::at(step as f32 / 100., field);
            assert!(morph.width >= last.width, "width at step {step}");
            assert!(morph.radius >= last.radius, "radius at step {step}");
            assert!(morph.content >= last.content, "content at step {step}");
            assert!(morph.border >= last.border, "border at step {step}");
            last = morph;
        }
        let halfway = SearchPill::at(0.5, field).width;
        assert!(
            halfway > SearchPill::SIZE && halfway < field,
            "halfway it is neither the button nor the field: {halfway}"
        );
    }

    #[test]
    fn progress_beyond_either_end_is_that_end() {
        let field = SearchPill::field_width(1000.);
        let (closed, open) = (SearchPill::at(0., field), SearchPill::at(1., field));
        for progress in [-3., -0.001, f32::NEG_INFINITY, f32::INFINITY, f32::NAN] {
            assert_eq!(SearchPill::at(progress, field), closed, "{progress}");
        }
        for progress in [1.001, 9.] {
            assert_eq!(SearchPill::at(progress, field), open, "{progress}");
        }
    }

    #[test]
    fn the_field_is_never_wider_than_the_room_nor_narrower_than_the_button() {
        for room in [
            f32::NEG_INFINITY,
            -50.,
            0.,
            20.,
            33.9,
            34.,
            41.9,
            42.,
            100.,
            300.,
            447.9,
            448.,
            449.,
            900.,
            f32::MAX,
            f32::INFINITY,
            f32::NAN,
        ] {
            let width = SearchPill::field_width(room);
            assert!(
                (SearchPill::SIZE..=SearchPill::FIELD_MAX).contains(&width),
                "{room}: {width}"
            );
            if room.is_finite() && room >= SearchPill::SIZE + SearchPill::MARGIN {
                assert!(
                    width <= room - SearchPill::MARGIN,
                    "the margin is kept at {room}"
                );
            }
        }
        assert_eq!(
            SearchPill::field_width(SearchPill::FIELD_MAX + SearchPill::MARGIN),
            SearchPill::FIELD_MAX
        );
        assert_eq!(
            SearchPill::field_width(SearchPill::SIZE + SearchPill::MARGIN),
            SearchPill::SIZE
        );
        assert_eq!(
            SearchPill::field_width(SearchPill::SIZE + SearchPill::MARGIN + 100.),
            SearchPill::SIZE + 100.,
            "a narrow window gives the field exactly what is left"
        );
    }

    #[test]
    fn the_shape_is_never_wider_than_the_field_asked_for_nor_narrower_than_the_button() {
        for field in [
            f32::NEG_INFINITY,
            0.,
            SearchPill::SIZE,
            200.,
            5000.,
            f32::NAN,
        ] {
            for step in 0..=20 {
                let morph = SearchPill::at(step as f32 / 20., field);
                assert!(
                    (SearchPill::SIZE..=SearchPill::FIELD_MAX).contains(&morph.width),
                    "{field} at step {step}: {}",
                    morph.width
                );
            }
        }
        assert_eq!(SearchPill::at(1., 5000.).width, SearchPill::FIELD_MAX);
        assert_eq!(SearchPill::at(1., 200.).width, 200.);
    }

    #[test]
    fn the_content_waits_until_the_shape_is_wide_enough_to_show_it() {
        let field = SearchPill::field_width(1000.);
        assert_eq!(SearchPill::at(0.2, field).content, 0.);
        assert_eq!(SearchPill::at(SearchPill::CONTENT_FROM, field).content, 0.);
        let halfway = SearchPill::at(0.7, field).content;
        assert!((halfway - 0.5).abs() < 1e-6, "{halfway}");
        assert_eq!(SearchPill::at(1., field).content, 1.);
    }
}
