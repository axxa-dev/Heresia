//! The window in small, in the colours of a theme: what a theme looks like before it is worn, and how Heresia is set now.
use super::super::{
    Action, Cx,
    paint::{Palette, ink},
};
use crate::config::ToolbarPosition;
use xen::{Rect, Scene};

/// Whether the bar of this window is at its foot.
pub(super) fn foot(cx: &Cx) -> bool {
    cx.app.config.header_position == ToolbarPosition::Bottom
}

pub(super) fn paint(s: &mut Scene<Action>, rect: Rect, theme: Palette, foot: bool) {
    let unit = rect.h / 84.;
    let line = theme.line(theme.background);
    s.quad(rect, 9., ink(theme.background));
    let bar_h = 13. * unit;
    let bar_y = if foot {
        rect.y + rect.h - bar_h
    } else {
        rect.y
    };
    let word = |s: &mut Scene<Action>, x: f32, y: f32, w: f32, color| {
        s.quad(Rect::new(x, y, w, 3. * unit), 1.5 * unit, ink(color));
    };
    let left = rect.x + 9. * unit;
    let wide = (rect.w - 18. * unit).max(0.);
    word(s, left, bar_y + 5. * unit, wide * 0.2, theme.text);
    for mark in 0..3 {
        let x = left + wide - (4. + 8. * mark as f32) * unit;
        let color = if mark == 0 { theme.accent } else { theme.muted };
        s.quad(
            Rect::new(x, bar_y + 4.5 * unit, 4. * unit, 4. * unit),
            unit,
            ink(color),
        );
    }
    let edge = if foot { bar_y } else { bar_y + bar_h };
    s.quad(Rect::new(rect.x, edge, rect.w, 1.), 0., ink(line));
    let mut y = if foot { rect.y } else { edge } + 6. * unit;
    // A graph on its panel.
    let panel = Rect::new(left, y, wide, 27. * unit);
    s.quad(panel, 4. * unit, ink(theme.line(theme.panel)));
    s.quad(panel.inset(1., 1.), 4. * unit - 1., ink(theme.panel));
    const HEIGHTS: [f32; 16] = [
        0.3, 0.42, 0.36, 0.55, 0.48, 0.7, 0.62, 0.5, 0.66, 0.84, 0.74, 0.92, 0.7, 0.58, 0.64, 0.5,
    ];
    let inner = panel.inset(5. * unit, 4. * unit);
    let step = inner.w / HEIGHTS.len() as f32;
    for (index, share) in HEIGHTS.into_iter().enumerate() {
        let tall = inner.h * share;
        let bar = Rect::new(
            inner.x + index as f32 * step,
            inner.y + inner.h - tall,
            step * 0.62,
            tall,
        );
        s.quad(bar, unit, ink(theme.accent));
    }
    y += panel.h + 5. * unit;
    // Rows, one of them chosen.
    for (index, share) in [0.42, 0.3, 0.36].into_iter().enumerate() {
        let row = Rect::new(left, y, wide, 9. * unit);
        if index == 0 {
            s.quad(row, 2.5 * unit, ink(theme.selected));
        }
        let middle = row.y + 3. * unit;
        word(s, left + 4. * unit, middle, wide * share, theme.text);
        word(s, left + wide * 0.8, middle, wide * 0.15, theme.muted);
        y += 9.5 * unit;
    }
}
