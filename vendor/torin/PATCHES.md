# Heresia: Peersus's torin 0.6.0-alpha.4 copy

Copied unchanged on 2026-12-11 from Peersus's `vendor/torin` (its tracked files). `vendor/freya-core` marks an offset-only change `InnerLayout` and relies on the torin repair below, so the two move together. Heresia's root `Cargo.toml` replaces the registry crate with this copy through `[patch.crates-io]` and excludes it from the workspace. The regressions named below that live in Peersus's suites are not part of Heresia's checks; in Heresia these patches are verified in the real window.

# A child of a wrapping box is measured against a whole line

Baseline: published torin 0.6.0-alpha.4, [revision `cd0ae4f6feb0`](https://github.com/marc2332/freya/commit/cd0ae4f6feb0ea70c9c0fe0abd976502882889b8), matching vendored `freya-core` and `freya-components`. The published package carries no license file; `LICENSE.md` retains the upstream MIT license. Alpha.4's phase-aware fill-min checks ([#2645](https://github.com/marc2332/freya/pull/2645)) are retained; they change alignment decisions, not the available area passed to wrapping children.

Local change in `src/measure.rs` (`measure_children`, initial phase, marked `PEERSUS PATCH`): in a parent whose content wraps (`Content::Wrap`), each child is measured against the parent's whole available area, not against what the children before it left of the line. Upstream measures each child against the shrinking rest of the line and then, in the final phase, moves a child to the next line only when that measured size does not fit the rest. A child whose content wraps to the width it is offered (a text of more than one line) squeezes itself into the rest, is judged to fit, and is laid out there with its word broken letter by letter. Seen on NX in an extension's page: the last chip of a wrapping row read "b" / "or" / "de" / "r". Measured at its own size (capped at a whole line), it goes to the next line whole when it does not fit, which is what a wrapping row promises (the application's `crate::text` rule, and `Style::wrap` in the extension contract).

Children whose size does not depend on the width offered (fixed sizes, one-line labels, which `freya-core` lays out unbounded) measure the same either way, so their wrapping does not change. The initial phase's accumulated sizes are not used for a wrapping parent (it allows no alignments), so nothing else reads the larger measurements.

Test: `a_text_in_a_box_that_wraps_goes_under_the_others_whole` in `crates/peersus-ui/src/headless/tests.rs` (`cargo test -p peersus-ui --features headless --lib -- wraps_goes_under`), with real paragraphs. On the unpatched alpha.3 baseline the third word was squeezed onto several lines on the first row.

Removal: drop this copy when a torin release measures wrapping children at their own size; run that test and the headless broken-word gate (`no_text_is_broken_inside_a_word`) after removal.

# An offset moves content by whole device pixels

Local change in `src/node.rs` (`Scaled for Node`, marked `PEERSUS PATCH`): `offset_x` and `offset_y` are rounded to whole device pixels when the layout is scaled. Upstream kept the fraction of a smooth scroll or an animation, so a scrolled text moved by a fractional translation at every frame; Skia's GPU text cache reuses a text only for an integer translation (`can_use_direct`), so every frame made new text blobs and searched a growing list of them. Profiled on MSI (wheel scroll, release build): `TextBlobRedrawCoordinator::findOrCreateBlob` 17% of the UI thread, `TextBlob::Key::operator==` alone 13%. Content now moves by at most half a device pixel less smoothly, as native toolkits and browsers snap scroll offsets.

Test: `scrolled_content_moves_by_whole_device_pixels` in `vendor/freya-components/tests/scroll_gesture.rs`, run through `peersus-ui` (`cargo test -p peersus-ui --features headless --lib -- toolkit_scroll_gesture`). The unpatched alpha.3 baseline positioned a row at -10.3; the regression checks scales 1, 1.25, 1.5 and 2.

Removal: drop when torin or Freya snaps offsets to device pixels.

# A node that only translates is measured when something under it changes

`src/torin.rs` keeps the deferred candidate collection and root resolution from [#2676](https://github.com/marc2332/freya/pull/2676). `invalidate_with_reason` lets measurement or reorder replace `InnerLayout`. `collect_dirty_dependants` (used by `check_dirty_dependants`) propagates stronger invalidation through an already-marked offset-only ancestor. `find_best_root` reads each mark when its turn arrives, and the shared candidate resolver propagates promotions made during resolution before resolving roots again. This refreshes ancestor sizes and following siblings instead of only promoting the offset node itself.

This is what lets `freya-core`'s `mark_layout` use `InnerLayout` for a changed offset again (its PATCHES.md), so that a scroll translates the page instead of measuring it.

Dropped the local edit to `measure_node`: the [released translate-only condition](https://github.com/freya-rs/freya/blob/cd0ae4f6feb0ea70c9c0fe0abd976502882889b8/crates/torin/src/measure.rs#L196-L203) includes the exact `!parent_is_dirty` guard. It preserves the new placement of a translating node when its parent is measured again, independent of dirty-node order.

Tests: `crates/peersus-ui/src/layout_regression.rs` covers pure translation without measurement, two cases of new descendants during a scroll, and a changed preceding sibling with both node orders (`a_changed_offset_under_a_parent_measured_again_takes_its_new_place`). Also run torin's own suite.

Removal: drop when upstream torin does the same; keep the `layout_regression` tests passing.
