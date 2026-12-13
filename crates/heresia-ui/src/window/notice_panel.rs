//! The announcement outside the window: the window's side of it, and the panel itself, which is
//! this program started with `heresia_app::NOTICE_PANEL`. What is shown when, and the words the
//! two exchange, are `crate::app::notice_panel`'s.
//!
//! The panel is a window the window manager does not manage (override-redirect): it takes no
//! focus, has no frame, stands over what the person is doing, and is placed by this program at
//! the edge of the screen the person chose in Settings (`Config::notice_place`). It is as tall
//! as what it shows and is moved when that changes, so that it stays at its edge. Where the
//! screen keeps a bar of its own the panel stands clear of it by a fixed margin: the desktop's
//! free area is not asked for.
use super::*;
use crate::app::notice_panel::{Answer, Frame};

impl Link {
    /// Every wake of the window: keep the panel in step with what is announced and with whether
    /// this window is in front, and do what the person did in the panel. Where no panel can be
    /// started (the demo, another system, no X display) this only looks.
    pub(super) fn notice_panel_tick(&self) {
        let (frame, hidden) = {
            let app = self.0.app.borrow();
            (Frame::of(&app), app.window_hidden)
        };
        let in_front = self.0.focused.get() && !hidden;
        let step = self.0.notice_panel.borrow_mut().follow(
            frame.as_ref(),
            in_front,
            self.0.panel_launch.borrow().as_ref(),
        );
        if let Some(again) = step.again {
            self.request_repaint_after(again);
        }
        let mut open = false;
        if !step.answers.is_empty() {
            let mut app = self.0.app.borrow_mut();
            for answer in step.answers {
                match answer {
                    Answer::Dismiss { id } => app.notifications.dismiss(id),
                    Answer::Open => open = true,
                }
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
    use crate::{
        app::notice_panel::{self, Card},
        config::NoticePlace,
    };
    use freya_winit::winit::{
        dpi::{PhysicalPosition, PhysicalSize},
        monitor::MonitorHandle,
        platform::x11::{WindowAttributesX11, WindowType},
        window::{Window as NativeWindow, WindowLevel},
    };
    use x11rb::{protocol::randr::ConnectionExt, rust_connection::RustConnection};

    /// The panel's width, in the toolkit's logical units: that of an announcement in the window.
    const WIDTH: f32 = notice_view::TOAST_WIDTH;
    /// The height the window opens with, before what it shows has been measured: about one card.
    const FIRST_HEIGHT: f32 = 72.;
    /// What is kept clear between the panel and the top or the bottom of the screen: more than a
    /// desktop's own bar is tall.
    const CLEAR_OF_A_BAR: f32 = 56.;
    /// What is kept clear between the panel and a side of the screen.
    const CLEAR_OF_A_SIDE: f32 = 16.;

    fn margin(place: NoticePlace, scale: f64) -> u32 {
        let clear = match place {
            NoticePlace::Top | NoticePlace::Bottom => CLEAR_OF_A_BAR,
            NoticePlace::Left | NoticePlace::Right => CLEAR_OF_A_SIDE,
        };
        pixels(clear, scale)
    }

    fn pixels(logical: f32, scale: f64) -> u32 {
        (f64::from(logical) * scale).round().max(1.) as u32
    }

    /// Where a panel of this size stands, when the monitor's geometry is available.
    fn origin(
        place: NoticePlace,
        monitor: &MonitorHandle,
        size: PhysicalSize<u32>,
        display: Option<&RustConnection>,
    ) -> Option<PhysicalPosition<i32>> {
        // The video mode measures the unrotated mode; the CRTC bounds are in desktop coordinates,
        // so a screen turned on its side is as wide as the desktop sees it.
        let (corner, extent) = display
            .and_then(|display| {
                let id = u32::try_from(monitor.native_id())
                    .ok()
                    .filter(|id| *id != 0)?;
                let bounds = display
                    .randr_get_crtc_info(id, x11rb::CURRENT_TIME)
                    .ok()?
                    .reply()
                    .ok()?;
                (bounds.width != 0 && bounds.height != 0).then_some((
                    PhysicalPosition::new(i32::from(bounds.x), i32::from(bounds.y)),
                    PhysicalSize::new(u32::from(bounds.width), u32::from(bounds.height)),
                ))
            })
            .or_else(|| Some((monitor.position()?, monitor.current_video_mode()?.size())))?;
        let (x, y) = notice_panel::origin(
            place,
            ((corner.x, corner.y), (extent.width, extent.height)),
            (size.width, size.height),
            margin(place, monitor.scale_factor()),
        );
        Some(PhysicalPosition::new(x, y))
    }

    /// Make the window as tall as what it shows and put it at its edge. `chosen` is the interface
    /// scale the person chose, which the toolkit applies on top of the desktop's.
    fn stand(
        window: &dyn NativeWindow,
        place: NoticePlace,
        height: f32,
        chosen: f64,
        display: Option<&RustConnection>,
    ) {
        let scale = window.scale_factor() * chosen;
        let size = PhysicalSize::new(pixels(WIDTH, scale), pixels(height, scale));
        let _ = window.request_surface_size(size.into());
        if let Some(position) = window
            .primary_monitor()
            .or_else(|| window.current_monitor())
            .or_else(|| window.available_monitors().next())
            .and_then(|monitor| origin(place, &monitor, size, display))
        {
            window.set_outer_position(position.into());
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
        // What is shown first decides how the panel is made (its scale, its edge), so it is read
        // before any window exists. The window hands it over at once; one that never does ends
        // this program with its own end, which closes the pipe.
        let first = {
            let mut input = std::io::stdin().lock();
            notice_panel::read_line(&mut input, notice_panel::MAX_FRAME)
                .and_then(|line| Frame::read(&line))
                .filter(|frame| !frame.cards.is_empty())
                .ok_or(NOBODY)?
        };
        let (send, frames) = async_channel::bounded::<Frame>(4);
        std::thread::Builder::new()
            .name("notice-panel-frames".into())
            .spawn(move || {
                let mut input = std::io::stdin().lock();
                // The end of the pipe, or a line the window could not have sent, ends the panel:
                // the channel closes with this thread.
                while let Some(frame) = notice_panel::read_line(&mut input, notice_panel::MAX_FRAME)
                    .and_then(|line| Frame::read(&line))
                {
                    if send.send_blocking(frame).is_err() {
                        break;
                    }
                }
            })
            .map_err(|_| "The notification panel could not listen to its window.")?;
        let chosen = f64::from(first.look.scale);
        let place = first.look.place;
        let display = x11rb::connect(None)
            .ok()
            .map(|(display, _)| Rc::new(display));
        let placed = display.clone();
        let window = WindowConfig::new_app(Panel {
            first,
            frames,
            display,
        })
        .with_title("Heresia notifications")
        // The toolkit takes the size before the chosen scale, in the desktop's own units.
        .with_size(f64::from(WIDTH) * chosen, f64::from(FIRST_HEIGHT) * chosen)
        .with_custom_scale_factor(chosen)
        .with_decorations(false)
        .with_transparency(true)
        .with_background(Color::TRANSPARENT)
        .with_resizable(false)
        .with_required_renderer(renderer_preference(renderer.unwrap_or_default()))
        .with_window_attributes(move |attributes, event_loop| {
            let attributes = attributes
                .with_platform_attributes(Box::new(
                    WindowAttributesX11::default()
                        .with_override_redirect(true)
                        .with_x11_window_type(vec![WindowType::Notification]),
                ))
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_active(false);
            // Where it will stand, before it is first shown: a window nobody manages is shown
            // where it is made.
            let position = event_loop
                .primary_monitor()
                .or_else(|| event_loop.available_monitors().next())
                .and_then(|monitor| {
                    let scale = monitor.scale_factor() * chosen;
                    let size = PhysicalSize::new(pixels(WIDTH, scale), pixels(FIRST_HEIGHT, scale));
                    origin(place, &monitor, size, placed.as_deref())
                });
            match position {
                Some(position) => attributes.with_position(position),
                None => attributes,
            }
        });
        freya_winit::launch_checked(
            LaunchConfig::new()
                .with_font(crate::font::FAMILY, crate::font::BYTES)
                .with_default_font(crate::font::FAMILY)
                .with_window(window),
        )
        .map_err(|_| "The notification panel could not be drawn with the window's renderer.".into())
    }

    struct Panel {
        first: Frame,
        frames: async_channel::Receiver<Frame>,
        display: Option<Rc<RustConnection>>,
    }

    impl App for Panel {
        fn render(&self) -> impl IntoElement {
            let mut frame = use_state(|| self.first.clone());
            // The window's frames, for as long as there is a window. When it has nothing more to
            // show or is gone, nobody is left to stop this program, so it ends itself.
            use_hook(|| {
                let frames = self.frames.clone();
                spawn(async move {
                    while let Ok(next) = frames.recv().await {
                        if next.cards.is_empty() {
                            break;
                        }
                        frame.set_if_modified(next);
                    }
                    Platform::get().exit();
                });
            });
            let shown = frame.read().clone();
            let look = &shown.look;
            let theme = Palette::with(look.dark, look.accent);
            let mut native_theme = use_init_theme(|| theme.native(look.dark));
            let palette_changed = {
                let current = native_theme.peek();
                current.color(ColorRole::Background) != theme.background
                    || current.color(ColorRole::Primary) != theme.accent
            };
            if palette_changed {
                native_theme.set(theme.native(look.dark));
            }
            use_side_effect_with_deps(&look.text, |factor| {
                Platform::get().current_window().set_text_scale(*factor);
            });
            // Reduce motion also makes the toolkit's own animations finish at once.
            use_side_effect_with_deps(&look.reduce_motion, |reduced| {
                if *reduced {
                    AnimationClock::get().disable();
                }
            });
            // As tall as what is shown, at the edge the person chose: again whenever either
            // changes (another edge chosen in Settings while the panel is up).
            let mut height = use_state(|| 0_f32);
            let display = self.display.clone();
            let chosen = f64::from(self.first.look.scale);
            use_side_effect_with_deps(&(height(), look.place), move |&(height, place)| {
                if height <= 0. {
                    return;
                }
                let display = display.clone();
                Platform::get().with_window(Platform::window_id(), move |window| {
                    stand(window, place, height, chosen, display.as_deref());
                });
            });
            let instant = look.reduce_motion;
            // The panel comes in as it appears, and stands still with reduced motion.
            let arrival = ui::use_presence(true, instant);
            rect()
                .width(Size::fill())
                .height(Size::auto())
                .spacing(6.)
                .opacity(arrival)
                .on_sized(move |event: Event<SizedEventData>| {
                    height.set_if_modified(event.area.height());
                })
                .children(shown.cards.iter().map(|card| posted(theme, card, instant)))
        }
    }

    /// One card: its cross removes the notice, a press on its words brings the window forward.
    fn posted(theme: Palette, card: &Card, instant: bool) -> Element {
        let id = card.id;
        let words = notice_view::Words {
            id,
            source: &card.source,
            message: &card.message,
            severity: card.severity,
            count: card.count,
        };
        notice_view::card_of(
            theme,
            words,
            instant,
            move || say(Answer::Dismiss { id }),
            Some(Rc::new(|| say(Answer::Open))),
        )
    }
}
