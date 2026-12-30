## Purpose and usage

Name the extension and its stable manifest ID. Describe the problem it solves and a concrete example of where the user finds it, what they do and what they see. For updates, state what changes.

## Platforms and execution

List the supported platforms, execution kind (WASM, native library or executable), and Heresia/API requirements. Link the extension README and explain platform limitations without implying untested support.

## Permissions and data handling

For each requested capability, explain why it is needed, what data it exposes, and what requires explicit approval. Describe what the extension stores or sends, to which providers, for how long, and what happens after a grant is withdrawn. Use synthetic evidence only; never include real process lists, private paths or credentials.

## Settings

List required and optional settings, defaults, how credentials are supplied through Heresia's native Settings, and expected behavior when a prerequisite or permission is missing. For updates, describe settings changes and migration where applicable.

## Verification and known limitations

Record the exact commands, exit codes, platform, build and observed behavior. Mark platforms, execution variants, permission-denial paths or provider paths that were not run **UNTESTED**. A compiled module does not prove it works in the desktop or its worker.

| Platform and execution kind | Scenario and command/evidence | Result or exit code |
| --- | --- | --- |
| | | UNTESTED |

## Submission checklist

- [ ] The owner requested this submission; it targets `extensions` from `submission/<id>-<date>` and touches the intended `extension/<name>/` source directory.
- [ ] The package includes its `LICENSE` and `NOTICE`, with applicable third-party attribution.
- [ ] The manifest declares only the capabilities the extension needs.
- [ ] The submission contains no secrets, private diagnostics or local package state.
