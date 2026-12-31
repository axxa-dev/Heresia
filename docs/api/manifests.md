# Extension manifests

Source: [`api.rs`](../../crates/heresia-api/src/api.rs), [`service_bus.rs`](../../crates/heresia-api/src/service_bus.rs), [`plugin_host.rs`](../../crates/heresia-app/src/plugin_host.rs), [`plugin_cli.rs`](../../crates/heresia-app/src/plugin_cli.rs), and the [desktop install agreement](../../crates/heresia-ui/src/window/catalog/agreement.rs).

## Top-level fields

`heresia-plugin.toml` is UTF-8 TOML, limited to 256 KiB. Unknown fields are refused. The manifest version is independent of the [execution ABI](module-abi.md) and service versions.

| Field | Contract |
| --- | --- |
| `api_version` | Required; exactly `2`. |
| `id` | Required; installed package ID. `heresia` is reserved, regardless of ASCII case. |
| `name` | Required display label. |
| `version` | Required plugin version: three decimal components of 1–9 digits each (`major.minor.patch`), not general SemVer. |
| `platforms` | Optional; omission means unrestricted. Otherwise 1–32 names, each 1–32 ASCII lowercase letters, digits, or underscores. Admission requires a literal match to `std::env::consts::OS`. |
| `min_heresia_version` | Optional minimum host SemVer, not a range. Compares precedence including prereleases, ignoring build metadata. |
| `description` | Display text, at most 1024 bytes; defaults to empty. |
| `capabilities` | Requested permission IDs; defaults to empty. |
| `reasons` | Optional table from a requested permission ID to why it is needed: one line, at most 240 bytes. Shown as the author's words beside Heresia's own description of the permission, never instead of it. A reason for a permission that is not requested refuses the manifest. |
| `process_demand` | Optional boolean, default `false`. Also deliver `process-demand` events (the rows the user can see; see the [event table](module-abi.md)). Requires `process-data`; otherwise the manifest is refused. Omitted from serialized manifests when `false`, so existing packages are unchanged. |
| `network` | `[network]` with `origins`; required exactly when `network` is requested. Use 1–8 distinct exact HTTPS origins, without paths, queries, fragments, credentials, wildcard hosts, or IP literals. Origins are normalized before comparison. The declared authority is at most 260 bytes, the domain 253 and each label 63; an explicit port is decimal and in `1..=65535`. |
| `imports`, `exports` | Optional versioned service route declarations; default to empty. See [service declarations](host-services.md#route-declarations). |
| `actions` | `[[actions]]` entries; default empty. Each has an `id`, `label`, optional `confirm` prompt (ask each time), and `destructive` (default `false`; destructive styling and not the default button). |
| `actions[].executable` | An action may declare `executable = "hash"` or `executable = "upload"` for a running process. Both require `confirm`, `process-data` and `executable-read`. Hash requires `files.sha256`; only upload with `http.request` and `network` may authorize one upload. |
| `search_commands` | `[[search_commands]]` entries with `alias`, declared `action`, and optional `effect = "sparkle"`; default empty. |
| `settings` | `[[settings]]` entries with `key`, `label`, `kind`, optional `default`, and `help` (defaults to empty, at most 1024 bytes). |
| `workspace_options` | Table from workspace item ID to its own default-off toggle key; default empty. At most 64 entries, and requires `workspace`. |
| `items` | `[[items]]` templates available when enabled, subject to grants and page choices; default empty. IDs are unique; at most 64 items per plugin, also enforced for runtime contributions. |
| `service` | Required entry point; see [execution](#execution). |

IDs are 1–96 ASCII bytes, use letters, digits, `.`, `_`, or `-`, and do not begin with `.`. Action IDs and setting keys are unique within their lists. Labels (including action confirmation text) are nonblank, at most 256 bytes and contain no control characters. Other bounded display text allows tab and LF but no other control characters.

## Permissions

These are the host-authored labels and prompts (`Capability::prompt`); a package cannot substitute its own permission text.

| ID | Label | Prompt |
| --- | --- | --- |
| `workspace` | Workspace | Add a page to the main navigation. |
| `hosted-page` | Page lifecycle | Receive events for this extension's open pages and panels. |
| `canvas` | Hosted canvas | Draw and receive local activation in this extension's own pages and panels. |
| `side-panel` | Side panels | Add panels and receive their placement in the window. |
| `attached-window` | Attached windows | Offer small windows attached to the sides of the Heresia window, and receive where they stand. |
| `process-column` | Process columns | Add columns and populate their cells. |
| `application-tag` | Application tags | Read active application names and IDs and add labels beside their names. |
| `process-menu` | Process menu | Add actions that receive the targeted process, including its executable path. |
| `inspector-tab` | Process inspector | Add an inspector tab and receive the selected process, including its executable path. |
| `status` | Status bar | Add information and actions to the status bar. |
| `settings-section` | Settings | Add a section to this plugin's settings. |
| `notifications` | Notifications | Show notifications in the window and, when asked for, on the desktop while the window is not in front. |
| `device-card` | Device cards | Add a selectable card and its details to Performance. |
| `process-data` | Process inventory | Read the process count and changes to process IDs, names, start times and executable paths. |
| `app-control` | Control application | Override built-in UI, change panel layouts and invoke host commands. |
| `service-bridge` | Extension services | Exchange messages only with named extensions on approved service routes. |
| `search-commands` | Search commands | Handle registered commands submitted in Search, without receiving other search text. |
| `network` | Network | Send HTTPS requests to the origins this extension declares. |
| `executable-read` | Executable contents | Read and hash executables of processes this extension receives. |
| `storage` | Private storage | Keep this extension's own data between runs. |
| `history` | Recorded history | Read the recorded measurements of this computer's devices over time, not its processes. |

Effective grants are the intersection of the saved grants and requested permissions. Each placement needs its matching grant. Grants limit host mediation, not OS rights.

Declare `service-bridge` for imports from other extensions and for exports. Imports from `heresia` require only the relevant [method capabilities](host-services.md#host-methods); the clock methods need no capability. The exact host import is required even when no grant is needed.

A notification is an entry in the application's own list, which the person removes; the `notifications` capability lets an extension post entries ([`notify`](module-abi.md)) and ask that one is also announced on the desktop while the window is not in front (`reach`), but not choose how or where it is drawn.

## Settings and actions

| `kind.type` | Additional fields and valid values |
| --- | --- |
| `toggle` | Boolean. |
| `text` | `secret` defaults to `false`; `max_length` defaults to 256 and must be in `1..=65536` Unicode scalar values. Control characters are refused. |
| `number` | Required finite `min`, `max` with `min <= max`; finite values in that inclusive interval. |
| `choice` | Required list of 1–64 valid labels; values must match an option exactly. |

An omitted `default` is null; a supplied default must be valid for the kind. Secret text may only omit the default or declare `default = ""`. The [OS credential store](../../crates/heresia-app/src/secrets.rs) stores secret values (Secret Service on Linux, Credential Manager on Windows). The host sends only a presence boolean in `start` and `settings`; enter user credentials in native Settings. An empty secret value clears the entry. See [secret bindings](host-services.md#httprequest).

Native Settings refreshes an untouched ordinary text field when a committed value changes, for example after a guest or CLI update. While the field is open, an external update does not replace unsaved edits. Secret text fields never preload a saved value. Text fields use the available width, and choice buttons wrap to additional rows as needed.

A workspace is published only with the `workspace` grant and a native Settings choice for the corresponding toggle, for example `[workspace_options]` followed by `main = "show_main"`. The referenced toggle must omit its default or set it to `false`. CLI `set`, generic `call`, and guest `set-setting` cannot change the choice. Turning it off withdraws the workspace and retires its mount. A page may be published dynamically, but a page with canvases must match the ordered canvas IDs of its manifest workspace template and also needs `hosted-page` and `canvas`. A side panel and an attached window need no toggle of their own, since neither is shown until the person chooses it (in the menu of a navigation tab), but one that holds a canvas needs the same two grants. See [`workspace_allowed`](../../crates/heresia-plugins/src/host.rs).

Native Search accepts an exact submitted alias with the `search-commands` grant. A manifest may declare up to 32 aliases of 1–32 ASCII bytes: a letter or digit followed by letters, digits, `-`, or `_`. Uniqueness and matching ignore ASCII case; matching trims surrounding whitespace. Ambiguity between running extensions invokes neither. The guest receives the declared action without a target or any search query. A destructive Search action must have `confirm`. A refused confirmation does not trigger the optional host-rendered effect. See the [Search action dispatcher](../../crates/heresia-ui/src/app/plugin_view.rs).

## Items and elements

An item has `id`, `placement`, `title`, `elements` (default empty), `order` (signed integer, default zero, lower first), optional `side` (an [attachment](layout.md): `left` or `right` for a side panel, which the host reports back; `overlay` is refused for an extension's panel), `views` (default empty meaning all for side panels and status), and optional `width` (40–600 logical points, preferred process-column width). An attached window has a `width` (120–480) and a `height` (60–480), both needed, and an optional `attach = { side, offset }`: the side of the window it first stands against (`top`, `bottom`, `left` or `right`) and how far along it, in points; it has neither `side` nor `views`. At most 32 views per item: `performance`, `apps`, `services`, `containers`, or `plugin:<id>/<item>`.

| Placement | Host surface |
| --- | --- |
| `workspace` | Main navigation tab (`plugin:<id>/<item>`), subject to page choice. |
| `side-panel` | View edge; actual placements are reported by `panel`. |
| `attached-window` | A window of its own size outside the Heresia window, against one of its sides ([Attached windows](layout.md#attached-windows)); where it stands is reported by `attached-window`. |
| `device-card` | Selectable device card with details in Performance. |
| `process-column` | Process table heading; values supplied by `set-cells`. |
| `process-menu` | Process context menu; buttons target the relevant process. |
| `inspector-tab` | Process inspector, follows `select`. |
| `status` | Status strip; `views` can restrict visibility. |
| `settings-section` | The extension's section in Settings → Extensions. |

Element objects use `k` as a discriminator (`?` denotes optional). Action references must name declared actions. Tones are `good`, `warn`, `bad`, and `accent`.

| `k` | Fields and constraints |
| --- | --- |
| `heading`, `text` | `text`; `text` nodes also support `tone?`, `weak?`, `mono?` (booleans default false). |
| `button` | `text`, `action`, `target?` (JSON, default null), `enabled?` (default true). |
| `progress` | `label`, `value`, `total`; finite, `0 <= value <= total`, `total > 0`. |
| `fields` | `pairs`: up to 256 two-string arrays. |
| `sparkline` | `label`, `detail?` (default empty), `values` (up to 512 finite numbers), finite positive `max`, `tone?`, `action?`, `target?` (default null). |
| `table` | `columns` (1–16), `rows` (up to 2048), `select?` (action), `selected?` (highlighted row key). Each row has nonempty `key` (up to 256 bytes), one string in `cells` per column, `tone?`, and `menu?` (up to 32 `{label, action}` entries). Selection and menu actions target the row key. |
| `row`, `col`, `card` | Child array `c`; `card` also has `title`. |
| `canvas` | `id`, accessible `label`, and `height` (48–1600 logical pixels); up to four distinct canvas IDs per workspace or side panel. |
| `rule`, `spacer` | No additional fields. |

The item tree is checked at depth 32 and against a 4096-node budget; table rows contribute to that budget. Node display text is limited to 4096 bytes per string unless a field has its own bound. `set-cells` accepts at most 8192 cells with at most 64 bytes of text each; the transport frame limit still applies.

## Execution

| `[service] kind` | Other fields |
| --- | --- |
| `wasm` | `abi = 1`, `file` inside the package. Preferred format. |
| `native-library` | `abi = 1`, `file` inside the package; requires a supported native sandbox. |
| `process` | `command`: 1–32 nonempty strings, at most 4096 bytes per argument, without NUL. The first is `./` followed by a package-relative executable, or a bare distribution runner name; no shell is used. A table with only `command` is also parsed as `process`. |

A module `file` is a slash-separated relative path, at most 4096 bytes, without empty, `.` or `..` components, backslashes, colons, or control characters. The entry must resolve to a regular file within the captured package. See [runtime isolation](module-abi.md#workers-and-isolation).

## Package and review

Install a directory named for the manifest ID. It contains `heresia-plugin.toml`, the entry point and any assets it needs, plus `LICENSE` and `NOTICE` (nonblank UTF-8 regular files, each at most 48 KiB; only LF, CR, and tab control characters allowed). `.installation` is reserved. The [WASM packager](../../scripts/package-plugin.py) stages a standalone guest with these four files and prints its package path:

```sh
python3 scripts/package-plugin.py plugins/<id>
```

The installer snapshots and validates the source before preview or publication. The limits are 4096 entries (files and directories) and 256 MiB total file contents; symlinks, special files and non-UTF-8 file paths are refused. The digest is lowercase SHA-256 of `heresia-package-v2\0` followed by each regular file in sorted path order: little-endian `u64` UTF-8 name length, slash-separated name bytes, little-endian `u64` file size, and file contents. Empty directories and file mode bits are not hashed. Package installation adds a unique `.installation` file, so the source acceptance digest is not the later installed approval digest. Reinstalling identical source bytes does not restore the previous grants. The launch path rechecks compatibility, captures privately again, and runs only the snapshot that matches the reviewed package revision. A change in hashed content or names requires re-review; this digest proves integrity, not publisher identity or sandboxing.

1. In **Settings → Extensions**, choose **Install local extension…** and select the source directory or its manifest. Read the outside-store warning to the end, hold **Hold to agree** for 2.5 seconds, then review the license and notice and select **Accept TOS**. The CLI has a [separate explicit review flow](local-control.md#install-and-remove).
2. Review the installed revision and save an explicit grant set in **Settings → Permissions**. An empty set is valid; a missing set is not approval. Installation itself starts no worker and grants nothing.
3. Enable the reviewed package in **Settings → Extensions**. Disabling stops it without forgetting approval or grants. Uninstall archives the package outside discovery and removes private storage. A running generation does not observe edits to the installed files; permission changes retire it rather than altering its authority in place.
