//! The announcement outside the window: the window's side of it, and the panel itself, which is this program
//! started with `heresia_app::NOTICE_PANEL`. What is shown when, and the words the two exchange, are
//! `crate::app::notice_panel`'s.
//!
//! The panel is a window the window manager does not manage (a Xen popup: override-redirect, of type notification):
//! it takes no focus, has no frame, stands over what the person is doing, and is placed by this program at the edge
//! of the screen the person chose in Settings (`Config::notice_place`). It is as tall as what it shows and is moved
//! when that changes, so that it stays at its edge. Where the screen keeps a bar of its own the panel stands clear
//! of it by a fixed margin: the desktop's free area is not asked for.
use super::Window;
use crate::app::lifecycle::UiEffects;
use crate::app::notice_panel::{Answer, Frame};
use crate::config::Renderer;

impl Window {
    /// Every update of the window: keep the panel in step with what is announced and with whether this window is in
    /// front, and do what the person did in the panel. Where no panel can be started (the demo, another system, no
    /// X display) this only looks.
    pub(super) fn notice_panel_tick(&mut self) {
        let frame = Frame::of(&self.app);
        let in_front = self.ui.focused && !self.app.window_hidden;
        let step =
            self.notice_panel
                .follow(frame.as_ref(), in_front, self.ui.panel_launch.as_ref());
        if let Some(again) = step.again {
            self.fx.request_repaint_after(again);
        }
        let mut open = false;
        for answer in step.answers {
            match answer {
                Answer::Dismiss { id } => self.app.notifications.dismiss(id),
                Answer::Open => open = true,
            }
        }
        if open {
            self.raise_window();
        }
    }
}

/// Be the panel and nothing else, for the window that started this program.
///
/// # Errors
/// Returns a fixed sentence when no panel can be shown here or nobody tells it what to show.
#[cfg(not(target_os = "linux"))]
pub(super) fn run(_: Option<Renderer>) -> Result<(), String> {
    Err("The notification panel is not available on this system.".into())
}

#[cfg(target_os = "linux")]
pub(super) use panel::run;

#[cfg(target_os = "linux")]
mod panel {
    use super::*;
    use crate::app::notice_panel::{self, Card};
    use crate::config::NoticePlace;
    use crate::window::{
        backend, fonts,
        notice_view::{self, Words},
        paint::{Faces, Palette, ink},
    };
    use std::{
        cell::Cell,
        collections::VecDeque,
        rc::Rc,
        sync::{
            Arc, Mutex,
            mpsc::{Receiver, TryRecvError, sync_channel},
        },
        time::{Duration, Instant},
    };
    use x11rb::rust_connection::RustConnection;
    use xen::{
        Event, Monitor, Rect, Redraw, Render, Scene, WindowCommand, WindowKind, WindowLevel,
        WindowOptions,
    };

    /// The panel's width, in the window's logical units: that of an announcement in the window.
    const WIDTH: f32 = notice_view::TOAST_WIDTH;
    /// The height the window opens with, before what it shows has been measured: about one card.
    const FIRST_HEIGHT: f32 = 72.;
    /// What is kept clear between the panel and the top or the bottom of the screen: more than a desktop's own bar
    /// is tall.
    const CLEAR_OF_A_BAR: f32 = 56.;
    /// What is kept clear between the panel and a side of the screen.
    const CLEAR_OF_A_SIDE: f32 = 16.;
    /// Between two cards.
    const GAP: f32 = 6.;
    /// How long the panel takes to come in.
    const ARRIVAL: Duration = Duration::from_millis(140);

    fn margin(place: NoticePlace, scale: f32) -> u32 {
        let clear = match place {
            NoticePlace::Top | NoticePlace::Bottom => CLEAR_OF_A_BAR,
            NoticePlace::Left | NoticePlace::Right => CLEAR_OF_A_SIDE,
        };
        pixels(clear, scale)
    }

    fn pixels(logical: f32, scale: f32) -> u32 {
        (logical * scale).round().max(1.) as u32
    }

