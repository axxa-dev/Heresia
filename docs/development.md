# Development and verification

Heresia is a development prerelease. The application and every extension stay at version 0.1.0; a build is identified by its commit and artifact digest.

## Prerequisites

- Rust from `rust-toolchain.toml` (1.96.1 with `rustfmt`, `clippy` and the `wasm32-unknown-unknown` target). `rustup` installs it on first use.
- Linux: install the Fontconfig and FreeType headers, OpenGL/EGL, Wayland, X11 and xkbcommon development packages. On Ubuntu, see [the exact build dependencies](../scripts/install-linux-deps.sh).
- Windows: Visual Studio C++ build tools, Windows SDK and Git Bash. macOS: Xcode Command Line Tools.
- Python 3.12 or newer for the scripts; no third-party Python packages.
- For the strict gate: `cargo install cargo-audit cargo-deny cargo-nextest --locked`.
- For native interface checks on Linux: `gamescope`, `bwrap`, `xdotool`, `gamescopectl` and ImageMagick (`identify` or `magick`). They run the application in a private headless compositor and PID namespace; nothing touches the user session. The notification panel check (`--notices`) also needs `yad`, `xwininfo` and `xprop`; the detached graphs check (`--graphs`) needs `xwininfo`, `xvfb-run` and ImageMagick `import`.

## Languages

English is written in the code, as whole sentences, and is the only language inside the application. Every other one is a gettext file by the English text, fetched from the branch `languages` of this repository (`languages/<version>/`: `languages.json` and one `.po` per language) or added by the person in Settings.

| Where | How |
| --- | --- |
| The window | `t!("Open {name}", name = file)`, `t!("{count} process", "{count} processes", count = found)` |
| A table, a constant, or a crate that knows no window | `title!("Base speed")` where it stands, `tr(text)` where it is shown |

`cargo xtask languages` gathers the sentences into `languages/messages.pot` and brings the files in `languages/<version>/` and the offer beside them up to date; that folder is a copy of the one on the branch and is not tracked here. `cargo xtask check-languages`, a part of the gate, says when that was forgotten and when a translation does not fit. `cargo test -p heresia-ui forgotten -- --ignored --nocapture` prints the words on the pages that no file can translate. The reading, keeping and gathering is `vendor/axxa-languages`, which our other applications have too; when it is asked is `heresia-app/src/languages.rs`, and it is fetched by `heresia-store-fetch`.

## Entry points

| Command | What it does | What it never does |
|---|---|---|
| `./check.sh` (`cargo xtask gate`) | fmt → metadata → clippy → test (nextest, then the documentation tests) → audit; stops at the first FAIL and prints PASS/WARN/FAIL/INCONCLUSIVE per step. `check` is not part of it: clippy compiles the same crates and targets | fix code, skip a missing tool |
| `./check.sh <task>` | one of `fmt`, `metadata`, `check`, `clippy`, `test`, `docs`, `audit`, `bench` | |
| `bash build.sh desktop` | builds optimized desktop programs for Linux, Windows or macOS and prints their paths: launcher, UI, three plugin workers, Store helper, plus Linux diagnostics or the Windows sign-in helper on their respective platform | install, sign, publish |
| `python3 scripts/stage-macos.py --programs target/release --out target/macos-stage` | produces an ad hoc–signed and locally verified `Heresia.app` with all six macOS desktop programs, the icon, license and notices | install, sign with a distribution identity, notarize |
| `./dev.sh desktop` | builds the seven Linux desktop programs in debug mode on the host | stage or install |
| `./dev.sh desktop --out NEW_DIRECTORY` | builds and stages the optimized Linux desktop programs and icon, matching the Peersus development CLI | install or replace an existing stage |
| `./dev.sh deploy <target>… [--dry-run] [--stage DIR] [--restart]` | builds once, then installs and verifies on the owner's desktops, which `~/.config/dev/targets.toml` names; `--stage` takes a staged build instead, `--dry-run` changes nothing on them | end or restart a running instance, unless `--restart` is given |
| `python3 scripts/package-plugin.py <plugin-dir> [--out DIR] [--check]` | optionally runs guest checks, builds an extension for `wasm32-unknown-unknown` and stages `<id>/` with the manifest, module, `LICENSE` and `NOTICE` | install it |

