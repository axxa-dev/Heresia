//! The workbench owns presentation-independent notices. Plugin admission remains in the protocol host.
use super::{UiEffects, Workbench};
use crate::diagnostics::trail::Event;
use crate::locale::t;
use heresia_api::api::{Lifetime, Reach, Severity};
use std::{
    collections::{BTreeMap, VecDeque},
    time::{Duration, Instant},
};

/// How long a notice is announced (shown as a toast) after it was posted or repeated.
const ANNOUNCEMENT: Duration = Duration::from_secs(7);
const RATE_WINDOW: Duration = Duration::from_secs(60);
const EXTENSION_RATE: usize = 6;
/// What one sender keeps; past it the oldest of its notices makes room.
const PER_SOURCE: usize = 8;
/// What the list keeps in all. The application never holds more than `PER_SOURCE` of it, so a full
/// list always has an extension notice to give way.
const TOTAL: usize = 32;
/// Announcements shown outside the window at once.
pub(crate) const OUTSIDE: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Application,
    Extension {
        id: String,
        generation: u64,
        label: String,
    },
}

impl Source {
    pub fn label(&self) -> &str {
        match self {
            Self::Application => t!("Application"),
            Self::Extension { label, .. } => label,
        }
    }

    fn identity(&self) -> Option<(&str, u64)> {
        match self {
            Self::Application => None,
            Self::Extension { id, generation, .. } => Some((id, *generation)),
        }
    }

    /// An extension is one sender across restarts: a new generation does not start over.
    fn is_same_sender(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Application, Self::Application) => true,
            (Self::Extension { id, .. }, Self::Extension { id: theirs, .. }) => id == theirs,
            _ => false,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Notice {
    pub id: u64,
    pub source: Source,
    pub message: String,
    pub severity: Severity,
    /// A permanent notice stays listed after its announcement, until the person removes it.
    pub lifetime: Lifetime,
    /// Whether its announcement also goes outside the window while the window is not in front.
    pub reach: Reach,
    /// How many times it was posted; shown as ×N above one.
    pub count: u32,
    /// While set, the notice is announced (a toast) until then.
    announced_until: Option<Instant>,
}

impl Notice {
    /// Whether its toast should be on screen now.
    pub fn is_announced(&self) -> bool {
        self.announced_until.is_some()
    }
}

#[derive(Default)]
pub(crate) struct State {
    /// Oldest first: a repeated notice moves to the end.
    shown: VecDeque<Notice>,
    attempts: BTreeMap<(String, u64), VecDeque<Instant>>,
    next: u64,
}

impl State {
    /// Every notice the person can still read, oldest first.
    pub fn entries(&self) -> &VecDeque<Notice> {
        &self.shown
    }

    /// The notices being announced right now, oldest first.
    pub fn announced(&self) -> impl DoubleEndedIterator<Item = &Notice> {
        self.shown.iter().filter(|notice| notice.is_announced())
    }

    /// The announcements that also go outside the window, newest first and no more than
    /// [`OUTSIDE`]. A notice that stays listed is not among them once its announcement ended:
    /// what is kept is read in the window.
    pub fn outside(&self) -> impl Iterator<Item = &Notice> {
        self.announced()
            .rev()
            .filter(|notice| notice.reach == Reach::Outside)
            .take(OUTSIDE)
    }

    pub fn dismiss(&mut self, id: u64) {
        self.shown.retain(|notice| notice.id != id);
    }

    /// The rate bookkeeping stays, so clearing the list does not give a sender a fresh allowance.
    pub fn clear(&mut self) {
        self.shown.clear();
    }

