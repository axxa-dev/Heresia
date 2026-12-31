//! The screen as a target: the person presses a window and the process that owns it is named.
//!
//! One blocking call, [`pick`], for a worker of its own: it takes the pointer for at most [`LIMIT`], waits for one
//! press, and gives the pointer back. A press on a window names its process; the right button, Escape and the
//! limit end it without one. Nothing is done to the window or the process here.
//!
//! A person who is already in the window they ask about has nothing to point at: [`current`] names the window that has
//! the keyboard, where the desktop says which one that is.
//!
//! Who can say what is under the pointer differs by desktop. A compositor that offers a picker of its own is asked
//! first, over the session bus: it sees every window. A desktop that lets the screen be covered and names its own
//! windows is next. Then a GNOME Shell that says which window has the keyboard: the press goes to the window, which
//! comes forward and is named ([`Reach::Focus`]). Last is the X server, which on a Wayland desktop sees only the
//! windows of X11 programs ([`Reach::X11`]).
//!
//! # The picker a desktop may offer
//!
//! Any program that runs inside a compositor may own the session-bus name
//! `dev.axxa.Heresia.WindowTarget` and export, at
//! `/dev/axxa/Heresia/WindowTarget`, the interface of the same name with three methods:
//!
//! - `Pick(s purpose) -> (u pid, s title)`. `purpose` is `identify` or `end` and only chooses how the window under the
//!   pointer is marked. The method returns when the person presses a window; the error
//!   `…WindowTarget.Error.Cancelled` says they gave up and `…WindowTarget.Error.NotAWindow` that what they pressed is
//!   not a window of a program.
//! - `Current() -> (u pid, s title)`: the window that has the keyboard, or the error `…WindowTarget.Error.NotAWindow`.
//! - `Place() -> (i x, i y, i width, i height, a(iiii) over)`: where the caller's own window stands on the desktop, in
//!   the desktop's logical units, and the places of the windows that lie over it, which say nothing of whose they are. A
//!   window of a Wayland desktop is told that by no one else.
use crate::ProcessKey;
use languages::title;
use serde::{Deserialize, Serialize};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

/// How long the screen stays a target while nothing is pressed.
pub const LIMIT: Duration = Duration::from_secs(30);
const TITLE_CHARS: usize = 120;

/// Why the window is asked for; it chooses the pointer the screen shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Purpose {
    /// Show whose window it is.
    Identify,
    /// End the process that owns it.
    End,
}

/// The window that was pressed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picked {
    /// The process that owns the window, as it is now.
    pub key: ProcessKey,
    /// The window's title, shortened and without control characters; empty when it has none.
    pub title: String,
}

#[cfg(not(windows))]
const UNAVAILABLE: &str = title!("Windows cannot be picked from the screen on this system.");
#[cfg(any(target_os = "linux", windows))]
const BUSY: &str = title!("The pointer is held by another program. Close its menu and try again.");
#[cfg(any(target_os = "linux", windows))]
const NOT_A_WINDOW: &str = title!("That is not a window.");
#[cfg(any(target_os = "linux", windows))]
const TIMED_OUT: &str = title!("No window was picked.");
#[cfg(any(target_os = "linux", windows))]
const LOST: &str = title!("The screen stopped answering while a window was being picked.");

/// Where a window stands on the desktop, in the desktop's logical units.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Place {
    /// The largest a desktop is taken to be, in either direction.
    const MOST: f64 = 1_000_000.;

    /// `None` for what is not a place: no size, or numbers no desktop has.
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Option<Self> {
        let sane = [x, y, width, height]
            .into_iter()
            .all(|value| value.is_finite() && value.abs() <= Self::MOST);
        (sane && width > 0. && height > 0.).then_some(Self {
            x,
            y,
            width,
            height,
        })
    }
}

impl Place {
    /// Whether the point `(x, y)` of the desktop is in it.
    pub fn holds(&self, x: f64, y: f64) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

/// Where the window of this program stands on the desktop, and what lies over it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    /// `None` while nobody says it: a shell that only knows the window that has the keyboard does while this one has it.
    pub own: Option<Place>,
    /// The windows over this one, as far as the desktop says. A shell that only knows the window that has the keyboard
    /// names that one, unless it is this one: the person brought it forward to work in it.
    pub over: Vec<Place>,
}

