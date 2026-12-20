//! Local diagnostics use a closed vocabulary; neither process nor extension text enters the trail.
use crate::config::Workspace;
use std::{collections::VecDeque, fmt::Write, time::Instant};

const CAPACITY: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    SessionStarted,
    WindowReady,
    WorkspaceChanged(Workspace),
    PreferencesSaved,
    PreferencesSaveFailed,
    ProcessControlFinished(bool),
    ServiceControlFinished(bool),
    ContainerControlFinished(bool),
}

impl Event {
    pub fn title(self) -> &'static str {
        match self {
            Self::SessionStarted => "Session started",
            Self::WindowReady => "Native window ready",
            Self::WorkspaceChanged(Workspace::Processes) => "Opened Apps",
            Self::WorkspaceChanged(Workspace::Resources) => "Opened Performance",
            Self::WorkspaceChanged(Workspace::Inspect) => "Opened executable inspection",
            Self::WorkspaceChanged(Workspace::Plugins) => "Opened plugin settings",
            Self::WorkspaceChanged(Workspace::Services) => "Opened Services",
            Self::WorkspaceChanged(Workspace::Containers) => "Opened Containers",
            Self::WorkspaceChanged(Workspace::PluginView) => "Opened an extension workspace",
            Self::PreferencesSaved => "Preferences saved",
            Self::PreferencesSaveFailed => "Preferences save failed",
            Self::ProcessControlFinished(true) => "Process action completed",
            Self::ProcessControlFinished(false) => {
                "Process action failed or was only partly applied"
            }
            Self::ServiceControlFinished(true) => "Service action completed",
            Self::ServiceControlFinished(false) => "Service action failed",
            Self::ContainerControlFinished(true) => "Container action completed",
            Self::ContainerControlFinished(false) => "Container action failed or was not confirmed",
        }
    }
}

pub struct Trail {
    started: Instant,
    entries: VecDeque<(u64, Event)>,
}

impl Default for Trail {
    fn default() -> Self {
        let mut trail = Self {
            started: Instant::now(),
            entries: VecDeque::with_capacity(CAPACITY),
        };
        trail.record(Event::SessionStarted);
        trail
    }
}

impl Trail {
    pub fn record(&mut self, event: Event) {
        if self
            .entries
            .back()
            .is_some_and(|(_, previous)| previous == &event)
        {
            return;
        }
        if self.entries.len() == CAPACITY {
            self.entries.pop_front();
        }
        let at = self
            .started
            .elapsed()
            .as_millis()
            .try_into()
            .unwrap_or(u64::MAX);
        self.entries.push_back((at, event));
        super::incident::note(event.title());
    }

    pub fn entries(&self) -> impl DoubleEndedIterator<Item = (u64, Event)> + '_ {
        self.entries.iter().copied()
    }

    /// A shareable timeline with the caller's diagnostic facts first.
    pub fn summary(&self, facts: &[String]) -> String {
        let mut text = String::from("Local diagnostic timeline\n");
        for fact in facts {
            text.push_str(fact);
            text.push('\n');
        }
        for (millis, event) in self.entries() {
            let _ = writeln!(text, "{millis:>7} ms  {}", event.title());
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_deduplicates_consecutive_events_and_keeps_a_bounded_tail() {
        let mut trail = Trail::default();
        trail.record(Event::PreferencesSaveFailed);
        trail.record(Event::PreferencesSaveFailed);
        assert_eq!(trail.entries().count(), 2);
        for _ in 0..CAPACITY {
            trail.record(Event::WorkspaceChanged(Workspace::PluginView));
            trail.record(Event::PreferencesSaved);
        }
        assert_eq!(trail.entries().count(), CAPACITY);
        assert!(
            !trail
                .summary(&["Crash capture: Off".into()])
                .contains("Session started")
        );
        assert!(
            trail
                .summary(&["Crash capture: Watching".into()])
                .contains("Crash capture: Watching")
        );
        assert!(trail.summary(&[]).contains("Opened an extension workspace"));
    }
}
