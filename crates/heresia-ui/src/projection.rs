//! Single-worker, latest-generation projection mailbox.
use heresia_core::{ProcessKey, Snapshot};
use std::{
    collections::HashSet,
    io,
    sync::{Arc, Condvar, Mutex, MutexGuard, TryLockError},
    thread::{self, JoinHandle},
};

#[cfg(test)]
use crate::view;
use crate::{hierarchy, view::Sort};

#[derive(Debug)]
pub(crate) struct Request {
    pub(crate) generation: u64,
    pub(crate) snapshot: Arc<Snapshot>,
    pub(crate) search: String,
    pub(crate) status: Option<String>,
    pub(crate) sort: Sort,
    pub(crate) descending: bool,
    pub(crate) collapsed: HashSet<ProcessKey>,
    pub(crate) tree: bool,
    pub(crate) order: Vec<ProcessKey>,
}

pub(crate) struct Completion {
    pub(crate) generation: u64,
    pub(crate) snapshot: Arc<Snapshot>,
    pub(crate) rows: Vec<usize>,
    pub(crate) depths: Vec<usize>,
    pub(crate) branches: Vec<bool>,
    pub(crate) siblings: Vec<hierarchy::Siblings>,
    pub(crate) apps: Vec<hierarchy::AppSource>,
    pub(crate) display: Vec<hierarchy::DisplayRow>,
}

#[derive(Default)]
struct State {
    closed: bool,
    latest: Option<u64>,
    pending: Option<Request>,
    completion: Option<Completion>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    ready: Condvar,
}

// A poisoned mailbox still owns valid Rust values. No operation depends on an
// invariant spanning a panic: publication and replacement happen under one lock.
fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|error| error.into_inner())
}