/// Where the window of this program stands, on a Wayland desktop that says so to it. A short question to the session
/// bus; `None` where nobody answers.
pub fn standing() -> Option<Standing> {
    #[cfg(target_os = "linux")]
    {
        bus::standing()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// The window that has the keyboard now, named without a press on it. A short question to the desktop; `None` where it
/// does not say, or where no window of a running program has the keyboard.
pub fn current() -> Option<Picked> {
    let (pid, title) = platform::current()?;
    Some(Picked {
        key: ProcessKey::current(pid).ok()?,
        title: clean_title(&title),
    })
}

/// The person called the pick off in the window that asked for it. Nothing on the screen can where a press goes to the
/// window that is pressed ([`Reach::Focus`], [`Reach::X11`]).
static GIVEN_UP: AtomicBool = AtomicBool::new(false);

/// Stop waiting for a press ([`Reach::Focus`], [`Reach::X11`]). Good for the pick that follows the last [`reach`].
pub fn give_up() {
    GIVEN_UP.store(true, Ordering::Release);
}

#[cfg(target_os = "linux")]
fn given_up() -> bool {
    GIVEN_UP.load(Ordering::Acquire)
}

/// Which windows a press can name on this desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reach {
    /// Every window on the screen.
    Desktop,
    /// Every window that can have the keyboard: the press goes to the window and brings it forward, and that is how it
    /// is known. The window that asked gives up with [`give_up`].
    Focus,
    /// Only the windows of X11 applications: the desktop keeps its other windows to itself, and a press on one of
    /// those goes to that window.
    X11,
}

/// Which windows a press can name here, or `None` where the screen cannot be a target. A short question to the
/// session bus and the X server; nothing is shown or taken. It is asked before every [`pick`], and a pick given up
/// before it ([`give_up`]) is not the one that follows.
pub fn reach() -> Option<Reach> {
    GIVEN_UP.store(false, Ordering::Release);
    platform::reach()
}

/// Whether the desktop's own picker is on the session bus: the piece a desktop loads so that Heresia can ask it which
/// window was pressed ([`HELPER_NAME`]). A short question to the bus; `false` where there is no such bus.
pub fn helper_present() -> bool {
    #[cfg(target_os = "linux")]
    {
        bus::helper_present()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// The session-bus name of the desktop's own picker: one object at the same path with dots as slashes, with the methods
/// this module describes and the errors `….Error.Cancelled` and `….Error.NotAWindow`.
pub const HELPER_NAME: &str = "dev.axxa.Heresia.WindowTarget";

/// What the person is told while the screen is a target.
pub fn hint(reach: Reach) -> &'static str {
    match reach {
        Reach::Desktop => title!("Click a window. Right click or Escape cancels."),
        Reach::Focus => {
            title!(
                "Click a window: it comes forward and is named here. The same key again cancels."
            )
        }
        Reach::X11 => {
            title!(
                "Click a window. On this desktop only the windows of X11 programs can be named; right click cancels."
            )
        }
    }
}

/// Make the screen a target and wait for one press. `asker` is the process of the window that asks: a press on that one
/// is its own. `Ok(None)` when the person gave up; an error is a fixed sentence for the status line.
pub fn pick(purpose: Purpose, asker: u32) -> Result<Option<Picked>, String> {
    let Some((pid, title)) = platform::pick(purpose, asker).map_err(str::to_owned)? else {
        return Ok(None);
    };
    let key = ProcessKey::current(pid)
        .map_err(|_| title!("That is not a window of a running program.").to_owned())?;
    Ok(Some(Picked {
        key,
        title: clean_title(&title),
    }))
}

/// A title as it is shown: one line, no control characters, at most [`TITLE_CHARS`] characters.
fn clean_title(title: &str) -> String {
    let mut clean: String = title
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if clean.chars().count() > TITLE_CHARS {
        clean = clean.chars().take(TITLE_CHARS - 1).collect();
        clean.push('…');
    }
    clean
}

#[cfg(target_os = "linux")]
mod focus;
#[cfg(target_os = "linux")]
mod overlay;
#[cfg(target_os = "linux")]
mod tiling;

#[cfg(target_os = "linux")]
mod platform {
    //! X11, and the X11 windows of a Wayland desktop: the pointer is grabbed on the root window, as `xkill`
    //! does, and the press reports the top-level window under it.
    use super::{
        BUSY, LIMIT, LOST, NOT_A_WINDOW, Purpose, Reach, TIMED_OUT, UNAVAILABLE, bus, given_up,
        overlay, tiling,
    };
    use crate::apps::bounded_x11::{self, Connection};
    use std::{collections::VecDeque, time::Duration};
    use x11rb::{
        CURRENT_TIME, NONE,
        connection::Connection as _,
        protocol::{
            Event,
            res::{ClientIdMask, ClientIdSpec, ConnectionExt as _},
            xproto::{AtomEnum, ConnectionExt as _, EventMask, GrabMode, GrabStatus, Window},
        },
    };

    /// Glyphs of the server's `cursor` font; the mask of a glyph is the one after it.
    const CROSSHAIR: u16 = 34;
    const PIRATE: u16 = 88;
    const ESCAPE: u32 = 0xff1b;
    /// How often the server is asked for a press: soon enough to answer it.
    const GLANCE: Duration = Duration::from_millis(20);
    /// A key that starts the pick may still be held by the desktop for a moment.
    const GRAB_ATTEMPTS: u32 = 20;
    const GRAB_PAUSE: Duration = Duration::from_millis(50);
    /// How many windows under the pressed one are looked at for the application's own window.
    const DESCENT: usize = 64;
    /// For finding out whether there is an X server to ask, on a machine that may be busy.
    const LOOKUP: Duration = Duration::from_secs(1);

    pub(super) fn reach() -> Option<Reach> {
        let picker = bus::picker().map(|(_, picker)| picker);
        if picker.is_some_and(|picker| picker != bus::Picker::Focus)
            || (overlay::offered() && tiling::desktop().is_some())
        {
            return Some(Reach::Desktop);
        }
        if picker.is_some() {
            return Some(Reach::Focus);
        }
        bounded_x11::connect_within(LOOKUP).ok()?;
        Some(if crate::apps::is_wayland_session() {
            Reach::X11
        } else {
            Reach::Desktop
        })
    }

    /// The window that has the keyboard: said by the session bus, by a desktop that names its own windows, or by the
    /// window manager of an X11 session. The X server of a Wayland desktop knows only the windows of X11 programs, and
    /// is not asked there.
    pub(super) fn current() -> Option<(u32, String)> {
        if let Some((connection, picker)) = bus::picker()
            && let Some(window) = bus::current(&connection, picker)
        {
            return Some(window);
        }
        if let Some(desktop) = tiling::desktop() {
            return tiling::current(&desktop);
        }
        if crate::apps::is_wayland_session() {
            return None;
        }
        let (connection, screen) = bounded_x11::connect_within(LOOKUP).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let atom = connection
            .intern_atom(true, b"_NET_ACTIVE_WINDOW")
            .ok()?
            .reply()
            .ok()?
            .atom;
        if atom == NONE {
            return None;
        }
        let window = connection
            .get_property(false, root, atom, AtomEnum::WINDOW, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
            .filter(|window| *window != NONE)?;
        Some((owner(&connection, window)?, title(&connection, window)))
    }

    pub(super) fn pick(
        purpose: Purpose,
        asker: u32,
    ) -> Result<Option<(u32, String)>, &'static str> {
        let offered = bus::picker();
        if let Some((connection, picker)) = &offered
            && *picker != bus::Picker::Focus
        {
            return bus::pick(connection, *picker, purpose, asker);
        }
        // A desktop that lets the screen be covered and names its own windows: the press is taken by a clear
        // surface and the desktop is asked whose window is there.
        if overlay::offered()
            && let Some(desktop) = tiling::desktop()
        {
            let Some(press) = overlay::press(LIMIT)? else {
                return Ok(None);
            };
            return tiling::window_at(&desktop, &press).map(Some);
        }
        if let Some((connection, picker)) = offered {
            return bus::pick(&connection, picker, purpose, asker);
        }
        // Every read and write of this connection ends at the limit, so the wait for a press does too; a server
        // that loses its client lets go of the pointer by itself.
        let (connection, screen) = bounded_x11::connect_within(LIMIT).map_err(|_| UNAVAILABLE)?;
        let root = connection
            .setup()
            .roots
            .get(screen)
            .ok_or(UNAVAILABLE)?
            .root;
        let cursor = cursor(&connection, purpose).ok_or(LOST)?;
        grab(&connection, root, cursor)?;
        let escape = escape_keycode(&connection);
        if escape.is_some() {
            // Without the keyboard the right button still cancels.
            let _ = connection
                .grab_keyboard(false, root, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
                .ok()
                .and_then(|cookie| cookie.reply().ok());
        }
        let pressed = wait(&connection, escape);
        let _ = connection.ungrab_keyboard(CURRENT_TIME);
        let _ = connection.ungrab_pointer(CURRENT_TIME);
        let _ = connection.flush();
        let Some(top) = pressed? else {
            return Ok(None);
        };
        if top == NONE || top == root {
            return Err(NOT_A_WINDOW);
        }
        let window = client_window(&connection, top);
        // A press in the last moment cannot be read any more: it counts as none.
        let pid = owner(&connection, window).ok_or_else(|| {
            if connection.expired() {
                TIMED_OUT
            } else {
                NOT_A_WINDOW
            }
        })?;
        Ok(Some((pid, title(&connection, window))))
    }

    fn cursor(connection: &Connection, purpose: Purpose) -> Option<u32> {
        let font = connection.generate_id().ok()?;
        let cursor = connection.generate_id().ok()?;
        let glyph = match purpose {
            Purpose::Identify => CROSSHAIR,
            Purpose::End => PIRATE,
        };
        connection.open_font(font, b"cursor").ok()?;
        connection
            .create_glyph_cursor(
                cursor,
                font,
                font,
                glyph,
                glyph + 1,
                0,
                0,
                0,
                u16::MAX,
                u16::MAX,
                u16::MAX,
            )
            .ok()?;
        connection.close_font(font).ok()?;
        Some(cursor)
    }

    fn grab(connection: &Connection, root: Window, cursor: u32) -> Result<(), &'static str> {
        for attempt in 0..GRAB_ATTEMPTS {
            let status = connection
                .grab_pointer(
                    false,
                    root,
                    EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    NONE,
                    cursor,
                    CURRENT_TIME,
                )
                .map_err(|_| LOST)?
                .reply()
                .map_err(|_| LOST)?
                .status;
            if status == GrabStatus::SUCCESS {
                return Ok(());
            }
            if attempt + 1 < GRAB_ATTEMPTS {
                std::thread::sleep(GRAB_PAUSE);
            }
        }
        Err(BUSY)
    }

    fn escape_keycode(connection: &Connection) -> Option<u8> {
        let setup = connection.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let mapping = connection
            .get_keyboard_mapping(first, last.checked_sub(first)?.checked_add(1)?)
            .ok()?
            .reply()
            .ok()?;
        let per = usize::from(mapping.keysyms_per_keycode).max(1);
        mapping
            .keysyms
            .chunks(per)
            .position(|symbols| symbols.contains(&ESCAPE))
            .and_then(|index| u8::try_from(index).ok())
            .and_then(|index| first.checked_add(index))
    }

    /// The window under the first button when it is pressed and released; `None` when the person gave up.
    fn wait(connection: &Connection, escape: Option<u8>) -> Result<Option<Window>, &'static str> {
        let mut pressed = None;
        loop {
            // The connection's deadline ends this wait: nothing arrives from a screen nobody presses.
            let event = connection.poll_for_event().map_err(|_| {
                if connection.expired() {
                    TIMED_OUT
                } else {
                    LOST
                }
            })?;
            let Some(event) = event else {
                // On a Wayland desktop the server does not hear Escape in the other programs, nor in this one.
                if given_up() {
                    return Ok(None);
                }
                std::thread::sleep(GLANCE);
                continue;
            };
            match event {
                Event::ButtonPress(press) if pressed.is_none() => {
                    pressed = Some((press.detail, (press.detail == 1).then_some(press.child)));
                }
                // The release is taken here too, so that it never reaches the window that was pressed.
                Event::ButtonRelease(release)
                    if pressed.is_some_and(|(button, _)| button == release.detail) =>
                {
                    return Ok(pressed.and_then(|(_, window)| window));
                }
                Event::KeyPress(key) if Some(key.detail) == escape => return Ok(None),
                _ => {}
            }
        }
    }

    fn has_property(connection: &Connection, window: Window, property: u32) -> bool {
        connection
            .get_property(false, window, property, AtomEnum::ANY, 0, 0)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| reply.type_ != NONE)
    }

    /// The application's window under a top-level one: a window manager wraps it in a frame of its own.
    fn client_window(connection: &Connection, top: Window) -> Window {
        let Some(state) = connection
            .intern_atom(true, b"WM_STATE")
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.atom)
            .filter(|atom| *atom != NONE)
        else {
            return top;
        };
        let mut queue = VecDeque::from([top]);
        let mut seen = 0;
        while let Some(window) = queue.pop_front() {
            if has_property(connection, window, state) {
                return window;
            }
            seen += 1;
            if seen >= DESCENT {
                break;
            }
            if let Some(tree) = connection
                .query_tree(window)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
            {
                queue.extend(tree.children.into_iter().take(DESCENT));
            }
        }
        top
    }

    /// The process behind a window: the one the server knows for its connection, which a sandbox cannot rename,
    /// or the one the window itself declares.
    fn owner(connection: &Connection, window: Window) -> Option<u32> {
        let server_knows = connection
            .res_query_version(1, 2)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .is_some_and(|reply| (reply.server_major, reply.server_minor) >= (1, 2));
        if server_knows {
            let spec = ClientIdSpec {
                client: window,
                mask: ClientIdMask::LOCAL_CLIENT_PID,
            };
            let pid = connection
                .res_query_client_ids(&[spec])
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .and_then(|reply| {
                    reply.ids.into_iter().find_map(|id| {
                        (id.spec.mask == ClientIdMask::LOCAL_CLIENT_PID)
                            .then(|| id.value.first().copied())
                            .flatten()
                    })
                })
                .filter(|pid| *pid != 0);
            if pid.is_some() {
                return pid;
            }
        }
        let atom = connection
            .intern_atom(true, b"_NET_WM_PID")
            .ok()?
            .reply()
            .ok()?
            .atom;
        if atom == NONE {
            return None;
        }
        connection
            .get_property(false, window, atom, AtomEnum::CARDINAL, 0, 1)
            .ok()?
            .reply()
            .ok()?
            .value32()?
            .next()
            .filter(|pid| *pid != 0)
    }

    fn title(connection: &Connection, window: Window) -> String {
        let read = |property: u32| {
            connection
                .get_property(false, window, property, AtomEnum::ANY, 0, 128)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .filter(|reply| reply.format == 8 && !reply.value.is_empty())
                .map(|reply| String::from_utf8_lossy(&reply.value).into_owned())
        };
        connection
            .intern_atom(true, b"_NET_WM_NAME")
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.atom)
            .filter(|atom| *atom != NONE)
            .and_then(read)
            .or_else(|| read(AtomEnum::WM_NAME.into()))
            .unwrap_or_default()
    }
}

