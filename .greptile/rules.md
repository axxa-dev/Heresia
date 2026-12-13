# Heresia review guide

## Where things belong

| Path | Responsibility |
|---|---|
| `crates/heresia-api` | Extension contracts, manifest, permissions, data validation and guest SDK; independent of the host and UI. |
| `crates/heresia-core` | Native snapshots and explicit system controls; no extensions. |
| `crates/heresia-plugins` | Guest worker supervision, authorization, quotas, versioned service routing and generic host services. |
| `crates/heresia-plugin-runtime` | Isolated helper process with the WebAssembly interpreter and native guest loader. |
| `crates/heresia-app` | Runtime owner, CLI, preferences, credentials, package review and desktop adapters. |
| `crates/heresia-ui` | Workbench state in `src/app/`; Freya rendering and native interactions in `src/window/`. |
| `crates/heresia-store-fetch`, `crates/heresia-diag` | Separate bounded downloader and Linux-only crash capture. |
| `extension/<name>/` (on `extension`) | Source for a separately installed extension. |

## What to check

- **Optional by design.** No built-in extension IDs, providers or settings. Native shell starts without any extension. A package needing new host behavior gets a reusable, permissioned capability with a real consumer.
- **Isolation.** Bound untrusted frames, calls and host IO. No unchecked unwrap or blocking guest requests on the UI thread. Stop a failed guest alone. Do not imply that native guests have the WASM sandbox.
- **User approvals.** Installations show license and notice and grant nothing. Each workspace page starts off and is enabled only by the user in native Settings.
- **Credential handling.** Secrets never reach guest memory or telemetry; origin-bound requests reference credential names under explicit policy.
- **Verifiable claims.** No fake capability, silent recovery path, generic API without a caller, or claim supported only by a unit test when the native/packaging path matters.

## What not to flag

Formatting, naming taste, or suggestions to add features, abstractions or tests unrelated to the change.
