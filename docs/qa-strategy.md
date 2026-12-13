# Test strategy

What is tested, by what, where it runs, and what no test here shows. A kind of test that does not exist is listed under "Gaps", not described as if it ran.

## Levels

| Level | What it is evidence of | Where it lives | Runs in the gate |
| --- | --- | --- | --- |
| Unit | One rule: manifest validation, a grant decision, a parser, a projection, a view decision. No process, socket or display. | `#[cfg(test)]` modules beside the code, in every crate | yes |
| Integration | Real parts together: the settings store on disk, the plugin host with a real worker process and its framed transport, a WASM guest in the real interpreter, host services over the wire, the CLI talking to a live owner. | `crates/*/tests/`, `heresia-plugins/src/host/service_tests.rs` | yes, except the ignored tests below |
| Interface, no display | The real Freya root component, layout, drawing and input on a synthetic snapshot through `freya_testing::TestingRunner`: navigation, dialogs, settings, plugin permission review, keyboard paths, scrolling. | `crates/heresia-ui/src/window/tests.rs` | yes |
| Tooling | Packaging, install, deploy preflight, gate runner and documentation generator on synthetic fixtures; no network or display. | `scripts/test-*.py` | yes (`metadata`) |
| Native interface | The built desktop in a private headless gamescope session inside a bubblewrap PID namespace: real renderer, real window, pointer and keyboard through `xdotool`, screenshots checked for blank frames and expected pixels. | `scripts/runtime-smoke.py` (`--capture`, `--views`, `--reference`, `--containers`, `--extensions`, `--process-package` (reviewed WASM only), `--parity`, `--notices`, `--demo`), `scripts/api-probe-ui.py` | no: run on a workstation with the tools listed in [development](development.md#prerequisites) |
| Measurement | CPU-only Freya layout and process projection against a stored baseline; native desktop CPU, RSS/PSS per role, first present and replay in an isolated session. | `cargo xtask bench`, `scripts/desktop-benchmark.py` | no |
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
- Host services (`http`, `files`, `storage`, `time`) enforce origins, single-use executable authority, quotas, deadlines and cancellation (`heresia-plugins/src/host/service_tests.rs`).
- Per-page consent: a workspace page or canvas the user did not switch on is never published (`heresia-plugins/tests/service.rs`, `heresia-app/tests/api_probe_contract.rs`).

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
- Nothing here measures scanout, input latency, a paced display or allocations.