#[cfg(target_os = "linux")]
mod bus {
    //! The picker a compositor offers over the session bus: the one described at the top of this module, KWin's own,
    //! or what GNOME Shell says of the window that has the keyboard ([`super::focus`]).
    use super::{LIMIT, LOST, NOT_A_WINDOW, Place, Purpose, Standing, TIMED_OUT, focus};
    use async_io::Timer;
    use futures_util::future::{Either, select};
    use std::{collections::HashMap, future::Future, pin::pin, time::Duration};
    use zbus::{Connection, OwnedVariant, connection::Builder};

    const HELPER: &str = super::HELPER_NAME;
    const HELPER_PATH: &str = "/dev/axxa/Heresia/WindowTarget";
    const KWIN: &str = "org.kde.KWin";
    const DBUS: &str = "org.freedesktop.DBus";
    /// For finding out who is on the bus and asking it, on a machine that may be busy: a late answer is better than
    /// another way that names fewer windows. The pick itself waits for the person.
    const LOOKUP: Duration = Duration::from_secs(3);
    /// KWin lists a window that is not a program's as one without a process.
    const NO_OWNER: &str = languages::title!("This desktop does not say whose window that is.");

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(super) enum Picker {
        Helper,
        KWin,
        /// Not a picker: the window that is pressed is the next one to have the keyboard.
        Focus,
    }