Development builds run directly on the host. For deployment to a desktop with an older glibc, stage the build on a host whose C library is no newer than the target's and reuse that stage.

`metadata` runs every `scripts/test-*.py` (stdlib `unittest`, synthetic fixtures, no external network or display; website tests use loopback) and `scripts/gen-docs.py --check`. `.github/CHANGELOG.md` has a generated region: edit `docs/changes.json`, then run `python3 scripts/gen-docs.py`.

The contributor contract is `cargo fmt --all` followed by `./check.sh`. Linux runs the full gate. Windows and macOS run nextest and doctests, with desktop build and app-bundle staging on macOS. Manual CI dispatch defaults to quality checks, not a benchmark. A workflow file is not evidence that a hosted run passed.

### Hosted checks and artifacts

| Workflow | What it covers | What it cannot establish |
|---|---|---|
| Quality gates | Native build and test jobs, locked Nix package and shell evaluation, and a manually requested CPU-budget report. Only trusted `main` runs save the Rust cache. | No native GPU or compositor measurement on hosted runners. Use the workstation benchmark for a baseline/candidate desktop comparison. |
| Release build / Release deployment | On dispatch, the first builds and signs one build number and publishes nothing; the second publishes a finished build as a GitHub release and builds nothing. | A failed platform is repeated alone; files are kept 14 days. |
| Security audit | Strict checks of the lockfile; manual and scheduled runs also resolve a fresh lockfile in a disposable checkout and audit it separately. | Does not change dependencies in the repository or waive advisory findings. |
| Dependency roll into dev | On Mondays, or by hand, folds the open Dependabot pull requests into one commit on `dev`, in the name given by the repository variables `DEV_COMMIT_NAME` and `DEV_COMMIT_EMAIL`, and starts the quality gates there. One that does not apply cleanly is left out and named. | Does not reach `main`, tag or publish; `dev` is not a copy of `main` as it is today. |
| Generated documentation | Tests the generator, uploads the regenerated changelog and fails if the committed region is stale. | Does not commit its output. |
| Desktop artifact preparation | Linux staging, Windows executables and MSIX, and an ad hoc macOS bundle on dispatch. | No Store submission, installation or public release. |
| Website preview artifact | Validates the claims, fetches a verified catalog when configured, stages the site and verifies the bundled map against the checked-out source. | Does not deploy or prove that an external site serves these files. |
| CodeFlow card / Architecture map data | Each push to `main` redraws the card and the map. Each publisher replaces a single snapshot on its own generated branch, `codeflow-card` or `architecture-map`. | Neither is a correctness, security or performance verdict. |
| Dependency news | New workspace releases, including prereleases, and newer upstream versions of vendored dependencies; job summary and artifact only. | Does not open issues, combine pull requests or modify dependency declarations. |
| Validate / Approve an extension | A credentials-free build produces a WASM package, checked against an exact SDK revision on a fresh runner. Manual approval signs only the exact reviewed extension. | No reviewer-bot or PR label automation and no hosted extension performance comparison. |

Linux linting and documentation, desktop packaging and web staging use the runner selector in `scripts/ci-runner.py`. The default-branch ledger counts normalized Blacksmith minutes and queued jobs. Missing, stale, unhealthy or exhausted ledgers fall back to GitHub-hosted Ubuntu. Fork checks do not select a private runner. The repository budget is a share of the organization's allowance, not a separate subscription. Run **Runner budget** before the first heavy job. The full Linux test suite runs on a GitHub-hosted VM because the Blacksmith environment refused the crash-capture trace. Windows and macOS use native GitHub runners.

## Website and architecture map

`./website.sh` opens a loopback preview with clean page addresses, including **Store** and **Architecture**; `./website.sh --stage-live <new-directory> [--catalog VERIFIED_JSON]` prepares production-shaped static files but does not deploy. `python3 site/build.py --claims` checks the site's evidence and `python3 site/check.py <directory>` validates the built pages, links and scripts.

