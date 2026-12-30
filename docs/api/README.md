# API reference

Heresia is a private, unpublished development prerelease (`0.1.0`, [Apache-2.0](../../LICENSE)). These are current development contracts, not a stable external SDK. The manifest schema, module ABI, versioned service routes, and local control channel are separate interfaces.

Rust guests depend on [`heresia-api`](../../crates/heresia-api/Cargo.toml) for the contract and guest SDK. The `heresia-plugins` host crate is not part of the guest dependency graph.

| Interface | Reference | Source files |
| --- | --- | --- |
| Package layout, permissions, and UI contributions | [Manifests](manifests.md) | [`api.rs`](../../crates/heresia-api/src/api.rs), [`plugin_host.rs`](../../crates/heresia-app/src/plugin_host.rs), [`plugin_cli.rs`](../../crates/heresia-app/src/plugin_cli.rs) |
| Window anatomy: the bar, pages and panels, attachments and zones | [Window layout](layout.md) | [`layout.rs`](../../crates/heresia-api/src/layout.rs) |
| Host methods, storage revisions, and extension-to-extension routing | [Host services](host-services.md) | [`service_bus.rs`](../../crates/heresia-api/src/service_bus.rs), [`host/broker.rs`](../../crates/heresia-plugins/src/host/broker.rs), [`host/storage.rs`](../../crates/heresia-plugins/src/host/storage.rs) |
| WASM and native-library entry points, worker messages, and hosted pages | [Module ABI](module-abi.md) | [`heresia_plugin_v1.h`](../../crates/heresia-plugin-runtime/include/heresia_plugin_v1.h), [`runtime/src/lib.rs`](../../crates/heresia-plugin-runtime/src/lib.rs), [`heresia-api/src/lib.rs`](../../crates/heresia-api/src/lib.rs) |
| Command line and live desktop owner | [Local control](local-control.md) | [`heresia-app/src/lib.rs`](../../crates/heresia-app/src/lib.rs), [`plugin_cli.rs`](../../crates/heresia-app/src/plugin_cli.rs), [`plugin_profile.rs`](../../crates/heresia-app/src/plugin_profile.rs), [`plugin_ipc.rs`](../../crates/heresia-app/src/plugin_ipc.rs) |

## Generate Rust API documentation

From the [workspace root](../../Cargo.toml), with the declared toolchain and platform build prerequisites:

```sh
cargo doc --workspace --no-deps --locked
```

## Security boundaries

- The Linux profile owner is controlled through a same-user local connection, not a network API. Another process running as that user is inside this boundary.
- The host derives extension identity from the authenticated channel and its associated worker generation. A message cannot supply its own sender. A service route names the destination, not the caller.
- Host service imports require their own method grants. `service-bridge` is reserved for routes between extensions.
- Declarations grant nothing. Installation, approval of the exact package bytes, permission grants, and enabling are distinct. A workspace also needs the user's choice in native Settings.
- Credentials do not belong in examples, command arguments, or logs. For an HTTP binding, document only the declared setting key, never its stored value.
- Losing a reply after sending a command leaves its outcome unknown. Inspect current state before deciding whether to retry a command with side effects.