    async fn within<T>(work: impl Future<Output = T>, budget: Duration) -> Option<T> {
        match select(pin!(work), pin!(Timer::after(budget))).await {
            Either::Left((value, _)) => Some(value),
            Either::Right(_) => None,
        }
    }

    async fn owned(bus: &Connection, name: &str) -> bool {
        let reply = bus
            .call_method(
                Some(DBUS),
                "/org/freedesktop/DBus",
                Some(DBUS),
                "NameHasOwner",
                &(name,),
            )
            .await;
        reply.is_ok_and(|reply| reply.body().deserialize::<bool>().unwrap_or(false))
    }

    pub(super) fn helper_present() -> bool {
        zbus::block_on(within(
            async {
                let Ok(bus) = Builder::session().build().await else {
                    return false;
                };
                owned(&bus, HELPER).await
            },
            LOOKUP,
        ))
        .unwrap_or(false)
    }

    /// The session bus and the picker on it, if the desktop offers one.
    pub(super) fn picker() -> Option<(Connection, Picker)> {
        zbus::block_on(within(
            async {
                let bus = Builder::session()
                    // A person may look for the window for as long as the screen is a target.
                    .method_timeout(LIMIT + Duration::from_secs(5))
                    .build()
                    .await
                    .ok()?;
                let picker = if owned(&bus, HELPER).await {
                    Picker::Helper
                } else if owned(&bus, KWIN).await {
                    Picker::KWin
                } else if focus::offered(&bus).await {
                    Picker::Focus
                } else {
                    return None;
                };
                Some((bus, picker))
            },
            LOOKUP,
        ))
        .flatten()
    }

