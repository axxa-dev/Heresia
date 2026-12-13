//! CPU rasterizer used by the canvas worker, never by the owner or the window.
#![forbid(unsafe_code)]

use heresia_api::surface::{COORDINATE_MAX, Point, Shape, raster::Layout};
use skia_safe::{AlphaType, Color, ColorType, ImageInfo, Paint, PaintStyle, Rect, surfaces};
use std::io;

#[derive(Default)]
pub struct Renderer {
    pixels: Vec<u8>,
}

impl Renderer {
    /// Draws a validated list onto a transparent surface, reusing the worker's pixel allocation.
    pub fn draw(&mut self, layout: Layout, shapes: &[Shape]) -> io::Result<&[u8]> {
        let len = layout.byte_len().ok_or(io::ErrorKind::InvalidData)?;
        self.pixels
            .try_reserve_exact(len.saturating_sub(self.pixels.len()))?;
        self.pixels.resize(len, 0);
        let (w, h) = layout.dimensions();
        let info = ImageInfo::new(
            (i32::from(w), i32::from(h)),
            ColorType::RGBA8888,
            AlphaType::Premul,
            None,
        );
        let mut surface = surfaces::wrap_pixels(&info, &mut self.pixels, usize::from(w) * 4, None)
            .ok_or_else(|| io::Error::other("could not create canvas surface"))?;
        let canvas = surface.canvas();
        canvas.clear(Color::TRANSPARENT);
        let (w, h) = (f32::from(w), f32::from(h));
        let units = f32::from(COORDINATE_MAX);
        let p = |point: Point| {
            (
                f32::from(point.x) / units * w,
                f32::from(point.y) / units * h,
            )
        };
        let scale = |length: u16| f32::from(length) / units * w.min(h);
        let mut paint = Paint::default();
        paint.set_anti_alias(true);
        for shape in shapes {
            let [r, g, b, a] = match *shape {
                Shape::Rect { rgba, .. }
                | Shape::Line { rgba, .. }
                | Shape::Circle { rgba, .. } => rgba,
            };
            paint.set_color(Color::from_argb(a, r, g, b));
            match *shape {
                Shape::Rect { from, to, .. } => {
                    let (x, y) = p(from);
                    let (right, bottom) = p(to);
                    paint.set_style(PaintStyle::Fill);
                    canvas.draw_rect(Rect::new(x, y, right, bottom), &paint);
                }
                Shape::Line {
                    from, to, width, ..
                } => {
                    paint
                        .set_style(PaintStyle::Stroke)
                        .set_stroke_width(scale(width).max(1.));
                    canvas.draw_line(p(from), p(to), &paint);
                }
                Shape::Circle { center, radius, .. } => {
                    paint.set_style(PaintStyle::Fill);
                    canvas.draw_circle(p(center), scale(radius), &paint);
                }
            }
        }
        drop(surface);
        Ok(&self.pixels)
    }
}
