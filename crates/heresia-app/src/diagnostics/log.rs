//! Structured diagnostics for every program of Heresia: `tracing` events with fixed fields, written off the thread
//! that emits them to standard error (on Android, which has none, to the log of the system), and nowhere else. Nothing here opens a listener, reads a payload or sends
//! anything.
//!
//! Normal output is warnings and errors. `HERESIA_LOG` adds first-party targets, for example
//! `HERESIA_LOG=heresia_app::desktop=debug`; dependency targets stay at warnings even with `trace`, and a value
//! that does not parse falls back to the defaults with a fixed warning that does not echo it. Development
//! builds (debug assertions) also show the reviewed `heresia::dev` events, which are compiled out of release
//! builds.
//!
//! Fields are reviewed where they are emitted: fixed reason codes, counts and local state, never credentials,
//! the text of a process or an extension, or the contents of a file.
use std::sync::Mutex;
use tracing_subscriber::{EnvFilter, filter::Targets, prelude::*};

/// The target of the events that only development builds emit.
pub const DEV: &str = "heresia::dev";

/// Emit a development event: nothing in a release build.
#[macro_export]
macro_rules! dev_trace {
    ($($field:tt)+) => {
        if cfg!(debug_assertions) {
            ::tracing::debug!(target: $crate::diagnostics::log::DEV, $($field)+);
        }
    };
}

static INITIALIZED: Mutex<bool> = Mutex::new(false);

/// Why the diagnostics could not be set up.
#[derive(Debug, PartialEq, Eq)]
pub enum InitError {
    /// The name of the program is not a short lowercase word.
    InvalidRole,
    AlreadyConfigured,
    Unavailable,
}

/// Keep this until the program ends: the writer drains what is queued when it goes.
#[must_use]
pub struct Guard {
    _worker: Option<tracing_appender::non_blocking::WorkerGuard>,
    dropped: Option<tracing_appender::non_blocking::ErrorCounter>,
}

impl Guard {
    /// How many records the queue refused because it was full.
    pub fn dropped(&self) -> u64 {
        self.dropped
            .as_ref()
            .map_or(0, |count| count.dropped_lines() as u64)
    }
}

/// The filter for a `HERESIA_LOG` value: what it names is added to the warnings of everything, never put in their
/// place, so one target named does not silence the warnings of the others.
fn filter_for(value: &str) -> Option<EnvFilter> {
    EnvFilter::builder()
        .with_regex(false)
        .parse(format!("warn,{value}"))
        .ok()
}

#[cfg(not(target_os = "android"))]
fn output() -> std::io::Stderr {
    std::io::stderr()
}

#[cfg(target_os = "android")]
fn output() -> logcat::Logcat {
    logcat::Logcat
}

#[cfg(target_os = "android")]
mod logcat {
    use std::ffi::{CString, c_char, c_int};

    pub(super) struct Logcat;

    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(priority: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }

    impl std::io::Write for Logcat {
        fn write(&mut self, record: &[u8]) -> std::io::Result<usize> {
            const WARN: c_int = 5;
            if let Ok(text) = CString::new(record.trim_ascii_end()) {
                // SAFETY: both are strings that end with a zero and live across the call, which copies them.
                unsafe { __android_log_write(WARN, c"Heresia".as_ptr(), text.as_ptr()) };
            }
            Ok(record.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
}

/// Set up the diagnostics of the program called `role`. Call it once at the start of a program, before it spawns
/// anything, and hold the guard.
pub fn init(role: &'static str) -> Result<Guard, InitError> {
    if role.is_empty()
        || role.len() > 14
        || !role
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
    {
        return Err(InitError::InvalidRole);
    }
    let mut initialized = INITIALIZED.lock().map_err(|_| InitError::Unavailable)?;
    if *initialized {
        return Err(InitError::AlreadyConfigured);
    }
    let default_filter = if cfg!(debug_assertions) {
        "warn,heresia::dev=trace"
    } else {
        "warn"
    };
    let mut invalid_filter = false;
    let filter = match std::env::var("HERESIA_LOG") {
        Ok(value) => filter_for(&value).unwrap_or_else(|| {
            invalid_filter = true;
            EnvFilter::new(default_filter)
        }),
        Err(std::env::VarError::NotPresent) => EnvFilter::new(default_filter),
        Err(_) => {
            invalid_filter = true;
            EnvFilter::new(default_filter)
        }
    };
    let (writer, worker) = tracing_appender::non_blocking::NonBlockingBuilder::default()
        .buffered_lines_limit(1024)
        .lossy(true)
        .thread_name("heresia-diagnostics")
        .finish(output());
    let dropped = writer.error_counter();
    // First-party code is what the filter can open up; a dependency never goes past warnings.
    let first_party = Targets::new()
        .with_target("heresia", tracing::level_filters::LevelFilter::TRACE)
        .with_target("heresia_app", tracing::level_filters::LevelFilter::TRACE)
        .with_target("heresia_core", tracing::level_filters::LevelFilter::TRACE)
        .with_target("heresia_ui", tracing::level_filters::LevelFilter::TRACE)
        .with_target(
            "heresia_plugins",
            tracing::level_filters::LevelFilter::TRACE,
        )
        .with_default(tracing::level_filters::LevelFilter::WARN);
    let subscriber = tracing_subscriber::registry().with(first_party).with(
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(writer)
            .with_filter(filter),
    );
    tracing::subscriber::set_global_default(subscriber)
        .map_err(|_| InitError::AlreadyConfigured)?;
    *initialized = true;
    if invalid_filter {
        tracing::warn!(code = "invalid-log-filter", role);
    }
    Ok(Guard {
        _worker: Some(worker),
        dropped: Some(dropped),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_value_adds_to_the_warnings_and_a_bad_one_is_refused() {
        assert!(filter_for("heresia_app::desktop=debug").is_some());
        assert!(filter_for("=====").is_none());
        assert!(matches!(init(""), Err(InitError::InvalidRole)));
        assert!(matches!(init("Bad Name"), Err(InitError::InvalidRole)));
    }
}
