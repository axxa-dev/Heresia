//! The border of a panel. A window is one bar and panels (`heresia_api::layout`): the bar belongs to the window and
//! has none, every panel is drawn inside a fine border of its own, so that what is a panel can be seen. The room
//! between panels is a setting (`panel_gap`); at 0 the borders touch and read as the lines between panels.
use super::{
    Cx,
    paint::{Rgb, ink},
};
use heresia_api::layout::{Member, PanelKind};
use xen::Rect;

const RADIUS: f32 = 5.;

/// The room between two panels, and between a panel and the edge of the window or of the bar: what the person
/// chose, never more than the most there can be.
pub(super) fn gap(app: &crate::app::Workbench) -> f32 {
    f32::from(app.config.panel_gap.min(crate::config::PANEL_GAP_MAX))
}

/// Draw the border of a panel of `kind` at `rect`, and the `fill` inside it; returns the room inside the border,
/// which is where the panel draws what it holds.
pub(super) fn frame(cx: &mut Cx, rect: Rect, kind: PanelKind, fill: Rgb) -> Rect {
    debug_assert!(Member::Panel(kind).bordered());
    // A phone shows one panel, and the screen is its frame.
    if cx.ui.phone.on {
        cx.s.quad(rect, 0., ink(fill));
        return rect;
    }
    let edge = cx.t.muted_at(40, cx.t.background);
    cx.s.quad(rect, RADIUS, ink(edge));
    let inner = rect.inset(1., 1.);
    cx.s.quad(inner, RADIUS - 1., ink(fill));
    inner
}
