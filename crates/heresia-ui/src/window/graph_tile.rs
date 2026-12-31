//! A measurement as a tile: its last samples behind its value now, and its name on the tile's top edge. The graph
//! bar shows the pinned measurements as such tiles, and the window of the detached graphs shows its own, larger.
use super::{
    charts,
    paint::{Faces, Palette, Rgb, Text, ink, mixed},
};
use heresia_core::performance::Sample;
use xen::{Rect, Scene};

/// What a tile shows.
pub(super) struct Tile<'a> {
    /// The device and the measurement, on the top edge.
    pub legend: &'a str,
    /// The value now, as it is read.
    pub value: &'a str,
    pub color: Rgb,
    /// Whether the measurement has a reading now: one that has none is muted.
    pub available: bool,
    pub history: &'a [Sample],
    pub bounds: Option<(f64, f64)>,
}

/// The sizes of a tile's words.
#[derive(Clone, Copy)]
pub(super) struct Size {
    pub value: f32,
    pub legend: f32,
}

/// A tile of the graph bar.
pub(super) const BAR: Size = Size {
    value: 16.,
    legend: 9.,
};
/// A card of the detached graphs.
pub(super) const PANEL: Size = Size {
    value: 24.,
    legend: 11.,
};

/// How a tile is being used.
#[derive(Clone, Copy, Default)]
pub(super) struct Face {
    pub hovered: bool,
    pub focused: bool,
    /// Held over a place where letting go does something else than putting it down: its edge says so.
    pub marked: bool,
}

/// The card of a tile at `rect`: what is under the half of the legend that stands above it.
pub(super) fn card(rect: Rect, size: Size) -> Rect {
    let above = ((size.legend + 1.) / 2.).round();
    Rect::new(rect.x, rect.y + above, rect.w, rect.h - above - 1.)
}

/// How large `value` is written in `room`: as large as `size`, and smaller in a narrow tile. A number that is cut says
/// something else than it means.
fn value_size(faces: &Faces, value: &str, size: f32, room: f32) -> f32 {
    let wide = Text::new(value, size, Rgb::default())
        .semibold()
        .width(faces);
    if wide <= room {
        return size;
    }
    // Rounded down to half a point, so that a value that changes does not make its letters tremble.
    ((size * room.max(0.) / wide * 2.).floor() / 2.).max(8.)
}

/// Paint `tile` at `rect`, on a surface of colour `ground`. `id` names the measurement, so its line is drawn again
/// only when its samples change.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint<A: Copy>(
    s: &mut Scene<A>,
    faces: &Faces,
    theme: Palette,
    cache: &mut charts::Cache,
    rect: Rect,
    id: u64,
    tile: &Tile,
    size: Size,
    ground: Rgb,
    face: Face,
) {
    let surface = if face.hovered {
        mixed(theme.fill, ground, 110. / 255.)
    } else {
        ground
    };
    let edge = if face.focused || face.marked {
        theme.accent
    } else {
        mixed(tile.color, surface, 150. / 255.)
    };
    let card = card(rect, size);
    charts::card(
        s,
        cache,
        card,
        7.,
        (edge, surface),
        id,
        tile.history,
        tile.bounds,
        tile.color,
    );
    Text::new(
        tile.value,
        value_size(faces, tile.value, size.value, card.w - 12.),
        if tile.available {
            theme.text
        } else {
            theme.muted
        },
    )
    .semibold()
    .center()
    .paint(s, faces, card);
    // The legend sits on the tile's top edge, on a patch of the surface the tile is on.
    let room = (rect.w - 14.).max(0.);
    let label = Text::new(tile.legend, size.legend, theme.muted).center();
    let width = (label.width(faces) + 6.).min(room);
    let chip = Rect::new(
        rect.x + (rect.w - width) / 2.,
        rect.y,
        width,
        size.legend + 3.,
    );
    s.quad(chip, 0., ink(ground));
    label.paint(s, faces, chip.inset(3., 0.));
}
