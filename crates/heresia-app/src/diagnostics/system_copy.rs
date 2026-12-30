//! What the system itself keeps of a program that a signal ends.
//!
//! Many a Linux gives such a program to `systemd-coredump`: its whole memory goes to the disk, its arguments and
//! environment to the journal, with the keys in them. Heresia has no such copy made of itself; where it crashed is told by
//! `heresia-diag`, whose copy holds none of that ([`super::crash_watch`]). On other systems nothing is done here.
#[cfg(target_os = "linux")]
use {
    rustix::process::{Resource, Rlimit, getrlimit, setrlimit},
    std::sync::{Mutex, MutexGuard, PoisonError},
};

/// The limit this program was started with, once it has another.
#[cfg(target_os = "linux")]
static BEFORE: Mutex<Option<Rlimit>> = Mutex::new(None);

#[cfg(target_os = "linux")]
fn before() -> MutexGuard<'static, Option<Rlimit>> {
    BEFORE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One byte, which the kernel takes for no copy at all. With none, `systemd-coredump` is still started and writes the
/// arguments and the environment down.
#[cfg(target_os = "linux")]
fn lower(limit: Rlimit) {
    let least = limit.maximum.map_or(1, |most| most.min(1));
    // Anyone may lower it: there is nothing that could be refused.
    let _ = setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(least),
            ..limit
        },
    );
}

/// Has the system keep nothing of this program, however it ends. Called first, before there is a secret in it. What it
/// starts is treated the same, but for what is started [as before](as_before).
pub fn leave_no_core() {
    #[cfg(target_os = "linux")]
    {
        let now = getrlimit(Resource::Core);
        before().get_or_insert(now);
        lower(now);
    }
}

/// Starts a program as this one was started: one that is the person's, or one of ours that starts such programs in turn
/// and calls [`leave_no_core`] itself. `start` does nothing else, and has started it when it returns.
pub fn as_before<T>(start: impl FnOnce() -> T) -> T {
    #[cfg(target_os = "linux")]
    let _lowered = {
        // One at a time: the limit is the whole program's.
        let before = before();
        if let Some(before) = *before {
            let _ = setrlimit(Resource::Core, before);
        }
        Lowered(before)
    };
    start()
}

/// Lowers the limit again when it goes.
#[cfg(target_os = "linux")]
struct Lowered(MutexGuard<'static, Option<Rlimit>>);

#[cfg(target_os = "linux")]
impl Drop for Lowered {
    fn drop(&mut self) {
        if let Some(before) = *self.0 {
            lower(before);
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{as_before, leave_no_core};
    use std::process::Command;

    fn soft_limit_of_a_child() -> String {
        let output = Command::new("sh")
            .args(["-c", "ulimit -Sc"])
            .output()
            .expect("sh is there");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// Each test is a process of its own under nextest, so the limit it changes is nobody else's.
    #[test]
    fn a_program_of_the_person_keeps_the_limit_this_one_was_started_with() {
        let at_first = soft_limit_of_a_child();
        leave_no_core();
        let lowered = soft_limit_of_a_child();
        assert_eq!(as_before(soft_limit_of_a_child), at_first);
        assert_eq!(soft_limit_of_a_child(), lowered);
        let own = rustix::process::getrlimit(rustix::process::Resource::Core);
        assert!(own.current.is_some_and(|bytes| bytes <= 1), "{own:?}");
    }
}
