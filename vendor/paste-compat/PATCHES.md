# Replace the unmaintained `paste` macro crate

Baseline: none copied. This is a three-line local crate named `paste` 1.0.15 that re-exports `pastey::paste` ([pastey](https://crates.io/crates/pastey) 0.2, MIT OR Apache-2.0). The root `Cargo.toml` substitutes it for crates.io `paste` through `[patch.crates-io]` and excludes it from the workspace.

**Why:** Freya 0.6.0-alpha.2 (`freya-core`, `freya-components`) still imports `paste::paste`. The `paste` crate is archived and reported unmaintained by RustSec (RUSTSEC-2024-0436), so `cargo audit --deny warnings` would fail on it. `pastey` is the maintained drop-in fork with the same macro syntax.

**Test:** `cargo tree -i paste` shows only this path crate; `cargo xtask audit` reports no `paste` advisory; the workspace builds, so every Freya `paste!` expansion is accepted by `pastey`.

**Removal:** drop when Freya depends on `pastey` (or no longer uses `paste`); then delete this directory and its `[patch.crates-io]` and `exclude` entries.
