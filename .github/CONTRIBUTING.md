# Contributing to Heresia

Heresia is an unpublished development prerelease. Keep changes focused and distinguish implementation, automated checks and platform runtime evidence.

## Before changing code

Read the [architecture](../docs/architecture.md) and the [API reference](../docs/api/README.md) first. Reproduce defects through their original entry point when practical. Keep OS-specific work behind the existing platform interfaces and keep plugin execution out of the desktop process. Update affected callers and documentation when a contract changes.

## Verification

Use the pinned Rust toolchain and locked dependencies. From the repository root, run:

```sh
cargo fmt --all
cargo xtask gate
```

`./check.sh` is an alternative to `cargo xtask gate`, not to the formatting step. Report exact commands and exit codes, including missing prerequisites or failures. Headless tests and cross-compilation do not verify the real desktop. For desktop changes, distinguish what ran on Linux Wayland, Linux X11 and Windows from what was not tested. Use synthetic processes and fixtures for screenshots, logs and other evidence; never include real process lists, private paths or credentials.

## Generated documentation

Do not edit the generated region of [CHANGELOG.md](CHANGELOG.md) between `<!-- CHANGES-START -->` and `<!-- CHANGES-END -->`. Edit [`docs/changes.json`](../docs/changes.json), run `python3 scripts/gen-docs.py`, and check the result with `python3 scripts/gen-docs.py --check`. Entries under `unreleased` do not represent a published release or verified platform support.

## Extensions

Develop and test packages locally. The repository's ignored `plugins/` directory is for local working copies, not submissions. When the owner requests a submission, use a `submission/<id>-<date>` branch and a [submission pull request](PULL_REQUEST_TEMPLATE/extension.md) targeting `extensions`, with sources under `extension/<id>/`. Include `LICENSE` and `NOTICE` and document the package's requested capabilities and data handling. A successful build is not approval; Store publication requires independent review of the exact source commit and the protected publisher workflow.

## Security reports

Follow [SECURITY.md](SECURITY.md). Do not put vulnerability details or sensitive diagnostics in a public issue or discussion.
