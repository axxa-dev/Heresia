# Test strategy

What is tested, by what, where it runs, and what no test here shows. A kind of test that does not exist is listed under "Gaps", not described as if it ran.

## Levels

| Level | What it is evidence of | Where it lives | Runs in the gate |
| --- | --- | --- | --- |
| Unit | One rule: manifest validation, a grant decision, a parser, a projection, a view decision. No process, socket or display. | `#[cfg(test)]` modules beside the code, in every crate | yes |
| Integration | Real parts together: the settings store on disk, the plugin host with a real worker process and its framed transport, a WASM guest in the real interpreter, host services over the wire, the CLI talking to a live owner. | `crates/*/tests/`, `heresia-plugins/src/host/service_tests.rs` | yes, except the ignored tests below |
| Interface, no display | The real window, its scene, drawing and input on the demo workbench through `xen::Headless`: navigation, dialogs, settings, plugin permission review, keyboard paths, scrolling. | `crates/heresia-ui/src/window/tests.rs` | yes |
| Tooling | Packaging, install, deploy preflight, gate runner and documentation generator on synthetic fixtures; no network or display. | `scripts/test-*.py` | yes (`metadata`) |
| Native interface | The built desktop in a private headless gamescope session inside a bubblewrap PID namespace: real renderer, real window, pointer and keyboard through `xdotool`, screenshots checked for blank frames and expected pixels. | `scripts/runtime-smoke.py` (`--capture`, `--views`, `--reference`, `--containers`, `--extensions`, `--process-package` (reviewed WASM only), `--parity`, `--notices`, `--demo`), `scripts/api-probe-ui.py`, `scripts/gnome-picker-check.py` (the window picker in a headless GNOME Shell of its own) | no: run on a workstation with the tools listed in [development](development.md#prerequisites) |
| Measurement | CPU-only Xen scene composition and process projection against a stored baseline; native desktop CPU, RSS/PSS per role, first present and replay in an isolated session. | `cargo xtask bench`, `scripts/desktop-benchmark.py` | no |
| Desktop | The installed application on the owner's real desktops. | `./dev.sh deploy`, then by hand | no |

The gate is `./check.sh` (`cargo xtask gate`): formatting, metadata (tooling tests, generated documentation, languages), Clippy with warnings denied, `cargo nextest run --locked --workspace`, doctests, then `cargo audit` and `cargo deny`. Missing tools are INCONCLUSIVE, never PASS. `check` and `docs` run separately. Only the timer-sensitive UI cases named in `.config/nextest.toml` can retry; run with `--retries 0` to diagnose them. Standalone extensions use `scripts/package-plugin.py --check` outside the application workspace.

## Regression

A fixed defect gets a test that fails without the fix, at the lowest level that can show it, named for the behavior. Where the defect cannot be reproduced on demand, the test is described as evidence that the new code holds, not that the old code failed.

An interface defect that the headless runner can show (a control that does nothing, a state not restored, a dialog that cannot be dismissed) is tested there. One that only a real compositor, GPU or input device can show is checked with the native scripts and is not claimed by the headless tests.

## Extension isolation

The host must stay responsive whatever an extension does. What exists:

- Grants are checked by the host for every contribution, event, command and service call, independently of the live manifest; a withdrawn grant ends the worker generation and its pending calls (`heresia-plugins/tests/service.rs`, `service_contract.rs`).
- Oversized frames, floods and malformed traffic stop the service without reaching the host queue (`heresia-plugins/tests/service.rs`, `heresia-plugins/src/service.rs`); native modules run sandboxed in their own worker (`heresia-app/tests/plugin_modules.rs`).
- The WASM interpreter limits linear memory and fuel, and fuel is not refilled at end of input; a guest has no system API beyond `receive` and `send` (`heresia-plugin-runtime/src/wasm.rs`).
- Host services (`http`, `files`, `storage`, `history`, `time`) enforce origins, single-use executable authority, bounds on what is asked, quotas, deadlines and cancellation (`heresia-plugins/src/host/service_tests.rs`).
- Per-page consent: a workspace page or canvas the user did not switch on is never published (`heresia-plugins/tests/service.rs`, `heresia-app/tests/api_probe_contract.rs`).
- Several mounts at once: the page and the panels beside it each take only the frames and input that name their own mount, and each ends alone (`heresia-plugins/tests/service.rs`, the service gate and canvas worker tests, `scripts/extension-ui-driver.py` in a real window).

## What needs something the gate does not have

These tests exist and are marked ignored, each with its reason in the source:

| Needs | Tests |
| --- | --- |
| The staged Test package (`HERESIA_TEST_GUEST=<package-dir>/test`) | `heresia-app/tests/api_probe_contract.rs` |
| Linux bubblewrap with nested user namespaces allowed | `heresia-app/tests/plugin_modules.rs`, one test in `heresia-app/src/plugin_host.rs` |
| Permission to write the system credential store | `heresia-app/src/secrets.rs` |
| A live X display and the desktop user's authorized session | `heresia-ui/src/app/notice_panel.rs`, X authority lookup |

## Gaps

- The native interface scripts and the benchmark are not part of the gate or CI; their results are only what a person recorded for a given build.
- The default gate does not contact the live reputation provider, use personal credentials or manage a real container engine. An ignored credential-store round-trip test needs separate consent.
- Windows has no native interface test in CI. See the [engineering log](engineering-log.md) for versioned Windows Software and named-pipe fixture acceptance. An earlier build also verified the Windows sign-in helper's `Run` value and key press (from closed, a second press raising the same window, Ctrl+Shift+Esc left to Task Manager). macOS targets Metal and explicit Software rendering; a signed bundle alone verifies neither graphical path.
- The owner that runs with no window (keep running, start at sign-in) has run only on Linux. On Windows and macOS its loopback endpoint and the entry that starts it (a `Run` value, a launch agent, the window program that starts the headless one with no console) are compiled for both targets, and the endpoint's handshake, the command lines and the property list are unit-tested on Linux; no Windows or macOS system has run any of it.
- Identify window and Kill window depend on the desktop, and no desktop is part of the gate. Run by hand for this build: X11 and XWayland windows (the real window on a private Xvfb and in gamescope); GNOME Shell 51.1 on Wayland (`scripts/gnome-picker-check.py`, and the real window in a private headless session: the Settings card adds the piece, the next start of the shell loads it, a native window is marked, identified and ended after the question; without the piece, the same window named through the extension that says which window has the keyboard; with either, the key reported by a stand-in for the desktop's key portal while another program's window has the keyboard names that window, and a graph widget brought to the side of the window while another one has the keyboard snaps there where it is not covered); Sway 1.12 (the real window and the core call in a container, Sway drawing into Xvfb for a pointer and a keyboard: tiled, floating, title bar, second output, no motion before the press, give-up paths, the 30-second limit); KWin 6.8.4 (the core call only, against `kwin_wayland --virtual` pressed through its fake-input protocol). Never run: Hyprland (its answers are covered by unit tests written from its source), the Windows cover window (compiled only), and the window with the keyboard as X11 window managers, Sway, Hyprland and Windows say it. macOS has no picker: the commands say so.
- Nothing here measures scanout, input latency, a paced display or allocations.
