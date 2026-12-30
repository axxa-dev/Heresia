//! Taking an advisory file lock without waiting for another holder, and without mistaking a starting process for one.
//!
//! The lock belongs to the open file, not to the descriptor. A process this program starts on another thread holds a copy of
//! every open descriptor from the moment it is created until it runs its own program, so a lock this program has just released
//! stays held for that moment, and the next operation, which opens the file again, is refused although nobody is working.
//! Measured on the build host with a loop of lock, release, lock again on a file nobody else touches: with four threads
//! starting processes, 351 and 459 of 20000 rounds were refused, each for under a millisecond; with none starting, 0.
use std::{
    fs::{File, TryLockError},
    thread,
    time::{Duration, Instant},
};

/// How long a refusal is tried again before it is another operation. A copy held by a starting process goes within
/// milliseconds; an operation that really holds the lock is still there after this, and is refused as before.
const PATIENCE: Duration = Duration::from_millis(100);
const STEP: Duration = Duration::from_millis(2);

/// Lock `file` for this operation alone, or say why not. Never waits longer than [`PATIENCE`].
pub(crate) fn acquire(file: &File) -> Result<(), TryLockError> {
    acquire_with(file, thread::sleep)
}

fn acquire_with(file: &File, mut wait: impl FnMut(Duration)) -> Result<(), TryLockError> {
    let deadline = Instant::now() + PATIENCE;
    loop {
        match heresia_plugins::file_lock::try_lock(file) {
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => wait(STEP),
            outcome => return outcome,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;

    fn open(path: &std::path::Path) -> File {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .unwrap()
    }

    #[test]
    fn a_free_lock_is_taken_at_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("lock");
        let file = open(&path);
        acquire_with(&file, |_| {
            panic!("a free lock must never enter the retry path")
        })
        .unwrap();
        assert!(matches!(
            open(&path).try_lock(),
            Err(TryLockError::WouldBlock)
        ));
    }

    #[test]
    fn a_lock_left_with_a_copy_that_closes_in_a_moment_is_waited_for_and_taken() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("lock");
        let first = open(&path);
        acquire(&first).unwrap();
        // What a process being started holds: a copy of the descriptor, of the same open file, which outlives the release.
        let copy = first.try_clone().unwrap();
        drop(first);
        let again = open(&path);
        assert!(
            matches!(again.try_lock(), Err(TryLockError::WouldBlock)),
            "the copy keeps the lock, which is the refusal that must not be taken for another operation"
        );
        // Release the duplicated handle at the first real collision, not by hoping a
        // second thread is scheduled inside the production deadline on a loaded runner.
        let mut copy = Some(copy);
        let moment = PATIENCE / 4;
        let started = Instant::now();
        acquire_with(&again, |delay| {
            assert_eq!(delay, STEP);
            thread::sleep(moment);
            drop(copy.take().expect("only the first collision holds a copy"));
        })
        .unwrap();
        assert!(copy.is_none());
        assert!(started.elapsed() >= moment);
        assert!(matches!(
            open(&path).try_lock(),
            Err(TryLockError::WouldBlock)
        ));
    }

    #[test]
    fn a_lock_another_operation_keeps_is_refused_after_the_patience_and_not_before() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("lock");
        let held = open(&path);
        acquire(&held).unwrap();
        let other = open(&path);
        let started = Instant::now();
        assert!(matches!(acquire(&other), Err(TryLockError::WouldBlock)));
        let waited = started.elapsed();
        assert!(waited >= PATIENCE && waited < PATIENCE * 20, "{waited:?}");
        drop(held);
        assert!(acquire(&other).is_ok());
    }
}
