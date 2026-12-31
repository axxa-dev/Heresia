# Heresia: zbus-secret-service-keyring-store on secret-service 6 and zbus 6

Ported on 2026-12-01 so that Heresia's Linux credential store runs on upstream `secret-service` 6.0.0 and zbus 6, instead of `secret-service` 5.2.0 on zbus 5 and the `zvariant` 5 releases the advisory database reports (RUSTSEC-2026-0370, -0371, -0372). `secret-service` itself is **not** vendored: Heresia takes 6.0.0 from crates.io unmodified, and only this crate is overridden through `[patch.crates-io]`. Nothing is suppressed and nothing is switched off.

# Local compatibility patch

Upstream: [zbus-secret-service-keyring-store 1.0.1](https://crates.io/crates/zbus-secret-service-keyring-store/1.0.1), [source](https://github.com/open-source-cooperative/zbus-secret-service-keyring-store/tree/a97612aa64dd0148ad2504b3a9d4d82ca94e070b).
Revision: `a97612aa64dd0148ad2504b3a9d4d82ca94e070b`, as recorded in the published crate's `.cargo_vcs_info.json`.
License: MIT OR Apache-2.0; the published `LICENSE-MIT` and `LICENSE-APACHE` are retained unchanged. Not carried: `Cargo.lock` and cargo's `.cargo-ok` marker.

This port requires Rust 1.89 or newer, matching `secret-service` 6.0.0 and zbus 6; the application toolchain is newer.

## What changed

- **Dependencies** (`Cargo.toml` and `Cargo.toml.orig` alike): `secret-service` "5" becomes "6" and `zbus` "5" becomes "6" (both keep their default features, as before); `rust-version` 1.88 becomes 1.89.
- **Features** keep their six names and what they select. `secret-service` 6 renamed its runtime features (`rt-async-io*` and `rt-tokio-crypto-*` are gone; the runtime that zbus brings along is now `rt-default`, and `rt-default` is on by default), so the forwarding changed:

  | store feature | forwarded to `secret-service` 5 | forwarded to `secret-service` 6 |
  | --- | --- | --- |
  | `crypto-rust` | `crypto-rust` | `crypto-rust` |
  | `crypto-openssl` | `crypto-openssl` | `crypto-openssl` |
  | `rt-async-io-crypto-rust` | `rt-async-io-crypto-rust` | `rt-default`, `crypto-rust` |
  | `rt-async-io-crypto-openssl` | `rt-async-io-crypto-openssl` | `rt-default`, `crypto-openssl` |
  | `rt-tokio-crypto-rust` | `rt-tokio-crypto-rust` | `rt-tokio`, `crypto-rust` |
  | `rt-tokio-crypto-openssl` | `rt-tokio-crypto-openssl` | `rt-tokio`, `crypto-openssl` |

  So Heresia's `features = ["crypto-rust"]` still selects the pure-Rust cryptography and, as before, the runtime that comes with zbus's default features (zbus 5's `async-io`, now zbus 6's `default-rt`). The `rt-tokio-*` features add zbus's Tokio integration; the default runtime stays on, because both crates keep their default features, and zbus then picks the backend per connection.
- **Source**: `src/cred.rs` and `src/service.rs` import `zbus::OwnedObjectPath` instead of `zbus::zvariant::OwnedObjectPath` (zvariant was merged into zbus; the deprecated path is not used). `src/errors.rs` gains three tests that need no Secret Service. Nothing else changed: the public API (`Store`, `cred::{Specifier, Wrapper}`, `errors::{decode_error, empty_target, platform_failure}`) and the credential logic are the published ones.

## What Heresia exercises

Only the blocking API of `secret-service`, through this store: `crates/heresia-app/src/secrets.rs` builds a fresh `Store::new()` for every read, write or delete on a short-lived worker thread (so one D-Bus connection and one Diffie-Hellman session per call) and uses the `target=default` modifier. That reaches `blocking::SecretService::{connect(Dh), search_items, unlock_all, get_item_by_path, get_default_collection}`, `Collection::{is_locked, unlock, create_item (replace)}` and `Item::{ensure_unlocked, get_secret, set_secret, delete}`. Heresia does not use plain sessions, the async API, non-default targets (`create_collection`, `delete_collection`), labels, attribute updates or `connect_with_existing`; the public API of the store stays whole regardless.

## Is upstream secret-service 6.0.0 suitable?

Nothing found makes it unsuitable for this store.

- **API the store relies on**: identical. The `src/` diff between 5.2.0 and 6.0.0 changes no signature that the store calls (only spelling such as `Result<Self, Error>` and `&[&Item<'_>]`); `blocking::{SecretService, Collection, Item}` keep the same methods and the public `item_path` field. The one removed item is `Error::Zvariant` (zbus 6 has a single error type, wire errors surface as `Error::Zbus`); `errors::decode_error` matches only `Locked`, `NoResult` and `Prompt` and sends everything else to `PlatformFailure`, so it is unaffected.
- **Blocking API**: zbus 6 has none; 6.0.0 implements `blocking` as a facade over its async client, each method waiting through `zruntime::block_on` on the calling thread, the same design as the finished 5.2.0 port kept in the scratch directory as a fallback. Constraints that follow: do not call it from a task that zbus or Tokio runs.
- **Dependencies**: new direct dependency `zruntime` 0.2 (feature `helper`), which zbus 6 already pulls in (`zruntime 0.2.4` is in Heresia's lockfile through the other zbus 6 ports); `once_cell` is dropped; MSRV 1.89. License MIT OR Apache-2.0, as 5.2.0.
- **Observed behaviour differences** (mock Secret Service, below): none on the Secret Service calls. zbus 6 reports an error reply with a standard `org.freedesktop.DBus.Error.*` name (for example `AccessDenied`) as `zbus::Error::FDO` where zbus 5 reported `MethodError`; the store maps both to `PlatformFailure`. At the bus level (match-rule bookkeeping only, not the Secret Service), the blocking runs of the zbus 6 clients sent one `RemoveMatch` less than the zbus 5 client (the cleanup of the last prompt's rule, probably lost to the process exiting right after it) and the store run with the default runtime sent one more (the cleanup of the `PropertiesChanged` rule); the other runs were identical. The cause was not investigated.

## Verification and its limits

Verified in the isolated scratch workspace (`cargo tree -i zbus` shows only zbus 6.6.0, `secret-service` 6.0.0 and this crate; `zvariant`, `zvariant_derive`, `zvariant_utils` and `zbus_names` are absent):

- `cargo check --all-targets` and `cargo clippy --all-targets -- -D warnings` with zero warnings for `crypto-rust`, `crypto-openssl`, `rt-async-io-crypto-rust`, `rt-async-io-crypto-openssl`, `rt-tokio-crypto-rust`, `rt-tokio-crypto-openssl` and `rt-async-io-crypto-rust` with `rt-tokio-crypto-rust`. With no feature at all the build stops at `secret-service`'s own `compile_error!` asking for a cryptography feature, as the published store does. `rustfmt --check` is clean.
- The three new tests (no service, run under `env -i` with a bus address that cannot exist) pass.
- The crate's own tests, one process per test, against a **mock** Secret Service (an in-memory server written for this check, on a private `dbus-run-session` bus, not a keyring): 23 pass and 1 is ignored upstream ("Requires user interaction"), with the default runtime and with `rt-tokio-crypto-rust`; they include the multi-threaded entries.
- Scenario clients on the same mock, published stack (store 1.0.1 + secret-service 5.2.0, zbus 5) against this port over 6.0.0: the transcripts of the async API (plain and DH sessions), the store API and Heresia's call pattern (fresh `Store` per call on a short-lived thread, `target=default`) are identical, and the Secret Service method calls (member, signature, arguments, order) are identical in all six modes, the blocking API (plain and DH, with unlock, dismissed, create and delete prompts) included.

Not verified: the crate's tests against a live Secret Service (gnome-keyring is not installed, and running the installed oo7 daemon was ruled out after a first smoke test touched a socket path outside the throwaway environment), a real prompter, long-lived use (thread and match-rule growth), and hosted CI.

Remove this override when an upstream release of this store supports `secret-service` 6 and zbus 6 and keeps the behavior Heresia needs.