The map generator reads the Cargo workspace and reviewed source anchors, not local extensions or runtime data. Run `python3 scripts/gen-architecture-map.py --data-only <new-directory>` to produce `map.json` and `--check-data <directory>/map.json` to verify its exact bytes against this checkout. The **Architecture map data** workflow validates `map.json` against `main` and publishes that file alone to `architecture-map`. The site bundles a copy and can check for a newer public snapshot on request.

## Artifacts

Cargo writes to the standard `target/`. Do not point `CARGO_TARGET_DIR` at a RAM-backed `/tmp`; set `TMPDIR` to a directory on disk for large builds. The desktop launcher `heresia` starts the adjacent `heresia-ui` for the window; CLI commands such as `snapshot` and `plugins` do not load the graphics toolkit. The three workers (`heresia-wasm-host`, `heresia-wasm-canvas-host`, `heresia-native-host`) and the read-only download helper (`heresia-store-fetch`) sit beside the launcher, as does `heresia-open-key` on Windows.

`heresia-core` is a Rust library, not an executable. In a live desktop session the adjacent `heresia` executable runs the monitor and sends snapshots to `heresia-ui` over a private inherited connection. The window renders those snapshots; it never starts its own collector. The adjacent helper executables are separate programs and run only for their corresponding jobs.

Open Heresia while it is not running: on GNOME, Settings → Binds writes one custom keybinding that runs the launcher; when another custom shortcut already holds the key, Settings offers to give it to Heresia and gives it back when Heresia's entry is removed (keys of the desktop itself are never taken). On Windows, Ctrl+Shift+Esc opens Task Manager and no program can register it; Settings offers Replace Task Manager, which, after administrator approval, sets `heresia-open-key --task-manager` as the `Debugger` of `taskmgr.exe` under `Image File Execution Options` (machine-wide, as Process Explorer does). Windows then starts the helper instead of Task Manager and the helper opens Heresia for whoever pressed the key; giving the key back removes only Heresia's own entry. For another Open Heresia key, Settings adds one value to the user's `Run` key that starts `heresia-open-key` at sign-in; it holds that key with `RegisterHotKey` and raises or starts the window. On macOS, launch the staged bundle through Finder or `open`; GNOME and Windows sign-in shortcuts do not apply.

Identify window and Kill window on GNOME: a Wayland GNOME Shell tells no program whose window was pressed, so Settings → Binds offers the window picker, a GNOME Shell extension Heresia carries (`packaging/linux/gnome-shell/heresia-window-target@DarkPhilosophy.github.io/`). Add writes its two files under `$XDG_DATA_HOME/gnome-shell/extensions/` and lists it in `org.gnome.shell enabled-extensions` (and takes it off `disabled-extensions`); Remove undoes exactly that. GNOME reads its extension directories when a session starts, so it works after signing out and in again; until then the two commands open Settings on this card and say so, unless another extension of the person's says which window has the keyboard (`org.gnome.shell.extensions.FocusedWindow`): then a press on any window names it at once, without a mark on it. On a GNOME Shell release its `metadata.json` does not name (now only 51) they reach X11 applications only. Inside Flatpak the card only says so: the sandbox has neither that directory nor the desktop's settings. Any program of the session can ask the picker; what it gets is the process and title of the window the person then presses, or the place of its own window.

`./dev.sh deploy` goes through `scripts/devices.py`, the same file in all the owner's projects, copied from their common source; what is particular to Heresia is in `dev.toml`. A computer is sent nothing that does not fit its processor and C library, every file is verified before the first one is replaced, and the version before comes back when the new one does not start. Programs live in `~/.local/lib/heresia`, with `~/.local/bin/heresia` as the launcher. The desktop entry `dev.axxa.Heresia.desktop`, its themed icon `dev.axxa.Heresia.svg` and its window class share the same application ID. The entry passes `%u`, as Heresia opens `heresia:` links. The graphics card chosen in an entry that is there stays chosen, and a file that a later version no longer has is taken away. The desktop is notified; existing windows keep their files until restarted.

