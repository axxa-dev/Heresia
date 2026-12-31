<p align="center">
  <img src="../assets/hero/hero.png" alt="Heresia. Watch what runs. Question it. A woman with long fair hair looks at a heartbeat on a ring of green light" width="100%">
</p>

<p align="center">
  <a href="https://github.com/axxa-dev/Heresia/actions/workflows/codeflow-card.yml"><img src="https://raw.githubusercontent.com/axxa-dev/Heresia/codeflow-card/codeflow-card.svg" alt="The source tree's size, languages and structural health, redrawn on every change to main"></a>
</p>

<h1 align="center">Heresia · Watch what runs. Question it.</h1>

<p align="center">
  A native Rust task manager for Linux, Windows and macOS.<br>
  Follow an application down to a process, inspect its executable and see which resources it uses.
</p>

<p align="center">
  <strong>Active development · Not a supported release · Apache-2.0</strong><br><br>
  <a href="#install">Install</a> ·
  <a href="#start-building">Build</a> ·
  <a href="#how-it-fits-together">Architecture</a> ·
  <a href="#extend-without-forking-the-app">Extensions</a> ·
  <a href="#cli">CLI</a> ·
  <a href="../docs/README.md">Documentation</a> ·
  <a href="SECURITY.md">Security</a>
</p>

---

## Install

