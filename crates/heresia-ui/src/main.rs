#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> std::process::ExitCode {
    heresia_app::diagnostics::system_copy::leave_no_core();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    return_freed_memory();
    let _diagnostics = heresia_app::diagnostics::log::init("heresia-ui").ok();
    match heresia_ui::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// Lets memory the window frees go back to the system instead of staying with the process.
///
/// By default glibc raises its mmap threshold to the largest block freed so far: once a large
/// buffer (a snapshot being read, a frame) has been freed, buffers that size come from its arenas,
/// whose free space is kept, and it raises the trim threshold with it. It also gives every thread
/// that allocates at the same time as another an arena of its own, up to eight per core. Fixed
/// thresholds keep large buffers in mappings of their own, unmapped when freed, and two arenas
/// keep the window's threads from holding free space in many places. Measured on the release
/// build in the same private session for a minute: 115 MB resident by default, 101 MB with
/// these values, the difference all of it the window's own heap.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn return_freed_memory() {
    const MMAP_THRESHOLD: libc::c_int = 256 * 1024;
    const TRIM_THRESHOLD: libc::c_int = 1024 * 1024;
    const ARENAS: libc::c_int = 2;
    for (parameter, value) in [
        (libc::M_MMAP_THRESHOLD, MMAP_THRESHOLD),
        (libc::M_TRIM_THRESHOLD, TRIM_THRESHOLD),
        (libc::M_ARENA_MAX, ARENAS),
    ] {
        // SAFETY: `mallopt` only changes the parameters of glibc's own allocator and takes plain
        // integers; it runs first in `main`, before this program has started any thread. A value
        // glibc refuses leaves its default in place, so the result needs no handling.
        unsafe {
            libc::mallopt(parameter, value);
        }
    }
}
