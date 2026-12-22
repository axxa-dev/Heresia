//! Spreads periodic per-process work over time.
//!
//! Every process first seen in the same sample would otherwise come due for each periodic
//! refresh in the same later sample, turning a cheap per-process read into a burst that
//! repeats at the refresh interval. A stable per-process offset keeps the refreshes apart.
use crate::ProcessKey;
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    time::Duration,
};

/// A stable offset in `[0, window)` for this process: the same on every call, different
/// between processes.
pub(crate) fn offset(key: ProcessKey, window: Duration) -> Duration {
    offset_of(&key, window)
}

/// The same for any item that is refreshed on its own schedule, such as a path.
pub(crate) fn offset_of(item: &impl Hash, window: Duration) -> Duration {
    let mut hasher = DefaultHasher::new();
    item.hash(&mut hasher);
    let millis = u64::try_from(window.as_millis()).unwrap_or(u64::MAX).max(1);
    Duration::from_millis(hasher.finish() % millis)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_are_stable_bounded_and_spread_across_the_window() {
        let window = Duration::from_secs(30);
        let key = |pid| ProcessKey {
            pid,
            start_time: 1_700_000_000,
        };
        assert_eq!(offset(key(7), window), offset(key(7), window));
        assert_eq!(offset(key(7), Duration::ZERO), Duration::ZERO);
        let mut tenths = [0_u32; 10];
        for pid in 1..=2000 {
            let at = offset(key(pid), window);
            assert!(at < window);
            tenths[(at.as_millis() * 10 / window.as_millis()) as usize] += 1;
        }
        // Consecutive PIDs started together must not land in one part of the window.
        assert!(
            tenths.iter().all(|count| (120..=280).contains(count)),
            "{tenths:?}"
        );
    }
}