For a local Windows development install, keep all seven `.exe` files in one directory. Register per-user Desktop and Start → All apps shortcuts to `heresia-ui.exe` for a window without a console; run `heresia.exe` from a shell for CLI output. On a virtual machine without a supported graphics driver, set `--renderer software` on the VM shortcuts only. Use a separate `--config <test-settings.toml>` for a disposable test profile; this does not change the release default.

The list of installed applications comes from the uninstall keys of the registry (`HKLM` in both views and `HKCU`) and from the packages of this person (`installed/windows.rs`). An entry that hides itself, or that updates another program, is left out, as Windows leaves it out. Nothing there is removed by Heresia: App info opens the Installed apps page of Windows. Running processes are not joined to installed applications there yet, so the page does not say which of them run.

For a local macOS development install, copy the verified `Heresia.app` directly into Applications, not inside a versioned subfolder. To launch normally from Finder on a VM without Metal, set `renderer = "software"` explicitly in that VM user's Heresia settings. For automated replay with separate preferences and plugin discovery, create a disposable home and use `open -n -a "$bundle" --env "HOME=$test_home" --args --config "$test_home/settings.toml" --renderer software`. This leaves the default Metal renderer fail-closed. An ad hoc signature is not a distribution signature or notarization.

### The Windows MSIX

Run **Windows programs** on the default branch with an increasing build number from 1 to 65535, or use **Desktop artifact preparation**. The seven Windows programs are packaged with the project's icon assets, LICENSE and NOTICE. The **windows-msix** artifact contains `heresia.msix`. Extract the artifact and upload the MSIX itself to Partner Center, not the portable archive or the Actions ZIP.

