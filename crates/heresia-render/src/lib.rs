//! CPU rasterizer used by the canvas worker, never by the owner or the window.
#![forbid(unsafe_code)]

use heresia_api::surface::{COORDINATE_MAX, Point, Shape, raster::Layout};
use std::io;
use xen_draw::Canvas;
use xen_scene::{Fill, Outline, Rect, Stroke};

#[derive(Default)]
pub struct Renderer {
    pixels: Vec<u8>,
    canvas: Canvas,
}

/// A colour as the canvas takes it: opaque `0xRRGGBB` and an opacity.
fn ink([r, g, b, a]: [u8; 4]) -> (u32, f32) {
    (u32::from_be_bytes([0, r, g, b]), f32::from(a) / 255.)
}

impl Renderer {
    /// Draws a validated list onto a transparent surface, reusing the worker's pixel allocation.
    pub fn draw(&mut self, layout: Layout, shapes: &[Shape]) -> io::Result<&[u8]> {
        let len = layout.byte_len().ok_or(io::ErrorKind::InvalidData)?;
        self.pixels
            .try_reserve_exact(len.saturating_sub(self.pixels.len()))?;
        self.pixels.clear();
        self.pixels.resize(len, 0);
        let (w, h) = layout.dimensions();
        let mut frame = self
            .canvas
            .begin(&mut self.pixels, u32::from(w), u32::from(h))
            .ok_or_else(|| io::Error::other("could not create canvas surface"))?;
        let (w, h) = (f32::from(w), f32::from(h));
        let units = f32::from(COORDINATE_MAX);
        let p = |point: Point| {
            (
                f32::from(point.x) / units * w,
                f32::from(point.y) / units * h,
            )
        };
        let scale = |length: u16| f32::from(length) / units * w.min(h);
        for shape in shapes {
            match *shape {
                Shape::Rect { from, to, rgba } => {
                    let (x, y) = p(from);
                    let (right, bottom) = p(to);
                    let (left, top) = (x.min(right), y.min(bottom));
                    let rect = Rect::new(left, top, (right - x).abs(), (bottom - y).abs());
                    let (color, opacity) = ink(rgba);
                    frame.fill(
                        &Outline::new().rect(rect, 0.),
                        Fill::NonZero,
                        color,
                        opacity,
                    );
                }
                Shape::Line {
                    from,
                    to,
                    width,
                    rgba,
                } => {
                    let (x, y) = p(from);
                    let (x2, y2) = p(to);
                    let (color, opacity) = ink(rgba);
                    frame.stroke(
                        &Outline::new().move_to(x, y).line_to(x2, y2),
                        Stroke::new(scale(width).max(1.)),
                        color,
                        opacity,
                    );
                }
                Shape::Circle {
                    center,
                    radius,
                    rgba,
                } => {
                    let (x, y) = p(center);
                    let (color, opacity) = ink(rgba);
                    frame.fill(
                        &Outline::new().circle(x, y, scale(radius)),
                        Fill::NonZero,
                        color,
                        opacity,
                    );
                }
            }
        }
        Ok(&self.pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
        let i = (y * 100 + x) * 4;
        pixels[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn shapes_land_in_their_pixels_and_a_reused_buffer_starts_transparent() {
        let layout = Layout::fit(100, 100).unwrap();
        let point = |x, y| Point { x, y };
        let mut renderer = Renderer::default();
        let pixels = renderer
            .draw(
                layout,
                &[
                    Shape::Rect {
                        from: point(5000, 0),
                        to: point(0, 10_000),
                        rgba: [255, 0, 0, 255],
                    },
                    Shape::Circle {
                        center: point(7500, 7500),
                        radius: 1000,
                        rgba: [0, 0, 255, 128],
                    },
                    Shape::Line {
                        from: point(5000, 2000),
                        to: point(10_000, 2000),
                        width: 400,
                        rgba: [0, 255, 0, 255],
                    },
                ],
            )
            .unwrap()
            .to_vec();
        // An inverted rectangle still covers the area between its corners.
        assert_eq!(at(&pixels, 25, 50), [255, 0, 0, 255]);
        assert_eq!(at(&pixels, 75, 50), [0; 4]);
        // Half-transparent ink is premultiplied.
        let [r, g, b, a] = at(&pixels, 75, 75);
        assert_eq!((r, g), (0, 0));
        assert!((127..=129).contains(&a) && b == a, "{:?}", [r, g, b, a]);
        assert_eq!(at(&pixels, 80, 20), [0, 255, 0, 255]);
        assert_eq!(at(&pixels, 80, 30), [0; 4]);

        let pixels = renderer.draw(layout, &[]).unwrap();
        assert!(pixels.iter().all(|&byte| byte == 0));
    }
}
