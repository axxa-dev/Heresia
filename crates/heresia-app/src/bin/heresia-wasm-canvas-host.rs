use heresia_api::{
    api::{Event, Operation},
    surface::{Frame, Input, MAX_CANVASES, MAX_MOUNTS, raster::Header},
};
use heresia_plugin_runtime::{CanvasTransport, Format, run_canvas};
use heresia_render::Renderer;
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::Path,
    process::ExitCode,
    time::{Duration, Instant},
};

#[path = "canvas_worker/executable.rs"]
#[cfg(target_os = "linux")]
mod executable;

#[derive(Default)]
struct CanvasWorker {
    /// The pages mounted now, by page and mount: the page the window shows and the panels beside it.
    mounts: BTreeMap<(String, u64), Mount>,
    renderer: Renderer,
    next_frame: Option<Instant>,
}

#[derive(Default)]
struct Mount {
    canvases: BTreeMap<String, Canvas>,
    serial: u64,
}

#[derive(Default)]
struct Canvas {
    viewport: Option<(u16, u16)>,
    drawing: Option<Frame>,
}

impl CanvasWorker {
    fn draw(&mut self, key: &(String, u64), id: &str, output: &mut dyn Write) -> io::Result<()> {
        let Some(mount) = self.mounts.get_mut(key) else {
            return Ok(());
        };
        let Some(canvas) = mount.canvases.get(id) else {
            return Ok(());
        };
        let (Some(viewport), Some(frame)) = (canvas.viewport, &canvas.drawing) else {
            return Ok(());
        };
        mount.serial = mount
            .serial
            .checked_add(1)
            .ok_or(io::ErrorKind::InvalidData)?;
        let header = Header {
            page: key.0.clone(),
            mount: key.1,
            canvas: id.into(),
            serial: mount.serial,
            viewport,
        };
        let layout = header.layout().ok_or(io::ErrorKind::InvalidData)?;
        // This wait only delays this extension. Bound aggregate raster work and IPC even
        // when the guest submits frames as fast as its interpreter can run; the mounts share one pace.
        if let Some(next) = self.next_frame {
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        let len = layout.byte_len().ok_or(io::ErrorKind::InvalidData)? as u64;
        let interval = Duration::from_micros(
            (len * 1_000_000).div_ceil(heresia_api::surface::raster::BYTES_PER_SECOND as u64),
        );
        self.next_frame = Some(Instant::now() + interval.max(Duration::from_millis(34)));
        header.write(output, self.renderer.draw(layout, &frame.shapes)?)
    }
}

impl CanvasTransport for CanvasWorker {
    fn event(&mut self, payload: &[u8], output: &mut dyn Write) -> io::Result<()> {
        #[derive(serde::Deserialize)]
        struct Envelope<'a> {
            event: &'a str,
        }
        if serde_json::from_slice::<Envelope<'_>>(payload)
            .map_err(io::Error::other)?
            .event
            != "page"
        {
            return Ok(());
        }
        let Event::Page { page, mount, input } =
            serde_json::from_slice(payload).map_err(io::Error::other)?
        else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        if input == Input::Open {
            if mount == 0 || !heresia_api::api::valid_id(&page) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            // A page is mounted once: opening it again leaves its earlier mount behind. The host never
            // holds more than `MAX_MOUNTS`, so one more is a protocol violation.
            self.mounts.retain(|(old, _), _| *old != page);
            if self.mounts.len() >= MAX_MOUNTS {
                return Err(io::ErrorKind::InvalidData.into());
            }
            self.mounts.insert((page, mount), Mount::default());
            return Ok(());
        }
        let key = (page, mount);
        let Some(active) = self.mounts.get_mut(&key) else {
            return Ok(());
        };
        if input == Input::Close {
            self.mounts.remove(&key);
        } else if input.valid()
            && let Input::CanvasResize {
                canvas,
                width,
                height,
            } = input
        {
            if !active.canvases.contains_key(&canvas) && active.canvases.len() >= MAX_CANVASES {
                let speculative = active
                    .canvases
                    .iter()
                    .find(|(_, state)| state.viewport.is_none());
                let Some((id, _)) = speculative else {
                    return Err(io::ErrorKind::InvalidData.into());
                };
                let id = id.clone();
                active.canvases.remove(&id);
            }
            let state = active.canvases.entry(canvas.clone()).or_default();
            let viewport = (width, height);
            if state.viewport.replace(viewport) != Some(viewport) {
                self.draw(&key, &canvas, output)?;
            }
        }
        Ok(())
    }

