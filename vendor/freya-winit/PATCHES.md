# Heresia patches to freya-winit

Baseline: published freya-winit 0.6.0-alpha.4, [revision `cd0ae4f6feb0`](https://github.com/marc2332/freya/commit/cd0ae4f6feb0ea70c9c0fe0abd976502882889b8). The upstream `Cargo.toml.orig`, `README.md` and tests are retained; `LICENSE.md` (MIT) is the license of that revision. Heresia's root `Cargo.toml` replaces the registry crate with this copy through `[patch.crates-io]` and excludes it from the workspace. Every patch below moves to each new Freya release together with this file.

Moved from 0.6.0-alpha.3 on 2026-12-11 by a three-way merge of Peersus's alpha.4 copy (`vendor/freya-winit` there) with Heresia's alpha.3 copy, against the published alpha.3: Heresia's hunks in `Cargo.toml`, `src/config.rs`, `src/drivers/vulkan.rs`, `src/plugins.rs` and `src/lib.rs` applied unchanged; in `src/drivers/mod.rs`, `src/renderer.rs` and `src/window.rs` they were put on top of Peersus's backend choice and report (see the first section), and `src/drivers/metal.rs` is Peersus's (its start errors are boxed errors; `GraphicsDriver::required` turns them into the message). Sections that exist only in Peersus's file (touch events one by one, the Android Vulkan port) are carried unchanged: Android is not one of Heresia's targets, and the code is inert there.

# Fail-closed renderer admission

Local change in `src/config.rs`, `src/drivers/mod.rs`, `src/drivers/vulkan.rs`, `src/window.rs`, `src/renderer.rs` and `src/lib.rs`: `WindowConfig::with_required_renderer(preference)` sets the renderer and `require_renderer`. Window creation then goes through `GraphicsDriver::for_window`, which calls `required` instead of `new`:

- a required Vulkan device must report an integrated, discrete or virtual GPU (`VulkanDriver::is_hardware`);
- a required OpenGL context is refused when its renderer name is a known software rasterizer (llvmpipe, softpipe, swiftshader, lavapipe, swrast, WARP, GDI Generic, Microsoft Basic Render);
- on macOS, `src/config.rs`, `src/drivers/mod.rs` and `src/drivers/metal.rs` admit explicit Metal; missing devices, AppKit window creation and context initialization return an error instead of panicking. No fallback is permitted for a required Metal window.
- an explicitly required software renderer is created as requested;
- nothing falls back to another backend, either at startup, on Android-style resume, or when a lost driver would otherwise be rebuilt (`needs_recovery`).

The error is stored in a shared `graphics_error` slot and the event loop exits. `launch_checked(LaunchConfig) -> Result<(), String>` returns it, together with event-loop creation and `run_app` errors, instead of panicking; `launch` keeps upstream behaviour by calling it with `expect`. `RendererContext::try_launch_window` is the fallible form of `launch_window`.

**Why:** Heresia's benchmark and acceptance runs must measure the renderer they asked for. Upstream silently substitutes the software renderer, which makes a GPU measurement report CPU rasterisation.

**Test:** start the desktop with a required hardware renderer on a host whose only Vulkan/GL device is llvmpipe/lavapipe (or under `LIBGL_ALWAYS_SOFTWARE=1` with OpenGL required); the process must exit with the admission error and draw nothing. The ordinary automatic path is exercised by `scripts/runtime-smoke.py` and `scripts/api-probe-ui.py`.
  On a macOS guest without Metal, required Metal must return the startup error and `--renderer software` must draw. On physical Apple hardware, test a required Metal window and actual frames.

**Removal:** drop when upstream exposes an exact-renderer mode that reports failure instead of falling back, including on driver recovery.

**With the backend report (alpha.4):** `GraphicsDriver::for_window` returns `(driver, window, RendererStatus)` like `GraphicsDriver::new`, whose candidate order and startup report Peersus added (see "Report the active backend and its fallback to the window" below). A required renderer is never tried through that order: `required` creates the one backend named and reports it with no failed attempt and no override.

# Client-side resize border for the custom title bar

Local change in `src/config.rs` (`CLIENT_RESIZE_GRIP`, `with_client_resize_border`), `src/window.rs` (`resize_border_at_cursor`, `resizing_from_border`, resize cursor in `update_cursor_icon`) and `src/renderer.rs` (left mouse press in `WindowEvent::PointerButton`). When enabled for a resizable, non-maximized, non-fullscreen window, a press within 6 logical pixels of an edge, 12 of a corner, or the 18-pixel bottom-right grip calls `drag_resize_window` directly from the native press and swallows that press and its release.

**Why:** Heresia draws its own caption without server decorations. On Wayland the compositor accepts an interactive resize only with the serial of the press that started it; a request issued later from the toolkit's queued event is refused.

**Test:** on GNOME Wayland and on X11, drag each edge, each corner and the bottom-right grip of the Heresia window; the window resizes and the press does not reach the element under it. Maximized and fullscreen windows ignore the border.

**Removal:** drop when upstream handles client-side resize borders from the native press, with the same exclusions.

# Visibility, focus and pre-redraw plugin events

Local change in `src/plugins.rs` (`PluginEvent::WindowOccluded`, `WindowFocused`, `BeforeRedraw`) and `src/renderer.rs` (sent from `WindowEvent::Occluded`, `WindowEvent::Focused` after held keys are released, and at the start of `RedrawRequested` before layout).

**Why:** Heresia lowers sampling while its window is hidden, tracks focus for its window chrome, and its incident diagnostics time each frame from before layout to `AfterRedraw`. Upstream has no event before layout measurement.

**Test:** minimise and restore, switch focus away and back, and check that sampling pauses and resumes and that every recorded frame has both a start and a finish.

**Removal:** drop when upstream reports occlusion and focus changes to plugins and has an event before layout measurement.

# Lighter image decoding and the maintained Wayland frame

Local change in `Cargo.toml`: `image` without default features, only `ico`, `jpeg` and `png`; `winit` without default features, with `x11`, `wayland`, `wayland-dlopen` and `wayland-csd-adwaita`. With `vendor/winit` (Peersus's copy), `wayland-csd-adwaita` is the maintained title renderer (`winit-wayland/csd-adwaita-skrifa`); the feature this file asked for before, `wayland-csd-adwaita-notitle`, still pulled `ab_glyph` and `ttf-parser` (RUSTSEC-2026-0192) through `sctk-adwaita`. Winit 0.31 no longer has an `rwh_06` feature (raw-window-handle 0.6 is a plain dependency).

**Why:** the application loads only icons and PNG/JPEG images, and draws its own caption without server decorations, so the frame's title is never seen; what matters is that the unmaintained font parser is not built.

**Test:** `cargo tree -e features -i image` and `-i winit` show only the listed features; `cargo audit --deny warnings` and `cargo deny check` pass; on Wayland the window shows no second title bar.

**Removal:** drop when upstream exposes these as features of freya-winit and the compatible Winit defaults use the maintained title renderer.

# Bounded Vulkan resource cache

`src/drivers/vulkan.rs` caps the Ganesh `DirectContext` resource cache at 32 MiB,
respecting a lower limit passed through `LaunchConfig`. This constrains unlocked
GPU resources; it is not a limit on in-flight allocations or host RSS. Other
backends and renderer admission are unchanged.

**Test:** `scripts/desktop-benchmark.py --renderer vulkan` reports the actual
Ganesh limit and peak cache bytes alongside the independent host RSS samples.

**Removal:** drop when upstream provides a suitably bounded Vulkan default.

# Deferred embedded-font decoder

`src/lib.rs` constructs the custom font manager for decoding embedded fonts
only when the launch configuration provides those fonts. System fallback and
the dynamic provider used for later registrations are initialized as before.

**Test:** the native window renders using system fonts without embedded fonts.

**Removal:** drop when upstream initializes the decoder lazily.

# Text scale relayout

`src/renderer.rs` handles the erased window command `TextScaleChanged` from
the patched `vendor/freya-core` (see its PATCHES.md). `Window::set_text_scale`
updates the current window's tree and schedules layout and redraw only when it changes,
keeping the root size and interface scale.

**Test:** changing Settings → Appearance → Text scale resizes text at once
while the rest of the interface keeps its size.

**Removal:** drop together with the freya-core text scale patch.

# Only the part of a window that changed is drawn again

Ported from Peersus, with `freya-core`'s patch of the same name (see `vendor/freya-core/PATCHES.md`). While a window keeps drawing (a frame within 250 ms of the last one, `KEEPS_DRAWING`), `src/renderer.rs` keeps the frame in a target of the window's own (`AppWindow::kept_frame`, a `KeptFrame` made from the frame's surface) and copies it whole onto the frame's surface (blend `Src`) before the plugins and render callbacks draw on it as before. A frame with a damage (`AppWindow::frame_damage`, from `PaintMemory::damage`) is drawn by `RenderPipeline::render_area` on a second target of the same size (`KeptFrame::part`) and only the damage's rectangle is copied into the kept frame. A window at rest for `KEPT_FRAME_RELEASE` (1 s) gives the targets back (`update_control_flow`); a font change, driver recovery or surface loss drops them first (`drop_kept_frame`). Frames drawn by the processor (the software driver, a software OpenGL rasterizer, a Vulkan device that is not a GPU: `GraphicsDriver::draws_on_the_cpu`, which shares the admission's rasterizer list) are always drawn whole, because the copies cost more there than drawing.

`AppWindow` declares `kept_frame` and then `driver` before the runner and tree, so the targets are released before the graphics context and the context before the component resources.

**Test:** in the real window, scroll a long list and let a graph animate; every frame must match the same frame drawn whole (Peersus compared six pages pixel by pixel), and after one second at rest the window draws whole again.

**Removal:** when upstream renders incrementally; drop together with the `freya-core` patch.

# A window opened again in place of the old one

`src/renderer.rs` adds `RendererContext::replace_window(old, config)`: `config` sees the open window and may return the configuration of a new one; then `old` is closed the way `WinitCommand::CloseWindow` does (unregistered, `PluginEvent::WindowClosed` sent, dropped) and the new window is created with `try_launch_window`, in that order and inside one renderer callback, so the event loop does not exit between the two and the old components' drop hooks run before the new ones are created.

**Why:** on GNOME Wayland a running program cannot bring its window forward without an activation token, and winit's `focus_window` does nothing there. A key the desktop runs (GNOME's custom shortcuts start the command without a token) can only be answered by mapping a new toplevel, which the compositor focuses.

**Test:** with Heresia open behind another window on GNOME Wayland, run the launcher again (or press its desktop shortcut); the window comes forward focused, with the same page and size.

**Removal:** drop when winit can activate an existing Wayland window without a token from the requesting launch, or when GNOME passes one to custom shortcuts.

# Input events are polled one by one again

Baseline: published freya-winit 0.6.0-alpha.4, [revision `cd0ae4f6feb0`](https://github.com/marc2332/freya/commit/cd0ae4f6feb0ea70c9c0fe0abd976502882889b8). This release still uses Winit 0.31.0-beta.4 and Skia bindings 0.105.0-beta.5.

`src/window.rs` (`process_buffered_events`) keeps the release's synchronization before and after the batch, and also polls the runner and measures layout after **each** buffered event. Upstream still processes the entire batch between synchronizations ([#2528](https://github.com/marc2332/freya/pull/2528)).

**Why:** the scroll views set the page from the position they drew at their last render, which the poll refreshes; with several touch moves in one buffer every move starts from the same stale position. Seen on a phone (ROG, frames of about 24 ms, so buffers of several moves): with the 0.5.2 behaviour a drag in Settings was "uncontrollable, jumps everywhere"; with this change and the accessibility fix of `freya-core` (see its `PATCHES.md`) the page followed the finger in 94 % of the steps of a drag, measured from a log (1479 steps). The change alone, without the accessibility fix, showed no difference: that fix hid it. The maintainer's reason for #2528 is a high-DPI desktop mouse; the cost here is one poll per touch event, which a phone reports a few hundred times a second at most.

Not done: a version limited to touch moves, which would keep #2528 for everything else (to be proposed upstream, with the measurements, if the owner agrees).

Removal: drop when upstream's scroll views do not depend on the position of the last render while a buffer is handled, or when #2528 is reverted for touch events.

# The file dialog crate one release ahead

The normalized and source manifests use `rfd` 0.18 instead of the release's 0.17, so the app and crash handler share one version. Both use the same default features.

Removal: drop when upstream asks for `rfd` 0.18 or newer.

# Release the graphics driver ahead of window components

`AppWindow` in `src/window.rs` drops its driver before the runner, tree and pending render callbacks. OpenGL makes its own context current and releases or abandons it on driver drop. A component retaining a Skia GPU image can then be destroyed during window teardown without deleting a texture in another window's current GL context.

Vulkan explicitly lends its shared device lifetime to retained Skia resources through `WindowGpuDevice`. It stores only a weak reference in the window context, and updates it whenever the driver changes. Pending component and render callback resources drop before the last lease destroys the Vulkan device and Skia allocator, including on renderer recovery.

Removal: drop with an equivalent upstream driver/context drop order and device lease. Verify cached canvas resources across recovery and window teardown.

# Report the active backend and its fallback to the window

`src/config.rs` exposes the built-in backend order and a reactive `State<RendererStatus>` in each native window's root context. `src/drivers/mod.rs` records failed/skipped starts and honours `FREYA_RENDERER` only for Automatic. An explicit choice is attempted once before automatic fallback. Linux, Windows and Android try Vulkan, then OpenGL (ES on Android), then software; macOS uses Metal or software. Metal setup is fallible so a VM without Metal can use the software window. `src/window.rs` and `src/renderer.rs` update the report on recovery and recreation. The release's `AfterPresenting` is sent only after `BeforePresenting`; the local `presented` field still distinguishes an accepted frame from one the backend did not present.

The existing Android `WindowResumed` event also reports when driver recreation began and which backend reattached. The opt-in renderer probe uses these fields to time the first accepted frame after recreation and to reject a fallback rather than measuring the wrong backend.

Removal: drop when the upstream window can expose the actual backend, failed attempts and changes to consumers, and has the same automatic order. Verify explicit selection and fallback in native windows, not just in the headless runner.

# Use the Vulkan backend on Android's native surface

The manifests enable Android Ganesh Vulkan alongside GL, using Ash and `ash-window` on Winit's `ANativeWindow`. In `src/drivers/vulkan.rs`, Android prefers RGBA, requests FIFO and the minimum image count, permits devices without sample-rate shading, and leaves rotation to the compositor where the identity transform is supported. Skia receives the device-supported API version if it is lower than the loader's. The port retains surface/swapchain error cleanup, usage validation, desktop RGBA fallback, and Android Ganesh cache purge. A cached texture's explicit lease can keep the device alive after the window releases its surface. The upstream destroy/create-surface callbacks ([#2570](https://github.com/marc2332/freya/pull/2570)) retain the component tree.

Dropped the separate Android submission path: [#2611](https://github.com/marc2332/freya/pull/2611) implements the reusable WSI acquire fence, per-image present semaphores, and Skia layout transition plus semaphore signal in one flush. Android now uses that shared implementation; desktop takes the upstream synchronization rather than retaining its old empty queue submission. The deferred swapchain recreation and Windows minimize/restore handling from [#2655](https://github.com/marc2332/freya/pull/2655) are retained.

Removal: drop the Android port when upstream ships the same Android Vulkan/GL build, surface lifecycle and synchronization. Reverify real presentations on a phone; compiling Ganesh alone is not evidence of Vulkan availability.

## Resize Android Vulkan buffers from the live window size

`src/drivers/vulkan.rs` chooses the current physical `Window::surface_size()` within Vulkan's image extent limits on Android. Android's [Vulkan WSI](https://android.googlesource.com/platform/frameworks/native/+/refs/tags/android-16.0.0_r1/vulkan/libvulkan/swapchain.cpp#948) queries the surface's cached default width and height, which [Surface refreshes when a buffer is queued](https://android.googlesource.com/platform/frameworks/native/+/refs/tags/android-16.0.0_r1/libs/gui/Surface.cpp#1188). A resize can reach layout first; recreating from stale capabilities can retain a portrait buffer under landscape layout.

The driver also checks the window size before acquiring an image, independently of Winit's resize event. A successful recreation records the requested size so duplicate notifications do not rebuild the swapchain. Android can report `VK_SUBOPTIMAL_KHR` on presentation for a rotation with the identity transform, but not for a size-only change: neither acquire nor present `SUBOPTIMAL` alone now triggers Android recreation. Resize, out-of-date and surface loss still do. The test in `src/drivers/vulkan.rs` exercises old capabilities on both portrait/landscape transitions and a size-only change; native rotation, window resizing, and resume need a device. The desktop extent policy is unchanged.

Removal: drop when upstream reconciles Android's live window size and Vulkan swapchain extent without recreating on every frame in landscape.
