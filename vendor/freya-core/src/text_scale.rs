//! Window command for changing the relative text scale without resizing controls.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextScaleChanged(pub f32);

pub(crate) fn normalize(scale: f32) -> f32 {
    if scale.is_finite() {
        scale.clamp(0.25, 4.0)
    } else {
        1.0
    }
}