fn try_lock(state: &Mutex<State>) -> Option<MutexGuard<'_, State>> {
    match state.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(error)) => Some(error.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

pub(crate) struct Client {
    shared: Arc<Shared>,
}

impl Client {
    /// Move the pending request into the mailbox on acceptance. Otherwise leave
    /// it in place so the UI can retry after contention without allocating.
    pub(crate) fn try_submit(&self, pending: &mut Option<Request>) -> bool {
        let Some(request) = pending.as_ref() else {
            return false;
        };
        let Some(mut state) = try_lock(&self.shared.state) else {
            return false;
        };
        if state.closed
            || state
                .latest
                .is_some_and(|latest| request.generation < latest)
        {
            return false;
        }
        state.latest = Some(request.generation);
        let replaced = std::mem::replace(&mut state.pending, pending.take());
        let completion = state.completion.take();
        drop(state);
        self.shared.ready.notify_one();
        // Snapshot destruction can be proportional to the process count.
        drop(replaced);
        drop(completion);
        true
    }

    pub(crate) fn take(&self) -> Option<Completion> {
        let mut state = try_lock(&self.shared.state)?;
        state.completion.take()
    }
}

pub(crate) struct Runtime {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

impl Runtime {
    pub(crate) fn start(wake: Arc<dyn Fn() + Send + Sync>) -> io::Result<(Runtime, Client)> {
        let shared = Arc::new(Shared::default());
        let worker_shared = Arc::clone(&shared);
        let worker = thread::Builder::new()
            .name("heresia-projection".into())
            .spawn(move || run(worker_shared, wake))?;
        Ok((
            Runtime {
                shared: Arc::clone(&shared),
                worker: Some(worker),
            },
            Client { shared },
        ))
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let (pending, completion) = {
            let mut state = lock(&self.shared.state);
            state.closed = true;
            (state.pending.take(), state.completion.take())
        };
        self.shared.ready.notify_one();
        drop(pending);
        drop(completion);
        // The owner must drop Runtime outside the event loop. An in-flight
        // projection finishes, but cannot publish after shutdown begins.
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// The exact work the projection worker does per request; also timed directly by the CPU benchmark so the gate measures
/// the production (tree) projection, not a flat stand-in.
pub(crate) fn project(request: Request) -> Completion {
    let rows = hierarchy::project_with_layout(
        &request.snapshot,
        hierarchy::Layout {
            search: &request.search,
            status: request.status.as_deref(),
            sort: request.sort,
            descending: request.descending,
            collapsed: &request.collapsed,
            tree: request.tree,
            order: &request.order,
        },
    );
    Completion {
        generation: request.generation,
        snapshot: request.snapshot,
        rows: rows.indices,
        depths: rows.depths,
        branches: rows.branches,
        siblings: rows.siblings,
        apps: rows.apps,
        display: rows.display,
    }
}

fn publish(shared: &Shared, completion: Completion) -> bool {
    let mut state = lock(&shared.state);
    if state.closed || state.latest != Some(completion.generation) {
        drop(state);
        drop(completion);
        return false;
    }
    let replaced = state.completion.replace(completion);
    drop(state);
    drop(replaced);
    true
}

fn run(shared: Arc<Shared>, wake: Arc<dyn Fn() + Send + Sync>) {
    loop {
        let request = {
            let mut state = lock(&shared.state);
            while !state.closed && state.pending.is_none() {
                state = shared
                    .ready
                    .wait(state)
                    .unwrap_or_else(|error| error.into_inner());
            }
            if state.closed {
                return;
            }
            state.pending.take().expect("pending request after wait")
        };
        // Filtering, sorting, and all rejected/replaced result destruction are
        // deliberately outside the mailbox critical section.
        if publish(&shared, project(request)) {
            wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    fn request(generation: u64, count: usize) -> Request {
        Request {
            generation,
            snapshot: Arc::new(view::synthetic(count)),
            search: String::new(),
            sort: Sort::Pid,
            descending: true,
            collapsed: HashSet::new(),
            tree: true,
            status: None,
            order: Vec::new(),
        }
    }

    fn mailbox() -> Client {
        Client {
            shared: Arc::new(Shared::default()),
        }
    }

    fn submit(client: &Client, request: Request) {
        let mut pending = Some(request);
        assert!(client.try_submit(&mut pending));
        assert!(pending.is_none());
    }

    #[test]
    fn projection_preserves_exact_snapshot_and_filter_order() {
        let (tx, rx) = mpsc::channel();
        let (runtime, client) = Runtime::start(Arc::new(move || {
            tx.send(()).unwrap();
        }))
        .unwrap();
        let mut input = request(7, 200);
        input.search = "BENCHMARK-PROCESS-001".into();
        let snapshot = Arc::clone(&input.snapshot);
        // The worker can be entering its first wait and still hold the mailbox lock.
        // Retry the same request, just as the client contract requires on contention.
        let mut pending = Some(input);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !client.try_submit(&mut pending) {
            assert!(pending.is_some() && std::time::Instant::now() < deadline);
            thread::yield_now();
        }
        assert!(pending.is_none());
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let result = lock(&client.shared.state)
            .completion
            .take()
            .expect("published before wake");
        assert_eq!(result.generation, 7);
        assert!(Arc::ptr_eq(&snapshot, &result.snapshot));
        assert_eq!(result.rows, (100..200).rev().collect::<Vec<_>>());
        assert!(client.take().is_none());
        drop(runtime);
    }

    #[test]
    fn pending_mailbox_coalesces_before_worker_starts() {
        let client = mailbox();
        let first = request(1, 3);
        let retired = Arc::downgrade(&first.snapshot);
        submit(&client, first);
        submit(&client, request(2, 4));
        let latest = request(3, 5);
        let snapshot = Arc::clone(&latest.snapshot);
        submit(&client, latest);
        assert!(retired.upgrade().is_none());
        assert_eq!(
            lock(&client.shared.state)
                .pending
                .as_ref()
                .unwrap()
                .generation,
            3
        );
        let (tx, rx) = mpsc::channel();
        let shared = Arc::clone(&client.shared);
        let worker = thread::spawn(move || {
            run(
                shared,
                Arc::new(move || {
                    tx.send(()).unwrap();
                }),
            )
        });
        let runtime = Runtime {
            shared: Arc::clone(&client.shared),
            worker: Some(worker),
        };
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let result = lock(&client.shared.state).completion.take().unwrap();
        assert_eq!(result.generation, 3);
        assert!(Arc::ptr_eq(&snapshot, &result.snapshot));
        assert_eq!(result.rows, vec![4, 3, 2, 1, 0]);
        drop(runtime);
    }

    #[test]
    fn newer_submission_rejects_in_flight_stale_publication() {
        let client = mailbox();
        submit(&client, request(1, 3));
        let in_flight = lock(&client.shared.state).pending.take().unwrap();
        submit(&client, request(2, 4));
        assert!(!publish(&client.shared, project(in_flight)));
        assert!(client.take().is_none());
        let latest = lock(&client.shared.state).pending.take().unwrap();
        assert!(publish(&client.shared, project(latest)));
        let mut stale = Some(request(1, 2));
        assert!(!client.try_submit(&mut stale));
        assert_eq!(stale.unwrap().generation, 1);
        assert_eq!(client.take().unwrap().generation, 2);
    }

    #[test]
    fn newer_submission_retires_unconsumed_completion() {
        let client = mailbox();
        submit(&client, request(1, 3));
        let first = lock(&client.shared.state).pending.take().unwrap();
        assert!(publish(&client.shared, project(first)));
        submit(&client, request(2, 4));
        assert!(client.take().is_none());
        assert_eq!(
            lock(&client.shared.state)
                .pending
                .as_ref()
                .unwrap()
                .generation,
            2
        );
    }

    #[test]
    fn idle_shutdown_joins_and_closes_surviving_client() {
        let (tx, rx) = mpsc::channel();
        let owner = thread::spawn(move || {
            let (runtime, client) = Runtime::start(Arc::new(|| {})).unwrap();
            drop(runtime);
            let mut pending = Some(request(1, 1));
            assert!(!client.try_submit(&mut pending));
            assert_eq!(pending.unwrap().generation, 1);
            assert!(client.take().is_none());
            tx.send(()).unwrap();
        });
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        owner.join().unwrap();
    }

    #[test]
    fn client_calls_return_without_waiting_for_held_mutex() {
        let client = mailbox();
        let shared = Arc::clone(&client.shared);
        let guard = lock(&shared.state);
        let (tx, rx) = mpsc::channel();
        let caller = thread::spawn(move || {
            let mut pending = Some(request(9, 2));
            let original = Arc::clone(&pending.as_ref().unwrap().snapshot);
            assert!(!client.try_submit(&mut pending));
            let retained = pending.unwrap();
            let empty = client.take().is_none();
            tx.send((
                retained.generation,
                Arc::ptr_eq(&original, &retained.snapshot),
                empty,
            ))
            .unwrap();
        });
        let result = rx.recv_timeout(Duration::from_secs(5));
        // Release even on failure so a regression cannot strand the caller.
        drop(guard);
        caller.join().unwrap();
        assert_eq!(result.unwrap(), (9, true, true));
        let state = lock(&shared.state);
        assert!(state.pending.is_none());
        assert!(state.completion.is_none());
    }

    #[test]
    fn shutdown_rejects_already_computed_result() {
        let client = mailbox();
        submit(&client, request(1, 3));
        let in_flight = lock(&client.shared.state).pending.take().unwrap();
        lock(&client.shared.state).closed = true;
        assert!(!publish(&client.shared, project(in_flight)));
        assert!(client.take().is_none());
    }
    #[test]
    fn worker_keeps_grouped_tree_metadata_and_snapshot_together() {
        let mut input = request(19, 4);
        let snapshot = Arc::make_mut(&mut input.snapshot);
        snapshot.processes[1].parent_pid = Some(1);
        snapshot.processes[2].parent_pid = Some(2);
        snapshot.processes[3].parent_pid = Some(3);
        snapshot.applications.source = heresia_core::WindowSource::X11;
        snapshot.processes[0].context = heresia_core::ProcessContext::User;
        snapshot.processes[3].context = heresia_core::ProcessContext::System;
        snapshot.applications.owners = vec![snapshot.processes[1].key, snapshot.processes[2].key];
        input.collapsed.insert(snapshot.processes[1].key);
        let result = project(input);
        assert_eq!(result.rows, [1, 0, 3]);
        assert_eq!(result.depths, [0, 0, 0]);
        assert_eq!(result.branches, [true, false, false]);
        use hierarchy::AppSource::{Unattributed, Window};
        assert_eq!(result.apps, [Window, Unattributed, Unattributed]);
        assert_eq!(result.generation, 19);
        assert_eq!(result.snapshot.processes[result.rows[0]].key.pid, 2);
    }
}
