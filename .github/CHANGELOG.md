# Changelog

This changelog is generated from `docs/changes.json`. Edit that source and run `python3 scripts/gen-docs.py`; text outside the markers is maintained manually. Unreleased entries do not imply publication or platform runtime verification.

<!-- CHANGES-START -->
## Unreleased

### Added

- Generic host services for extensions: HTTPS to declared origins with host-bound secrets, executable hashing, private storage with compare-and-set revisions, and timers.
- Per-page consent: each extension workspace page appears only after its own switch is turned on in Settings.
- Containers engine socket setting in Settings.
- Extension template and packaging script for building extensions outside the application.
- Heresia application icon (window, Linux desktop entry and icon theme, Windows executables, About).
- Interface glyphs derived from ByteDance IconPark, shared in style with Peersus.
- Process rows show their application's icon, or a neutral program or system glyph chosen from observable data, instead of an empty square.
- Quick graphs can be reordered by dragging one onto another, in the graph bar and in the window bar.
- Notifications can reach outside the window: an extension may post one with reach "outside", and while the window is not in front its announcement is also shown in a small panel at the edge of the screen chosen in Settings (bottom by default; Linux with an X display, XWayland included), with a close button that removes it and a press that brings the window forward.
- The Store page and desktop links select one extension in Settings. Local packages and Store listings share a searchable list; a listing is not proof of the installed copy’s origin.

### Fixed

- Background replies (saves, inspections, service and container results) completed together are all handled after one wake, including while sampling is paused.
- Unreadable process memory is shown as unknown instead of 0, sorts after measured values and marks partial application totals.
- Offline plugin edits from the CLI can no longer be overwritten by a running desktop: the desktop holds a profile lease and Linux routes edits to it.
- Plugin text settings follow committed changes without overwriting an edit in progress; long choice lists wrap.
- A tooltip never leaves the window: one that does not fit on the side it was asked for opens on the other, and slides back from an edge.
- An extension store or settings operation is no longer refused as "in progress" when nothing else is working: a lock just released could still be held for a moment by a process being started, and is now tried again for a tenth of a second before it is called busy.
- Menus that hang from a header or graph bar button (the page's actions, the search options, the quick graphs) open from the button itself: the same place wherever the button is pressed, and over a bar at the bottom of the window they touch it, as tall as what they hold, instead of floating above it by the difference between a reserved height and the real one. The quick graphs entry of the Apps actions opens next to the quick graphs button, not at the window's left edge.
- An executable hash lookup cannot grant a file upload. Both actions confirm a current process; only an explicit upload can authorize one transfer.

### Changed

- Notifications no longer have a permanent icon in the window bar: a floating button appears in the corner beside the bar only while the list has entries and opens the list from there. A notification stays until the person removes it with its close button or Clear all; extensions can also post temporary ones that end with their announcement, and a repeated message is counted instead of listed again.
- VirusTotal is an ordinary, separately installed WASM extension using host services; the application no longer bundles any extension.
- Containers is part of the core collectors instead of a built-in integration crate.
- The extension contract and Rust guest SDK are a separate crate, heresia-api, without host dependencies.
- Starting, stopping and installing plugins run on a background worker; the window shows Starting and Stopping instead of blocking.
- Host services need only their own permissions; Extension services is required only for routes between extensions. Storage writes and deletes return the new revision.
- The window keeps less memory on Linux: large buffers it frees go back to the system instead of staying in its heap.
- The window and the notification panel are drawn with the Xen engine 0.1.0-dev.4 from crates.io instead of Freya, Skia and winit; the vendored copies of Freya, winit, the accessibility chain and mundy are gone. Xen does not yet expose the window to screen readers.

### Interface

- One accessible confirmation shell over the current view for process, extension and container actions, each keeping its own checks; destructive actions are never the default.
- Settings → About shows the application identity, licence and notices, a risk notice, dependency credits and an optional Ko-fi support link that opens only when pressed.
- Tab default widths follow their labels; resized widths are kept.
- Search is one control: the magnifier in the window bar grows into the field in place and shrinks back, instead of a separate bar over the tabs.
- Window buttons shown on approach come out of the bar under a Window controls button at its right end (over it with the bar at the bottom), so they cover no control of the bar; the page's actions and the search keep their places.
- A new profile lists Performance first, then Apps, Services and Containers; a saved tab order is kept.
- Choices of a few options (language, renderer, navigation layout, graph position, window buttons, notification edge, byte units) use the sliding selector of Peersus: the highlight flows to the pressed option.
- Dragging a quick graph makes room for it: the other graphs move aside while it is held, and the order is saved when it is dropped.
- About lists the notices the bundled components ask for (FreeType, Skia, IconPark, Quicksand and the notes of dependencies under the MPL), and Settings search finds them.

### Performance

- Linux process sampling reads /proc once per inventory with reused handles and caches slow-changing evidence per process identity; optional window probes run on their own worker; the window redraws only when something visible changed.
- The Vulkan Skia resource cache is bounded, the embedded-font decoder is skipped when unused and unused placements are not cloned, lowering the window's private memory.
- While the window is minimized or occluded, processes are sampled every fifth interval while system totals keep their rate; showing the window samples immediately.

### Development

- Align the desktop UI with Freya 0.6.0-alpha.2.
- Clarify plugin isolation around supervised WASM and native workers and capability grants.
- Add consistent build and verification entry points, including the strict workspace gate.
- Update the native interface scripts to the per-page consent and current dialog layout.
- Move every dependency to its newest release: sysinfo 0.40 (a platform without system information is now an error of starting instead of an empty sampler), toml 1.2, wasmi 2.0.4, nix 0.32, minidump-writer 0.14, x11rb 0.14, windows-sys 0.101 and zbus 6 only. The accessibility chain and desktop preferences use Peersus's zbus 6 ports and the Linux keyring store a local port to secret-service 6, so the dependency audit passes without suppressions.
- The gate runs the tests with cargo-nextest (documentation tests separately), no longer runs a separate cargo check before clippy, and has a docs task for rustdoc; CI installs the pinned test runner on every platform.
- Freya 0.6.0-alpha.4 with the vendored torin, winit and winit-wayland copies of Peersus; the audit and the dependency policy pass with no advisory left.
- The website adds a social preview image, structured data and llms.txt, and its claims no longer cite the old advisories.
- The extension packager can run standalone guest checks, including nextest, before the WASM build. The desktop and guest release paths remap local source locations.

### Documentation

- Add repository licensing and attribution, contributor and security policies, and issue, discussion and pull request templates.
- Split the plugin contract into an API reference and add development, architecture and test strategy documents.
- Extension store: how a submission is checked, approved, signed and installed, and what each step does not prove.
- The architecture map shows Store review and CLI action flows and marks an uncommitted source snapshot as local.
<!-- CHANGES-END -->