The repository variables `MSIX_IDENTITY`, `MSIX_PUBLISHER` and `MSIX_PUBLISHER_DISPLAY` correspond to Package/Identity/Name, Package/Identity/Publisher and Package/Properties/PublisherDisplayName under Product identity. The package uses version `0.1.<build>.0`, launches the UI and exposes the command line as an execution alias. The SDK packs and unpacks it and the job compares file digests. The [Microsoft Store signs the submission](https://learn.microsoft.com/en-us/windows/msix/package/sign-msix-package-guide); this unsigned archive is not a sideloading installer. A local `-TestPackage` build is for packaging checks only and must not be submitted. Packaging is not Store certification.

## Android

`cargo xtask android [--local|--trial|--release|--play] [arm64-v8a|x86_64]` builds `heresia-android` and the programs beside it with `cargo ndk`, stages them in `target/android` and lets Gradle pack them. It needs the NDK (`ANDROID_NDK_HOME`), the SDK and a JDK. Android 11 is the oldest it runs on.

- Without an option it is built quickly; `--local` is as published, with the key of this computer; `--release` has no key, which whoever publishes it has.
- `--play` is the bundle for Google Play, without a key: the release build signs it with the upload key when its `google_play` is asked for. What the store shows is in `fastlane/metadata/android`.
- `--trial` is another application, `ro.heresia.trial`, beside the one the owner of a phone uses. Try on a phone with that one.

Android shows an application only its own processes. For the others the person presses **Allow**, and `heresia-sampler` is started with the shell's rights by Athena, or by Shizuku where Athena is not there or was refused. Without either the window says that it shows only itself. While the window is not on the screen nothing is sampled.

Checked on a phone with Android 16: the pages, the devices and their graphs, Settings, the menu of a held row, the way back, the keyboard, and that the application rests while it is not shown. Its owner's rights were not asked for there.

Checked on an emulator with Android 11, once with Athena and once with Shizuku: asking, refusing and allowing, every process with its name and icon, stopping an application, a permission that runs out, and the service ending and starting again. What the shell may read differs between the two: Android 16 keeps `/sys/class/net/*/statistics` from it, which Android 11 does not.

The list of installed applications comes from the package manager through the activity (`Installed.java`). Sizes and actions need the rights of the shell: the helper runs `pm`, and for what only Java offers `Storage.java` with `app_process`, out of the same package. A saved package goes to `Download/Heresia`, as `.apk`, or as `.apks` where it is in pieces.

An emulator needs the `x86_64` package. Under SELinux it ends with a segmentation fault after half a minute unless it is started with `TCMALLOC_SKIP_SBRK=1 GLIBC_TUNABLES=glibc.malloc.mmap_threshold=65536`.

## Profile data

The default profile lives in Heresia's data directory, by the same rule as Peersus's: `$XDG_DATA_HOME/heresia`, defaulting to `~/.local/share/heresia` (macOS too), and `%LOCALAPPDATA%\heresia` on Windows. Its `settings.toml`, installed extensions (`plugins`), their private data (`extension-data`), the extension Store catalog and admission state (`store`), the recorded history (`history`: one `YYYY-MM-DD.hist` file a day and three lock files) and diagnostics sit directly in that directory; nothing goes to `~/.config`. An explicit `--config settings.toml` puts those directories beside the file. With another filename, profile data goes in a sibling directory whose name ends in `.profile` (for example `test.toml.profile`). The executable updater keeps its user-wide lock and version floor in `update` of the data directory: changing profiles must not allow a rollback of the shared executables.

The default profile has this one location. An earlier location (such as `~/.config/heresia` or `~/.local/share/heresia/profile`) is neither read nor changed, and it never stops the program from starting; there is no migration step.

At desktop startup, unusable settings are preserved beside the original file as `settings.toml.unusable-N` before a valid document replaces them. Valid preferences in a readable document are retained, and an unsupported newer settings version or a failed backup leaves the file untouched. Read-only CLI commands do not repair profiles.

## Extensions

Extensions are separate programs and are not part of the application build.

1. Copy `templates/hello-guest/` to `plugins/<id>/`, set the ID in `heresia-plugin.toml` and the package name in `Cargo.toml`. Each extension is its own Cargo project with its own `[workspace]` and lockfile.
2. Declare everything the extension needs in the manifest: placements, settings (with `secret = true` for credentials), host services in `[[imports]]` from provider `heresia`, `[network] origins` for HTTPS, and per-page `[workspace_options]`. See the [API reference](api/README.md).
3. `python3 scripts/package-plugin.py plugins/<id> --check` runs standalone formatting, Clippy and nextest, then builds and stages the WASM package. This standalone workspace is not part of `cargo nextest run --workspace` at the application root.
4. `heresia plugin-install <dir> --review-in-app` saves a private WASM copy for review in **Settings → Extensions → Review and install…**. `heresia plugin-pending` lists these copies. This does not install, grant access, or accept the outside-Store risk. You can also use **Install local extension…** or `heresia plugin-install <dir>` (preview, then `--accept <digest> --accept-outside-store-risk` only after reading the terms). Installing grants nothing.
5. **Review permissions** on the plugin card, switch on what it needs (each switch is saved at once), then **Enable**. Each page appears only after its own Settings switch is turned on.

`plugins/` is ignored by git. Extension sources will be tracked on the `extensions` branch (`extension/<name>/`), submitted as `submission/<id>-<date>` pull requests, only when the owner asks for it; until then a local `plugins/` copy is the only copy of an extension's source.

An extension's lockfile also locks what `heresia-api` depends on. When one of those requirements moves in the workspace (`toml` 0.8 to 1.2 did), `scripts/package-plugin.py` refuses the extension with Cargo's `--locked` error until `cargo update` is run in `templates/hello-guest/` and in each `plugins/<id>/`.

## Signed distribution

The runtime reads **public** catalog and release data through `heresia-store-fetch`, without GitHub credentials. Builds with no pinned public key say that the Store or application updates are not set up. The initial development build does not publish or trust any catalog or release.

- **Extensions:** `extension/<id>/heresia-plugin.toml` on the `extensions` branch identifies a candidate. The `extension/<id>/v<version>` release must carry its signed `approval.json`, `approval.sig`, and the exact WASM archive it approves. `heresia store` reads the verified cache; `heresia store-refresh` updates it; `heresia store-install <id>` presents the license, notice and digest. Accepting installs no grants. To replace an older installation using the CLI, close its profile owner and also supply `--replace <installed-digest>`.
- **Application:** signed `v<version>-<channel>.<build>` releases offer a Linux user-installation archive. Each executable is checked against its signed digest. The same release carries an AppImage, a Windows archive, the Microsoft Store MSIX (unsigned; the Store signs what it accepts) and experimental, ad hoc signed macOS zips; these are outside the signed update list and carry GitHub build provenance (`gh attestation verify FILE --repo axxa-dev/Heresia`). `scripts/package-flatpak.py` builds a Flatpak bundle, attached only on request: inside the sandbox Heresia sees only the sandbox's own processes until the sampling owner runs on the host. Preferences, cache, extensions and license decisions stay outside the program folder. Check manually with `heresia update-check`, apply with `heresia update-install`, or use Settings → About. Automatic installation and automatic restart are off by default. Windows, Flatpak and AppImage do not use in-app replacement.
- **Publisher setup:** generate separate keys with `cargo xtask store-keygen --out <new-path>` and `cargo xtask update-keygen --out <new-path>` (one for each channel used). Pin only their **public** keys in `crates/heresia-app/src/store/trust.rs`. Restrict GitHub environments `extension-publisher` and `application-publisher-<channel>` to `main` and require a maintainer reviewer. Each environment must hold only its own PKCS#8 signing key, base64-encoded, under the secret name used by the workflow. No key is needed for submission validation; guest builds do not run in the signing job.
- **Release attribution:** restrict `application-release-publication` to `main` and require the maintainer's approval. Set the repository variable `RELEASE_PUBLISH_LOGIN` to the authorized publishing account, not the organization name. In that environment only, set `RELEASE_PUBLISH_TOKEN` to the release owner's fine-grained personal access token for this repository with **Contents: read and write**. This is not a signing key. The publication job does not check out or run source code; it verifies the authenticated account and the draft's author before making the release public. A missing or wrong token stops publication; there is no workflow-token fallback. If publishing fails after creating a draft, inspect that draft before retrying; never overwrite an existing release to recover.
- **Publication:** submission validation builds but never publishes. After reviewing and merging a submission, a maintainer dispatches **Approve and publish an extension** with that exact commit, ID and package digest from the successful validation summary. A different rebuild must not be signed; repeat validation and review. **Release build** takes the channel and a build number greater than every tagged build, and signs the Linux archive compiled by that run. **Release deployment** then publishes that build when **GitHub release** is ticked. Local `cargo xtask store-approve` and `cargo xtask update-sign` prepare signed files only; they neither push nor publish.

## Diagnostics and running with no window

Every program starts the shared diagnostics once (`diagnostics::log::init`): `tracing` events with fixed fields, written off the emitting thread to standard error through a bounded queue (a full queue drops records and counts them), never to a listener or over the network. Output is warnings and errors; `HERESIA_LOG=heresia_app::desktop=debug` adds first-party targets (dependencies stay at warnings even at `trace`), a value that does not parse falls back to the defaults with a fixed warning that does not echo it, and debug builds also show the `heresia::dev` events (`dev_trace!`, compiled out of release builds). Fields are reviewed where they are emitted: reason codes, counts and local state, never credentials, process or extension text or file contents. Use these events, not ad hoc prints, to find out what the owner is doing.

`heresia owner --serve` keeps the owner running with no window and lets windows attach to it one at a time. On Linux the connection is a socket private to the user, named by the profile and checked against the peer's user ID (`plugin_ipc`). On Windows and macOS it is a loopback port the owner picks: a window finds the port and a random secret in a file named by the profile in the person's own data folder (`owner/<hash>.endpoint`, never beside the settings, removed when the owner ends) and must show the secret before the owner sends it anything; on Windows the owner also takes the port exclusively (`owner_endpoint`). `--service` is how the system starts it with the session. Settings → Monitoring → Running in the background, and Start recording when you sign in for the recorder, write what does that for the person's own session and never install anything system-wide (`session_service`): a systemd user unit (`heresia-owner.service`) on Linux, a launch agent in `~/Library/LaunchAgents` on macOS, a value in the user's `Run` key on Windows. The `Run` value starts the window program, which has no console and starts the headless owner next to it, so that no console window opens. Closing the window detaches; the owner ends with it unless the system started it or the setting `keep_running` is on. While no window is attached it samples every 5 seconds and writes the history as the setting asks; extensions run only while a window is attached. The Windows and macOS halves are compiled for both targets and their endpoint, command lines and property list are tested on Linux; neither has run on its system.

## Native verification

```sh
python3 scripts/runtime-smoke.py --binary target/debug/heresia --renderer vulkan --capture
python3 scripts/runtime-smoke.py --binary target/debug/heresia --renderer vulkan --views
python3 scripts/runtime-smoke.py --binary target/debug/heresia --renderer vulkan --reference
python3 scripts/runtime-smoke.py --binary target/debug/heresia --renderer vulkan --containers
python3 scripts/runtime-smoke.py --binary target/debug/heresia --renderer vulkan --extensions
python3 scripts/runtime-smoke.py --binary target/debug/heresia --renderer vulkan --notices
python3 scripts/runtime-smoke.py --binary target/debug/heresia --renderer vulkan --graphs
python3 scripts/runtime-smoke.py --binary target/debug/heresia --renderer vulkan --history
python3 scripts/runtime-smoke.py --binary target/debug/heresia --renderer vulkan --demo
python3 scripts/api-probe-ui.py [--lifecycle] <stage>/heresia [<package-dir>/test [<capture-dir>]]
python3 scripts/gnome-picker-check.py
```

The Linux smoke driver accepts `vulkan`, `opengl` or `software`; the macOS application accepts `metal` (its default) or `software`. A renderer named by `--renderer` is required and fails closed: with only a software device (for example `VK_ICD_FILENAMES` pointing at lavapipe, or `LIBGL_ALWAYS_SOFTWARE=1` for OpenGL) no hardware frame is drawn and startup reports the error. The first frames come from the processor on every system, so the window may be there for a moment before it. `--containers` drives a private engine fixture (`scripts/container_engine_fixture.py`), never real workloads. `--notices` posts notifications that reach outside from a disposable extension, puts a plain dialog (`yad`) in front of the window, and checks the panel as an X window (`xwininfo`, `xprop`): where it stands, that it leaves with the announcement, that its close button removes the notification and that a press brings the window forward. `--history` runs the window with recording in the background switched on, shows five minutes on the Performance page and drags a time across the plot, and checks that the window ends on the Apps page listing the processes recorded then; that a recorder with no window then records for the same profile; that a second window takes the record over and one recorder is left after it; and that `heresia history` reads back one day written by all three, in a folder only its owner can read. `--graphs` starts with two pinned graphs and two graphed columns, drags a tile from the graph bar onto the page and checks that it is saved as a widget attached to the window with no program of its own, then makes it a window of the desktop's own by its button and checks that a second program shows it in an unmanaged window that leaves with the main window; what is done inside such a widget (a press, its cross, a card moved in its stack, a card pulled out of it and the widget moved by its grip, a new widget that starts clear of another, the widget carried over another and the button that attaches it) is tried on a plain X server of its own (`xvfb-run`), because the private compositor hands the pointer only to the window in front.

## Performance

`cargo xtask bench` measures CPU-only Xen scene composition and process projection against `scripts/perf-baseline.json`; a noisy or loaded machine gives INCONCLUSIVE, not a regression. `python3 scripts/desktop-benchmark.py --binary <release-binary>` measures the native desktop (CPU, RSS/PSS per role, first present and replay) in an isolated session. Neither measures scanout or input latency. Compare only the same build profile and conditions.

## Vendored crates

Each directory under `vendor/` replaces a published crate through `[patch.crates-io]` and keeps a `PATCHES.md` with the upstream baseline revision, each change and why, how to test it, and when to remove it. The Linux keyring store there is a port to `secret-service` 6 and goes when its upstream publishes a release on zbus 6.

`sysinfo` and `wasmi` are pinned to an exact version on purpose: raise the pin together with the code that reads them.