    /// The primary screen's place on the desktop and its size, from the X server. The CRTC bounds are in desktop
    /// coordinates, so a screen turned on its side is as wide as the desktop sees it.
    fn primary_screen(display: &RustConnection) -> Option<((i32, i32), (u32, u32))> {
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

    /// Where the panel stands: the screen from the X server, else the screen the window opened on.
    #[derive(Clone, Copy)]
    struct Screen {
        bounds: Option<((i32, i32), (u32, u32))>,
        monitor: Option<Monitor>,
    }

    impl Screen {
        /// The top left corner of a panel of `size` physical pixels at `place`.
        fn origin(self, place: NoticePlace, size: (u32, u32)) -> Option<(i32, i32)> {
            let monitor = self.monitor?;
            let screen = self
                .bounds
                .or_else(|| Some((monitor.position?, monitor.size)))?;
            Some(notice_panel::origin(
                place,
                screen,
                size,
                margin(place, monitor.scale),
            ))
        }
    }

    /// One line to the window that started this program, which reads them on a thread of its own.
    fn say(answer: Answer) {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{}", answer.line()).and_then(|()| out.flush());
    }

    pub(in crate::window) fn run(renderer: Option<Renderer>) -> Result<(), String> {
        const NOBODY: &str =
            "The notification panel is started by the Heresia window, which tells it what to show.";
        // A panel is placed by the program, which only the X server allows.
        let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        if !set("DISPLAY") || set("WAYLAND_DISPLAY") || set("WAYLAND_SOCKET") {
            return Err("The notification panel needs an X display and nothing else.".into());
        }
        // What is shown first decides how the panel is made (its scale, its edge), so it is read before any window
        // exists. The window hands it over at once; one that never does ends this program with its own end, which
        // closes the pipe.
        let first = {
            let mut input = std::io::stdin().lock();
            notice_panel::read_line(&mut input, notice_panel::MAX_FRAME)
                .and_then(|line| Frame::read(&line))
                .filter(|frame| !frame.cards.is_empty())
                .ok_or(NOBODY)?
        };
        let redraw: Arc<Mutex<Option<Redraw>>> = Arc::default();
        let (send, frames) = sync_channel::<Frame>(4);
        {
            let redraw = Arc::clone(&redraw);
            std::thread::Builder::new()
                .name("notice-panel-frames".into())
                .spawn(move || {
                    let mut input = std::io::stdin().lock();
                    // The end of the pipe, or a line the window could not have sent, ends the panel: the channel
                    // closes with this thread.
                    while let Some(frame) =
                        notice_panel::read_line(&mut input, notice_panel::MAX_FRAME)
                            .and_then(|line| Frame::read(&line))
                    {
                        if send.send(frame).is_err() {
                            break;
                        }
                        wake(&redraw);
                    }
                    drop(send);
                    wake(&redraw);
                })
                .map_err(|_| "The notification panel could not listen to its window.")?;
        }
        let chosen = first.look.scale;
        let place = first.look.place;
        let bounds = x11rb::connect(None)
            .ok()
            .and_then(|(display, _)| primary_screen(&display));
        let screen = Rc::new(Cell::new(Screen {
            bounds,
            monitor: None,
        }));
        fonts::prepare();
        let faces = Faces::load()?;
        let placed = Rc::clone(&screen);
        let options = WindowOptions::new("Heresia notifications")
            .app_id(super::super::APPLICATION_ID)
            // The window takes its size in the desktop's own units, before the chosen scale.
            .size(WIDTH * chosen, FIRST_HEIGHT * chosen)
            .min_size(None)
            .resizable(false)
            .decorations(false)
            .transparent(true)
            .level(WindowLevel::AlwaysOnTop)
            .kind(WindowKind::Popup)
            .renderer(xen::Renderer::Exact(backend(renderer.unwrap_or_default())))
            // Where it will stand, before it is first shown: a window nobody manages is shown where it is made.
            .place(move |monitor| {
                let mut known = placed.get();
                known.monitor = Some(monitor);
                placed.set(known);
                let scale = monitor.scale * chosen;
                known.origin(place, (pixels(WIDTH, scale), pixels(FIRST_HEIGHT, scale)))
            });
        let panel = Panel {
            frame: first,
            frames,
            redraw,
            faces,
            screen,
            stood: None,
            commands: VecDeque::new(),
            started: None,
            closing: false,
        };
        xen::run_with_options(options, panel).map_err(|_| {
            "The notification panel could not be drawn with the window's renderer.".into()
        })
    }

    fn wake(redraw: &Mutex<Option<Redraw>>) {
        if let Some(redraw) = redraw
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
        {
            redraw.request();
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Act {
        Dismiss(u64),
        Open,
    }

    struct Panel {
        frame: Frame,
        frames: Receiver<Frame>,
        redraw: Arc<Mutex<Option<Redraw>>>,
        faces: Faces,
        screen: Rc<Cell<Screen>>,
        /// The height and the edge the window was last made to stand at.
        stood: Option<(f32, NoticePlace)>,
        commands: VecDeque<WindowCommand>,
        /// When the panel was first drawn, for its arrival.
        started: Option<Instant>,
        closing: bool,
    }

    impl Panel {
        /// The window's frames, for as long as there is a window. When it has nothing more to show or is gone,
        /// nobody is left to stop this program, so it ends itself.
        fn take_frames(&mut self) {
            loop {
                match self.frames.try_recv() {
                    Ok(next) if next.cards.is_empty() => return self.close(),
                    Ok(next) => self.frame = next,
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => return self.close(),
                }
            }
        }

        fn close(&mut self) {
            if !self.closing {
                self.closing = true;
                self.commands.push_back(WindowCommand::Close);
            }
        }

        /// Make the window as tall as what it shows and put it at its edge, again whenever either changes (another
        /// edge chosen in Settings while the panel is up).
        fn stand(&mut self, height: f32) {
            let place = self.frame.look.place;
            if self
                .stood
                .is_some_and(|(stood, at)| at == place && (stood - height).abs() < 0.5)
            {
                return;
            }
            self.stood = Some((height, place));
            let chosen = self.frame.look.scale;
            let size = (
                (WIDTH * chosen).round().max(1.) as u32,
                (height * chosen).ceil().max(1.) as u32,
            );
            self.commands.push_back(WindowCommand::Size(size.0, size.1));
            let screen = self.screen.get();
            let system = screen.monitor.map_or(1., |monitor| monitor.scale);
            let physical = (pixels(size.0 as f32, system), pixels(size.1 as f32, system));
            if let Some((x, y)) = screen.origin(place, physical) {
                self.commands.push_back(WindowCommand::Position(x, y));
            }
        }
    }

    impl Render for Panel {
        type Action = Act;

        fn mounted(&mut self, redraw: Redraw) {
            *self
                .redraw
                .lock()
                .unwrap_or_else(|error| error.into_inner()) = Some(redraw);
        }

        fn ui_scale(&self, _width: f32, _height: f32) -> f32 {
            self.frame.look.scale
        }

        fn caption_height(&self) -> Option<f32> {
            Some(0.)
        }

        fn take_window_command(&mut self) -> Option<WindowCommand> {
            self.commands.pop_front()
        }

        /// The cross removes the notice, a press on its words brings the window forward.
        fn event(&mut self, target: Act, event: Event) -> bool {
            if !matches!(event, Event::Press) {
                return false;
            }
            say(match target {
                Act::Dismiss(id) => Answer::Dismiss { id },
                Act::Open => Answer::Open,
            });
            true
        }

        fn render(&mut self, scene: &mut Scene<Act>, bounds: Rect) -> Option<Duration> {
            self.take_frames();
            let look = &self.frame.look;
            scene.text_scale = look.text;
            let theme = Palette::with(look.dark, look.accent);
            let words: Vec<Words> = self.frame.cards.iter().map(words).collect();
            let heights: Vec<f32> = words
                .iter()
                .map(|words| notice_view::card_height(&self.faces, words, WIDTH))
                .collect();
            let height = heights.iter().sum::<f32>() + GAP * heights.len().saturating_sub(1) as f32;
            let now = scene.now();
            let started = *self.started.get_or_insert(now);
            // The panel comes in as it appears, and stands still with reduced motion.
            let arrival = if look.reduce_motion {
                1.
            } else {
                (now.saturating_duration_since(started).as_secs_f32() / ARRIVAL.as_secs_f32())
                    .min(1.)
            };
            let faces = &self.faces;
            scene.quad(bounds, 0., ink(theme.background));
            scene.opacity(arrival, |s| {
                let mut y = bounds.y;
                for ((card, words), h) in self.frame.cards.iter().zip(&words).zip(&heights) {
                    let rect = Rect::new(bounds.x, y, bounds.w, *h);
                    notice_view::paint_card(
                        s,
                        faces,
                        theme,
                        rect,
                        words,
                        Act::Dismiss(card.id),
                        Some(Act::Open),
                    );
                    y += h + GAP;
                }
            });
            scene.window_outline(12.);
            self.stand(height);
            (arrival < 1.).then_some(Duration::from_millis(16))
        }
    }

    fn words(card: &Card) -> Words<'_> {
        Words {
            source: &card.source,
            message: &card.message,
            severity: card.severity,
            count: card.count,
        }
    }
}
