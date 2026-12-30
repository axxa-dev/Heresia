//! Host implementation of the [`heresia_api`] plugin contract: transport supervisor
//! ([`service`]), toolkit-independent dispatch ([`host`]), and host services.
//!
//! Desktop callers use an OS sandbox for installed native code in addition to
//! worker lifecycle containment. WASM modules have a separate interpreter boundary.
mod containment;
pub mod file_lock;
pub mod host;
#[cfg(target_os = "linux")]
mod sandbox;
pub mod service;