The [releases page](https://github.com/axxa-dev/Heresia/releases) has numbered development builds; they are prereleases without support. See the [installation guide](https://heresia.axxa.dev/install), or [build the desktop](#start-building) yourself, and try the read-only demo before inspecting a live system.

| Platform | Default graphics | What to expect |
| :--- | :--- | :--- |
| **Linux** | Vulkan | Wayland or X11. OpenGL and Software are explicit alternatives. |
| **Windows** | Vulkan | Software has run in a test VM. GPU rendering still needs native verification. |
| **macOS** | Metal | Development target. Interactive rendering has not been verified. |

## Inside the workbench

| Find the process | Follow the activity | Check the context |
| :--- | :--- | :--- |
| Expand an app to see its process trees. Switch to a flat list for individual PIDs. | Pin quick graphs and compare one-minute histories. Missing samples appear as gaps. | Inspect a local executable without running it. Check services and local containers in their own workspaces. |

> [!IMPORTANT]
> Monitoring needs no elevated privileges. An unavailable reading is not zero, and a missing reputation report is not a clean verdict. No extension is bundled.

<details>
<summary><strong>Workspace metadata and rendering</strong></summary>


Heresia is a GPU-first desktop resource monitor and process investigation workbench. Rust 2024, drawn with the Xen engine. Vulkan is the default on Linux and Windows; Metal is the default on macOS. Software is available on all three platforms and OpenGL on Linux and Windows, as a choice in Settings or where nothing before them can draw. A development prerelease; every component is version 0.1.0.

</details>

## How it fits together

The window renders snapshots. A separate owner handles live sampling and supervises workers. The CLI can also run without loading the desktop toolkit.

```mermaid
flowchart LR
    Window[Xen window] -->|commands| Owner[Desktop owner]
    Owner -->|snapshots| Window
    Owner --> Core[System sampling and history]
    CLI[CLI] --> Core
    CLI -->|live requests| Owner
    Owner --> Host[Permission checks and service bus]
    Host <-->|bounded messages| Worker[Extension worker]
    Worker --> Guest[WASM or native extension]
```

[Architecture guide](../docs/architecture.md) · [API contracts](../docs/api/README.md) · [Interactive map and website](../docs/development.md#website-and-architecture-map)

## Start building

### Desktop development

Requires Rust 1.96 or newer and a native desktop/display. Vulkan and OpenGL also require a suitable GPU driver. No administrator/root access is needed for normal monitoring. Some OS process fields may be inaccessible.
Extensions are built separately and need the Rust `wasm32-unknown-unknown` target (`rustup target add wasm32-unknown-unknown`); the application build does not include any extension.

```sh
./build.sh desktop
./target/release/heresia --renderer vulkan     # Linux and Windows
./target/release/heresia --renderer opengl     # Linux and Windows
./target/release/heresia --renderer software   # all desktop targets
```

The launcher starts the adjacent `heresia-ui` executable for desktop and benchmark requests. Keep the extension workers and the Store fetcher beside both executables, along with the diagnostics helper on Linux. On macOS, omit the renderer flag for Metal. CLI commands such as `snapshot` and `plugins` do not load the graphics toolkit.

For a debug build, run `cargo build --locked --bins` from the workspace before opening `target/debug/heresia`. Building only the CLI package does not build `heresia-ui`.

On Linux, `./dev.sh deploy` puts the programs in `~/.local/lib/heresia/`, their launcher in `~/.local/bin/` and the application in the desktop menu. It verifies the full SHA-256 of every file before replacing any of them.

Vulkan requires a surface-compatible hardware adapter; OpenGL rejects recognized software driver strings but does not offer a portable device-class query. Software draws on the CPU. The window takes the first renderer that can draw: Vulkan, then OpenGL, then Software on Linux and Windows, and Metal, then Software on macOS. A launch with `--renderer` requires that renderer and says why it cannot start.

### Using the desktop

The titlebar groups **Apps**, **Performance**, **Services**, and **Containers**, with **Settings** and the window controls on the right. Drag any visible tab, including an extension page, to move it, or use its right-click menu. Drag a built-in tab’s divider to set its width. The order and widths are saved without switching views. A free part of the titlebar starts a native window move; dragging an edge or the corner grip hands resizing to the compositor.

Heresia's own dark theme uses pure black (`#000000`) surfaces; **Settings → Appearance** has the other themes, and takes theme files. Focus and selection are shown with outlines and accents, not brighter panel backgrounds.

Drag a column header in Apps, Services or Containers to move it. Extension columns in Apps move independently among built-in columns. The highlighted slot shows where the item will land. Press **Escape** to cancel. Click a sortable header to sort, or drag a divider to resize. Double-clicking a process, pressing **Enter** on it or choosing **Properties** (the last entry of its right-click menu) opens one panel for it, centred over the window or docked as a resizable pane on the right or on the left of the list; drag its title bar toward either edge to dock it there and away from it to float it again, or use the buttons of its title bar. **Overview** holds the process's resources, command line, facts, subprocesses and lifecycle actions; **Modules**, **Threads**, **Handles** and any extension tabs read their listing only while they are open. **Escape** closes the panel. Settings can open it as soon as a process is selected. Services have the same panel, with **Overview**, **Processes** and **Resources**, and support scope, search and refresh; interruptive controls ask for confirmation.

Open **Devices** from the left titlebar button in Apps, Performance, Services, Containers or a plugin workspace. Opening the panel keeps the current page; selecting a device opens its Performance view.

Open **Search** with its button or **Ctrl+F**. The editor retracts after a pause without
clearing the current page's filter; **Escape** clears it. In Apps, typing with Search
closed jumps to a matching name without filtering the table. Repeat a letter after a
pause to cycle, or enter `>prefix` in Search to jump explicitly. Right-click the Search
button to toggle **Typing opens search**.

**Containers** is a built-in workspace. It does not require enabling a plugin.

Run `heresia --demo` to open the native Apps, Performance, Services and Containers preview with example data. Expand an application to inspect its process trees and resource totals, or select a device to see its readings and one-minute history. The preview does not start live collectors or contact container engines, service managers, extensions, or the keyring. Application group confirmations are previews only: no system actions run and no preferences are saved.

## CLI

```sh
cargo run --release --locked -p heresia-app -- snapshot
cargo run --release --locked -p heresia-app -- services
cargo run --release --locked -p heresia-app -- services --user
cargo run --release --locked -p heresia-app -- inspect path/to/executable
cargo run --release --locked -p heresia-app -- hash path/to/executable
cargo run --release --locked -p heresia-app -- benchmark --processes 10000 --frames 120
```

`snapshot` prints local process data: redirect/share deliberately. Heresia does not transmit this output. CPU percentages are normalized to the whole machine. I/O/network values are byte deltas per collection interval, not bytes/second. The first CPU sample is explicitly unready. Missing OS fields can be inaccessible; this is not evidence of zero activity.

`inspect` parses at most 64 MiB; `hash` streams regular files of any size. Both are local read-only operations. Static imports indicate declarations, not observed API calls. W+X sections and the EICAR test marker are evidence, not malware verdicts. On-disk executable bytes are not a scan of live process memory or injected code. Hashing occurs on explicit request, not on every monitoring refresh.

<details>
<summary><strong>Settings, process grouping and sensor readings</strong></summary>

Settings opens over the current workspace. Interface scaling previews live while dragging and commits on release; percentage presets and Reset apply immediately. Preferences save automatically after a 500 ms quiet period; **Save preferences** appears only to retry a save that failed. Window close waits for pending writes, and failed writes retain edits with retry feedback. A subsequent explicit close after an error can leave without trapping the window. Preference saves preserve independently committed Performance, navigation and provider state. The main header can sit at the top or bottom. In **Keyboard shortcuts**, add up to three shortcuts per action; select an existing shortcut to replace it, press Backspace to remove it, or Escape to cancel recording. Under `[keybinds]`, single strings and arrays of strings are supported; an empty string unbinds the action. F5 requests a sample even while paused. Right-click an Apps or Performance tab for related tools; executable inspection and Extensions are workspaces, not settings pages. Column menus control visibility and order; the graph icon controls the pinned mini-graphs.

In **Display**, the interface and text scale together by default. Turn on **Scale text separately** to resize text without changing the interface scale. **Reduce motion** makes transitions immediate.

In **Keyboard shortcuts**, enable outside-app shortcuts for supported single chords. Cold launch is separate: on GNOME, **Desktop shortcut → Register with the desktop** registers the Open Heresia binding (Ctrl+Shift+Esc by default) if it is free. This does not require a background Heresia process. Other Linux desktops can bind the launcher in their own settings; Windows reserves Ctrl+Shift+Esc for Task Manager.

**Identify window** (Ctrl+Alt+I) and **Kill window** (Ctrl+Alt+Escape), also in the Apps actions menu and, for the first, as the target button beside the search, are about one window: Heresia selects its process, or asks before ending it. The key pressed in another program's window takes that window, where the desktop says which one has the keyboard. Asked for in Heresia itself, it turns the screen into a target, and its window shows nothing else for as long as it is one, 30 seconds at most: press a window, or give up with a right click, Escape or Cancel. On a Wayland desktop a press reaches X11 applications everywhere and every window on Sway, and on KDE through KWin's own picker (only that call was run so far, not the whole window; the Hyprland and Windows pickers are written and not yet run; macOS has none); on GNOME, **Window picker for GNOME** in the same settings adds a small GNOME Shell extension that marks and names every window, which works from the next sign-in; until then a press names a window only where another extension says which window has the keyboard.

The default Apps columns are Name, PID, Memory, CPU %, GPU %, GPU memory, Threads, I/O · interval, Uptime and Publisher. Contributed columns initially follow Publisher. Drag any of them into place or use the Columns menu. Read, Write and Parent PID are optional. Reset columns restores the default layout.

**Apps** lists active registered desktop applications, including tray-only applications, not every installed program. In tree view each application occupies its own named row above its associated process trees. A UI process and a separate daemon can appear as siblings when desktop registration or a live application scope ties both to the same application. An OS child remains beneath its real parent. Expand the application row, then select a specific PID for the inspector or process actions. Flat view still shows actual processes only.

Right-click the application row to copy its details, customize its menu, or choose **End all processes**. The confirmation covers the distinct live processes shown in that application group, including collapsed rows. With **Typing opens search** off, typing in Apps selects and scrolls to the best match without filtering the table.

On Linux, registered identities come from desktop entries matched to executable paths or launch scopes. A process that cannot be associated reliably is not guessed into another application's tree. Observed X11/XWayland windows and Wayland accessibility provide a fallback for running applications without catalog entries. X11/XWayland prefer local XRes process IDs, including for sandboxed applications.

**System processes** includes Linux system-service and machine scopes, kernel threads, and Windows session-zero processes. **Background processes** contains other identified user-session processes. Missing evidence remains unclassified. Tree searches include ancestors; flat-list searches do not.

Routine application identification reads only the interpreter and first script-path argument, never subsequent arguments. Selecting General details explicitly reads a bounded command line (32 KiB / 128 arguments); sensitive option values and private positional arguments are masked before presentation. Those details are not included in snapshot exports. Visible Publisher cells load installed application/package metadata automatically in the background, without selecting a process or reading its command line. A process-identity/executable cache avoids repeated lookups; only one automatic lookup is in flight, and explicit Properties requests take priority over further automatic work. Publisher information is provenance, not signature verification; missing metadata remains explicit. No account names, process environments or window text are collected.

Incomplete or temporarily unavailable window queries do not erase previously observed application ownership. Two successful absence checks retire a retained window classification; an exited process or reused PID retires it immediately. Registered desktop identities and fallback window observations remain separate, so an old fallback observation cannot mark a freshly identified desktop app as stale.

Performance keeps timestamped one-minute histories across workspaces, with explicit gaps for unavailable measurements. Linux devices include CPU frequency/temperature, RAPL package power when readable, cache/topology metadata, physical disk activity, network rates, hwmon sensors and DRM GPU utilization/clocks/power/VRAM/shared memory. Device names and values come from OS metadata; inaccessible counters remain unavailable. Device navigation, graphs and metric details scroll independently instead of overflowing the window. Other platforms retain supported CPU/memory/network/volume data without fabricated GPU readings.

On Linux, NCT677x/NCT679x board readings are refreshed on the hardware discovery pass (at least five seconds apart). Between passes the graphs show the last measured value; dedicated CPU, GPU and other sensors retain their usual sampling cadence.

Process columns also expose **GPU %**, **GPU memory**, separate read/write interval counters, parent PID and uptime. The columns measured over time (**CPU %**, **Memory**, **I/O**, **GPU %** and **GPU memory**) can each show their value over a graph of the last 60 samples: in **Columns…**, press the graph button at the end of the column's entry. While such a column is shown, the readings of every listed process are kept in memory; otherwise only those of the process whose Properties are open. On Linux, GPU values come from bounded DRM `fdinfo` accounting, deduplicated by device/client identity; utilization uses successive engine-time or GPU-cycle counters and engine capacity. GPU % is the busiest engine, not whole-device utilization. GPU memory counts resident video and system-backed buffers, not exclusively dedicated VRAM; shared buffers can overlap between processes. The first utilization sample, denied access and unsupported drivers/platforms remain unavailable rather than zero. Existing eight-column layouts migrate without losing order or visibility. About lives only at the bottom of Settings and explains the active renderer, components, declared licenses and data boundaries.

In tree mode, an application's root row shows the CPU/GPU sum of its distinct live members, even when descendants are collapsed or filtered out; CPU/GPU sorting uses these same sums. A `+` after a GPU total marks missing per-process readings, and an entirely unavailable group remains unavailable. These are sums of per-process readings, so shared GPU clients may overlap. Flat mode and Properties keep individual-process values. Child processes retain their own names and inherit their owning application's icon.

The native device page and quick graphs consume the same toolkit-independent `heresia_core::performance` catalog, history and command types. Quick graphs can select any exposed metric; byte values use automatic units or explicit MiB/GiB. Sensors are attached to their physical device where the OS exposes ownership. Different-unit series have separate labeled axes. The hardware selector at the left belongs to the Performance page, which opens with it every time; beside Apps, Services and Containers it is an extra that stays as it was left there.

Over the plots of a device, **1 min** is the live minute and **5 min** to **30 d** show the recorded history: the mean of each measurement in steps with its highest values fainter behind it, the times nothing was recorded hatched, and under the plots the times a watched measurement (processor, memory, temperatures that have a limit) stayed at nine tenths of its limit for half a minute. Press a moment of a recorded plot, drag across an interval or press a time of load, and **Apps** lists the processes recorded then in place of the live ones: the busiest of each ranking and the followed ones, never everyone that ran. One that still runs is shown in the live list when its row is pressed; **Back to live** or **Escape** returns to now.

The history is kept by the desktop owner: five-second frames of every measurement (mean and highest value) and of the busiest processes (names and numbers; no command line, path or account). The last hour is in memory. With **Settings → Monitoring → Keep a history on disk** (on by default) each day is also a file in the profile's owner-only `history` folder, only ever added to and checked record by record; days older than a week are kept as one frame a minute, and the oldest days are removed past the days and the space chosen there (30 days and 1 GiB by default; a day of five-second frames measured about 10 MiB on a desktop with 700 processes). While a window is open, the transfer and graphics of a process are recorded only where the window measures them. **Keep recording after the window closes** (off by default) leaves a process with no window, `heresia record`, reading the system every 5 seconds until a window opens again; **Start recording when you sign in** has your own session manager start that recorder with the session: the systemd user manager on Linux, a launch agent on macOS, the `Run` key on Windows (the last two compiled and unit-tested, not yet run on those systems). Without them, the time Heresia is closed is a gap. **Remove the history…** deletes every day after a confirmation. Nothing recorded leaves the computer.

A pinned graph dragged out of the graph bar (or **Alt+Up** / **Alt+Down** on a focused one) is detached: it leaves the bar and is drawn larger in a small window of its own that stays above the other windows, so it is visible whatever application is in front. That window is one panel with two zones; drag a card to sort it into the upper or the lower zone, press it to bring Heresia forward on its measurement, use its cross to put it back in the bar, and drag the grip at the top to move the panel. It is drawn on the processor, so it holds no graphics memory. Linux with an X display only (XWayland included); elsewhere a graph stays in the bar.

</details>

### History command

`history` reads the days recorded for a profile, with no window and no other process: the days on disk and, for the time asked about, a trace of each measurement (mean and highest value of every point, `null` where nothing was recorded), the gaps, the times of load and, when asked, the busiest processes.

```sh
heresia history --last-seconds 86400 --points 96 --metric cpu/utilization --metric memory/used
heresia history --last-seconds 3600 --processes
heresia history --until-millis 1797854400000 --last-seconds 600 --processes-at 1797854100000
```

Measurements are named as `performance` lists them; without `--metric`, processor utilization and memory in use are traced. A day whose file ends in the middle of a record is read up to there.

### Performance commands

`performance` prints a JSON catalog and the shared saved preferences. `--history` collects a fresh CLI history; it does not retrieve the running GUI's in-memory samples (the recorded past is read with `history`, above). Repeated `--command` arguments form one atomic configuration transaction. `--expected-revision` optionally rejects stale writers. Use the same `--config` file as the GUI to update its preferences; the GUI checks for external changes approximately once per second when no local edit/save is pending.

```sh
heresia --config settings.toml performance --history --samples 4
heresia --config settings.toml performance \
  --command '{"action":"set_quick_graph","metric":"memory/used","enabled":true}' \
  --command '{"action":"set_byte_unit","unit":"mib"}'
heresia --config settings.toml performance \
  --command '{"action":"select_device","device":"cpu"}'
heresia details 1234 --kind general
```

Discover device/metric IDs from the catalog instead of assuming hardware names. Selection commands also activate the Performance page. Hiding or dropping a device saves its layout without clearing metric history; Done closes the inline editor. Ordinary appearance/table changes use debounced autosave. Schema 2 migrates legacy quick-graph flags once into the shared Performance preferences. The inspector and `details` use the same process-details provider and argument redaction; process disappearance or PID reuse is reported rather than attaching stale metadata.

## Extend without forking the app

```mermaid
flowchart LR
    Package[Extension package] --> Review[Review license and notice]
    Review --> Installed[Installed with no grants]
    Installed --> Permissions[Choose permissions]
    Permissions --> Enable[Enable worker]
    Enable --> Items[Columns, actions and panels]
    Enable -->|separate opt-in| Pages[Workspace pages]
```

**Store** lists verified packages when a trust key is configured. **Settings → Extensions** also accepts local packages through a separate review. Neither installing a package nor opening a Store link grants access.

### Extensions

Extensions can add and control parts of the application: header workspaces, side panels on any view (left or right), process-table columns, process context-menu entries, inspector tabs, status-bar segments, settings sections and notifications. With the `app-control` capability a plugin can also replace or hide host elements (for example the Devices panel, a process column or a whole view), move panels between views and edges, and run host commands. The full contract is in the [API reference](../docs/api/README.md).

With `hosted-page` and `canvas` grants, a workspace or a side panel can render declarative cards and an interactive canvas, receive local input and viewport events, and replace its drawing without loading code into the UI; a page and the panels beside it are drawn at the same time. Each workspace page has its own switch in Settings, off until the user turns it on. `runtime-smoke.py --extensions` verifies that path with an approved package in an isolated session.

A plugin is a folder with a `heresia-plugin.toml` manifest and a WebAssembly module (preferred), native library, or executable. They share the same API. Approval for user packages is bound to a digest of the entire package, including resources and scripts. Permission changes retire the running generation before taking effect. The host renders settings from the manifest; secrets are kept in the OS credential store rather than in preferences, and an extension only learns whether a secret is set. HTTPS, executable hashing, private storage, the recorded measurements and timers are generic host services that an extension imports and the user grants; no extension has special access.

To install a local package, open **Settings → Extensions → Install local extension…** and enter its folder or `heresia-plugin.toml`. Read the outside-store notice and **Hold to agree**, then review the package's license and notice before choosing **Accept TOS**. Installing never grants access or starts a worker.

Open **Settings → Permissions** and expand the installed plugin to review its requested access and declared API routes. Each permission switch is saved as you change it, without starting a stopped plugin; **Approve as shown** approves a package that is to get none. In **Settings → Extensions**, **Enable** starts an approved plugin, **Disable** stops it without removing it, and **Uninstall** stops it and archives its package. Old approval records without an explicit grant set require review again.

Installed executables and native libraries require Linux with Bubblewrap and user namespaces; the application refuses to run them if the sandbox cannot be established. The sandbox mounts a read-only copy of the approved package, with private scratch space and no host home, network or desktop session. WASM has a separate supervised interpreter without WASI or system imports. Application permissions and action confirmations are enforced separately from worker isolation.

### Building an extension

Copy `templates/hello-guest/` to `plugins/<id>/` (git-ignored; each extension is its own Cargo project), then stage it with `python3 scripts/package-plugin.py plugins/<id>` and install the staged folder as above. Local working copies are not part of this checkout. See [development](../docs/development.md#extensions) for the standalone workflow.

To review a staged local WASM package without immediately installing it:

```sh
heresia plugin-install ./my-extension --review-in-app
heresia plugin-pending
```

The source review branch is `extensions`. A submission changes only `extension/<id>/` and does not create a Store release. See the [submission and approval process](../docs/extension-store.md).

### VirusTotal

VirusTotal adds a reputation column, a process-menu entry and an inspector tab. It asks the host for an executable's SHA-256 and sends HTTPS only to its declared VirusTotal origins; the host attaches the API key from the OS credential store, so the guest never receives the key or the file bytes. Lookups need the **Network**, **Executable contents**, **Private storage** and **Process inventory** grants. Automatic column lookups are off by default and share a persisted daily budget with manual lookups. **Upload to VirusTotal** sends the executable only after a separate confirmation for that process, once, within two minutes. Missing reports are not shown as clean.

Manual lookups ask for confirmation of the selected running executable. They do not authorize a file upload. A separate opt-in setting enables automatic hash lookups for visible rows. See [Store and local installation](../docs/extension-store.md) and [CLI controls](../docs/api/local-control.md).

## Local containers

The **Containers** workspace shows Docker and Podman through their local sockets or named pipes, discovered automatically or set as **Engine socket** in **Settings → Tables & columns** while Containers is open. Filter by engine, select a container for resource usage and its process list, or use its context menu. Start, stop and restart require confirmation and are sent to the engine that listed that full container ID. The inventory refreshes after a control. No registry credentials, remote endpoints, image pulls, exec or deletion are used. Shared PID and network namespaces are labelled.

`runtime-smoke.py --containers` drives a private engine fixture through the native workspace and local HTTP transport without touching real workloads.

## Explore the workspace

| You want to… | Start here |
| :--- | :--- |
| Understand the processes and data flow | [Architecture](../docs/architecture.md) |
| Write an extension | [Guest SDK and APIs](../docs/api/README.md) · [Starter project](../templates/hello-guest/) |
| Build the desktop or preview the website | [Development](../docs/development.md) · [Website](../docs/development.md#website-and-architecture-map) |
| Check coverage and known limits | [QA strategy](../docs/qa-strategy.md) · [Engineering log](../docs/engineering-log.md) |
| Contribute or report a security issue | [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) |
| Review recent changes | [Development changelog](CHANGELOG.md) |

<details>
<summary><strong>Workspace components</strong></summary>


- `crates/heresia-core`: reusable headless sampling, owned worker, static evidence, local container engine client.
- `crates/heresia-api`: plugin API v2 contract and Rust guest SDK, without host dependencies; extensions depend only on it.
- `crates/heresia-plugins`: plugin host (service supervisor, grant enforcement, host services).
- `crates/heresia-plugin-runtime`: bounded WASM interpreter and native shared-library ABI for the supervised workers.
- `crates/heresia-app`: toolkit-independent app runtime, CLI, package installation and approval, and local plugin control.
- `crates/heresia-ui`: native Xen window and workbench; consumes the app runtime and API. On Linux it starts a headless owner which supervises the WASM workers.
- `crates/heresia-render`: CPU rasterization of extension canvases in the worker.
- `crates/heresia-store-fetch`: separate downloader for Store and release metadata.
- `crates/heresia-diag`: optional Linux diagnostics helper.
- [CodeFlow card workflow](workflows/codeflow-card.yml): generates a source-structure report, not a performance or security verdict.
- [Architecture map workflow](workflows/architecture-map.yml): generates a versioned map from the source. Open **Architecture** in `./website.sh` to explore a bundled snapshot without GitHub access.

</details>

## Verification and security maintenance

`./dev.sh desktop` builds the desktop in debug mode; `./dev.sh desktop --out NEW_DIRECTORY` stages an optimized bundle without installing it. `./dev.sh deploy` builds the same optimized bundle unless given `--stage`, and puts it on the computers it is told; with `--dry-run` it changes nothing on them. `python3 scripts/test-dev.py` exercises both with isolated fixtures.

```sh
cargo fmt --all --check
./check.sh             # same as cargo xtask gate
cargo xtask bench      # separate, judged CPU benchmark
```

The gate requires `cargo-audit`, `cargo-deny` and `cargo-nextest`. The Linux job runs the full gate; Windows and macOS run nextest and doctests. A workflow file is not evidence that CI has run. `cargo xtask bench` measures CPU-only Xen scene composition and process projection, not GPU presentation, scanout, cold startup or input latency. On Linux, `scripts/runtime-smoke.py --binary <binary> --renderer vulkan --capture` verifies a real GPU window and a nonblank compositor frame in an isolated session. Use `--renderer opengl` for the other GPU API.

<details>
<summary><strong>Performance acceptance and dependency audit</strong></summary>

For Linux native performance acceptance, run `python3 scripts/desktop-benchmark.py --binary <release-binary>`
and optionally use `--baseline <base-release-binary>` to alternate the two releases on the same machine.
A private headless compositor measures first presented frame, tree/layout/render/present
timings, untouched native idle, static demo, live monitoring with 160 fixture processes,
and 30 Hz demo replay. JSON keeps per-run CPU, main-thread CPU, RSS, PSS, anonymous
memory and thread counts by process role. Non-replay scenarios require median CPU
at most 1% of one core and sampled window RSS below 100 MiB on every run.
Replay reports active workload cost separately. The default software run does not
measure GPU memory or input latency.
Pass `--wasm-probe <built-probe.wasm>` to also measure the repository API probe and
its worker in a disposable profile. The scenario requires real process cells from
the guest; it does not use an installed plugin, API key, or network connection.

The dependency audit (`cargo audit --deny warnings` and `cargo deny check`) passes with no advisory suppressed. The three zbus 5 maintenance advisories (RUSTSEC-2026-0370, RUSTSEC-2026-0371 and RUSTSEC-2026-0372) that the accessibility chain once brought are gone because nothing links zbus 5 any more: the window is drawn with Xen, which brings neither the accessibility adapters, `mundy` nor winit, and the Linux keyring store is a local port to `secret-service` 6 under `vendor/`. That is a statement about the lockfile on the day it was run; run the gate again for today.

</details>

## Scope boundaries

Kernel drivers, live ETW/Linux call tracing, memory scanning, debugger attachment, symbol/stack resolution, certificate validation, privileged process actions and native plugin sandboxing on Windows are not implemented. The current workbench is not an antivirus and makes no clean verdict from missing findings. Windows runtime compatibility requires native Windows execution; cross-compilation alone cannot validate it.

---

Licensed under [Apache-2.0](../LICENSE). See [NOTICE](../NOTICE) for third-party attribution and [the changelog](../CHANGELOG.md) for the complete development history.