    pub(super) fn pick(
        bus: &Connection,
        picker: Picker,
        purpose: Purpose,
        asker: u32,
    ) -> Result<Option<(u32, String)>, &'static str> {
        let asked = zbus::block_on(within(
            async {
                match picker {
                    Picker::Helper => helper(bus, purpose).await,
                    Picker::KWin => kwin(bus).await,
                    Picker::Focus => focus::pick(bus, asker).await,
                }
            },
            // A picker ends by itself at the limit; following the keyboard ends here.
            match picker {
                Picker::Focus => LIMIT,
                Picker::Helper | Picker::KWin => LIMIT + Duration::from_secs(2),
            },
        ));
        asked.unwrap_or(Err(TIMED_OUT))
    }

    /// The window that has the keyboard, as the picker this module describes or the shell says it; KWin does not.
    pub(super) fn current(bus: &Connection, picker: Picker) -> Option<(u32, String)> {
        let asked = zbus::block_on(within(
            async {
                match picker {
                    Picker::Helper => {
                        let reply = bus
                            .call_method(Some(HELPER), HELPER_PATH, Some(HELPER), "Current", &())
                            .await
                            .ok()?;
                        reply.body().deserialize::<(u32, String)>().ok()
                    }
                    Picker::KWin => None,
                    Picker::Focus => focus::current(bus).await,
                }
            },
            LOOKUP,
        ));
        asked.flatten().filter(|(pid, _)| *pid != 0)
    }

    /// Where this program's window stands and what lies over it: said by the picker this module describes, else by the
    /// shell that says which window has the keyboard.
    pub(super) fn standing() -> Option<Standing> {
        zbus::block_on(within(
            async {
                let bus = Builder::session().build().await.ok()?;
                if owned(&bus, HELPER).await {
                    let reply = bus
                        .call_method(Some(HELPER), HELPER_PATH, Some(HELPER), "Place", &())
                        .await;
                    if let Ok(reply) = reply {
                        return placed(reply.body().deserialize().ok()?);
                    }
                }
                focus::standing(&bus, std::process::id()).await
            },
            LOOKUP,
        ))
        .flatten()
    }

    type Corners = (i32, i32, i32, i32);

    /// What the picker says of a place, read as far as a desktop is crowded.
    fn placed((x, y, width, height, over): (i32, i32, i32, i32, Vec<Corners>)) -> Option<Standing> {
        const MOST: usize = 256;
        let place = |(x, y, width, height): Corners| {
            Place::new(x.into(), y.into(), width.into(), height.into())
        };
        Some(Standing {
            own: Some(place((x, y, width, height))?),
            over: over.into_iter().take(MOST).filter_map(place).collect(),
        })
    }

    /// What a refused call means: the person gave up, pressed something that is not a window, or the desktop
    /// stopped answering.
    fn refused(error: &zbus::Error) -> Result<Option<(u32, String)>, &'static str> {
        match error {
            zbus::Error::MethodError(name, _, _)
                if name.ends_with(".Cancelled") || name.ends_with(".UserCancel") =>
            {
                Ok(None)
            }
            zbus::Error::MethodError(name, _, _)
                if name.ends_with(".NotAWindow") || name.ends_with(".InvalidWindow") =>
            {
                Err(NOT_A_WINDOW)
            }
            _ => Err(LOST),
        }
    }

    async fn helper(
        bus: &Connection,
        purpose: Purpose,
    ) -> Result<Option<(u32, String)>, &'static str> {
        let purpose = match purpose {
            Purpose::Identify => "identify",
            Purpose::End => "end",
        };
        let reply = match bus
            .call_method(Some(HELPER), HELPER_PATH, Some(HELPER), "Pick", &(purpose,))
            .await
        {
            Ok(reply) => reply,
            Err(error) => return refused(&error),
        };
        let (pid, title): (u32, String) = reply.body().deserialize().map_err(|_| LOST)?;
        if pid == 0 {
            return Err(NOT_A_WINDOW);
        }
        Ok(Some((pid, title)))
    }

    async fn kwin(bus: &Connection) -> Result<Option<(u32, String)>, &'static str> {
        let reply = match bus
            .call_method(Some(KWIN), "/KWin", Some(KWIN), "queryWindowInfo", &())
            .await
        {
            Ok(reply) => reply,
            Err(error) => return refused(&error),
        };
        let window: HashMap<String, OwnedVariant> = reply.body().deserialize().map_err(|_| LOST)?;
        let pid = window
            .get("pid")
            .and_then(|value| {
                i32::try_from(value)
                    .ok()
                    .and_then(|pid| u32::try_from(pid).ok())
                    .or_else(|| u32::try_from(value).ok())
                    .or_else(|| {
                        i64::try_from(value)
                            .ok()
                            .and_then(|pid| u32::try_from(pid).ok())
                    })
            })
            .filter(|pid| *pid != 0)
            .ok_or(NO_OWNER)?;
        let title = window
            .get("caption")
            .and_then(|value| <&str>::try_from(value).ok())
            .unwrap_or_default()
            .to_owned();
        Ok(Some((pid, title)))
    }
}

