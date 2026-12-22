//! The screen as a target on a Wayland desktop that lets a program lay a surface over everything (the layer shell
//! of wlroots desktops such as Sway and Hyprland): one clear surface over every output takes the pointer and the
//! keyboard, and the press says where on which output it was. Whose window is there is the desktop's to say
//! ([`super::tiling`]); nothing is drawn and nothing of another program is read.
//!
//! Every wait ends: the connection is only read after its descriptor was polled within what is left of the limit.
use super::{LOST, TIMED_OUT, UNAVAILABLE};
use std::{
    fs::OpenOptions,
    io::{self, Write as _},
    os::{
        fd::{AsFd as _, AsRawFd as _},
        unix::fs::OpenOptionsExt as _,
    },
    path::PathBuf,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop,
    protocol::{
        wl_buffer::WlBuffer,
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_keyboard::{self, WlKeyboard},
        wl_output::{self, WlOutput},
        wl_pointer::{self, WlPointer},
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_shm::{Format, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::{
    cursor_shape::v1::client::{
        wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
        wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

/// The buttons and the key of the kernel's input codes, as Wayland reports them.
const BUTTON_PRIMARY: u32 = 0x110;
const KEY_ESCAPE: u32 = 1;
/// For the desktop to say what it offers and to put the surfaces up, on a machine that may be busy.
const SETUP: Duration = Duration::from_secs(3);
/// More outputs than a desk holds; a desktop that names more is not covered.
const MAX_OUTPUTS: usize = 16;
/// What the surface of [`nudge`] is known by among the covers, which are known by their output.
const NUDGE: usize = usize::MAX;

/// Where the screen was pressed: the output as the desktop names it, and the place on it in the desktop's own
/// (logical) units from its top left corner.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Press {
    pub(super) output: Option<String>,
    pub(super) x: f64,
    pub(super) y: f64,
}

struct Output {
    output: WlOutput,
    name: Option<String>,
}

struct Cover {
    surface: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: WpViewport,
    output: usize,
    shown: bool,
}

#[derive(Default)]
struct State {
    compositor: Option<WlCompositor>,
    shm: Option<WlShm>,
    shell: Option<ZwlrLayerShellV1>,
    viewporter: Option<WpViewporter>,
    shapes: Option<WpCursorShapeManagerV1>,
    seat: Option<WlSeat>,
    pointer: Option<(WlPointer, Option<WpCursorShapeDeviceV1>)>,
    keyboard: Option<WlKeyboard>,
    outputs: Vec<Output>,
    covers: Vec<Cover>,
    /// The surface of [`nudge`], and whether it is shown.
    nudge: Option<(WlSurface, bool)>,
    buffer: Option<WlBuffer>,
    /// The cover under the pointer and the place on it.
    at: Option<(usize, f64, f64)>,
    pressed: Option<u32>,
    synced: bool,
    outcome: Option<Result<Option<Press>, &'static str>>,
}

/// Whether this session has a Wayland display to cover. Nothing is connected.
pub(super) fn offered() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty())
}

/// Cover every output and wait for one press, at most until `limit` has passed. `Ok(None)` when the person gave
/// up with another button or Escape.
pub(super) fn press(limit: Duration) -> Result<Option<Press>, &'static str> {
    let connection = Connection::connect_to_env().map_err(|_| UNAVAILABLE)?;
    let mut queue: EventQueue<State> = connection.new_event_queue();
    let handle = queue.handle();
    let mut state = State::default();
    let _registry = connection.display().get_registry(&handle, ());
    let setup = Instant::now() + SETUP;
    // Once for what the desktop offers, once more for the names of its outputs and what its seat has.
    for _ in 0..2 {
        sync(&connection, &mut queue, &mut state, setup)?;
    }
    cover(&mut state, &handle)?;
    let shown = |state: &State| state.covers.iter().all(|cover| cover.shown);
    while !shown(&state) {
        if state.outcome.is_some() || !pump(&mut queue, &mut state, setup)? {
            return Err(UNAVAILABLE);
        }
    }
    nudge(&connection, &mut queue, &mut state, &handle, setup)?;
    let until = Instant::now() + limit;
    let outcome = loop {
        if let Some(outcome) = state.outcome.take() {
            break outcome;
        }
        if !pump(&mut queue, &mut state, until)? {
            break Err(TIMED_OUT);
        }
    };
    // Taken down before the answer is used: the desktop has its screen back whatever comes next.
    for cover in state.covers.drain(..) {
        cover.viewport.destroy();
        cover.layer.destroy();
        cover.surface.destroy();
    }
    let _ = sync(&connection, &mut queue, &mut state, Instant::now() + SETUP);
    outcome
}

/// Put one clear surface over each output.
fn cover(state: &mut State, handle: &QueueHandle<State>) -> Result<(), &'static str> {
    let (Some(compositor), Some(shm), Some(shell), Some(viewporter)) = (
        &state.compositor,
        &state.shm,
        &state.shell,
        &state.viewporter,
    ) else {
        return Err(UNAVAILABLE);
    };
    if state.outputs.is_empty() || state.seat.is_none() {
        return Err(UNAVAILABLE);
    }
    let pixel = clear_pixel().map_err(|_| UNAVAILABLE)?;
    let pool = shm.create_pool(pixel.as_fd(), 4, handle, ());
    state.buffer = Some(pool.create_buffer(0, 1, 1, 4, Format::Argb8888, handle, ()));
    pool.destroy();
    for (index, output) in state.outputs.iter().enumerate() {
        let surface = compositor.create_surface(handle, ());
        let layer = shell.get_layer_surface(
            &surface,
            Some(&output.output),
            Layer::Overlay,
            "heresia-window-target".into(),
            handle,
            index,
        );
        layer.set_anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right);
        // Over the bars too: a place on it is a place on the output.
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        let viewport = viewporter.get_viewport(&surface, handle, ());
        surface.commit();
        state.covers.push(Cover {
            surface,
            layer,
            viewport,
            output: index,
            shown: false,
        });
    }
    Ok(())
}

