//! Guest-only ABI adapter. No filesystem, sockets or WASI imports.
use crate::{
    MAX_EVENT_FRAME_BYTES, MAX_FRAME_BYTES, MAX_OPERATION_FRAME_BYTES,
    api::{Capability, Event, Operation},
};
use std::collections::BTreeSet;

#[link(wasm_import_module = "heresia_v1")]
unsafe extern "C" {
    fn receive(pointer: *mut u8, capacity: usize) -> i32;
    fn send(pointer: *const u8, length: usize) -> i32;
}

/// Read host events until Stop or a terminal permission snapshot, returning the ABI exit code.
/// The handler sees permission changes, but only operations allowed by an active grant are sent.
#[must_use]
pub fn run(mut handle: impl FnMut(Event, &mut dyn FnMut(Operation))) -> i32 {
    run_with_output(|event, out| handle(event, &mut |operation| out.send(operation)))
}

/// A permission-filtered sink for one guest event.
pub struct Output<'a> {
    grants: Option<&'a BTreeSet<Capability>>,
    failed: bool,
}

impl Output<'_> {
    pub fn send(&mut self, operation: Operation) {
        if self
            .grants
            .is_some_and(|grants| operation.allowed_by(grants))
        {
            match serde_json::to_vec(&operation) {
                Ok(bytes) => self.write(&bytes),
                Err(_) => self.failed = true,
            }
        }
    }

    /// Send a complete JSON operation prepared over multiple turns. The
    /// caller's capability hint only filters locally; the host validates the
    /// actual operation, its contents and its permission independently.
    pub fn send_frame(&mut self, capability: Capability, frame: &[u8]) {
        if self
            .grants
            .is_some_and(|grants| grants.contains(&capability))
        {
            self.write(frame);
        }
    }

    fn write(&mut self, bytes: &[u8]) {
        if bytes.is_empty() || bytes.len() >= MAX_OPERATION_FRAME_BYTES || bytes.contains(&b'\n') {
            self.failed = true;
            return;
        }
        // SAFETY: immutable bytes stay live for the whole synchronous call.
        if unsafe { send(bytes.as_ptr(), bytes.len()) } != 0 {
            self.failed = true;
        }
    }
}

/// Like [`run`], also allowing operations prepared in earlier turns.
#[must_use]
pub fn run_with_output(mut handle: impl FnMut(Event, &mut Output<'_>)) -> i32 {
    let mut grants = None;
    let mut frame = vec![0_u8; MAX_FRAME_BYTES - 1];
    loop {
        // SAFETY: the writable slice has the capacity provided to the synchronous host.
        let mut size = unsafe { receive(frame.as_mut_ptr(), frame.len()) };
        if size < -1 {
            let required = (-i64::from(size) - 1) as usize;
            if !(frame.len() + 1..MAX_EVENT_FRAME_BYTES).contains(&required) {
                return 1;
            }
            frame.resize(required, 0);
            // SAFETY: the same event is still queued, and the resized buffer is writable.
            size = unsafe { receive(frame.as_mut_ptr(), frame.len()) };
        }
        if size == 0 {
            return 0;
        }
        let Some(payload) = usize::try_from(size)
            .ok()
            .and_then(|size| frame.get(..size))
        else {
            return 1;
        };
        match serde_json::from_slice(payload) {
            Ok(Event::Stop) => return 0,
            Ok(event) => {
                if let Event::Permissions {
                    active, granted, ..
                } = &event
                {
                    grants = active.then(|| granted.clone());
                }
                let retired = matches!(event, Event::Permissions { active: false, .. });
                let mut out = Output {
                    grants: grants.as_ref(),
                    failed: false,
                };
                handle(event, &mut out);
                if out.failed {
                    return 1;
                }
                if retired {
                    return 0;
                }
            }
            Err(_) => continue,
        }
    }
}
