# Changelog

This changelog is generated from `docs/changes.json`. Edit that source and run `python3 scripts/gen-docs.py`; text outside the markers is maintained manually. Unreleased entries do not imply publication or platform runtime verification.

<!-- CHANGES-START -->
## Unreleased

### Added

- Heresia on Android 11 and later, with pages chosen at the bottom and menus for a finger. It shows its own process until the person allows more, through Athena or Shizuku; not published yet.
- Generic host services for extensions: HTTPS to declared origins with host-bound secrets, executable hashing, private storage with compare-and-set revisions, and timers.
- Per-page consent: each extension workspace page appears only after its own switch is turned on in Settings.
- Containers engine socket setting in Settings.
- Extension template and packaging script for building extensions outside the application.
- Heresia application icon (Linux desktop entry and icon theme, Windows executables, macOS bundle, Android).
- The look of Heresia: a sign, colours and letters of its own, in the window and on the website. The accent is the green of the sign unless the person chose another, and on the light look it is darkened until it can be read.
- Interface glyphs of its own. In each, one part is in the accent, and it moves once when the pointer comes to it; not at all with Reduce motion.
- Process rows show their application's icon, or a neutral program or system glyph chosen from observable data, instead of an empty square.
- Quick graphs can be reordered by dragging one onto another, in the graph bar and in the window bar.
- Detached graphs: a pinned graph dragged out of the graph bar is drawn larger in a small window of its own, above the other windows, with an upper and a lower zone to sort the graphs into (Linux with an X display, XWayland included).
- Process list columns measured over time (CPU %, Memory, I/O, GPU % and GPU memory) can show their value over a graph of the last 60 samples, chosen per column in Columns….
- The Properties panel docks at the left of the list as well as at the right.
- Recorded history: every measurement and the busiest processes are kept in five-second frames, the last hour in memory and each day in a file of the profile's owner-only history folder, with retention by days and by space (Settings → Monitoring).
- The plots of the Performance page show 5 minutes to 30 days of recorded history, with the times nothing was recorded hatched and the times of sustained load listed; pressing a moment or dragging an interval lists on Apps the processes recorded then.
- Recording can go on after the window closes, in a process with no window, and on Linux can start with the session (both off by default).
- `heresia history` reads the recorded days of a profile from the command line.
- Extensions: the `history` permission and the host method `history.read` give an extension the recorded measurements of a time (never a process), within fixed bounds.
- Identify window and Kill window (the Apps actions menu; Ctrl+Alt+I and Ctrl+Alt+Escape, both can be rebound and used outside the window): the process of a window is selected with its Properties, or ended after a question that names the window. The key pressed in another program's window takes that window, where the desktop says which one has the keyboard. From Heresia itself, also with the target button beside the search, the screen becomes a target, and the whole window says so: what to press, how much of the half minute is left and how to call it off. On Linux this reaches X11 and XWayland windows everywhere and every window on GNOME (with the window picker below, which marks the window under the pointer, or at once where another shell extension says which window has the keyboard) and Sway; on KDE it asks KWin's own picker, of which only the call was run (KWin 6.8.4, not the whole window). The Hyprland and Windows pickers are written and have not been run yet; macOS has none.
- Window picker for GNOME (Settings → Binds, shown on a GNOME Wayland session): adds a small GNOME Shell extension that Heresia carries, which answers only while Heresia asks which window is pressed or has the keyboard, and names its process and title. It works from the next sign-in and is removed from the same card.
- Notifications can reach outside the window: an extension may post one with reach "outside", and while the window is not in front its announcement is also shown in a small panel at the edge of the screen chosen in Settings (bottom by default; Linux with an X display, XWayland included), with a close button that removes it and a press that brings the window forward.
- The Store page and desktop links select one extension in Settings. Local packages and Store listings share a searchable list; a listing is not proof of the installed copy’s origin.
- Window anatomy: a window is one bar and pages, and a page is made of panels, each drawn inside a fine border (`heresia_api::layout`, documented in `docs/api/layout.md`). Attachment is left, right or overlay; the graph panel has a top and a bottom zone; an extension's panel is attached left or right.
- Run in the background: `heresia owner --serve` keeps the owner running with no window, windows attach to it, and Settings can start it with the session (a systemd user unit on Linux, a launch agent on macOS, a `Run` value on Windows). Run on Linux; the Windows and macOS halves are compiled and unit-tested, not yet run.
- Themes: ten come with Heresia, and any other is a file added in Settings → Appearance, in the format Peersus writes too. Each color of the theme that is worn can be changed and kept under a name; words that could not be read are made lighter or darker by themselves.
- Settings open as one sheet with everything already unfolded. It begins with how Heresia is set now, said in sentences that lead to what they are about. It goes on without a break to About. On a phone every section is one touch from any other, in a rail above the pages, and going back leaves Settings from anywhere.
- An installed application's page ends it, and tells of the services that keep it running, with a mark in the list, a button to stop each, and one beside the end that stops them all.
- On a phone, what belongs to another profile (work, a private space, a clone) carries its name and a color of its own in Apps, Installed and Services, and in the question before it is stopped.
- Installed lists everything in the other open profiles of a phone when Heresia has the rights of the shell, not only what can be opened there, and shows one profile, several or all.
- The notice of risks in About stands under the support button and is folded once it was read to its end; its title opens it again.
- The search can be a button that floats over the page, on a phone and on a computer: Settings → Navigation layout → Search button. It is dragged where it is wanted and holds to the nearer side.
- Settings → Display → Panels: the room between panels, from 0 to 24 points.
- Graph panel in the window: pinned measurements as cards in a top and a bottom zone, in every page, a panel of the page (its first and its last panel, as wide as the page's column) and not a window. A graph let go over the upper or the lower half of the page goes there; the page makes room for it while it is still carried, and nothing is drawn over what the page shows.
- Attached windows: a window of its own size stands outside the Heresia window against its top, bottom, left or right, moves with it and slides along that side (`heresia_api::layout::{Host, Side, Attached}`, `docs/api/layout.md`). The graph widget is the first: carry a graph out to a side and the widget stands there while it is still held; its strip slides it or takes it to another side, one let go beside another stands clear of it, one let go over another joins its stack, a widget over the other windows brought to a side snaps to it and is attached there when it is let go, also while another program's window that does not cover it has the keyboard, and a button makes one a window of the desktop's own. No window of Heresia's goes away while a graph is carried or let go, so a desktop that gives the keyboard to whatever is under the pointer then neither ends the drag nor raises another window over Heresia. An extension offers its own with the placement `attached-window`, off until the person chooses it. Shown on Wayland; on X11, Windows and macOS not yet.
- Panels are laid out from the edges of the page inward, not at fixed numbers, and can be resized from the handle on their edge: an extension's side panel (its width, 144–600 points, kept for each panel) and the cards of the graph panel (their height, 56–240 points).
- An extension's side panel can hold a canvas, as its page can: the window shows a page and a panel on each side of it at once, each mounted on its own and drawing only what its own extension drew for it.
- Properties can stand beside the window as a window of its own, on any side, where the desktop shows one; its title bar slides it along, and a window that fills the screen docks it until there is room again.
- Open file location in Properties and in the menu of an application, beside copying the path.
- On Android an application of another profile has its name, its icon and the name of the profile: Work, Private, Clone. A process that is not named after its package is found by who runs it.
- An extension can say why it needs a permission (`[reasons]` in its manifest), shown as the author's words beside Heresia's own description.
- One button takes back every permission of an extension, and each permission says how often it was used since Heresia started, when last and for what.
- Languages: English is all that comes with Heresia; the language of the device is found when it starts and its file is fetched from GitHub, once, and looked for again once a day. Settings → Language lists what there is, marks what was translated by AI, and takes a language file of your own. Every sentence of the window can be translated.
- Inspect executable has a Browse… button that opens the file chooser of the system, on a computer and on a phone; the chosen file is inspected at once.
- On Android the services of applications are listed, with what keeps each one running, and can be stopped as far as Android lets the shell do it.
- Device information, on a computer and on a phone: maker, model, mainboard and firmware or chip, the system, processor, memory, graphics, storage and temperatures on one page, which can be copied. It is in the menus of Apps and Performance.
- On Android the processor and the memory can stand as live graphs on the home screen: Put graphs on the home screen, in the menu of Apps. They are measured only while the screen is on.
- Installed applications beside the running ones, on Android and Linux: size, data, cache, version and source of each, and one sheet that leads to its processes. With Athena or Shizuku an application can be disabled, uninstalled or saved as a file, and all caches cleared at once; on Linux a Flatpak or an AppImage can be removed, while packages of the distribution are only shown.
- Installed applications on Windows: the programs in the registry, for everybody and for one person, and the packages of the Microsoft Store and of the system, with their version, source, date and size where Windows has them. App info opens the page of Windows where they are changed or removed.

### Fixed

- Background replies (saves, inspections, service and container results) completed together are all handled after one wake, including while sampling is paused.
- Unreadable process memory is shown as unknown instead of 0, sorts after measured values and marks partial application totals.
- Offline plugin edits from the CLI can no longer be overwritten by a running desktop: the desktop holds a profile lease and Linux routes edits to it.
- Plugin text settings follow committed changes without overwriting an edit in progress; long choice lists wrap.
- A tooltip never leaves the window: one that does not fit on the side it was asked for opens on the other, and slides back from an edge.
- An extension store or settings operation is no longer refused as "in progress" when nothing else is working: a lock just released could still be held for a moment by a process being started, and is now tried again for a tenth of a second before it is called busy.
- Menus that hang from a header or graph bar button (the page's actions, the search options, the quick graphs) open from the button itself: the same place wherever the button is pressed, and over a bar at the bottom of the window they touch it, as tall as what they hold, instead of floating above it by the difference between a reserved height and the real one. The quick graphs entry of the Apps actions opens next to the quick graphs button, not at the window's left edge.
- An executable hash lookup cannot grant a file upload. Both actions confirm a current process; only an explicit upload can authorize one transfer.
- A pinned graph of the I/O of all processes is measured wherever it is pinned (the graph bar, the page's graph panel, a widget), not only while Performance or the hardware panel is open.
- A crash no longer leaves the memory of the window, of its owner and of extensions in the system's own crash store.
- The golden sparks an extension may ask for with a search command (`effect = "sparkle"`) are drawn again.
- The path of a local extension can be typed as soon as the form opens, without pressing the field first.
- The arrows of lists and headings are drawn, instead of showing as empty boxes until the system's faces were read.
- On a phone that does not show the processor to applications, the ring is filled by the memory instead of staying empty.
- When Athena ends soon after it started, Heresia goes on through Shizuku if that is allowed, instead of asking for one of them to be started.
- On Android the question before a stop names the application and its profile, as the whole of it stops, not one of its processes.
- On Android the home screen shows the sign by itself, without a plate behind it, and the system's own screens show it on black.
- On Android Heresia asks Athena or Shizuku for its rights when it is first opened, instead of waiting for Allow to be pressed.
- The Ko-fi button in About and on the website is a scene of its own: in a row of equal blades one refuses, and its light raises the others one by one.
- On a phone the ring at the head of a page holds the memory and the processor as simulated water: the larger the change, the harder it is thrown about, and at rest it lies still.
- On a phone a finger that moves over rows, graphs and devices scrolls. They are carried after it stays on them, or while the devices are edited.
- On Android the menu of an application opens Android's App info, and uninstalls it from its profile after a question.
- On Android an application of another profile carries the name the phone gives that profile, each in a colour of its own.
- A service manager that is slow under load is waited for and asked again, and one missed answer no longer takes the list away.
- Properties attached beside the window can be dragged back into it: docked at the left or the right of the list, or floating in the middle.
- The tabs of Properties stay where they were scrolled when one is pressed; one that is half hidden comes in whole.
- On Android nothing is measured while Heresia is not on the screen, except for the graphs on the home screen. It went on in the background and took about 5% of one processor core.
- On Android her heart beats and the water moves while the screen is touched and eight seconds longer. After that each measurement is drawn with one frame.
- A window opened right after another closed is taken by the running Heresia instead of being told that it may be an older version.
- Heresia no longer stays running behind when its window is gone before it was connected.
- Graphs attached to the window never stand over each other: those of one side arrange themselves and grow narrower to fit, and one that has no room goes to another side. In the graph panel every card fits before the row slides, and a value is written smaller instead of being cut.

### Changed

- Notifications no longer have a permanent icon in the window bar: a floating button appears in the corner beside the bar only while the list has entries and opens the list from there. A notification stays until the person removes it with its close button or Clear all; extensions can also post temporary ones that end with their announcement, and a repeated message is counted instead of listed again.
- VirusTotal is an ordinary, separately installed WASM extension using host services; the application no longer bundles any extension.
- Containers is part of the core collectors instead of a built-in integration crate.
- The extension contract and Rust guest SDK are a separate crate, heresia-api, without host dependencies.
- Starting, stopping and installing plugins run on a background worker; the window shows Starting and Stopping instead of blocking.
- Host services need only their own permissions; Extension services is required only for routes between extensions. Storage writes and deletes return the new revision.
- The window keeps less memory on Linux: large buffers it frees go back to the system instead of staying in its heap.
- The window and the notification panel are drawn with the Xen engine 0.1.0-dev.11 from crates.io instead of Freya, Skia and winit; the vendored copies of Freya, winit, the accessibility chain and mundy are gone. Xen does not yet expose the window to screen readers.
- Pages, the hardware selector, the extensions' side panels and the docked properties are drawn as panels with a fine border and room between them.
- Column graphs read against the machine: memory against the memory of the machine, graphics memory against the graphics cards, with a floor for transfer and threads so that one row does not fill its graph.
- Graph widgets are independent and stack: each graph dragged out of the window is a widget, attached to the side it was let go near, or a window of its own over the other windows when it is let go further out (`performance.widgets`); a graph pulled out of a widget is another; a widget let go over another joins its stack, which opens a place for it while it is over it. A new widget window never starts over another. `performance.panel` is the graph panel in the page; an extension's `side` is an `Attachment`.
- A renderer that cannot start gives its place to the next one: Vulkan, OpenGL, the processor. Only `--renderer` still requires exactly the one it names.
- On a phone Settings no longer shows what only a computer has: key binds, running with no window, starting with the session and the layout of the window.
- The water in her ring rests while the processor and the memory hardly change, so an open window draws nothing between two measurements.
- The warning before a package from outside a store is agreed to by holding the button and letting it go, so nothing happens under a finger that is still down. From the keyboard it is pressed twice. Until the warning was read to its end the button says so.
- A phone does less while Heresia is open: disks and temperatures are read more rarely, a window that nobody touches measures every five seconds except on the page of graphs, and what moves around the ring rests after three seconds.
- The Microsoft Store package is named Heresia: Process &amp; App Manager, as on Google Play; the Start menu still says Heresia.

### Interface

- One accessible confirmation shell over the current view for process, extension and container actions, each keeping its own checks; destructive actions are never the default.
- Settings → About shows the application identity, licence and notices, a risk notice, dependency credits and an optional Ko-fi support link that opens only when pressed.
- Tab default widths follow their labels; resized widths are kept.
- Search is one control: the magnifier in the window bar grows into the field in place and shrinks back, instead of a separate bar over the tabs.
- Window buttons shown on approach come out of the bar under a Window controls button at its right end (over it with the bar at the bottom), so they cover no control of the bar; the page's actions and the search keep their places.
- A new profile lists Performance first, then Apps, Services and Containers; a saved tab order is kept.
- Choices of a few options (language, renderer, navigation layout, graph position, window buttons, notification edge, byte units) use the sliding selector of Peersus: the highlight flows to the pressed option.
- Dragging a quick graph makes room for it: the other graphs move aside while it is held, and the order is saved when it is dropped.
- About lists the notices the bundled components ask for (FreeType, Skia, Marcellus, Quicksand and the notes of dependencies under the MPL), and Settings search finds them.
- The woman of the first page stands in the application: at the head of the phone's pages, where she makes room when a list is read on, and under the readings of a device on a computer. Her ring is filled as far as the processor is busy and its heart beats once for every sample; an empty page shows the ring alone.
- On a phone the devices show their first reading large beside the last minute, and a thread under each application tells its memory beside that of the largest.
- A family of pictures of its own, cut as the sign of Heresia is: whole blades with something living between them. Each has a gesture of its own when the pointer or a finger comes to it, and the picture of the page one is on stands open.
- A question stands between two blades of the sign, red where something can be lost, and a notice on one in its own colour.

### Performance

- Linux process sampling reads /proc once per inventory with reused handles and caches slow-changing evidence per process identity; optional window probes run on their own worker; the window redraws only when something visible changed.
- The Vulkan Skia resource cache is bounded, the embedded-font decoder is skipped when unused and unused placements are not cloned, lowering the window's private memory.
- While the window is minimized or occluded, processes are sampled every fifth interval while system totals keep their rate; showing the window samples immediately.
- The window is there at once: its first frames wait for no graphics driver, which can take seconds to read its shaders from a busy disk.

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
- Diagnostics for every program: `tracing` events with fixed fields written off the emitting thread to standard error, `HERESIA_LOG` to open first-party targets, and `heresia::dev` events in debug builds (`diagnostics::log`).
- Updates of dependencies are folded into one commit on the `dev` branch every Monday and checked there; `main` is not touched.

### Documentation

- Add repository licensing and attribution, contributor and security policies, and issue, discussion and pull request templates.
- Split the plugin contract into an API reference and add development, architecture and test strategy documents.
- Extension store: how a submission is checked, approved, signed and installed, and what each step does not prove.
- The architecture map shows Store review and CLI action flows and marks an uncommitted source snapshot as local.
<!-- CHANGES-END -->