/// Make the desktop look again at what is under a pointer that does not move. Sway 1.12 looks when a layer
/// surface appears, a moment before that surface can be found, and not again until the pointer moves: the first
/// press would go to the window underneath. One more clear pixel, shown under everything in a corner and taken
/// away at once, is a surface appearing while the covers are already there.
fn nudge(
    connection: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    handle: &QueueHandle<State>,
    until: Instant,
) -> Result<(), &'static str> {
    let (Some(compositor), Some(shell), Some(output)) =
        (&state.compositor, &state.shell, state.outputs.first())
    else {
        return Err(UNAVAILABLE);
    };
    let surface = compositor.create_surface(handle, ());
    let layer = shell.get_layer_surface(
        &surface,
        Some(&output.output),
        Layer::Background,
        "heresia-window-target".into(),
        handle,
        NUDGE,
    );
    layer.set_size(1, 1);
    layer.set_anchor(Anchor::Top | Anchor::Left);
    surface.commit();
    state.nudge = Some((surface, false));
    let shown = |state: &State| state.nudge.as_ref().is_none_or(|(_, shown)| *shown);
    while !shown(state) {
        if !pump(queue, state, until)? {
            break;
        }
    }
    sync(connection, queue, state, until)?;
    layer.destroy();
    if let Some((surface, _)) = state.nudge.take() {
        surface.destroy();
    }
    sync(connection, queue, state, until)
}

/// One clear pixel in a file with no name, stretched over an output by the desktop.
fn clear_pixel() -> io::Result<std::fs::File> {
    let directory = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|directory| directory.is_absolute())
        .ok_or(io::ErrorKind::NotFound)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let path = directory.join(format!(
        "heresia-window-target-{}-{stamp:x}",
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    std::fs::remove_file(&path)?;
    file.write_all(&[0; 4])?;
    Ok(file)
}

/// Wait until the desktop answered everything asked so far.
fn sync(
    connection: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    until: Instant,
) -> Result<(), &'static str> {
    state.synced = false;
    let _callback = connection.display().sync(&queue.handle(), ());
    while !state.synced {
        if !pump(queue, state, until)? {
            return Err(UNAVAILABLE);
        }
    }
    Ok(())
}