    /// Adds a notice, or counts a repeat of the one this sender already has, and announces it.
    /// Past a limit the oldest notice makes room instead of the new one being refused, and an
    /// extension never takes the place of the application's.
    pub fn post(
        &mut self,
        source: Source,
        message: String,
        severity: Severity,
        lifetime: Lifetime,
        reach: Reach,
        now: Instant,
    ) {
        self.expire(now);
        if let Some((id, generation)) = source.identity() {
            let recent = self
                .attempts
                .entry((id.to_owned(), generation))
                .or_default();
            recent.retain(|at| now.saturating_duration_since(*at) < RATE_WINDOW);
            // A repeat counts as well: it announces again.
            if recent.len() >= EXTENSION_RATE {
                return;
            }
            recent.push_back(now);
        }
        let announced_until = Some(now + ANNOUNCEMENT);
        let repeated = self.shown.iter().position(|notice| {
            notice.source.is_same_sender(&source)
                && notice.message == message
                && notice.severity == severity
        });
        if let Some(mut notice) = repeated.and_then(|index| self.shown.remove(index)) {
            // A repeat can make a notice stay, never let go of one nobody has removed.
            if lifetime.is_permanent() {
                notice.lifetime = lifetime;
            }
            // Reach belongs to the announcement, and this one is the newest.
            notice.reach = reach;
            notice.source = source;
            notice.count = notice.count.saturating_add(1);
            notice.announced_until = announced_until;
            self.shown.push_back(notice);
            return;
        }
        let Some(id) = self.next.checked_add(1) else {
            return;
        };
        let held = self
            .shown
            .iter()
            .filter(|notice| notice.source.is_same_sender(&source))
            .count();
        if held >= PER_SOURCE {
            self.evict(|notice| notice.source.is_same_sender(&source));
        }
        let full = self.shown.len() >= TOTAL;
        if full && !self.evict(|notice| notice.source != Source::Application) {
            return;
        }
        self.next = id;
        self.shown.push_back(Notice {
            id,
            source,
            message,
            severity,
            lifetime,
            reach,
            count: 1,
            announced_until,
        });
    }

    /// Drops the oldest notice `eligible` accepts; false when there is none.
    fn evict(&mut self, eligible: impl Fn(&Notice) -> bool) -> bool {
        let Some(oldest) = self.shown.iter().position(eligible) else {
            return false;
        };
        self.shown.remove(oldest);
        true
    }

    /// Ends the announcements that are due: a temporary notice goes with its announcement, a
    /// permanent one stays listed.
    fn expire(&mut self, now: Instant) {
        self.shown.retain_mut(|notice| {
            if notice.announced_until.is_some_and(|until| until <= now) {
                notice.announced_until = None;
            }
            notice.announced_until.is_some() || notice.lifetime.is_permanent()
        });
    }

    /// Ends due announcements, retires the rate bookkeeping of generations that stopped, and
    /// returns when the next announcement ends. A notice does not depend on its extension staying
    /// alive: it is only text.
    pub fn tick(&mut self, now: Instant, active: impl Fn(&str, u64) -> bool) -> Option<Duration> {
        self.expire(now);
        self.attempts.retain(|(id, generation), recent| {
            recent.retain(|at| now.saturating_duration_since(*at) < RATE_WINDOW);
            !recent.is_empty() && active(id, *generation)
        });
        self.shown
            .iter()
            .filter_map(|notice| notice.announced_until)
            .map(|until| until.saturating_duration_since(now))
            .min()
    }
}

impl Workbench {
    pub(crate) fn notify_application(
        &mut self,
        message: impl Into<String>,
        severity: Severity,
        lifetime: Lifetime,
    ) {
        self.notifications.post(
            Source::Application,
            message.into(),
            severity,
            lifetime,
            // The application reports what the person did in the window.
            Reach::Inside,
            Instant::now(),
        );
    }

    pub(crate) fn report_control(&mut self, event: Event) {
        self.report_control_as(event, event.title().into());
    }

