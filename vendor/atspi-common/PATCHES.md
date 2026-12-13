# Heresia: Peersus's atspi-common copy

Copied unchanged on 2026-12-01 from Peersus's `vendor/atspi-common` (its tracked files), so that Heresia's Linux accessibility and desktop-preference chain uses the maintained zbus 6 wire types as Peersus's does, instead of zbus 5 and the `zvariant` 5 releases the advisory database reports (RUSTSEC-2026-0370, -0371, -0372). Nothing is suppressed and nothing is switched off. The checks named below are Peersus's; in Heresia this copy is covered by the gate and by the real window. Move this copy together with Peersus's when either changes it.

# Local maintained-bus compatibility port

Upstream: [atspi-common 0.13.0](https://crates.io/crates/atspi-common/0.13.0).
Source repository: https://github.com/odilia-app/atspi
Published source revision: `f486755b9bf993613f63a779133aafc54925004a` (retained `.cargo_vcs_info.json`).
License: Apache-2.0 OR MIT; upstream license and attribution files remain unchanged.

This port requires Rust 1.89 or newer, matching zbus 6; the application toolchain is newer.

This local port adopts zbus 6.2.1's integrated wire types, names and derive macros instead of the unmaintained standalone serialization packages. Runtime consumers explicitly retain proxy/service support and map the former async-io runtime feature to default-rt. Existing feature selection remains available; no accessibility feature or XML signature validator is removed. Where needed, the maintained zbus_xml 6 release replaces version 5. Both dependency manifests record the migration.

The common accessibility error conversion is consolidated because zbus 6 unifies the former bus, name and wire errors. Name and wire validation failures retain their respective accessibility error categories; connection errors remain bus errors. This applies in atspi-common; other packages retain their existing conversion logic.

Signal construction follows zbus 6's deferred-error builders. Body conversion uses `deserialize_ignore_signature`, the maintained equivalent of the former unchecked-signature API, preserving compatible AT-SPI body encodings whose advertised signatures differ. Encoded bytes are still validated; existing event interface/member validation and event-body tests are retained.

All 1,141 retained common protocol/event tests pass, including wire-shape and XML signature checks. The desktop UI consumer compiles and the root workspace lockfile passes the strict local audit without suppressions. Complete AT-SPI screen-reader/platform behavior and hosted CI remain unverified.

Remove this override when a compatible upstream release supports zbus 6 and the required accessibility behavior is verified.
