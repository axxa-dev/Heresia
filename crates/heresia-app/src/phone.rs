//! What Android does around the program, given once by whoever starts it there (`heresia-android`), and what it tells.
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

pub struct Around {
    /// The folder of the application's own files.
    pub data: PathBuf,
    /// Where Android unpacked the programs that came with the application.
    pub programs: PathBuf,
    /// Opens an address in whatever the person uses for them; whether it could be asked for.
    pub browse: fn(&str) -> bool,
    /// Asks the person for the rights to see every process.
    pub ask_rights: fn(),
    /// Has the launcher ask the person where to put the graphs; whether it takes them.
    pub pin_graphs: fn() -> bool,
    /// The size of the screen and how often it is drawn, for a person to read.
    pub screen: fn() -> Option<String>,
    /// The language of the phone, as its tag.
    pub language: fn() -> Option<String>,
    /// Shows the files of the phone to choose one of; whether it could be asked for. [`picked`] has the answer.
    pub pick_file: fn() -> bool,
    /// The secret kept under a name, sealed with a key that Android holds.
    pub secret: fn(&str) -> Option<String>,
    /// Keeps a secret under a name, or forgets it when it is empty; whether it is so now.
    pub keep_secret: fn(&str, &str) -> bool,
}

/// What the program may see of the processes of the phone. `Rights.java` says it by number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Access {
    /// Its own alone: no service here gives more.
    #[default]
    NoService,
    /// Its own alone: the person did not allow more.
    NotAllowed,
    /// Its own alone: the person is being asked.
    Asked,
    Athena,
    Shizuku,
}

type Wake = Arc<dyn Fn() + Send + Sync>;
type Picked = Box<dyn FnOnce(Option<PathBuf>) + Send>;

static AROUND: OnceLock<Around> = OnceLock::new();
static ACCESS: Mutex<(Access, Option<Wake>)> = Mutex::new((Access::NoService, None));
static SHOWN: AtomicBool = AtomicBool::new(true);
/// Who waits for the file being chosen.
static PICKING: Mutex<Option<Picked>> = Mutex::new(None);

/// Say what is around, before anything else of this crate is used. The process keeps the first.
pub fn enter(around: Around) {
    let _ = AROUND.set(around);
}

pub fn around() -> Option<&'static Around> {
    AROUND.get()
}

pub fn access() -> Access {
    ACCESS.lock().unwrap_or_else(PoisonError::into_inner).0
}

/// Have the person choose a file. `answer` gets a copy this application may read, or nothing; whether it was asked.
pub fn pick_file(answer: Picked) -> bool {
    *PICKING.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer);
    let asked = around().is_some_and(|around| (around.pick_file)());
    if !asked {
        PICKING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
    asked
}

/// The person chose this file, or none.
pub fn picked(file: Option<PathBuf>) {
    let answer = PICKING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some(answer) = answer {
        answer(file);
    }
}

/// Whether the window is on the screen: nothing is sampled for one that nobody sees.
pub fn shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

/// The activity came to the screen, or left it.
pub fn set_shown(shown: bool) {
    if SHOWN.swap(shown, Ordering::AcqRel) != shown {
        wake();
    }
}

fn wake() {
    let wake = ACCESS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .1
        .clone();
    if let Some(wake) = wake {
        wake();
    }
}

/// Call `wake` whenever what is said here changes, instead of who was called before.
pub fn on_change(wake: Wake) {
    ACCESS.lock().unwrap_or_else(PoisonError::into_inner).1 = Some(wake);
}

/// The Java side found out what may be seen.
pub fn set_access(number: i32) {
    let new = match number {
        1 => Access::NotAllowed,
        2 => Access::Asked,
        3 => Access::Athena,
        4 => Access::Shizuku,
        _ => Access::NoService,
    };
    let old = std::mem::replace(
        &mut ACCESS.lock().unwrap_or_else(PoisonError::into_inner).0,
        new,
    );
    if old != new {
        wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn the_window_is_woken_once_for_every_change_and_not_without_one() {
        let woken = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&woken);
        on_change(Arc::new(move || {
            // Who is woken asks at once.
            let _ = (access(), shown());
            count.fetch_add(1, Ordering::Relaxed);
        }));
        for (number, expected, times) in [
            (0, Access::NoService, 0),
            (3, Access::Athena, 1),
            (3, Access::Athena, 1),
            (1, Access::NotAllowed, 2),
            (99, Access::NoService, 3),
        ] {
            set_access(number);
            assert_eq!((access(), woken.load(Ordering::Relaxed)), (expected, times));
        }
        set_shown(true);
        assert_eq!(woken.load(Ordering::Relaxed), 3);
        set_shown(false);
        assert!(!shown() && woken.load(Ordering::Relaxed) == 4);
    }
}
