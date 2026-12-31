//! Visible-row publisher loading, independent of selection and command-line inspection.
use super::*;
use crate::locale::t;

struct Entry {
    executable: Option<PathBuf>,
    value: Result<heresia_core::ProcessPublisher, String>,
    checked: Instant,
}
#[derive(Default)]
pub(crate) struct State {
    cache: std::collections::HashMap<ProcessKey, Entry>,
    candidate: Option<(ProcessKey, Option<PathBuf>)>,
    pending: Option<(ProcessKey, Option<PathBuf>)>,
    sequence: u64,
}
impl State {
    pub fn text(&mut self, process: &heresia_core::ProcessRow, available: bool) -> String {
        if let Some(entry) = self.cache.get(&process.key)
            && entry.executable == process.executable
            && entry.checked.elapsed()
                < Duration::from_secs(if entry.value.is_ok() { 300 } else { 5 })
        {
            return match &entry.value {
                Ok(metadata) => metadata
                    .publisher
                    .clone()
                    .unwrap_or_else(|| t!("Not in metadata").into()),
                Err(_) => "—".into(),
            };
        }
        if !available {
            return "—".into();
        }
        if self.candidate.is_none() {
            self.candidate = Some((process.key, process.executable.clone()));
        }
        t!("Loading…").into()
    }
}
impl Workbench {
    pub(crate) fn publisher_tick(&mut self) {
        if self.publishers.sequence != self.snapshot.sequence {
            let live: std::collections::HashMap<_, _> = self
                .snapshot
                .processes
                .iter()
                .map(|process| (process.key, &process.executable))
                .collect();
            self.publishers
                .cache
                .retain(|key, entry| live.get(key).is_some_and(|path| **path == entry.executable));
            self.publishers.sequence = self.snapshot.sequence;
        }
        let candidate = self.publishers.candidate.take();
        // At most one automatic lookup can precede an explicit Properties request.
        if self.publishers.pending.is_some()
            || (self
                .details
                .query
                .is_some_and(|(key, _)| self.selected == Some(key))
                && self.details.result.is_none())
        {
            return;
        }
        let Some((key, executable)) = candidate else {
            return;
        };
        let Some(client) = &self.detail_jobs else {
            return;
        };
        match client.sender.try_send(Request::Publisher(key)) {
            Ok(()) => self.publishers.pending = Some((key, executable)),
            Err(std::sync::mpsc::TrySendError::Full(_)) => {}
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                self.detail_jobs = None;
                self.publishers.pending = None;
            }
        }
    }
    pub(crate) fn publisher_received(
        &mut self,
        key: ProcessKey,
        result: Result<heresia_core::ProcessPublisher, String>,
    ) {
        let Some((expected, executable)) = self.publishers.pending.take() else {
            return;
        };
        if expected != key {
            self.publishers.pending = Some((expected, executable));
            return;
        }
        if self
            .snapshot
            .processes
            .iter()
            .any(|process| process.key == key && process.executable == executable)
        {
            self.publishers.cache.insert(
                key,
                Entry {
                    executable,
                    value: result,
                    checked: Instant::now(),
                },
            );
        }
    }
    pub(crate) fn detail_worker_disconnected(&mut self) {
        self.detail_jobs = None;
        self.publishers.pending = None;
        self.service_links.disconnected();
        if self.details.copy_requested.take().is_some() {
            self.status =
                t!("Could not copy the command line: metadata worker disconnected.").into();
        }
        if self.details.query.is_some() && self.details.result.is_none() {
            self.details.result = Some(Err(t!("Process metadata worker disconnected.").into()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn fixture() -> (Workbench, mpsc::Receiver<Request>, mpsc::Sender<Reply>) {
        let (sender, requests) = mpsc::sync_channel(4);
        let (replies, receiver) = mpsc::channel();
        let mut app = Workbench::new(
            Config::default(),
            PathBuf::new(),
            String::new(),
            Services {
                detail_jobs: Some(Client {
                    sender,
                    replies: receiver,
                }),
                ..Services::default()
            },
            None,
        );
        app.set_snapshot(view::synthetic(2));
        (app, requests, replies)
    }

    #[test]
    fn publisher_loads_without_selection_and_is_cached_without_general_inspection() {
        let (mut app, requests, replies) = fixture();
        let process = app.snapshot.processes[0].clone();
        assert_eq!(app.publishers.text(&process, true), "Loading…");
        app.publisher_tick();
        assert!(
            matches!(requests.try_recv().unwrap(), Request::Publisher(key) if key == process.key)
        );
        app.publishers.text(&app.snapshot.processes[1], true);
        app.publisher_tick();
        assert!(
            requests.try_recv().is_err(),
            "only one automatic request is in flight"
        );
        replies
            .send(Reply::Publisher(
                process.key,
                Ok(heresia_core::ProcessPublisher {
                    publisher: Some("Example Vendor".into()),
                    publisher_source: Some("Installed metadata".into()),
                }),
            ))
            .unwrap();
        app.poll();
        assert_eq!(app.publishers.text(&process, true), "Example Vendor");
        app.publisher_tick();
        assert!(
            requests.try_recv().is_err(),
            "cached metadata must not requeue"
        );
        assert!(app.selected.is_none());
        assert!(app.details.general.is_none());
    }

    #[test]
    fn explicit_details_take_priority_and_stale_executable_results_are_rejected() {
        let (mut app, requests, _) = fixture();
        let process = app.snapshot.processes[0].clone();
        app.selected = Some(process.key);
        app.details.query = Some((process.key, heresia_core::DetailKind::General));
        app.publishers.text(&process, true);
        app.publisher_tick();
        assert!(requests.try_recv().is_err());
        app.selected = None; // A stale/abandoned detail request cannot starve visible metadata.
        app.publishers.text(&process, true);
        app.publisher_tick();
        assert!(matches!(
            requests.try_recv().unwrap(),
            Request::Publisher(_)
        ));
        let mut snapshot = (*app.snapshot).clone();
        snapshot.processes[0].executable = Some(PathBuf::from("/changed-executable"));
        app.snapshot = Arc::new(snapshot);
        app.publisher_received(
            process.key,
            Ok(heresia_core::ProcessPublisher {
                publisher: Some("Stale Vendor".into()),
                publisher_source: None,
            }),
        );
        assert!(!app.publishers.cache.contains_key(&process.key));
    }
}
