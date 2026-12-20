//! Fonts of the system, found once per process: the monospace face of the numbers in tables, and a face for any
//! character the application's own typeface does not have (a name in another script, a symbol).
//!
//! The search runs beside the rest of the start, which takes longer than it does, so the first frame does not wait
//! for it. A process that never starts the search (a test, the benchmark) draws with the application's own
//! typeface alone and stays the same on every machine.
use std::sync::{Mutex, OnceLock};
use xen::{FontProvider, Typeface};
use xen_fonts::{Family, Fonts};

pub(super) struct System {
    pub(super) mono: Option<Typeface>,
    pub(super) fallback: FontProvider,
}

static SEARCH: Mutex<Option<std::thread::JoinHandle<System>>> = Mutex::new(None);
static FOUND: OnceLock<Option<System>> = OnceLock::new();

/// Starts the search. Only the first call does anything.
pub(super) fn prepare() {
    let mut search = SEARCH.lock().unwrap_or_else(|e| e.into_inner());
    if search.is_some() || FOUND.get().is_some() {
        return;
    }
    // A thread that cannot be started leaves the application's own typeface, as a failed search does.
    *search = std::thread::Builder::new()
        .name("fonts".to_owned())
        .spawn(|| {
            let mut fonts = Fonts::system();
            let mono = fonts.query(&[Family::Monospace], 400, false);
            System {
                mono,
                fallback: FontProvider::new(fonts.into_fallback()),
            }
        })
        .ok();
}

/// What the search found, once it finished; nothing while it runs, when it was never started, or when it failed.
pub(super) fn system() -> Option<&'static System> {
    if let Some(found) = FOUND.get() {
        return found.as_ref();
    }
    let mut search = SEARCH.lock().unwrap_or_else(|e| e.into_inner());
    if search.as_ref().is_some_and(|handle| !handle.is_finished()) {
        return None;
    }
    let found = search.take().and_then(|handle| handle.join().ok());
    drop(search);
    FOUND.get_or_init(|| found).as_ref()
}
