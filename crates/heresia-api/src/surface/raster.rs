//! Private transport between application programs; not part of the guest ABI.
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, Read, Write},
    sync::Arc,
};

pub const MARKER: u8 = 0;
pub const BYTES_PER_SECOND: usize = 48 * 1024 * 1024;
pub const MAX_BITMAP_BYTES: usize = 4 * MAX_PIXELS;
const MAX_EDGE: u16 = 2048;
const MAX_PIXELS: usize = 1024 * 1024;
const HEADER_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    width: u16,
    height: u16,
}

impl Layout {
    /// Fit the viewport with one scale factor. The window can composite a larger viewport.
    pub fn fit(width: u16, height: u16) -> Option<Self> {
        if !(1..=super::MAX_VIEWPORT).contains(&width)
            || !(1..=super::MAX_VIEWPORT).contains(&height)
        {
            return None;
        }
        let scale = (f64::from(MAX_EDGE) / f64::from(width.max(height)))
            .min((MAX_PIXELS as f64 / (f64::from(width) * f64::from(height))).sqrt())
            .min(1.);
        Some(Self {
            width: (f64::from(width) * scale).floor().max(1.) as u16,
            height: (f64::from(height) * scale).floor().max(1.) as u16,
        })
    }

    pub fn dimensions(self) -> (u16, u16) {
        (self.width, self.height)
    }

    pub fn byte_len(self) -> Option<usize> {
        let pixels = usize::from(self.width) * usize::from(self.height);
        (self.width <= MAX_EDGE && self.height <= MAX_EDGE && (1..=MAX_PIXELS).contains(&pixels))
            .then(|| pixels * 4)
    }
}

/// Tightly packed RGBA8888, premultiplied alpha, top to bottom. Cloning only shares the allocation.
#[derive(Clone, Debug)]
pub struct Bitmap {
    pub layout: Layout,
    bytes: Arc<Vec<u8>>,
}

impl Bitmap {
    pub fn read(layout: Layout, mut input: impl Read) -> io::Result<Self> {
        let len = layout.byte_len().ok_or(io::ErrorKind::InvalidData)?;
        let mut bytes = vec![0; len];
        input.read_exact(&mut bytes)?;
        Ok(Self {
            layout,
            bytes: Arc::new(bytes),
        })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl PartialEq for Bitmap {
    fn eq(&self, other: &Self) -> bool {
        self.layout == other.layout && Arc::ptr_eq(&self.bytes, &other.bytes)
    }
}

impl AsRef<[u8]> for Bitmap {
    fn as_ref(&self) -> &[u8] {
        self.bytes()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Header {
    pub page: String,
    pub mount: u64,
    pub canvas: String,
    pub serial: u64,
    pub viewport: (u16, u16),
}

impl Header {
    pub fn layout(&self) -> Option<Layout> {
        if self.mount == 0
            || self.serial == 0
            || !crate::api::valid_id(&self.page)
            || !crate::api::valid_id(&self.canvas)
        {
            return None;
        }
        Layout::fit(self.viewport.0, self.viewport.1)
    }

    /// The caller already consumed the marker. Validate before reading or allocating pixels.
    pub fn read(mut input: impl BufRead) -> io::Result<Self> {
        let mut bytes = Vec::new();
        (&mut input)
            .take(HEADER_BYTES as u64)
            .read_until(b'\n', &mut bytes)?;
        if bytes.pop() != Some(b'\n') {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let header: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        header.layout().ok_or(io::ErrorKind::InvalidData)?;
        Ok(header)
    }

    pub fn write(&self, mut output: impl Write, pixels: &[u8]) -> io::Result<()> {
        if self.layout().and_then(Layout::byte_len) != Some(pixels.len()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        output.write_all(&[MARKER])?;
        serde_json::to_writer(&mut output, self).map_err(io::Error::other)?;
        output.write_all(b"\n")?;
        output.write_all(pixels)?;
        output.flush()
    }
}

pub struct Frame {
    pub header: Header,
    pub bitmap: Bitmap,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_viewports_keep_their_aspect_ratio_and_bound_memory() {
        let layout = Layout::fit(8192, 4096).unwrap();
        let (width, height) = layout.dimensions();
        assert!(width.abs_diff(height * 2) <= 1);
        assert!(layout.byte_len().unwrap() <= MAX_BITMAP_BYTES);
        assert_eq!(Layout::fit(8192, 1).unwrap().dimensions(), (2048, 1));
        assert!(Layout::fit(8193, 1).is_none());
        assert!(Layout::fit(0, 1).is_none());
    }

    #[test]
    fn oversized_or_truncated_bitmaps_are_refused() {
        let invalid = Layout {
            width: 2048,
            height: 2048,
        };
        let unreadable = std::io::repeat(0).take(0);
        assert_eq!(
            Bitmap::read(invalid, unreadable).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        assert_eq!(
            Bitmap::read(Layout::fit(1, 1).unwrap(), &[9, 10, 0][..])
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof,
        );
    }
}
