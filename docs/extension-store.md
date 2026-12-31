# Extension store

The application works with an empty catalog. The current development build does not pin a Store verification key. It refuses to list or download unsigned packages. A development preview on the website is not a published release.

## The chain

```
author ──PR──▶ extensions branch ──check──▶ maintainer approves ──▶ release ──▶ the app
        (untrusted)   (sources)    (CI)     (protected workflow)   (signed)   (verified, then installed)
```

1. **Submit.** The author opens a pull request from a branch named `submission/<id>-<date>` into the `extensions` branch, changing only `extension/<id>/**`: the manifest `heresia-plugin.toml`, `Cargo.toml`, `Cargo.lock`, the guest source, `LICENSE` and `NOTICE`. `<id>` is the manifest ID and the directory name; `heresia` is reserved for the host's own services. A pull request that changes another path or more than one extension is refused ([`extension-validate.yml`](../.github/workflows/extension-validate.yml)).
2. **Check.** The unprivileged package job uses `scripts/package-plugin.py --check` from a pinned main checkout: matching Cargo and manifest versions, formatting, Clippy, standalone nextest, then a locked WASM build. The fresh validation runner treats the artifact as data and previews it with `heresia plugin-install`. It does not accept terms, grant access or execute the guest.
3. **Approve.** A maintainer dispatches [`extension-approve.yml`](../.github/workflows/extension-approve.yml) from `main` with the extension ID and the exact reviewed commit on `extensions` and the package digest in the successful validation summary. A fresh runner rejects the rebuild before signing if its digest differs. The package is built again from that commit without signing authority; only then does the job in the `extension-publisher` environment (must be restricted to `main` and protected by a reviewer; verify this separately, see [development](development.md)) sign it with `cargo xtask store-approve` and create the release. The signing key is never in the build job and the submitted source never runs with it.
4. **Publish.** One immutable release per version, tagged `extension/<id>/v<version>`, with three assets: `<id>-<version>.tar.gz`, `approval.json` and `approval.sig`. The approval names the extension ID, version, display name and description, the archive's file name, SHA-256 and size, and the source commit that was reviewed.
5. **Install.** *Settings → Extensions* (or `heresia store`, `heresia store-refresh`, `heresia store-install <id>`): the application fetches through the separate `heresia-store-fetch` helper, verifies, then hands the package to the **same installer as a local one**. The person reads the LICENSE and NOTICE and accepts them (`store-install` shows the package digest and installs only with `--accept <digest>`). An extension starts with **every permission refused**, whatever its origin.

Nothing in the branch, the tag or a listing authorises anything: they say where to look. What is trusted is `approval.json`, signed with the store key.

## What the application checks

| Step | Rule |
|---|---|
| Discovery | One listing of the `extensions` branch names each `extension/<id>/heresia-plugin.toml` by its blob. The manifest's version names a release; a version without a release is not listed. At most 512 extensions, 16 assets per release. |
| Signature | Ed25519 over a context line (`heresia-extension-approval-v1`) and the approval bytes, checked **before** the approval is parsed. A signature made for an application release never verifies as an approval, and the reverse. There is no fallback key and no unsigned path. |
| Archive | Size and SHA-256 are checked against the signed approval before anything is unpacked. The unpacked package must say the same ID and version. A package that brings its own `.store` marker is refused. |
| Rollback | The highest approved version accepted for each extension is kept in `admissions.json`. An older approval, or another one for the same version, is not listed again. A damaged record is an error, never "nothing accepted yet". |
| Transport | The helper runs with an empty environment, only against the one fixed repository, never follows an API redirect and follows at most one HTTPS redirect for a release asset (to GitHub's asset hosts). Every reply has a byte cap; the helper is killed after 90 seconds. |
| Rate limit | When GitHub reports its limit, the end of that limit (at most an hour) is kept in the store's private directory: until then no store request leaves, also after a restart. |

The listing is cached locally and checked again from its original signed bytes each time it is restored. A failed refresh keeps the last valid listing.

## Boundaries

- **Approval says who reviewed which bytes. It does not make an extension harmless.** A WASM guest runs in the interpreter with memory, fuel and stack limits and is bound by the permissions the person grants; a native library or executable is not sandboxed.
- **Approval does not merge, install or grant permissions.** Installing from the store is the installer's flow: preview, LICENSE and NOTICE accepted, permissions refused until granted, each page of a plugin off until the person turns it on in Settings.
- **The store is optional.** The application starts and is complete without it; a package from outside the store is installed from a folder with the outside-store warning shown first.
- **Checks do not prove runtime behaviour.** An installer preview is not an installation. For a reviewed WASM package with hash and upload actions, use the isolated process-package scenario below.

## Before publication

A local package does not need a Store key. `heresia plugin-install <package> --review-in-app` stages a copy of the validated WASM directory under the selected profile, outside the installed extension directory. `heresia plugin-pending` lists outstanding decisions. The new window shows **Local package · Awaiting review · Not installed** in Settings → Extensions. If the owner was already running, use **Rescan extensions**; a previous build must be restarted first.

**Review and install…** opens the normal local warning, license and notice. Cancelling leaves the package available for another review. Only acceptance of those exact bytes installs a disabled extension with no grants. The pending copy is consumed, not the original package. A matching Store listing never certifies local bytes.

## The website and desktop

The **Store** navigation item opens the catalog. The **Extension API** guide remains available from that page. Public builds use clean addresses. Export the complete JSON from `heresia store-refresh` on a configured build and pass it to `./website.sh --stage-live NEW_DIRECTORY --catalog EXPORT.json`. A broken or partial export stops staging. Only display metadata is copied, never credentials or installation authority. Without an export the first-party preview is marked as a preview, with no install link.

A desktop link such as `heresia://store/example` selects the exact extension ID in Settings → Extensions. It never grants access, starts a download or accepts terms. A pending review has priority. The installed package and the Store listing occupy one row, but the listing never certifies a manually installed copy.

For a local process-action guest, run `heresia plugin-install PACKAGE` to read the license, notice, permissions and warning. After reviewing that digest for test use, `python3 scripts/runtime-smoke.py --binary target/debug/heresia --renderer vulkan --process-package PACKAGE --accept-test-package DIGEST` exercises the real worker in a disposable, offline Linux desktop. It refuses both challenges and removes only the test installation. No online provider or personal profile is involved.

## Maintainer setup

Generate the signing key with `cargo xtask store-keygen --out <new-path>` (it prints only the public key), commit that public key as `STORE_PUBLIC_KEY`, and put the private key (PKCS#8, base64) only in the `extension-publisher` environment as `HERESIA_STORE_SIGNING_KEY`. Setting the key is a deliberate source change; until it exists the store refuses everything. The same pattern, with its own keys and environments, signs application releases ([development](development.md), publisher setup).

## Trying the store without publishing anything

`./store-demo.sh` (Linux) builds the application with the `store-demo` feature, signs a test package with a throw-away key and serves it to a real application instance with a fresh data root: signature, digest, installation, listing and removal are the normal implementation, only the transport is in memory. It does not touch the real store key, contact GitHub or use a personal profile. Try *Settings → Extensions*, review the store package, install it, then remove it.

## Not done here

This store is a smaller design than a catalogue with a separate approval record per platform. Not implemented: a measured resource-impact comparison between versions, a verified-account `ownership.json`, a `submission.toml` build recipe, per-platform archives (the store carries one WASM package per version), and pruning of old releases. An extension is a Cargo project that `scripts/package-plugin.py` builds; there is no other recipe format.
