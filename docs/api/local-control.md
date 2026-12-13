# Local application control

Source: [top-level CLI](../../crates/heresia-app/src/lib.rs), [plugin CLI](../../crates/heresia-app/src/plugin_cli.rs), [profile lease](../../crates/heresia-app/src/plugin_profile.rs), [Linux transport](../../crates/heresia-app/src/plugin_ipc.rs), and [live desktop dispatcher](../../crates/heresia-ui/src/app/plugin_control.rs). These are local application commands, not the [guest protocol](module-abi.md#guest-messages).

Plugin commands are top-level `heresia` subcommands. `heresia --config <path> <command>` selects the settings profile; omit `--config` for the default. The per-user plugin installation directory is independent of the settings profile. Successful plugin commands print JSON; errors return a diagnostic. A successful command reply may acknowledge delivery or a preference change without proving that a worker started, replied, or finished its work.

## Install and remove

| Command | Behavior |
| --- | --- |
| `plugin-install <source>` | Preview a local package directory or its `heresia-plugin.toml`. Returns `id`, name, version, description, permissions, network origins, imports, actions, Store verification status, the digest in `accept`, `licence`, `notice`, and a warning. Nothing is published. |
| `plugin-install <source> --review-in-app` | Save a private WASM snapshot for the native installer. The package appears in Settings → Extensions with **Review and install…**. This command neither accepts the outside-Store risk nor installs, approves or starts the package. A different package cannot overwrite a pending decision. |
| `plugin-pending` | List the pending local packages separately from installed extensions and signed Store entries. A successful install consumes only the matching snapshot. |
| `plugin-install <source> --accept <digest> --accept-outside-store-risk` | Explicitly accept the exact reviewed package and the unverified-source risk. The installer stages and verifies again, refuses changed bytes or an existing installation, and returns `status: "needs-approval"` and `grants: []`. It does not enable the plugin. |
| `plugin-list` | Discover from disk and show `needs-approval`, `changed`, `disabled`, `enabled`, or `broken`. This does not query the live worker; an `enabled` record is not proof that the worker is running. |
| `plugin-remove <plugin> --yes` | Move the package into recovery outside discovery and remove its private storage. Returns `id`, `status: "removed"`, and `recovery_directory` (the recovery folder name). The live owner stops the worker first. If storage removal fails, the installer attempts to restore the package; the command does not report success. |

`--accept` is the digest in the install preview, not the approval digest shown for an installed revision. Review the license, notice, and warning before accepting. See [package and review](manifests.md#package-and-review).

## Review and preferences

| Command | Behavior |
| --- | --- |
| `plugins` | List installed packages with review digest, requested permissions, effective saved grants, service routes, network declaration, actions and setting descriptors, not setting values. Against the live Linux owner it also reports `worker_state` (`stopped`, `starting`, `running` or `stopping`) along with `running` and `responded`; without the owner it uses the disk listing. `responded` records an admitted operation, not completion of a specific request. |
| `approve-plugin <plugin> --program <digest>` | Approve the precise installed revision from `plugins` or `plugin-list`. Despite the flag name, pass the installed package digest, not a program path or executable-only checksum. It does not grant any new permission. |
| `grant <plugin> [--allow <capability>]...` | Replace the grant set for an approved revision, using only declared capabilities. Omitting `--allow` revokes them all. A live grant change retires the current generation. |
| `set <plugin> <setting> <value>` | Validate and save a declared ordinary setting. A valid JSON value is tried first, then the original argument as a string. Secret settings and workspace visibility must be changed in native Settings, not via this command or `call`. The live worker receives a settings update when present; native Settings retains any local unsaved text draft. |
| `enable-plugin <plugin>` | Set the enabled preference for an approved revision; the live owner attempts to start it. |
| `disable-plugin <plugin>` | Clear the enabled preference and stop the live worker, without discarding revision approval or grants. |

`service-bridge` grants extension-to-extension messaging only. For `heresia` imports, grant only the relevant [method capabilities](host-services.md#host-methods); an empty grant set does not block declared clock methods.

## Live actions and pages

These commands require a running Linux desktop owner for the selected profile. They operate on the same worker generations as the native window.

| Command | Behavior |
| --- | --- |
| `restart-plugin <plugin>` | Restart an enabled and approved plugin; reports `running` or `starting`, or fails if it did not start. |
| `run <plugin> <action>` | Trigger a declared action on a running worker, with no target. Returns `delivered` or `awaiting-confirmation` and the challenge if required. `delivered` does not mean the guest finished. |
| `run-file <plugin> <action> <path>` | Canonicalize the path and match the executable of a currently listed process. The action must explicitly declare `executable = "hash"` or `executable = "upload"`. Both recheck the selected process on confirmation; only upload can issue a single-use ticket. Plain `run` has no process and cannot invoke either. The command opens a challenge for that process; it does not itself upload a file or grant path access. |
| `cancel-action <plugin> <action>` | Refuse the matching action still pending confirmation. Does not cancel an action already delivered. |
| `status` | Read worker IDs (`running`, `responded`) and the current `confirmation` object or null. The object includes `id`, `plugin`, `action`, `label`, `prompt`, and `destructive`. No credential values are returned. |
| `answer <id> --accept` / `answer <id> --refuse` | Answer only the exact pending challenge from `status` (the ID is `u64`); provide exactly one flag. Accept rechecks the worker generation and, where applicable, the executable target. Refuse delivers no action. |
| `page <plugin> <page>` | Read the published workspace item as `{"page": item}`. Does not navigate, mount the page, or deliver lifecycle/input events. An unapproved or unpublished workspace is unavailable. |

The desktop holds one action confirmation at a time. A challenge and any resulting upload authorization are tied to the current worker generation. See [HTTP upload](host-services.md#httprequest) for the separate one-use permission and [hosted pages](module-abi.md#hosted-pages-and-canvases) for mount behavior.

## Store and desktop links

`store` rechecks the cached catalog. `store-refresh` fetches fresh listings. Without a verification key, `store` reports `not-configured`. `store-install ID` previews a package. Only `--accept DIGEST` accepts that exact review. For a newer version also supply `--replace INSTALLED_DIGEST`. Close the running owner before accepting a Store package from the CLI, or use its native review. A local package or an update requires fresh permission review.

`open-link heresia://store/ID` or the desktop link opens Settings → Extensions with that ID selected. On Linux an existing owner receives the request. The link cannot specify a download, approval, file or arguments. It is not a `call` command.

## Generic commands

`commands` prints the accepted command names for `call`. `call <json>` accepts a `command`-tagged JSON object with the field names of the typed CLI command, not a string with flags. The supported set is `plugins`, `approve-plugin`, `grant`, `set`, `enable-plugin`, `plugin-remove`, `disable-plugin`, `restart-plugin`, `run`, `run-file`, `cancel-action`, `status`, `answer`, and `page`. `call` itself, `commands`, `plugin-install`, and `plugin-list` are not accepted inside `call`. Unknown fields are refused. Supply both booleans on a JSON `answer`, `yes` on `plugin-remove`, and an `allow` array (possibly empty) on `grant`.

```sh
heresia commands
heresia call '{"command":"status"}'
heresia call '{"command":"page","plugin":"example.guest","page":"main"}'
```

`heresia snapshot` is a separate built-in collector command, not a plugin command or an owner RPC. It takes two local samples 250 ms apart and prints the second as a JSON snapshot; it does not query or wake the desktop owner. `heresia --help` lists the other built-in commands.

## Connection and deadlines

On Linux a non-demo desktop owns an abstract Unix-domain socket for the settings profile. The socket address is derived from the user ID and a hash of the resolved profile path. Both ends compare peer credentials to their own UID. This is a same-user boundary, not isolation from other processes of the same user. The listener is not exposed to the network.

The transport sends one UTF-8 JSON object terminated by LF per connection and replies with a single JSON `Result` (`{"Ok": ...}` or `{"Err": "..."}`), also LF-terminated. Each frame is at most 512 KiB including LF. The desktop queues requests for owner dispatch and wakes the window; the queue capacity is eight and a failed admission returns `owner is busy`. The owner uses 400 ms socket read/write timeouts and waits up to three seconds for the handler reply. The client uses a 400 ms request write timeout and a four-second reply read timeout.

## Activation

A plain launch — `heresia` or the adjacent `heresia-ui` — asks a running desktop for the same profile to come forward instead of failing on the profile lease:

| Frame | Behavior |
| --- | --- |
| `{"control":"activate"}` | The running window unminimises and focuses itself where the window system allows it (X11, Windows), or requests the compositor's activation (Wayland, best effort), then replies `{"Ok":{"status":"raised"}}`. A window that does not exist yet replies `{"Err":"the window is not ready yet"}`. |

The request uses the same abstract socket, the same user check and the same deadlines as the plugin commands; plugin commands keep their existing wire shape. When no socket is listening the launch starts normally. A launch that delivered the request exits successfully without depending on the raise being painted. `--smoke-seconds` always starts its own window, and `--demo` never uses the transport.

On Windows a second launch signals the running profile's event in the current interactive session. It carries no payload, uses Windows' default ACL for the creator, and disappears when the last handle closes. A launch that cannot open the event starts normally. Windows does not forward plugin commands.

Activation is not a security boundary: any process of the same user may ask for it, as with every local command here.

The desktop holds an exclusive OS lease on its settings profile throughout the live session on Linux and Windows. Offline preference edits, installation and removal must take the same lease for the entire write; they fail if the desktop is using it. The OS releases the lease on process exit, including a crash. Linux tries the live owner first for mutations, including a confirmed `plugin-install`. Read-only `plugin-list`, install previews, and `commands` do not forward or need the lease. Windows has no live owner transport, so close the desktop before editing its profile from the CLI.

If the reply arrives too late or not at all, the command may already have happened. Inspect state (`plugins`, `status`, or the relevant native UI) before deciding whether to retry. The client does not fall back to an offline write after an ambiguous send or reply failure.
