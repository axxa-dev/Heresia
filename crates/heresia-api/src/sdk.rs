//! Plugin-side helper for Rust plugins: reads host events from stdin, calls your handler
//! on every event and on a periodic tick, and writes the operations it produced.
//! Any language can implement the same newline-delimited JSON instead.
use crate::api::{Capability, Event, Operation};
use std::collections::BTreeSet;
use std::io::{self, BufRead, Read, Write};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

/// What the handler reacts to: a host event, or the plugin's own periodic tick.
pub enum Input {
    Event(Event),
    Tick,
}

/// Operations produced during one handler call.
#[derive(Default)]
pub struct Out {
    pub operations: Vec<Operation>,
    grants: Option<Arc<BTreeSet<Capability>>>,
    retired: bool,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("plugin operation is not permitted by the host grant")]
pub struct PermissionDenied;
impl Out {
    pub fn push(&mut self, operation: Operation) {
        let _ = self.try_push(operation);
    }

    /// Returns a local refusal without writing the unauthorized operation to the host.
    pub fn try_push(&mut self, operation: Operation) -> Result<(), PermissionDenied> {
        if self.retired
            || self
                .grants
                .as_ref()
                .is_some_and(|grants| !operation.allowed_by(grants))
        {
            return Err(PermissionDenied);
        }
        self.operations.push(operation);
        Ok(())
    }
}

/// Reads framed host events and produces monotonic ticks without starving either source.
pub struct EventReader {
    inbox: mpsc::Receiver<Event>,
    tick: Duration,
    next_tick: std::time::Instant,
}

impl EventReader {
    pub fn open(tick: Duration) -> io::Result<Self> {
        let (events, inbox) = mpsc::sync_channel::<Event>(256);
        std::thread::Builder::new()
            .name("plugin-events".into())
            .spawn(move || {
                let mut input = io::stdin().lock();
                loop {
                    let mut frame = Vec::new();
                    let Ok(count) = (&mut input)
                        .take(crate::MAX_EVENT_FRAME_BYTES as u64)
                        .read_until(b'\n', &mut frame)
                    else {
                        break;
                    };
                    if count == 0
                        || count > crate::MAX_EVENT_FRAME_BYTES
                        || frame.last() != Some(&b'\n')
                    {
                        break;
                    }
                    if let Ok(event) = serde_json::from_slice::<Event>(&frame)
                        && events.send(event).is_err()
                    {
                        break;
                    }
                }
            })?;
        Ok(Self {
            inbox,
            tick,
            next_tick: std::time::Instant::now() + tick,
        })
    }
}

impl Iterator for EventReader {
    type Item = Input;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let now = std::time::Instant::now();
            if now >= self.next_tick {
                self.next_tick = now + self.tick;
                return Some(Input::Tick);
            }
            match self.inbox.recv_timeout(self.next_tick - now) {
                Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return None,
                Ok(event) => return Some(Input::Event(event)),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// Runs until the host sends `stop` or closes stdin. Unknown future events are ignored.
/// Output and periodic work are blocked until the host grants access and again on retirement.
pub fn run(tick: Duration, mut on: impl FnMut(Input, &mut Out)) -> io::Result<()> {
    let mut output = io::stdout().lock();
    let mut grants = None;
    let mut retired = true;
    for input in EventReader::open(tick)? {
        if let Input::Event(Event::Permissions {
            active, granted, ..
        }) = &input
        {
            grants = Some(Arc::new(granted.clone()));
            retired = !active;
        }
        if retired && matches!(input, Input::Tick) {
            continue;
        }
        let mut out = Out {
            grants: grants.clone(),
            retired,
            ..Out::default()
        };
        on(input, &mut out);
        for operation in out.operations {
            if retired
                || grants
                    .as_ref()
                    .is_some_and(|grants| !operation.allowed_by(grants))
            {
                continue;
            }
            let mut frame = serde_json::to_vec(&operation).map_err(io::Error::other)?;
            if frame.len() >= crate::MAX_OPERATION_FRAME_BYTES {
                continue; // never break framing; the host keeps the previous state
            }
            frame.push(b'\n');
            output.write_all(&frame)?;
        }
        output.flush()?;
    }
    Ok(())
}
