//! What a search command of an extension may ask for besides its action (`effect = "sparkle"`): a handful of golden sparks
//! falls out of the search field and is gone within a second. It covers nothing that is pressed, and with reduced motion
//! there is none.
use super::{Cx, glyph, paint::ink, ui};
use std::{sync::LazyLock, time::Duration};
use xen::{Outline, Rect, Shape};

const LENGTH: Duration = Duration::from_millis(700);
const COUNT: u16 = 22;

/// The four-pointed spark of the mark, in a square of 16.
static SPARK: LazyLock<Shape> = LazyLock::new(|| {
    let outline = Outline::new()
        .move_to(8., 0.)
        .line_to(9.8, 6.2)
        .line_to(16., 8.)
        .line_to(9.8, 9.8)
        .line_to(8., 16.)
        .line_to(6.2, 9.8)
        .line_to(0., 8.)
        .line_to(6.2, 6.2)
        .close();
    Shape::builder(Rect::new(0., 0., 16., 16.))
        .fill(&outline, xen::Fill::NonZero)
        .build()
});

/// Where one spark is after `part` of its way (0 to 1): its square in the units of a field that begins at (0, 0) and is
/// `width` wide, and how much of it is seen.
fn spark(index: u16, part: f32, width: f32) -> (Rect, f32) {
    // Spread evenly without a visible order, the same every time.
    let share = |step: f32| (f32::from(index) * step + 0.37).fract();
    let own = (part * 1.25 - share(0.618) * 0.25).clamp(0., 1.);
    let gone = 1. - (1. - own).powi(3);
    let size = 7. + 11. * share(0.755);
    let x = width * share(0.618) + (share(0.414) - 0.5) * 90. * gone;
    let y = (60. + 230. * share(0.303)) * gone;
    let seen = (own * 8.).min(1.) * (1. - own);
    (
        Rect::new(x - size / 2., y - size / 2., size, size),
        seen.sqrt(),
    )
}

pub(super) fn paint(cx: &mut Cx) {
    let Some((heresia_api::api::SearchEffect::Sparkle, since)) = cx.app.plugin_ui.search_effect
    else {
        return;
    };
    let passed = cx.s.now().saturating_duration_since(since);
    if passed >= LENGTH || ui::instant(cx.app) {
        cx.app.plugin_ui.search_effect = None;
        return;
    }
    let part = passed.as_secs_f32() / LENGTH.as_secs_f32();
    let (field, color) = (cx.ui.search.field(), ink(glyph::gold(cx.t)));
    for index in 0..COUNT {
        let (at, seen) = spark(index, part, field.w);
        cx.s.opacity(seen, |s| {
            s.shape(
                Rect::new(field.x + at.x, field.y + at.y, at.w, at.h),
                &SPARK,
                color,
            );
        });
    }
    cx.s.request_frame_in(Duration::from_millis(16));
}

#[cfg(test)]
mod tests {
    use super::{COUNT, spark};

    #[test]
    fn sparks_begin_and_end_unseen_and_only_fall() {
        for index in 0..COUNT {
            assert_eq!(spark(index, 0., 300.).1, 0.);
            assert_eq!(spark(index, 1., 300.).1, 0.);
            let heights: Vec<f32> = (0..=20)
                .map(|step| spark(index, step as f32 / 20., 300.).0)
                .map(|at| at.y + at.h / 2.)
                .collect();
            assert!(heights.is_sorted(), "{heights:?}");
        }
        assert!((0..COUNT).any(|index| spark(index, 0.4, 300.).1 > 0.5));
    }
}
