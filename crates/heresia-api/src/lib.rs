//! Heresia plugin API v2: the manifest and wire contract, pure validation, and
//! Rust guest adapters. No host workers, OS services, or UI live in this crate.
//!
//! The host sends [`api::Event`]s and the guest sends [`api::Operation`]s. Native
//! process guests exchange LF-terminated UTF-8 JSON objects using `sdk`; WASM
//! guests use the `wasm` module and pass the same JSON payloads without the LF.

pub mod api;
pub mod layout;
pub use languages as language;
#[cfg(not(target_family = "wasm"))]
pub mod sdk;
pub mod service_bus;
pub mod surface;
#[cfg(target_arch = "wasm32")]
pub mod wasm;

/// Ordinary event frame size, including its terminating LF.
pub const MAX_FRAME_BYTES: usize = 512 * 1024;
/// An operation can carry a 512 KiB JSON storage value plus its route envelope.
pub const MAX_OPERATION_FRAME_BYTES: usize = MAX_FRAME_BYTES + 16 * 1024;
/// A host reply can carry 2 MiB of text, with up to six JSON bytes per input byte.
pub const MAX_EVENT_FRAME_BYTES: usize = 12 * 1024 * 1024 + 128 * 1024;
