//! GNOME Shell, followed by which window has the keyboard.
//!
//! GNOME tells no program what is under the pointer, and only a piece loaded into its shell can. Heresia has one of its
//! own, which is the better way ([`super::HELPER_NAME`]). A person may already run another that says which window has
//! the keyboard, over the session bus: `org.gnome.shell.extensions.FocusedWindow`. A press on a window brings it
//! forward and gives it the keyboard, so the window that is pressed is the one that has it instead of the window that
//! asks.
//!
//! What the shell answers is not trusted: it is read within a size, and a window is named only when the answer says so
//! in the expected shape.
use super::{LOST, NOT_A_WINDOW, Place, Standing, given_up};
use async_io::Timer;
use serde::Deserialize;
use std::time::Duration;
use zbus::Connection;

const SHELL: &str = "org.gnome.Shell";
const PATH: &str = "/org/gnome/shell/extensions/FocusedWindow";
const WORDS: &str = "org.gnome.shell.extensions.FocusedWindow";
/// How often the shell is asked while a window is looked for: soon enough to answer a press.
const GLANCE: Duration = Duration::from_millis(100);
/// More than a window's title and its few numbers.
const MOST_SAID: usize = 64 * 1024;

/// The window that has the keyboard, as the shell describes it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Window {
    id: Option<u64>,
    pid: i64,
    title: Option<String>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Window {
    /// Its process and its title; `None` for one that is no program's.
    fn named(self) -> Option<(u32, String)> {
        let pid = u32::try_from(self.pid).ok().filter(|pid| *pid != 0)?;
        Some((pid, self.title.unwrap_or_default()))
    }
}

/// What an answer says: `None` when it is not one, `Some(None)` while no window has the keyboard.
fn read(said: &str) -> Option<Option<Window>> {
    if said.len() > MOST_SAID {
        return None;
    }
    let window: Window = serde_json::from_str(said).ok()?;
    Some(window.id.is_some().then_some(window))
}

async fn focused(bus: &Connection) -> Option<Option<Window>> {
    let reply = bus
        .call_method(Some(SHELL), PATH, Some(WORDS), "Get", &())
        .await
        .ok()?;
    let body = reply.body();
    read(body.deserialize::<&str>().ok()?)
}

/// Whether the shell gives these words here.
pub(super) async fn offered(bus: &Connection) -> bool {
    focused(bus).await.is_some()
}

/// Waits for a window of another process than `asker` to have the keyboard, and names its process. The window that asks
/// has it while it asks: one that has it already when this begins was pressed in the meantime, and a second press on it
/// would change nothing and never be heard.
pub(super) async fn pick(
    bus: &Connection,
    asker: u32,
) -> Result<Option<(u32, String)>, &'static str> {
    while !given_up() {
        // Between two windows nobody has the keyboard for a moment.
        if let Some(window) = focused(bus).await.ok_or(LOST)?
            && window.pid != i64::from(asker)
        {
            return window.named().ok_or(NOT_A_WINDOW).map(Some);
        }
        Timer::after(GLANCE).await;
    }
    Ok(None)
}

/// The window that has the keyboard now.
pub(super) async fn current(bus: &Connection) -> Option<(u32, String)> {
    focused(bus).await??.named()
}

/// Where the window of the process `pid` stands, while it has the keyboard, and else the window that has it instead.
pub(super) async fn standing(bus: &Connection, pid: u32) -> Option<Standing> {
    Some(stands(focused(bus).await?, pid))
}

fn stands(window: Option<Window>, pid: u32) -> Standing {
    let mut standing = Standing::default();
    if let Some(window) = window {
        let place = Place::new(window.x, window.y, window.width, window.height);
        if window.pid == i64::from(pid) {
            standing.own = place;
        } else {
            standing.over.extend(place);
        }
    }
    standing
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_names_a_window_or_says_that_none_has_the_keyboard() {
        // As the shell's piece writes it, with more than is read here.
        let said = r#"{"title":"Notes","wm_class":"notes","pid":4100,"id":2611904,"width":900,"height":600,
            "x":120,"y":64,"focus":true,"maximized":0,"area":{},"monitor":0}"#;
        let window = read(said).unwrap().unwrap();
        assert_eq!((window.id, window.pid), (Some(2_611_904), 4100));
        assert_eq!(window.title.as_deref(), Some("Notes"));
        assert_eq!(
            Place::new(window.x, window.y, window.width, window.height),
            Some(Place {
                x: 120.,
                y: 64.,
                width: 900.,
                height: 600.
            })
        );
        assert_eq!(read("{}"), Some(None), "nobody has it");
        // A window with no title has no words of its own.
        let untitled = read(r#"{"id":7,"pid":9,"title":null}"#).unwrap().unwrap();
        assert_eq!(untitled.title, None);
    }

    #[test]
    fn the_window_with_the_keyboard_is_this_one_in_its_place_or_another_over_it() {
        let said = r#"{"title":"Notes","pid":4100,"id":7,"width":900,"height":600,"x":120,"y":64}"#;
        let window = read(said).unwrap();
        let place = Place::new(120., 64., 900., 600.);
        let own = stands(window.clone(), 4100);
        assert_eq!((own.own, own.over.len()), (place, 0));
        let other = stands(window.clone(), 5);
        assert_eq!((other.own, other.over), (None, vec![place.unwrap()]));
        assert_eq!(
            stands(None, 5),
            Standing::default(),
            "nobody has the keyboard, and nothing is known to lie over this one"
        );
        assert_eq!(window.unwrap().named(), Some((4100, "Notes".to_owned())));
        let nobody_s = read(r#"{"id":7,"pid":0,"title":"Backdrop"}"#).unwrap();
        assert_eq!(nobody_s.unwrap().named(), None);
    }

    #[test]
    fn what_is_not_an_answer_names_nothing() {
        assert_eq!(read("not json"), None);
        assert_eq!(read(r#"{"id":"seven"}"#), None);
        assert_eq!(
            read(&format!("{{\"title\":\"{}\"}}", "x".repeat(MOST_SAID))),
            None
        );
        // A place needs a size, and numbers a desktop can have.
        assert_eq!(Place::new(0., 0., 0., 600.), None);
        assert_eq!(Place::new(f64::NAN, 0., 900., 600.), None);
        assert_eq!(Place::new(0., 0., 1e9, 600.), None);
    }
}
