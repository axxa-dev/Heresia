//! Local incident reports from the window and opt-in minidumps from the window and desktop owner.
//! Files land in the profile's `diagnostics/` directory, owner-only, never uploaded.
pub mod crash_watch;
pub mod incident;
pub mod log;
pub mod system_copy;
pub mod trail;
