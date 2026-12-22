//! Runs inside the existing native package sandbox. Guest pipes only speak the public JSON ABI.
use super::{CanvasTransport, CanvasWorker};
use heresia_api::{MAX_EVENT_FRAME_BYTES, MAX_OPERATION_FRAME_BYTES};
use std::{
    ffi::{OsStr, OsString},
    io::{self, BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
};

pub(super) fn run(program: &OsStr, args: impl Iterator<Item = OsString>) -> io::Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let result = (|| {
        let mut guest_input = child.stdin.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let guest_output = child.stdout.take().ok_or(io::ErrorKind::BrokenPipe)?;
        let worker = Arc::new(Mutex::new(CanvasWorker::default()));
        std::thread::Builder::new()
            .name("canvas-guest-input".into())
            .spawn({
                let worker = Arc::clone(&worker);
                move || {
                    // On stdin EOF or write failure drop the guest pipe. The process owns this
                    // thread; it cannot outlive the worker or hold up its exit.
                    let _ = lines(io::stdin().lock(), MAX_EVENT_FRAME_BYTES, |event| {
                        worker
                            .lock()
                            .map_err(|_| io::ErrorKind::Other)?
                            .event(event, &mut io::stdout().lock())?;
                        guest_input.write_all(event)?;
                        guest_input.write_all(b"\n")
                    });
                }
            })?;
        lines(
            BufReader::new(guest_output),
            MAX_OPERATION_FRAME_BYTES,
            |operation| {
                let mut worker = worker.lock().map_err(|_| io::ErrorKind::Other)?;
                let mut output = io::stdout().lock();
                if !worker.operation(operation, &mut output)? {
                    output.write_all(operation)?;
                    output.write_all(b"\n")?;
                    output.flush()?;
                }
                Ok(())
            },
        )
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait();
    result?;
    if !status?.success() {
        return Err(io::Error::other("native canvas guest failed"));
    }
    Ok(())
}

fn lines(
    mut input: impl BufRead,
    limit: usize,
    mut handle: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let mut frame = Vec::new();
    loop {
        frame.clear();
        let count = (&mut input)
            .take(limit as u64)
            .read_until(b'\n', &mut frame)?;
        if count == 0 {
            return Ok(());
        }
        if count == 1 || frame.pop() != Some(b'\n') {
            return Err(io::ErrorKind::InvalidData.into());
        }
        handle(&frame)?;
    }
}
