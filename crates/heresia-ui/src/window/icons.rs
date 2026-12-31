//! The pictures of applications (their desktop icons), decoded off the window's thread and kept while rows show
//! them. A picture still being decoded, or one that cannot be read, is drawn as the fallback glyph.
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        Arc, Mutex,
        mpsc::{Sender, channel},
    },
    time::{Duration, Instant},
};
use xen::{Picture, Redraw};

/// Visible rows share one thumbnail; a short grace keeps it through quick scrolling without keeping unused
/// rasters indefinitely.
const GRACE: Duration = Duration::from_secs(2);
/// The most pictures kept, whatever their age.
const KEPT: usize = 256;
/// The largest encoded icon decoded; a bigger file is drawn as the fallback.
const MAX_BYTES: usize = 2 << 20;

type Key = (u64, u32);

enum Entry {
    Pending,
    Ready(Picture),
    Failed,
}

struct Job {
    key: Key,
    bytes: Arc<[u8]>,
    svg: bool,
}

#[derive(Default)]
struct Done {
    results: Vec<(Key, Option<Picture>)>,
    redraw: Option<Redraw>,
}

/// The decoded icons of one window.
#[derive(Default)]
pub(super) struct Icons {
    entries: HashMap<Key, (Entry, Instant)>,
    jobs: Option<Sender<Job>>,
    done: Arc<Mutex<Done>>,
}

/// The identity of an icon: where it came from.
pub(super) fn identity(uri: &str) -> u64 {
    let mut key = DefaultHasher::new();
    ("application-icon", uri).hash(&mut key);
    key.finish()
}

impl Icons {
    pub(super) fn mounted(&mut self, redraw: Redraw) {
        self.done.lock().unwrap_or_else(|e| e.into_inner()).redraw = Some(redraw);
    }

    fn worker(&mut self) -> Option<&Sender<Job>> {
        if self.jobs.is_none() {
            let (send, receive) = channel::<Job>();
            let done = Arc::clone(&self.done);
            let started = std::thread::Builder::new()
                .name("icons".to_owned())
                .spawn(move || {
                    while let Ok(job) = receive.recv() {
                        let picture = decode(&job.bytes, job.svg, job.key.1);
                        let mut done = done.lock().unwrap_or_else(|e| e.into_inner());
                        done.results.push((job.key, picture));
                        if let Some(redraw) = &done.redraw {
                            redraw.request();
                        }
                    }
                })
                .is_ok();
            if started {
                self.jobs = Some(send);
            }
        }
        self.jobs.as_ref()
    }

    /// Take what the decoder finished and forget what no row asked for lately. Called once per frame.
    pub(super) fn frame(&mut self, now: Instant) {
        let results =
            std::mem::take(&mut self.done.lock().unwrap_or_else(|e| e.into_inner()).results);
        for (key, picture) in results {
            if let Some((entry, _)) = self.entries.get_mut(&key) {
                *entry = picture.map_or(Entry::Failed, Entry::Ready);
            }
        }
        self.entries.retain(|_, (entry, used)| {
            matches!(entry, Entry::Pending) || now.saturating_duration_since(*used) < GRACE
        });
    }

    /// The icon `id` at `pixels` physical pixels, when it is decoded. The first ask starts the decoding.
    pub(super) fn get(
        &mut self,
        id: u64,
        bytes: &Arc<[u8]>,
        svg: bool,
        pixels: u32,
        now: Instant,
    ) -> Option<&Picture> {
        let key = (id, pixels.clamp(8, 256));
        if !self.entries.contains_key(&key) {
            if self.entries.len() >= KEPT || bytes.len() > MAX_BYTES {
                return None;
            }
            let job = Job {
                key,
                bytes: Arc::clone(bytes),
                svg,
            };
            let sent = self.worker().is_some_and(|jobs| jobs.send(job).is_ok());
            let entry = if sent { Entry::Pending } else { Entry::Failed };
            self.entries.insert(key, (entry, now));
        }
        let (entry, used) = self.entries.get_mut(&key)?;
        *used = now;
        match entry {
            Entry::Ready(picture) => Some(picture),
            Entry::Pending | Entry::Failed => None,
        }
    }
}

/// An icon file as straight RGBA at `size` pixels a side: an SVG is drawn at that size, a PNG is decoded as it is.
fn decode(bytes: &[u8], svg: bool, size: u32) -> Option<Picture> {
    if svg {
        let options = resvg::usvg::Options::default();
        // An icon is read from its own bytes: a picture it names on disk is not opened.
        let resolvers = resvg::usvg::Resolvers {
            image_href: resvg::usvg::ImageHrefResolver {
                resolve_string: Box::new(|_, _, _| None),
                ..resvg::usvg::ImageHrefResolver::default()
            },
        };
        let tree = resvg::usvg::Tree::from_data(bytes, &options, &resolvers).ok()?;
        let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size)?;
        let view = tree.size();
        let scale = (size as f32 / view.width()).min(size as f32 / view.height());
        let (dx, dy) = (
            (size as f32 - view.width() * scale) / 2.,
            (size as f32 - view.height() * scale) / 2.,
        );
        let transform =
            resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(dx, dy);
        resvg::render(&tree, transform, &mut pixmap.as_mut());
        let mut rgba = pixmap.take();
        unpremultiply(&mut rgba);
        return Picture::rgba(size, size, rgba);
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = {
        let info = reader.info();
        (info.width, info.height)
    };
    if width == 0 || height == 0 || width > 1024 || height > 1024 {
        return None;
    }
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(info.buffer_size());
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => pixels,
        png::ColorType::Rgb => pixels
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => pixels
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => pixels.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    Picture::rgba(info.width, info.height, rgba)
}

/// The rasterizer writes premultiplied pixels; a picture of the engine takes straight ones.
fn unpremultiply(rgba: &mut [u8]) {
    for pixel in rgba.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_svg_icon_is_drawn_at_the_asked_size_and_garbage_is_refused() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" fill="#ff0000"/></svg>"##;
        assert!(decode(svg, true, 32).is_some());
        assert!(decode(b"not an icon", true, 32).is_none());
        assert!(decode(b"not an icon", false, 32).is_none());
    }
}
