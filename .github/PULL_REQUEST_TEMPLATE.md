**Submitting an extension?** Use the [extension template](PULL_REQUEST_TEMPLATE/extension.md) only for an owner-requested submission targeting `extensions`.

## Problem

Describe the user-visible problem, supporting evidence, affected platforms and contracts.

## Change

Describe what changes, relevant tradeoffs and anything intentionally unchanged.

## Verification

List each exact command and its exit code. Record missing prerequisites and mark any check that did not run **UNTESTED**.

| Command | Exit code | Result or evidence |
| --- | --- | --- |
| `cargo fmt --all` | | |
| `cargo xtask gate` (or `./check.sh`; name what ran) | | |

## Before / after

For visible or behavioral changes, show the same synthetic fixture and scenario at the base and head revisions. Include revision IDs and captures or exact observed behavior. Do not share real process lists, paths, credentials or machine data. If not applicable, explain why.

| Scenario and synthetic fixture | Before (base revision) | After (head revision) |
| --- | --- | --- |
| | | |

## Verification matrix

Mark any unrun case **UNTESTED**. Record the OS version, build, scenario and evidence for what actually ran. A headless or cross-compiled result does not count as real-desktop verification.

| Platform / environment | Build and scenario | Result or evidence |
| --- | --- | --- |
| Linux Wayland — real desktop | | UNTESTED |
| Linux X11 — real desktop | | UNTESTED |
| Windows — real desktop | | UNTESTED |
| Headless — name the platform and fixture | | UNTESTED |

## Risks and blockers

Name affected compatibility, permissions, process/service actions or other trust boundaries. Note remaining blockers and unverified behavior.

## Review checklist

- [ ] Related callers and API documentation match the change.
- [ ] Behavior and relevant failure paths were checked; untested cases are explicit.
- [ ] Generated changelog changes came from `docs/changes.json`, not a manual edit to the generated region.
- [ ] No private process data, paths, credentials or generated build artifacts are included.
- [ ] Plugin isolation, grants and control-action boundaries are preserved or explained.