    fn operation(&mut self, payload: &[u8], output: &mut dyn Write) -> io::Result<bool> {
        let operation = serde_json::from_slice::<Operation>(payload).map_err(io::Error::other)?;
        let Operation::CanvasFrame { frame } = operation else {
            return Ok(false);
        };
        if !frame.valid() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let key = (frame.page.clone(), frame.mount);
        let Some(active) = self.mounts.get_mut(&key) else {
            return Ok(true);
        };
        // Hold at most four speculative drawings; host-sized canvases take priority.
        if !active.canvases.contains_key(&frame.canvas) && active.canvases.len() >= MAX_CANVASES {
            return Ok(true);
        }
        let id = frame.canvas.clone();
        let canvas = active.canvases.entry(id.clone()).or_default();
        if canvas
            .drawing
            .as_ref()
            .is_none_or(|old| frame.sequence > old.sequence)
        {
            canvas.drawing = Some(frame);
            self.draw(&key, &id, output)?;
        }
        Ok(true)
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let result = match (args.next(), args.next()) {
        (Some(module), None) => {
            run_canvas(Format::Wasm, Path::new(&module), CanvasWorker::default())
        }
        (Some(mode), Some(module)) if mode == "--native" && args.next().is_none() => run_canvas(
            Format::NativeLibrary,
            Path::new(&module),
            CanvasWorker::default(),
        ),
        #[cfg(target_os = "linux")]
        (Some(mode), Some(program)) if mode == "--exec" => {
            executable::run(&program, args).map_err(|_| "native canvas worker failed")
        }
        _ => Err("invalid canvas worker invocation"),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use heresia_api::surface::{
        Point, Shape,
        raster::{Bitmap, MARKER},
    };

    fn page(page: &str, mount: u64, input: Input) -> Vec<u8> {
        serde_json::to_vec(&Event::Page {
            page: page.into(),
            mount,
            input,
        })
        .unwrap()
    }

    fn resize(canvas: &str) -> Input {
        Input::CanvasResize {
            canvas: canvas.into(),
            width: 2,
            height: 1,
        }
    }

    fn drawing(page: &str, mount: u64, canvas: &str, sequence: u64, rgba: [u8; 4]) -> Vec<u8> {
        serde_json::to_vec(&Operation::CanvasFrame {
            frame: Frame {
                page: page.into(),
                mount,
                canvas: canvas.into(),
                sequence,
                shapes: vec![Shape::Rect {
                    from: Point { x: 0, y: 0 },
                    to: Point {
                        x: 10_000,
                        y: 10_000,
                    },
                    rgba,
                }],
            },
        })
        .unwrap()
    }

    /// What the worker wrote: each frame's page, mount, canvas and its first pixel.
    fn frames(mut wire: &[u8]) -> Vec<(String, u64, String, [u8; 4])> {
        let mut frames = Vec::new();
        while !wire.is_empty() {
            assert_eq!(wire[0], MARKER);
            wire = &wire[1..];
            let header = Header::read(&mut wire).unwrap();
            let bitmap = Bitmap::read(header.layout().unwrap(), &mut wire).unwrap();
            frames.push((
                header.page,
                header.mount,
                header.canvas,
                bitmap.bytes()[..4].try_into().unwrap(),
            ));
        }
        frames
    }

    fn send(worker: &mut CanvasWorker, payload: Vec<u8>) -> Vec<(String, u64, String, [u8; 4])> {
        let mut wire = Vec::new();
        worker.event(&payload, &mut wire).unwrap();
        frames(&wire)
    }

    fn paint(worker: &mut CanvasWorker, payload: Vec<u8>) -> Vec<(String, u64, String, [u8; 4])> {
        let mut wire = Vec::new();
        assert!(worker.operation(&payload, &mut wire).unwrap());
        frames(&wire)
    }

    #[test]
    fn a_page_and_its_panels_draw_side_by_side_and_each_ends_alone() {
        let mut worker = CanvasWorker::default();
        for (name, token) in [("plot", 2), ("side", 3)] {
            send(&mut worker, page(name, token, Input::Open));
            send(&mut worker, page(name, token, resize("ink")));
        }
        let red = [255, 0, 0, 255];
        let green = [0, 255, 0, 255];
        // The same canvas id on two mounts is two canvases, and a frame goes to the mount it names.
        assert_eq!(
            paint(&mut worker, drawing("side", 3, "ink", 1, red)),
            [("side".into(), 3, "ink".into(), red)]
        );
        assert_eq!(
            paint(&mut worker, drawing("plot", 2, "ink", 1, green)),
            [("plot".into(), 2, "ink".into(), green)]
        );
        // A resize draws that mount's canvas again, from the display list it already holds.
        assert_eq!(
            send(
                &mut worker,
                page(
                    "side",
                    3,
                    Input::CanvasResize {
                        canvas: "ink".into(),
                        width: 4,
                        height: 1,
                    }
                )
            )
            .len(),
            1
        );
        // A mount that is not open takes no frame.
        assert!(paint(&mut worker, drawing("plot", 9, "ink", 5, red)).is_empty());
        assert!(paint(&mut worker, drawing("other", 2, "ink", 5, red)).is_empty());
        // Closing one leaves the other drawing.
        send(&mut worker, page("plot", 2, Input::Close));
        assert!(paint(&mut worker, drawing("plot", 2, "ink", 9, red)).is_empty());
        assert_eq!(
            paint(&mut worker, drawing("side", 3, "ink", 2, green)),
            [("side".into(), 3, "ink".into(), green)]
        );
        // Opening a page again leaves its earlier mount behind.
        send(&mut worker, page("side", 4, Input::Open));
        assert!(paint(&mut worker, drawing("side", 3, "ink", 3, red)).is_empty());
    }

    #[test]
    fn no_more_than_the_most_mounts_can_be_open() {
        let mut worker = CanvasWorker::default();
        for (index, name) in ["a", "b", "c"].into_iter().enumerate() {
            send(&mut worker, page(name, index as u64 + 1, Input::Open));
        }
        assert_eq!(worker.mounts.len(), MAX_MOUNTS);
        assert!(
            worker
                .event(&page("d", 4, Input::Open), &mut Vec::new())
                .is_err()
        );
        // A mount of the same page is not one more.
        send(&mut worker, page("c", 5, Input::Open));
        assert_eq!(worker.mounts.len(), MAX_MOUNTS);
    }
}