    /// The same in words that say more than what kind of thing was done.
    pub(crate) fn report_control_as(&mut self, event: Event, words: String) {
        // A control the person just asked for reports back briefly when it worked; a failure stays.
        let (severity, lifetime) = match event {
            Event::ProcessControlFinished(true)
            | Event::ServiceControlFinished(true)
            | Event::ContainerControlFinished(true) => (Severity::Success, Lifetime::Temporary),
            _ => (Severity::Warning, Lifetime::Permanent),
        };
        self.debug_trail.record(event);
        self.notify_application(words, severity, lifetime);
    }

    pub(crate) fn notification_clock(&mut self, ui: &impl UiEffects) {
        let listed = !self.notifications.entries().is_empty();
        let mut notifications = std::mem::take(&mut self.notifications);
        let delay = notifications.tick(Instant::now(), |id, generation| {
            self.extension_view().generation(id) == Some(generation)
        });
        self.notifications = notifications;
        // The list the person had open has just run out of entries: nothing is left to show.
        if listed && self.notifications.entries().is_empty() {
            ui.close_popups();
        }
        if let Some(delay) = delay {
            ui.request_repaint_after(delay);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::Services, config::Config};
    use heresia_api::api::Lifetime::{Permanent, Temporary};
    use std::path::PathBuf;

    fn extension(id: &str, generation: u64) -> Source {
        Source::Extension {
            id: id.into(),
            generation,
            label: id.to_uppercase(),
        }
    }

    fn post(state: &mut State, source: &Source, message: &str, lifetime: Lifetime, now: Instant) {
        let source = source.clone();
        state.post(
            source,
            message.into(),
            Severity::Info,
            lifetime,
            Reach::Inside,
            now,
        );
    }

    fn messages(state: &State) -> Vec<&str> {
        state
            .entries()
            .iter()
            .map(|notice| notice.message.as_str())
            .collect()
    }

    /// Notices from as many extensions as it takes to fill the list, each within its own limits.
    fn fill_with_extensions(state: &mut State, now: Instant) {
        let mut sender = 0;
        while state.entries().len() < TOTAL {
            let source = extension(&format!("x{sender}"), 1);
            for index in 0..PER_SOURCE.min(TOTAL - state.entries().len()) {
                // One generation may post `EXTENSION_RATE` notices a minute.
                let at = now + RATE_WINDOW * (index / EXTENSION_RATE) as u32;
                let message = format!("x{sender}.{index}");
                post(state, &source, &message, Permanent, at);
            }
            sender += 1;
        }
    }

    fn oldest_extension_message(state: &State) -> String {
        let oldest = state
            .entries()
            .iter()
            .find(|notice| notice.source != Source::Application);
        oldest.map(|notice| notice.message.clone()).unwrap()
    }

    #[test]
    fn a_permanent_notice_outlives_its_announcement_until_it_is_dismissed() {
        let now = Instant::now();
        let mut state = State::default();
        let app = Source::Application;
        post(&mut state, &app, "Disk is failing", Permanent, now);
        assert_eq!(state.announced().count(), 1);
        assert_eq!(state.tick(now, |_, _| true), Some(ANNOUNCEMENT));
        // The toast goes with the announcement and nothing is due any more, yet the notice stays.
        assert_eq!(state.tick(now + ANNOUNCEMENT, |_, _| true), None);
        assert_eq!(state.announced().count(), 0);
        assert_eq!(messages(&state), ["Disk is failing"]);
        let much_later = now + Duration::from_secs(86_400);
        assert_eq!(state.tick(much_later, |_, _| true), None);
        let id = state.entries()[0].id;
        state.dismiss(id);
        assert!(state.entries().is_empty());
    }

    #[test]
    fn a_temporary_notice_goes_with_its_announcement_and_is_not_kept() {
        let now = Instant::now();
        let mut state = State::default();
        let app = Source::Application;
        post(&mut state, &app, "Saved", Temporary, now);
        assert_eq!(state.tick(now, |_, _| true), Some(ANNOUNCEMENT));
        let nearly = now + ANNOUNCEMENT - Duration::from_millis(1);
        let left = state.tick(nearly, |_, _| true);
        assert_eq!(left, Some(Duration::from_millis(1)));
        assert_eq!(state.entries().len(), 1);
        assert_eq!(state.tick(now + ANNOUNCEMENT, |_, _| true), None);
        assert!(state.entries().is_empty());
    }

    #[test]
    fn posting_also_clears_what_has_ended() {
        let now = Instant::now();
        let later = now + ANNOUNCEMENT;
        let mut state = State::default();
        let app = Source::Application;
        post(&mut state, &app, "Brief", Temporary, now);
        post(&mut state, &app, "Kept", Permanent, later);
        assert_eq!(messages(&state), ["Kept"]);
        assert_eq!(state.announced().count(), 1);
    }

    #[test]
    fn a_repeated_notice_is_one_entry_with_a_count_that_is_newest_and_announced_again() {
        let now = Instant::now();
        let later = now + ANNOUNCEMENT;
        let mut state = State::default();
        let sender = extension("example", 1);
        let elsewhere = extension("elsewhere", 1);
        let app = Source::Application;
        post(&mut state, &sender, "Done", Permanent, now);
        post(&mut state, &app, "Other", Permanent, now);
        // Another severity, sender or message is another notice.
        let severity = Severity::Error;
        state.post(
            sender.clone(),
            "Done".into(),
            severity,
            Permanent,
            Reach::Inside,
            now,
        );
        post(&mut state, &elsewhere, "Done", Permanent, now);
        post(&mut state, &sender, "Different", Permanent, now);
        assert_eq!(state.entries().len(), 5);
        assert!(state.entries().iter().all(|notice| notice.count == 1));
        // Once its announcement is over, repeating the first one announces it again, as the newest.
        assert_eq!(state.tick(later, |_, _| true), None);
        assert_eq!(state.announced().count(), 0);
        post(&mut state, &sender, "Done", Permanent, later);
        assert_eq!(state.entries().len(), 5);
        let newest = state.entries().back().unwrap();
        assert_eq!(newest.message, "Done");
        assert_eq!(newest.severity, Severity::Info);
        assert_eq!(newest.count, 2);
        assert_eq!(state.announced().count(), 1);
        assert_eq!(state.tick(later, |_, _| true), Some(ANNOUNCEMENT));
    }

    #[test]
    fn a_repeat_can_only_make_a_notice_stay() {
        let now = Instant::now();
        let mut state = State::default();
        let app = Source::Application;
        for (message, first, second) in [
            ("Became permanent", Temporary, Permanent),
            ("Stayed permanent", Permanent, Temporary),
            ("Stayed temporary", Temporary, Temporary),
        ] {
            post(&mut state, &app, message, first, now);
            post(&mut state, &app, message, second, now);
        }
        assert!(state.entries().iter().all(|notice| notice.count == 2));
        state.tick(now + ANNOUNCEMENT, |_, _| true);
        assert_eq!(messages(&state), ["Became permanent", "Stayed permanent"]);
    }

    #[test]
    fn a_repeat_from_a_restarted_extension_joins_the_entry_and_refreshes_its_name() {
        let now = Instant::now();
        let mut state = State::default();
        let first = extension("example", 1);
        let restarted = Source::Extension {
            id: "example".into(),
            generation: 2,
            label: "Renamed".into(),
        };
        post(&mut state, &first, "Done", Permanent, now);
        post(&mut state, &restarted, "Done", Permanent, now);
        assert_eq!(state.entries().len(), 1);
        assert_eq!(state.entries()[0].count, 2);
        assert_eq!(state.entries()[0].source, restarted);
    }

    #[test]
    fn a_full_source_makes_room_by_dropping_its_oldest_notice_instead_of_refusing() {
        let now = Instant::now();
        let mut state = State::default();
        let app = Source::Application;
        for index in 0..PER_SOURCE {
            let message = format!("n{index}");
            post(&mut state, &app, &message, Permanent, now);
        }
        // A repeat makes a notice the newest, so it is not the next to go.
        post(&mut state, &app, "n0", Permanent, now);
        post(&mut state, &app, "new", Permanent, now);
        let mut expected: Vec<String> = (2..PER_SOURCE).map(|index| format!("n{index}")).collect();
        expected.extend(["n0".into(), "new".into()]);
        assert_eq!(messages(&state), expected);
    }

    #[test]
    fn an_extension_keeps_its_newest_notices_within_its_rate() {
        let now = Instant::now();
        let mut state = State::default();
        let sender = extension("example", 1);
        let mut sent = Vec::new();
        for batch in 0..PER_SOURCE.div_ceil(EXTENSION_RATE) + 1 {
            let at = now + RATE_WINDOW * batch as u32;
            for index in 0..EXTENSION_RATE {
                let message = format!("n{batch}.{index}");
                post(&mut state, &sender, &message, Permanent, at);
                sent.push(message);
            }
        }
        assert_eq!(messages(&state), &sent[sent.len() - PER_SOURCE..]);
    }

    #[test]
    fn a_full_list_gives_up_its_oldest_extension_notice_and_never_the_applications() {
        let now = Instant::now();
        let mut state = State::default();
        let app = Source::Application;
        let late = extension("late", 1);
        for index in 0..PER_SOURCE {
            let message = format!("app{index}");
            post(&mut state, &app, &message, Permanent, now);
        }
        fill_with_extensions(&mut state, now);
        assert_eq!(state.entries().len(), TOTAL);
        let oldest = oldest_extension_message(&state);
        // The application's notices are the oldest of all, yet an extension displaces another's.
        post(&mut state, &late, "late", Permanent, now);
        assert_eq!(state.entries().len(), TOTAL);
        assert!(!messages(&state).contains(&oldest.as_str()));
        assert_eq!(messages(&state).last(), Some(&"late"));
        let kept = state
            .entries()
            .iter()
            .filter(|notice| notice.source == Source::Application)
            .count();
        assert_eq!(kept, PER_SOURCE);
    }

    #[test]
    fn the_application_is_never_refused_by_a_list_the_extensions_filled() {
        let now = Instant::now();
        let mut state = State::default();
        let app = Source::Application;
        fill_with_extensions(&mut state, now);
        let oldest = oldest_extension_message(&state);
        post(&mut state, &app, "Disk is failing", Permanent, now);
        assert_eq!(state.entries().len(), TOTAL);
        assert_eq!(messages(&state).last(), Some(&"Disk is failing"));
        assert!(!messages(&state).contains(&oldest.as_str()));
    }

    #[test]
    fn an_extension_flood_stays_within_its_limits_and_leaves_the_application_alone() {
        let now = Instant::now();
        let mut state = State::default();
        let app = Source::Application;
        let sender = extension("noisy", 1);
        post(&mut state, &app, "Disk is failing", Permanent, now);
        for minute in 0..200 {
            let at = now + RATE_WINDOW * minute;
            // Twice the allowed rate: the surplus is refused, what is accepted is capped.
            for index in 0..EXTENSION_RATE * 2 {
                let message = format!("{minute}.{index}");
                post(&mut state, &sender, &message, Permanent, at);
            }
        }
        assert_eq!(state.entries().len(), PER_SOURCE + 1);
        assert_eq!(messages(&state)[0], "Disk is failing");
    }

    #[test]
    fn every_post_of_an_extension_counts_against_its_rate_even_a_repeat() {
        let now = Instant::now();
        let later = now + RATE_WINDOW;
        let mut state = State::default();
        let sender = extension("example", 1);
        let app = Source::Application;
        for _ in 0..EXTENSION_RATE + 3 {
            post(&mut state, &sender, "Same", Permanent, now);
        }
        assert_eq!(state.entries()[0].count, EXTENSION_RATE as u32);
        post(&mut state, &sender, "Another", Permanent, now);
        assert_eq!(state.entries().len(), 1);
        // The allowance comes back with the window.
        post(&mut state, &sender, "Same", Permanent, later);
        assert_eq!(state.entries()[0].count, EXTENSION_RATE as u32 + 1);
        // The application is not rate limited.
        for _ in 0..EXTENSION_RATE * 3 {
            post(&mut state, &app, "Again", Permanent, now);
        }
        assert_eq!(state.entries().len(), 2);
        assert_eq!(state.entries()[1].count, EXTENSION_RATE as u32 * 3);
    }

    #[test]
    fn notices_outlive_their_generation_while_its_rate_bookkeeping_is_retired() {
        let now = Instant::now();
        let later = now + ANNOUNCEMENT;
        let mut state = State::default();
        let first = extension("example", 1);
        let second = extension("example", 2);
        for index in 0..EXTENSION_RATE - 1 {
            let message = format!("kept {index}");
            post(&mut state, &first, &message, Permanent, now);
        }
        post(&mut state, &first, "brief", Temporary, now);
        assert!(state.attempts.contains_key(&("example".to_owned(), 1)));
        // The extension stops: what it said is only text and stays, its bookkeeping goes.
        assert_eq!(state.tick(now, |_, _| false), Some(ANNOUNCEMENT));
        assert!(state.attempts.is_empty());
        assert_eq!(state.entries().len(), EXTENSION_RATE);
        // A temporary notice still ends with its own announcement.
        assert_eq!(state.tick(later, |_, _| false), None);
        assert_eq!(state.entries().len(), EXTENSION_RATE - 1);
        // The restarted extension has a fresh allowance, and its repeat joins what it said before.
        post(&mut state, &second, "kept 0", Permanent, later);
        assert_eq!(state.entries().len(), EXTENSION_RATE - 1);
        let newest = state.entries().back().unwrap();
        assert_eq!((newest.message.as_str(), newest.count), ("kept 0", 2));
    }

    #[test]
    fn clear_removes_every_notice_but_gives_no_sender_a_fresh_allowance() {
        let now = Instant::now();
        let mut state = State::default();
        let sender = extension("example", 1);
        let app = Source::Application;
        post(&mut state, &app, "Stale", Permanent, now);
        for index in 0..EXTENSION_RATE {
            let message = format!("n{index}");
            post(&mut state, &sender, &message, Permanent, now);
        }
        let stale = state.entries()[0].id;
        state.clear();
        assert!(state.entries().is_empty());
        assert_eq!(state.announced().count(), 0);
        assert_eq!(state.tick(now, |_, _| true), None);
        post(&mut state, &sender, "again", Permanent, now);
        assert!(state.entries().is_empty());
        // An id is never reused: a late press on a removed notice cannot dismiss a newer one.
        post(&mut state, &app, "Fresh", Permanent, now);
        state.dismiss(stale);
        assert_eq!(messages(&state), ["Fresh"]);
    }

    #[test]
    fn a_control_that_worked_is_announced_briefly_and_anything_else_is_kept() {
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services::default(),
            None,
        );
        for event in [
            Event::ProcessControlFinished(true),
            Event::ServiceControlFinished(true),
            Event::ContainerControlFinished(true),
            Event::ProcessControlFinished(false),
            Event::ServiceControlFinished(false),
            Event::ContainerControlFinished(false),
        ] {
            app.report_control(event);
        }
        let seen: Vec<_> = app
            .notifications
            .entries()
            .iter()
            .map(|notice| (notice.severity, notice.lifetime))
            .collect();
        let worked = (Severity::Success, Temporary);
        let failed = (Severity::Warning, Permanent);
        assert_eq!(seen, [worked, worked, worked, failed, failed, failed]);
    }
}
