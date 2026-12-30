# Documentation

Heresia is a development prerelease of a desktop task manager with isolated extensions. Linux has native evidence; Windows is compiled and unit-tested in CI, and on a disposable Windows guest the window ran with the software renderer and the sign-in helper opened it with a key.

The Windows guest also exercised live monitoring and a disposable container fixture through the window. On macOS, the installed, ad hoc–signed bundle passed native CLI and package-installation checks; interactive rendering remains unverified. The [engineering log](engineering-log.md) separates the evidence for each build from what still needs testing.

## Start here

- [Architecture and ownership](architecture.md): crates, process model, the extension host and where each decision lives.
- [API reference](api/README.md): extension manifests, host services, the module ABI and local control.
- [Extension store](extension-store.md): how an extension is submitted, checked, approved, signed and installed, and what each step does not prove.
- [Development and verification](development.md): toolchain, entry points, artifacts and native checks.
- [Google Play](google-play.md): Android signing, testing, policy declarations and review instructions.
- [Website, architecture map and generated assets](development.md#website-and-architecture-map): local preview, build-time evidence and publication boundaries.
- [Test strategy](qa-strategy.md): what each kind of test is evidence of, what the gate runs and the known gaps.
- [Engineering log](engineering-log.md): evidence by platform and build, with unverified paths listed separately.
- [Support](support.md): voluntary support through Ko-fi from Settings → About.
- [Changelog](../.github/CHANGELOG.md).
- [Open release prerequisites](architecture.md#open-release-prerequisites): where distribution, platform acceptance and audits still need real evidence.

## Source of truth

The implementation, executable tests and package manifests define the current contract; this documentation distinguishes intended from demonstrated behavior. The extension manifest and message types live in `crates/heresia-api/src/api.rs`, host services in `crates/heresia-plugins/src/host/`, the module ABI in `crates/heresia-plugin-runtime/include/heresia_plugin_v1.h`, and CLI syntax in `crates/heresia-app/src/lib.rs` and `plugin_cli.rs`.

Never put credentials, API keys, process lists or private captures from a real machine in an issue or pull request. Use synthetic examples.
