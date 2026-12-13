# Heresia: Peersus's freya-core 0.6.0-alpha.4 copy

Copied unchanged on 2026-12-11 from Peersus's `vendor/freya-core` (its tracked files), so that both applications run the same toolkit core. It replaces the alpha.3 copy; every section below carries forward from it, and the alpha.4 baseline is the revision named in the first one. `vendor/freya-winit` carries the window side of the text scale and of the partial redraw, and `vendor/torin` the layout half of the layout mark below. The regressions named below that live in Peersus's suites (its headless tests and `layout_regression.rs`) are not part of Heresia's checks; in Heresia these patches are verified in the real window. Move this copy together with Peersus's when either changes Freya.

In Heresia, "Text stays inside its box" below held one-line tooltips to the width of the icon they hang from and broke button titles in narrow cells ("Copy" became "Cop" / "y"). Both keep their own width on one line (`max_width(Size::Inner)` in `crates/heresia-ui/src/window/ui/tooltip.rs` and in the shared `button` of `crates/heresia-ui/src/window.rs`; tests `a_one_line_tip_on_a_small_icon_shows_its_whole_name` and `button_titles_stay_whole_in_narrow_property_cells`).

# Maintained token-pasting dependency

Baseline: published freya-core 0.6.0-alpha.4, [revision `cd0ae4f6feb0`](https://github.com/marc2332/freya/commit/cd0ae4f6feb0ea70c9c0fe0abd976502882889b8). The released source and MIT license are retained.

Local change: replace only the `paste` dependency with `pastey` 0.2.3 using its documented Cargo package alias. Source calls remain unchanged. This removes the unmaintained dependency covered by RUSTSEC-2024-0436 without suppressing the advisory or removing application functionality. The packaging manifest and its source manifest describe the same dependency.

Compatibility reference: https://docs.rs/pastey/0.2.3/pastey/ documents this exact alias migration. Compatibility still requires compiling the actual consumers and running their behavior tests; the documentation alone is not verification.

Removal: drop this local patch when a compatible released upstream package uses a maintained replacement. Run the strict cross-target advisory gate and desktop/Android regression checks after removal.

# Text stays inside its box

Local change in `src/elements/label.rs`: a label's default maximum width is 100% of its parent, and its default text overflow is an ellipsis. Text therefore wraps inside its box instead of growing past it (a single word longer than the box is broken), and a label given `max_lines` ends with `…` when cut. Explicit widths, overflow and line limits set by a caller still win.

Removal: drop when upstream bounds label width by default, or replace with an equivalent theme default; re-check every screen for text extending past its container.

Correction in `src/elements/label.rs`: a one-line label (`max_lines(1)`, default alignment) whose width follows its own text (`max_width(Size::Inner)`) is laid out at unbounded width even though the ellipsis is now on by default. Measuring an inner-sized box offers the label almost no width, so the default ellipsis cut such words to "P…" or to nothing (the transfer filter chips, a row that scrolls sideways). Removal: with the patch above.

# Focus reveal does not interrupt a scroll

`src/data.rs` and `src/accessibility/tree.rs` (`scroll_to`) fully reveal a text field (`is_ime_role`) hidden in part by the on-screen keyboard or another clip. Other controls scroll only if completely out of view. A scroll view that takes focus during its own drag does not reveal itself; reveal is limited to axes that can actually scroll. This prevents a synthetic wheel from jumping a drag back or replacing a fling just after release. In the original Android trace, a custom wheel preceded 153 of 189 jumps.

Alpha.4's relative reveal ([#2672](https://github.com/marc2332/freya/pull/2672)) suppresses zero-delta wheels, so that is no longer a separate local correction. It does not distinguish IME fields from other controls or preserve clipping and inset behavior. Reveal emits a `WheelDelta::Custom` with `WheelSource::Unknown` under the split event API ([#2652](https://github.com/marc2332/freya/pull/2652)).

Dropped the extra “landed where requested” guard: the released `prepare_updates` only reveals a moved focus ([#2616](https://github.com/marc2332/freya/pull/2616)), and `focus_node_with_strategy(Node(id))` either moves directly to `id` or does not change focus.

Removal: drop when upstream preserves partially covered text-field reveal without moving other visible controls or interrupting touch drags and flings. Check obscured fields and continuous scrolling through buttons and switches.

# Focus can use an inset viewport without clipping the page

The split desktop dock paints over a full-size scroll viewport so the page shows in its gaps. The same viewport cannot tell keyboard or assistive focus that a control is covered by the dock. `src/elements/extensions.rs` adds the opt-in `focus_viewport_insets` builder; `src/data.rs` carries the optional focus ancestors, and `src/tree.rs` reads their inset bounds from the existing layout. `src/accessibility/tree.rs` reveals new focus in the clear region and refuses activation that still lies outside it; `src/events/measurer.rs` guards delivery to the focused target without filtering global keys. No caller without an inset changes focus behavior, and an inset does not affect layout, drawing or pointer hits.

Regression: `tests/focus_viewport.rs` is run from the Peersus headless suite (this vendor crate is outside the workspace), against the same toolkit event router. It checks non-integer display scale, absent insets, reveal before activation, an unreachable target after the inset changes, and a page already scrolled down that has to scroll back to clear a top inset. The last uses upstream's positive scroll offsets ([#2587](https://github.com/marc2332/freya/pull/2587)); the reveal limit once assumed negative ones and silently refused the move.

Removal: use the upstream equivalent when it can separate the keyboard/assistive viewport from the painting and pointer viewport.

# A changed offset moves the page; any other layout change is measured

Local change in `src/tree.rs` (`mark_layout`, exported from the prelude with `DiffModifies` as `LayoutDiff`): a node whose element diff says `LAYOUT` is marked dirty with no reason; a node of which only the offset changed (`INNER_LAYOUT` alone, which in this baseline the rect's diff gives for `offset_x`/`offset_y` and nothing else) is marked `DirtyReason::InnerLayout`, so torin translates what is under it and measures nothing; a reorder keeps `DirtyReason::Reorder`.

History: torin stopped at a node marked `InnerLayout` when something under it changed in the same render, leaving the node and its ancestors at stale sizes and following siblings overlapping. Until 2026-12-07 this patch avoided that by never using `InnerLayout`, which also turned every frame of a scroll into a measurement of the whole page: on the Peers page with 40 devices, 1.6–1.7 ms of layout a frame, every label measured and part of them shaped again (4K, 120 Hz, release build, `demo_window --demo-probe-scroll`). The stale sizes are now repaired where they came from (`vendor/torin/PATCHES.md`, "A node that only translates is measured when something under it changes"), and the offset alone moves the page again.

Regression: `crates/peersus-ui/src/layout_regression.rs` through `mark_layout` and torin's own test tree: an inner-layout mark together with a new child still grows the card (it stayed 30 px instead of 242 px without the torin repair); a changed offset moves the texts under it and measures none; a changed offset together with a new text deep under it still grows the page and moves what follows.

Removal: with the torin patch, when upstream torin measures an `InnerLayout` node that something under it invalidated; keep those tests passing.

# A custom painter for an image

`src/elements/image.rs` lets a caller substitute its painter without changing image sizing, clipping or sampling. Peersus uses it for continuously updated canvas rasters: the painter writes new pixels into the same GPU texture rather than passing every raster image to Skia's image upload cache. Regular image elements still use the original path.

Removal: drop when Freya offers an image draw callback with the same layout and clipping guarantees.

`WindowGpuDevice` provides an optional lease for a native device used by a component's retained Skia resources. The window renderer updates the weak owner when the driver changes.

Removal: drop the lease when Freya provides an equivalent way to retain a device for cached resources across driver recovery and window teardown.

# A text scale beside the scale factor

`PlatformWindow::set_text_scale` sends the relative `TextScaleChanged` factor to the window renderer. The receiving `Tree` owns the factor and resets only its own layout and text cache when it changes; another window does not inherit it. Content-sized boxes follow the text; fixed pixel boxes and canvas text do not.

Since 0.6.0-alpha.3 upstream shapes text through its own `TextScale` (`src/style/font_size.rs`: the scale factor and an optional platform converter, which `freya-android` sets from the system font size). The factor rides on it as one more field, `text_scale`, multiplied in `physical_font_size` (`converter(font_size) * text_scale * scale_factor`), so the window's own text size is one more factor there. The platform converter itself is not applied: `Tree::set_font_size_converter` drops whatever it is given (owner's decision of 2026-11-30: the size of text is chosen in the application alone, as interface size and text size, and the Android system font setting must not multiply it; `freya-android` hands its converter over at start, on resume and on a scale change, so it is refused where it arrives). The separate argument this patch used to pass through label, paragraph and span shaping is gone, and letter spacing follows the scale factor only, as upstream.

Removal: drop when Freya lets a window set a text factor beside the platform converter (a converter alone replaces the platform's).

# Only the part of a window that changed is drawn again

The render pipeline draws every node of a window for every frame (`// TODO: Use incremental rendering`), so a small thing that keeps moving costs as much as the whole window for as long as it moves.

The alpha.4 cascade optimization ([#2651](https://github.com/marc2332/freya/pull/2651)) selects roots from sets. `Tree::apply_mutations` records the affected subtrees from those same sets and leaves the released cascade traversal intact.

Local change: `src/damage.rs` (new) gives a window's `PaintMemory` the damage of the next frame: where each node could paint in the last frame (its visible area under its scales and clips, widened for shadows, outer borders and a margin for antialiasing and glyphs), compared with where it can paint now and with where it stands before any clip cuts it (a line wider than the box it scrolls in reaches the same area wherever it stands, and shows other pixels of itself there; without this it stood still on the screen while it scrolled and jumped at the next whole frame), plus the nodes `src/tree.rs` noted as changed since (`apply_mutations` marks every node whose drawing changes and, for a reorder or a layer, effect or text-style cascade, the whole subtree). The tree notes changes only from one `PaintMemory::damage` call until `PaintMemory::forget` or `Tree::invalidate_paint`, so a window that draws now and then, a test or a benchmark notes nothing; the first frame that asks draws everything. Nodes that cannot be bounded (rotation, blur, mask) make the damage the whole window, and so does a changed size, background or scale, a changed text scale or font size converter (`Tree::invalidate_paint`), or a damage over 60% of the window. A node painted by a callback (`Fill::Callback`) is drawn again every frame. `src/render_pipeline.rs` gains `render_area`, which clears a canvas of the window's size and draws on it only the nodes that may paint in the damage; `render` is unchanged, and the scale helper is shared with the damage. `render_area` clips nothing to the damage: a clip rectangle, or a canvas smaller than the window, cuts through the rounded clips of the nodes and the GPU backend then antialiases their corners differently from the whole frame (a window corner differed by up to 50 of 255). Whoever presents the frame copies only the damage's rectangle out of that canvas (see the `freya-winit` patch).

Verified: every frame of six pages of the application (Device, Send, Peers, Settings, Transfers, Receive; 20 to 125 frames each, most of them partial) equal pixel by pixel to the same frame drawn whole. Measured on the Settings > Device page (1200×780 at scale 2, Radeon RX 9070, 120 Hz, release build, three runs of 8 s each, the same program with and without the damage): with the strip of languages sliding, 14.6–14.8% of one core before and 9.6–9.9% after, a frame's work 1061–1074 µs before and 610–622 µs after (painting 401 → 77–82 µs, presenting 333–343 → 160–166 µs; the 274 µs of layout a scrolled line costs each frame are not touched); with that strip empty (frames still asked for at 120 a second, next to nothing changing), 11.3–11.6% before and 5.2–5.4% after, 733–741 µs before and 140–143 µs after.

Removal: when upstream renders incrementally; drop together with the `freya-winit` patch of the same name.
