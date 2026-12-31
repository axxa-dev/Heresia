//! What a panel of the window does as a program of its own, whichever panel it is: it stands only on an X display,
//! listens to the window that started it on one pipe and answers it on the other. What the panel shows and what
//! can be done in it is the panel's (`notice_panel`, `graph_widget`); the words it exchanges with the window are
//! `crate::app::panel_link`'s.
use crate::app::panel_link::read_line;
use std::sync::{
    Arc, Mutex,
    mpsc::{Receiver, sync_channel},
};
use x11rb::rust_connection::RustConnection;
use xen::Redraw;

/// The panel's way to be drawn again from another thread, once its window is up.
pub(super) type Waker = Arc<Mutex<Option<Redraw>>>;

/// A panel is placed by the program, which only the X server allows.
///
/// # Errors
/// Returns `otherwise` where there is no X display, or a Wayland one beside it.
pub(super) fn x_only(otherwise: &str) -> Result<(), String> {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if !set("DISPLAY") || set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") {
        return Err(otherwise.into());
    }
    Ok(())
}

pub(super) fn pixels(logical: f32, scale: f32) -> u32 {
    (logical * scale).round().max(1.) as u32
}

/// The primary screen's place on the desktop and its size, from the X server. The CRTC bounds are in desktop
/// coordinates, so a screen turned on its side is as wide as the desktop sees it.
pub(super) fn primary_screen(display: &RustConnection) -> Option<((i32, i32), (u32, u32))> {
    use x11rb::{CURRENT_TIME, connection::Connection, protocol::randr::ConnectionExt};
    let root = display.setup().roots.first()?.root;
    let output = display
        .randr_get_output_primary(root)
        .ok()?
        .reply()
        .ok()?
        .output;
    let info = display
        .randr_get_output_info(output, CURRENT_TIME)
        .ok()?
        .reply()
        .ok()?;
    let bounds = display
        .randr_get_crtc_info(info.crtc, CURRENT_TIME)
        .ok()?
        .reply()
        .ok()?;
    (bounds.width != 0 && bounds.height != 0).then_some((
        (i32::from(bounds.x), i32::from(bounds.y)),
        (u32::from(bounds.width), u32::from(bounds.height)),
    ))
}

/// One line to the window that started this program, which reads them on a thread of its own.
pub(super) fn say(line: &str) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}").and_then(|()| out.flush());
}

/// Draw the panel again, if its window is up.
pub(super) fn wake(redraw: &Mutex<Option<Redraw>>) {
    if let Some(redraw) = redraw
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
    {
        redraw.request();
    }
}

/// The first frame of the window that started this program, and every later one as it comes, read by a thread
/// named `thread` that wakes the panel for each. A frame is a line of at most `most` bytes that `read` takes. The
/// end of the pipe, or a line the window could not have sent, closes the channel: the panel ends then, as nobody
/// is left to stop it. `None` when the window hands over nothing to start with.
pub(super) fn listen<F: Send + 'static>(
    most: usize,
    read: fn(&str) -> Option<F>,
    thread: &str,
) -> Option<(F, Receiver<F>, Waker)> {
    let first = {
        let mut input = std::io::stdin().lock();
        read_line(&mut input, most).and_then(|line| read(&line))?
    };
    let redraw = Waker::default();
    let (send, frames) = sync_channel::<F>(4);
    let waker = Arc::clone(&redraw);
    std::thread::Builder::new()
        .name(thread.into())
        .spawn(move || {
            let mut input = std::io::stdin().lock();
            while let Some(frame) = read_line(&mut input, most).and_then(|line| read(&line)) {
                if send.send(frame).is_err() {
                    break;
                }
                wake(&waker);
            }
            drop(send);
            wake(&waker);
        })
        .ok()?;
    Some((first, frames, redraw))
}