/// Send what is waiting, read what the desktop says within what is left until `until`, and handle it. `false`
/// once the time is over.
fn pump(
    queue: &mut EventQueue<State>,
    state: &mut State,
    until: Instant,
) -> Result<bool, &'static str> {
    queue.dispatch_pending(state).map_err(|_| LOST)?;
    queue.flush().map_err(|_| LOST)?;
    let Some(left) = until
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
    else {
        return Ok(false);
    };
    // `None`: events were queued meanwhile and are handled below without reading.
    if let Some(guard) = queue.prepare_read() {
        let mut descriptor = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let milliseconds = left.as_millis().saturating_add(1).min(i32::MAX as u128) as i32;
        // SAFETY: one initialized pollfd is writable; the guard keeps the connection's descriptor open
        // throughout this call.
        let ready = unsafe { libc::poll(&mut descriptor, 1, milliseconds) };
        if ready > 0 {
            match guard.read() {
                Ok(_) => {}
                Err(wayland_client::backend::WaylandError::Io(error))
                    if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => return Err(LOST),
            }
        } else if ready < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return Err(LOST);
        }
    }
    queue.dispatch_pending(state).map_err(|_| LOST)?;
    Ok(true)
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        match interface.as_str() {
            "wl_compositor" if state.compositor.is_none() => {
                state.compositor = Some(registry.bind(name, version.min(4), handle, ()));
            }
            "wl_shm" if state.shm.is_none() => {
                state.shm = Some(registry.bind(name, 1, handle, ()));
            }
            "zwlr_layer_shell_v1" if state.shell.is_none() => {
                state.shell = Some(registry.bind(name, version.min(4), handle, ()));
            }
            "wp_viewporter" if state.viewporter.is_none() => {
                state.viewporter = Some(registry.bind(name, 1, handle, ()));
            }
            "wp_cursor_shape_manager_v1" if state.shapes.is_none() => {
                state.shapes = Some(registry.bind(name, 1, handle, ()));
            }
            "wl_seat" if state.seat.is_none() => {
                state.seat = Some(registry.bind(name, version.min(5), handle, ()));
            }
            "wl_output" if state.outputs.len() < MAX_OUTPUTS => {
                let index = state.outputs.len();
                state.outputs.push(Output {
                    output: registry.bind(name, version.min(4), handle, index),
                    name: None,
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.synced = true;
        }
    }
}

impl Dispatch<WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(output) = state.outputs.get_mut(*index)
        {
            output.name = Some(name);
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, usize> for State {
    fn event(
        state: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                if *index == NUDGE {
                    if let (Some((surface, shown)), Some(buffer)) =
                        (&mut state.nudge, &state.buffer)
                    {
                        surface.attach(Some(buffer), 0, 0);
                        surface.commit();
                        *shown = true;
                    }
                    return;
                }
                let (Some(cover), Some(buffer)) = (
                    state.covers.iter_mut().find(|cover| cover.output == *index),
                    &state.buffer,
                ) else {
                    return;
                };
                let (Ok(width), Ok(height)) = (i32::try_from(width), i32::try_from(height)) else {
                    return;
                };
                if width > 0 && height > 0 {
                    cover.viewport.set_destination(width, height);
                    cover.surface.attach(Some(buffer), 0, 0);
                    cover.surface.commit();
                    cover.shown = true;
                }
            }
            // An output that went away takes its surface with it; a desktop that takes the surface down while
            // the output stays has ended the pick.
            zwlr_layer_surface_v1::Event::Closed if *index != NUDGE && state.outcome.is_none() => {
                state.outcome = Some(Err(LOST));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        (): &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(has),
        } = event
        else {
            return;
        };
        // A seat gains and loses its devices while the screen is covered; what it took away no longer reports.
        if !has.contains(wl_seat::Capability::Pointer) {
            if let Some((pointer, shape)) = state.pointer.take() {
                if let Some(shape) = shape {
                    shape.destroy();
                }
                pointer.release();
            }
            state.at = None;
            state.pressed = None;
        } else if state.pointer.is_none() {
            let pointer = seat.get_pointer(handle, ());
            let shape = state
                .shapes
                .as_ref()
                .map(|shapes| shapes.get_pointer(&pointer, handle, ()));
            state.pointer = Some((pointer, shape));
        }
        if !has.contains(wl_seat::Capability::Keyboard) {
            if let Some(keyboard) = state.keyboard.take() {
                keyboard.release();
            }
        } else if state.keyboard.is_none() {
            state.keyboard = Some(seat.get_keyboard(handle, ()));
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                state.at = state
                    .covers
                    .iter()
                    .position(|cover| cover.surface == surface)
                    .map(|cover| (cover, surface_x, surface_y));
                if let Some((_, Some(shape))) = &state.pointer {
                    shape.set_shape(serial, Shape::Crosshair);
                }
            }
            wl_pointer::Event::Leave { .. } => state.at = None,
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                if let Some((_, x, y)) = &mut state.at {
                    (*x, *y) = (surface_x, surface_y);
                }
            }
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(pressed),
                ..
            } => match pressed {
                wl_pointer::ButtonState::Pressed => state.pressed = Some(button),
                // The release ends it, so that it never reaches the window that was pressed.
                wl_pointer::ButtonState::Released if state.pressed == Some(button) => {
                    let press = (button == BUTTON_PRIMARY)
                        .then_some(state.at)
                        .flatten()
                        .and_then(|(cover, x, y)| {
                            let output = state.outputs.get(state.covers.get(cover)?.output)?;
                            Some(Press {
                                output: output.name.clone(),
                                x,
                                y,
                            })
                        });
                    if state.outcome.is_none() {
                        state.outcome = Some(Ok(press));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // The keymap's descriptor is closed as the event is dropped; Escape is the same key on every layout.
        if let wl_keyboard::Event::Key {
            key: KEY_ESCAPE,
            state: WEnum::Value(wl_keyboard::KeyState::Pressed),
            ..
        } = event
            && state.outcome.is_none()
        {
            state.outcome = Some(Ok(None));
        }
    }
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: WpCursorShapeDeviceV1);
