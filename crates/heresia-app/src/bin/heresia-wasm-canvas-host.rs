use heresia_api::{
    api::{Event, Operation},
    surface::{Frame, Input, MAX_CANVASES, raster::Header},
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
    mount: Option<Mount>,
    renderer: Renderer,
    next_frame: Option<Instant>,
}

struct Mount {
    page: String,
    token: u64,
    canvases: BTreeMap<String, Canvas>,
    serial: u64,
}

#[derive(Default)]
struct Canvas {
    viewport: Option<(u16, u16)>,
    drawing: Option<Frame>,
}

impl CanvasWorker {
    fn draw(&mut self, id: &str, output: &mut dyn Write) -> io::Result<()> {
        let Some(mount) = &mut self.mount else {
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
            page: mount.page.clone(),
            mount: mount.token,
            canvas: id.into(),
            serial: mount.serial,
            viewport,
        };
        let layout = header.layout().ok_or(io::ErrorKind::InvalidData)?;
        // This wait only delays this extension. Bound aggregate raster work and IPC even
        // when the guest submits frames as fast as its interpreter can run.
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
            self.mount = Some(Mount {
                page,
                token: mount,
                canvases: BTreeMap::new(),
                serial: 0,
            });
            return Ok(());
        }
        let Some(active) = self
            .mount
            .as_mut()
            .filter(|active| active.page == page && active.token == mount)
        else {
            return Ok(());
        };
        if input == Input::Close {
            self.mount = None;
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
                self.draw(&canvas, output)?;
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
        let Some(active) = self
            .mount
            .as_mut()
            .filter(|active| active.page == frame.page && active.token == frame.mount)
        else {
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
            self.draw(&id, output)?;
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
