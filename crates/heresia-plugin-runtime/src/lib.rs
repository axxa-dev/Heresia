//! Execution of module plugins in a supervised child. This crate has no UI or application state.
mod native;
mod wasm;

use heresia_api::{MAX_EVENT_FRAME_BYTES, MAX_OPERATION_FRAME_BYTES};
use std::{
    io::{self, BufRead, Read, Write},
    path::Path,
};

pub enum Format {
    Wasm,
    NativeLibrary,
}

/// Transport used exclusively by a worker that can consume canvas display lists.
pub trait CanvasTransport {
    fn event(&mut self, payload: &[u8], output: &mut dyn Write) -> io::Result<()>;
    /// Returns true if the operation was consumed instead of being forwarded as JSON.
    fn operation(&mut self, payload: &[u8], output: &mut dyn Write) -> io::Result<bool>;
}

/// Opens an absolute module file in the application-selected worker.
pub fn run(format: Format, path: &Path) -> Result<(), &'static str> {
    run_module(format, path, None)
}

pub fn run_canvas(
    format: Format,
    path: &Path,
    canvas: impl CanvasTransport + 'static,
) -> Result<(), &'static str> {
    run_module(format, path, Some(Box::new(canvas)))
}

fn run_module(
    format: Format,
    path: &Path,
    canvas: Option<Box<dyn CanvasTransport>>,
) -> Result<(), &'static str> {
    if !path.is_absolute() || !path.is_file() {
        return Err("plugin module is missing or is not an absolute file");
    }
    let mut frames = Frames::new(io::stdin().lock(), io::stdout().lock());
    frames.canvas = canvas;
    match format {
        Format::Wasm => wasm::run(path, frames),
        Format::NativeLibrary => native::run(path, frames),
    }
}

// Small receive buffers leave the complete frame queued for a retry.
struct Frames<R, W> {
    input: R,
    output: W,
    frame: Vec<u8>,
    canvas: Option<Box<dyn CanvasTransport>>,
    pending: bool,
}

impl<R: BufRead, W: Write> Frames<R, W> {
    fn new(input: R, output: W) -> Self {
        Self {
            input,
            output,
            frame: Vec::new(),
            canvas: None,
            pending: false,
        }
    }

    fn receive(&mut self, capacity: usize) -> io::Result<Result<&[u8], i32>> {
        if !self.pending {
            self.frame.clear();
            let count = (&mut self.input)
                .take(MAX_EVENT_FRAME_BYTES as u64)
                .read_until(b'\n', &mut self.frame)?;
            if count == 0 {
                return Ok(Ok(&[]));
            }
            if count == 1 || self.frame.pop() != Some(b'\n') {
                return Err(io::Error::other("plugin event had invalid framing"));
            }
            self.pending = true;
        }
        let size = self.frame.len();
        if size > capacity {
            return Ok(Err(-(size as i32 + 1)));
        }
        if let Some(canvas) = self.canvas.as_mut() {
            canvas.event(&self.frame, &mut self.output)?;
        }
        self.pending = false;
        Ok(Ok(&self.frame))
    }

    fn receive_into(&mut self, target: &mut [u8]) -> io::Result<i32> {
        let frame = match self.receive(target.len())? {
            Ok(frame) => frame,
            Err(required) => return Ok(required),
        };
        target[..frame.len()].copy_from_slice(frame);
        Ok(frame.len() as i32)
    }

    fn send(&mut self, payload: &[u8]) -> io::Result<()> {
        if payload.is_empty()
            || payload.len() >= MAX_OPERATION_FRAME_BYTES
            || payload.contains(&b'\n')
        {
            return Err(io::Error::other("plugin operation had invalid framing"));
        }
        if let Some(canvas) = self.canvas.as_mut()
            && canvas.operation(payload, &mut self.output)?
        {
            return Ok(());
        }
        self.output.write_all(payload)?;
        self.output.write_all(b"\n")?;
        self.output.flush()
    }
}
