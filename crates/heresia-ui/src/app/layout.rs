//! One order for native entries and individually addressable contributions. Hidden entries
//! and temporarily absent providers keep their places, but never render a placeholder.
use crate::config::{ContributionSlots, MAX_CONTRIBUTION_SLOTS};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Id<T> {
    Core(T),
    Plugin(String),
}

/// The saved slots and the native order are complementary, not competing sources of order.
/// New contributions initially go before the table anchor, or at the end of the tab bar.
pub(crate) fn order<T: Copy + Eq>(
    native: &[T],
    slots: &ContributionSlots,
    before: Option<T>,
    live: impl Iterator<Item = String>,
) -> Vec<Id<T>> {
    let mut result = Vec::with_capacity(native.len() + slots.len());
    let mut saved: Vec<_> = slots.iter().collect();
    saved.sort_unstable_by_key(|(_, position)| **position);
    let mut native = native.iter().copied();
    for (reference, &position) in saved {
        result.extend(
            native
                .by_ref()
                .take(position.saturating_sub(result.len()))
                .map(Id::Core),
        );
        result.push(Id::Plugin(reference.clone()));
    }
    result.extend(native.map(Id::Core));
    let at = before
        .and_then(|key| result.iter().position(|id| id == &Id::Core(key)))
        .unwrap_or(result.len());
    result.splice(
        at..at,
        live.filter(|reference| !slots.contains_key(reference))
            .map(Id::Plugin),
    );
    result
}

pub(crate) fn move_to<T: Copy + Eq>(
    native: &mut [T],
    slots: &mut ContributionSlots,
    before: Option<T>,
    live: Vec<String>,
    source: &Id<T>,
    target: &Id<T>,
) -> bool {
    let available = |id: &Id<T>| match id {
        Id::Core(_) => true,
        Id::Plugin(reference) => live.contains(reference),
    };
    if source == target || !available(source) || !available(target) {
        return false;
    }
    let mut entries = order(native, slots, before, live.iter().cloned());
    // Only retire stale slots if needed to fit the current contributions.
    if entries.len() > native.len() + MAX_CONTRIBUTION_SLOTS {
        entries.retain(available);
        if entries.len() > native.len() + MAX_CONTRIBUTION_SLOTS {
            return false;
        }
    }
    let (Some(from), Some(to)) = (
        entries.iter().position(|id| id == source),
        entries.iter().position(|id| id == target),
    ) else {
        return false;
    };
    let moved = entries.remove(from);
    entries.insert(to, moved);
    slots.clear();
    let mut core = native.iter_mut();
    for (index, id) in entries.into_iter().enumerate() {
        match id {
            Id::Core(key) => {
                if let Some(slot) = core.next() {
                    *slot = key;
                }
            }
            Id::Plugin(reference) => {
                slots.insert(reference, index);
            }
        }
    }
    true
}
