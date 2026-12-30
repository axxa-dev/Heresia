//! Hosted surfaces. Coordinates are normalized to 0..=10,000 in the clipped canvas.
use serde::{Deserialize, Serialize};

#[doc(hidden)]
pub mod raster;

pub const COORDINATE_MAX: u16 = 10_000;
pub const MAX_CANVASES: usize = 4;
/// The pages of one extension that can be mounted at once: the page that is shown and a panel at each side of it.
pub const MAX_MOUNTS: usize = 3;
pub const MAX_SHAPES: usize = 128;
pub const MAX_VIEWPORT: u16 = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub x: u16,
    pub y: u16,
}

impl Point {
    fn valid(self) -> bool {
        self.x <= COORDINATE_MAX && self.y <= COORDINATE_MAX
    }
}

/// Pixel-independent drawing instructions; RGBA is straight alpha, not premultiplied.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Shape {
    Rect {
        from: Point,
        to: Point,
        rgba: [u8; 4],
    },
    Line {
        from: Point,
        to: Point,
        width: u16,
        rgba: [u8; 4],
    },
    Circle {
        center: Point,
        radius: u16,
        rgba: [u8; 4],
    },
}

impl Shape {
    fn valid(&self) -> bool {
        match *self {
            Self::Rect { from, to, .. } => {
                from.valid() && to.valid() && from.x < to.x && from.y < to.y
            }
            Self::Line {
                from, to, width, ..
            } => from.valid() && to.valid() && (1..=1000).contains(&width),
            Self::Circle { center, radius, .. } => center.valid() && (1..=5000).contains(&radius),
        }
    }
}

/// A replacement display list, with an increasing sequence per canvas and mount.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub page: String,
    pub mount: u64,
    pub canvas: String,
    pub sequence: u64,
    pub shapes: Vec<Shape>,
}

impl Frame {
    pub fn valid(&self) -> bool {
        crate::api::valid_id(&self.page)
            && crate::api::valid_id(&self.canvas)
            && self.mount != 0
            && self.sequence != 0
            && self.shapes.len() <= MAX_SHAPES
            && self.shapes.iter().all(Shape::valid)
    }
}

/// Events owned by one mounted page. No global pointer positions or keystrokes are exposed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Input {
    Open,
    Close,
    Resize {
        width: u16,
        height: u16,
    },
    Focus {
        focused: bool,
    },
    CanvasResize {
        canvas: String,
        width: u16,
        height: u16,
    },
    /// `point` is absent for a keyboard or accessibility activation.
    Activate {
        canvas: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        point: Option<Point>,
    },
}

impl Input {
    /// Checks viewport dimensions and normalized coordinates.
    pub fn valid(&self) -> bool {
        let size = |w, h| (1..=MAX_VIEWPORT).contains(&w) && (1..=MAX_VIEWPORT).contains(&h);
        match self {
            Self::Open | Self::Close | Self::Focus { .. } => true,
            Self::Resize { width, height } | Self::CanvasResize { width, height, .. } => {
                size(*width, *height)
            }
            Self::Activate { point, .. } => point.is_none_or(Point::valid),
        }
    }

    /// Returns the canvas targeted by this input, if any.
    pub fn canvas(&self) -> Option<&str> {
        match self {
            Self::CanvasResize { canvas, .. } | Self::Activate { canvas, .. } => Some(canvas),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_rejects_out_of_bounds_geometry_and_excess_work() {
        let shape = Shape::Circle {
            center: Point { x: 5_000, y: 5_000 },
            radius: 100,
            rgba: [255; 4],
        };
        let mut frame = Frame {
            page: "plot".into(),
            mount: 1,
            canvas: "graph".into(),
            sequence: 1,
            shapes: vec![shape.clone(); MAX_SHAPES],
        };
        assert!(frame.valid());
        frame.shapes.push(shape);
        assert!(!frame.valid());
        frame.shapes = vec![Shape::Rect {
            from: Point { x: 0, y: 0 },
            to: Point {
                x: COORDINATE_MAX + 1,
                y: 100,
            },
            rgba: [255; 4],
        }];
        assert!(!frame.valid());
        frame.shapes.clear();
        assert!(frame.valid(), "an empty frame clears the canvas");
    }
}
