use crate::{Frames, MAX_EVENT_FRAME_BYTES, MAX_OPERATION_FRAME_BYTES};
use libloading::Library;
use std::{
    ffi::c_void,
    io::{BufRead, Write},
    path::Path,
};

type Receive = unsafe extern "C" fn(*mut c_void, *mut u8, u32) -> i32;
type Send = unsafe extern "C" fn(*mut c_void, *const u8, u32) -> i32;
type Entry = unsafe extern "C" fn(*mut c_void, Receive, Send) -> i32;

struct Session<R, W> {
    frames: Frames<R, W>,
    failed: bool,
}

unsafe extern "C" fn receive<R: BufRead, W: Write>(
    session: *mut c_void,
    buffer: *mut u8,
    capacity: u32,
) -> i32 {
    // SAFETY: the module ABI requires the original context, only on the entry thread and
    // while the entry point is running. Native code is trusted and runs in a separate process.
    let session = unsafe { &mut *session.cast::<Session<R, W>>() };
    let capacity = capacity as usize;
    if session.failed || buffer.is_null() || !(1..=MAX_EVENT_FRAME_BYTES).contains(&capacity) {
        session.failed = true;
        return -1;
    }
    match session.frames.receive(capacity) {
        Ok(Ok(frame)) => {
            // SAFETY: the ABI supplies capacity writable bytes disjoint from the context.
            // The buffer can be uninitialized, so write directly through the pointer.
            unsafe { buffer.copy_from_nonoverlapping(frame.as_ptr(), frame.len()) };
            frame.len() as i32
        }
        Ok(Err(required)) => required,
        Err(_) => {
            session.failed = true;
            -1
        }
    }
}

unsafe extern "C" fn send<R: BufRead, W: Write>(
    session: *mut c_void,
    buffer: *const u8,
    size: u32,
) -> i32 {
    // SAFETY: see `receive`. Callbacks are synchronous on the module entry thread.
    let session = unsafe { &mut *session.cast::<Session<R, W>>() };
    let size = size as usize;
    if session.failed || buffer.is_null() || size == 0 || size >= MAX_OPERATION_FRAME_BYTES {
        session.failed = true;
        return -1;
    }
    // SAFETY: the ABI requires readable and initialized caller bytes valid for the callback.
    let payload = unsafe { std::slice::from_raw_parts(buffer, size) };
    if session.frames.send(payload).is_ok() {
        0
    } else {
        session.failed = true;
        -1
    }
}

pub(crate) fn run<R: BufRead, W: Write>(
    path: &Path,
    frames: Frames<R, W>,
) -> Result<(), &'static str> {
    #[cfg(windows)]
    // SAFETY: this is approved native code in its own child; path is absolute. Dependencies
    // are searched beside the library and in System32, not the process's ambient PATH.
    let library = unsafe {
        use libloading::os::windows::{
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
            Library as WindowsLibrary,
        };
        WindowsLibrary::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .map(Library::from)
    };
    #[cfg(not(windows))]
    // SAFETY: approved native code, loaded only in the child, from the validated absolute path.
    let library = unsafe { Library::new(path) };
    let library = library.map_err(|_| "could not load plugin library")?;
    // SAFETY: this versioned export has the exact `Entry` ABI documented for native modules.
    let entry = unsafe { library.get::<Entry>(c"heresia_plugin_main_v1") }
        .map_err(|_| "plugin library has no v1 entry point")?;
    let mut session = Session {
        frames,
        failed: false,
    };
    // SAFETY: both callbacks are monomorphized for the session passed here, and all three
    // arguments stay valid until the synchronous call returns. The library outlives the call.
    let status = unsafe { entry((&raw mut session).cast(), receive::<R, W>, send::<R, W>) };
    if status == 0 && !session.failed {
        Ok(())
    } else {
        Err("native plugin module failed")
    }
}