#[cfg(windows)]
mod platform {
    //! Windows: a window nobody sees covers every monitor with the target pointer and takes one press; the window
    //! that was under the pointer is read once it is gone.
    use super::{BUSY, LIMIT, LOST, NOT_A_WINDOW, Purpose, Reach, TIMED_OUT};
    use std::{cell::Cell, ptr};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, VK_ESCAPE},
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GA_ROOT,
                GetAncestor, GetCursorPos, GetForegroundWindow, GetMessageW, GetSystemMetrics,
                GetWindowTextW, GetWindowThreadProcessId, IDC_CROSS, IDC_NO, KillTimer, LWA_ALPHA,
                LoadCursorW, MSG, PostQuitMessage, RegisterClassW, SM_CXVIRTUALSCREEN,
                SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE,
                SW_SHOWNOACTIVATE, SetLayeredWindowAttributes, SetTimer, ShowWindow,
                UnregisterClassW, WM_CLOSE, WM_HOTKEY, WM_LBUTTONDOWN, WM_MBUTTONDOWN,
                WM_RBUTTONDOWN, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WindowFromPoint,
            },
        },
    };

    #[derive(Clone, Copy)]
    enum Outcome {
        Waiting,
        Pressed(POINT),
        Cancelled,
        TimedOut,
    }

    thread_local! {
        /// What the cover window was told; the pick runs on one thread from its first call to its last.
        static OUTCOME: Cell<Outcome> = const { Cell::new(Outcome::Waiting) };
    }

    const HOTKEY: i32 = 1;
    const TIMER: usize = 1;

    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let outcome = match message {
            WM_LBUTTONDOWN => {
                let mut point = POINT { x: 0, y: 0 };
                // SAFETY: `point` is live and writable for the call.
                if unsafe { GetCursorPos(&mut point) } != 0 {
                    Outcome::Pressed(point)
                } else {
                    Outcome::Cancelled
                }
            }
            WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_HOTKEY | WM_CLOSE => Outcome::Cancelled,
            WM_TIMER => Outcome::TimedOut,
            // SAFETY: the arguments are the ones this procedure was called with.
            _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
        };
        OUTCOME.set(outcome);
        // SAFETY: ends the message loop of the thread that owns this window, which is this thread.
        unsafe { PostQuitMessage(0) };
        0
    }

    pub(super) fn reach() -> Option<Reach> {
        Some(Reach::Desktop)
    }

    pub(super) fn pick(
        purpose: Purpose,
        _asker: u32,
    ) -> Result<Option<(u32, String)>, &'static str> {
        let class: Vec<u16> = "HeresiaWindowTarget\0".encode_utf16().collect();
        // SAFETY: a null name asks for the module of this process.
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        let shape = match purpose {
            Purpose::Identify => IDC_CROSS,
            Purpose::End => IDC_NO,
        };
        let description = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(procedure),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: ptr::null_mut(),
            // SAFETY: a null module and a predefined identifier load a system cursor.
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), shape) },
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        // SAFETY: `description` and the class name it points to are live for the call.
        if unsafe { RegisterClassW(&description) } == 0 {
            return Err(LOST);
        }
        let result = cover(&class, instance);
        // SAFETY: the class name is live and no window of the class is left.
        unsafe { UnregisterClassW(class.as_ptr(), instance) };
        let Some(point) = result? else {
            return Ok(None);
        };
        // SAFETY: takes a point by value.
        let under = unsafe { WindowFromPoint(point) };
        named(under).map(Some).ok_or(NOT_A_WINDOW)
    }

    /// The window the person works in.
    pub(super) fn current() -> Option<(u32, String)> {
        // SAFETY: takes nothing; no window is null.
        named(unsafe { GetForegroundWindow() })
    }

    /// The process and the title of the window `part` is in.
    fn named(part: HWND) -> Option<(u32, String)> {
        if part.is_null() {
            return None;
        }
        // SAFETY: `part` was just returned by the system; a window that closed since gives a null root.
        let root = unsafe { GetAncestor(part, GA_ROOT) };
        let window = if root.is_null() { part } else { root };
        let mut pid = 0_u32;
        // SAFETY: `pid` is live and writable for the call.
        if unsafe { GetWindowThreadProcessId(window, &mut pid) } == 0 || pid == 0 {
            return None;
        }
        let mut text = [0_u16; 256];
        // SAFETY: the buffer is writable for the length given.
        let length = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) };
        let length = usize::try_from(length).unwrap_or(0).min(text.len());
        Some((pid, String::from_utf16_lossy(&text[..length])))
    }

    /// Show the cover window until it is pressed or given up; the point pressed, in screen coordinates.
    fn cover(
        class: &[u16],
        instance: windows_sys::Win32::Foundation::HINSTANCE,
    ) -> Result<Option<POINT>, &'static str> {
        // SAFETY: these read system metrics and take no pointers.
        let (x, y, width, height) = unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        // SAFETY: the class is registered and its name is live; every other pointer is null by design.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                ptr::null(),
                WS_POPUP,
                x,
                y,
                width,
                height,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if window.is_null() {
            return Err(LOST);
        }
        OUTCOME.set(Outcome::Waiting);
        // SAFETY: `window` is the live window created above, owned by this thread, for every call below.
        let shown = unsafe {
            // Almost clear: it still takes the press, and what is under it stays in view.
            SetLayeredWindowAttributes(window, 0, 1, LWA_ALPHA) != 0
                && SetTimer(window, TIMER, LIMIT.as_millis() as u32, None) != 0
        };
        if shown {
            // SAFETY: as above; a taken Escape leaves the right button to cancel.
            unsafe {
                RegisterHotKey(window, HOTKEY, 0, u32::from(VK_ESCAPE));
                ShowWindow(window, SW_SHOWNOACTIVATE);
            }
            // SAFETY: `message` is writable; the loop ends when the procedure posts the quit message.
            unsafe {
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&message);
                }
            }
        }
        // SAFETY: `window` is still the live window created above.
        unsafe {
            UnregisterHotKey(window, HOTKEY);
            KillTimer(window, TIMER);
            ShowWindow(window, SW_HIDE);
            DestroyWindow(window);
        }
        if !shown {
            return Err(BUSY);
        }
        match OUTCOME.replace(Outcome::Waiting) {
            Outcome::Pressed(point) => Ok(Some(point)),
            Outcome::Cancelled => Ok(None),
            Outcome::TimedOut => Err(TIMED_OUT),
            Outcome::Waiting => Err(LOST),
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod platform {
    use super::{Purpose, Reach, UNAVAILABLE};

    pub(super) fn reach() -> Option<Reach> {
        None
    }

    pub(super) fn pick(
        _purpose: Purpose,
        _asker: u32,
    ) -> Result<Option<(u32, String)>, &'static str> {
        Err(UNAVAILABLE)
    }

    pub(super) fn current() -> Option<(u32, String)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_holds_its_near_edges_and_not_its_far_ones() {
        let place = Place::new(10., 20., 100., 50.).unwrap();
        assert!(place.holds(10., 20.) && place.holds(109.9, 69.9));
        assert!(!place.holds(9.9, 40.) && !place.holds(110., 40.));
        assert!(!place.holds(50., 19.9) && !place.holds(50., 70.));
    }

    #[test]
    fn a_title_is_one_short_line() {
        assert_eq!(
            clean_title("  Editor\n\tnotes.txt\u{7}  "),
            "Editor notes.txt"
        );
        let long = "x".repeat(400);
        let shown = clean_title(&long);
        assert_eq!(shown.chars().count(), TITLE_CHARS);
        assert!(shown.ends_with('…'));
        assert_eq!(clean_title(""), "");
    }
}
