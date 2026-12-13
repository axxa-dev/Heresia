# Heresia: Peersus's winit 0.31.0-beta.4 copy

Copied unchanged on 2026-12-11 from Peersus's `vendor/winit` (its tracked files), so that both applications link the same Wayland title renderer. Heresia's root `Cargo.toml` replaces the registry crate with this copy through `[patch.crates-io]` and excludes it from the workspace; `vendor/freya-winit` asks for `wayland-csd-adwaita`, which this copy maps to the maintained renderer (before, the dependency audit stopped on `ttf-parser`, RUSTSEC-2026-0192, through the old one).

