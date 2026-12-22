# Module ABI and guest messages

Source: [`heresia_plugin_v1.h`](../../crates/heresia-plugin-runtime/include/heresia_plugin_v1.h), [module host](../../crates/heresia-plugin-runtime/src/lib.rs), [WASM interpreter](../../crates/heresia-plugin-runtime/src/wasm.rs), [native loader](../../crates/heresia-plugin-runtime/src/native.rs), and [`Event` and `Operation`](../../crates/heresia-api/src/api.rs). ABI `1` is independent of manifest and JSON API `2`.

## WASM entry

Export linear `memory` and `heresia_plugin_main_v1: () -> i32`. Return `0` on success. The only linked host functions are `heresia_v1.receive` and `heresia_v1.send`, both `(i32 pointer, i32 length) -> i32`. No WASI or other system imports are linked, and a module may not have a start function. The Rust guest adapter is [`heresia_api::wasm`](../../crates/heresia-api/src/wasm.rs) for `wasm32`.

- `receive(pointer, capacity)` writes one event without LF and returns its positive size, or `0` at EOF. If the buffer is too small, it returns `-(required_size + 1)` without consuming the event. Resize to the indicated payload length and retry. A buffer for ordinary events can be `MAX_FRAME_BYTES - 1`; service replies can require more.
- `send(pointer, size)` writes one nonempty operation without LF and returns `0`; the helper appends LF. Invalid pointers, sizes, framing, or failed I/O trap. Do not write diagnostics to the operation channel.
- The interpreter caps modules at 8 MiB, linear memory at 64 MiB, table size at 4096 elements, and instances, memories, and tables at one each. It configures a stack height of `16 * 1024` and recursion depth 256. Fuel starts at 20,000,000 units and is reset to that amount only after a positive receive (not on EOF or a small-buffer reply). Send costs an additional `64 + size` units.

## Native entry

Export the C ABI entry from the library (use the header's types and visibility macro):

```c
HERESIA_PLUGIN_EXPORT int32_t heresia_plugin_main_v1(
    void *context, heresia_receive_v1 receive, heresia_send_v1 send);
```

Callbacks take the original context, a byte pointer (writable for receive, readable for send), and an unsigned 32-bit capacity or size. Use them only synchronously on the entry thread, while the entry is running. The receive buffer must not overlap the context. Receive uses the same byte count, EOF and small-buffer contract as WASM; `-1` is failure. Send returns `0` or `-1`. Return zero for success; the helper also fails the session if a callback failed, even if the entry returns zero. There is no host function table or separate data handle ABI.

## Workers and isolation

- A WASM module runs in an application-selected `heresia-wasm-host`, or `heresia-wasm-canvas-host` when the effective grants include `canvas`. Both use the same ABI and limits; the canvas worker also decodes outgoing operations and validates canvas frames before forwarding them. The worker has no inherited session environment. A missing helper is not replaced from the package or `PATH`. The headless desktop owner starts each worker directly.
- A native library loads in `heresia-native-host`, not in the desktop. A `process` service runs its declared program inside the native package sandbox and implements JSON lines directly. On Linux both installed native formats require Bubblewrap with user namespaces. The [sandbox](../../crates/heresia-plugins/src/sandbox.rs) uses separate namespaces (including network and process namespaces), drops capabilities, bars nested user namespaces, supplies a read-only package and system runtime, and uses a 64 MiB private temporary filesystem. It passes no host home, session sockets, or inherited environment. A bare runner name resolves under `/usr/bin` in the sandbox. Missing or unsupported isolation refuses launch; there is no unsandboxed fallback for an installed native package. WASM does not depend on Bubblewrap.
- The application opens only a verified package snapshot. Worker processes are contained for cleanup by a Unix process group or Windows kill-on-close Job Object. If the owner disappears, WASM workers lose the private pipes to it; EOF never renews interpreter fuel. See [`plugin_host.rs`](../../crates/heresia-app/src/plugin_host.rs) and [`containment.rs`](../../crates/heresia-plugins/src/containment.rs).
- The application lifecycle worker stages packages, starts workers and reaps them away from the window loop. Retirement immediately withdraws the old generation's contributions and authority; a prepared replacement is attached only if its revision and grants still match the active approval.

## Framing

The [transport](../../crates/heresia-plugins/src/service.rs) sends UTF-8 JSON objects, one on each LF-terminated line. Host events go to stdin; guest operations go to stdout. ABI callbacks carry only the payload, without LF. A raw newline inside a JSON string must be escaped.

Native Rust process guests can use [`heresia_api::sdk`](../../crates/heresia-api/src/sdk.rs) for the JSON-lines event loop.

| Bound, including LF for frames | Value |
| --- | --- |
| Ordinary event (`MAX_FRAME_BYTES`) | 512 KiB |
| Operation (`MAX_OPERATION_FRAME_BYTES`) | 512 KiB + 16 KiB |
| Service `reply` event (`MAX_EVENT_FRAME_BYTES`) | 12 MiB + 128 KiB |

The larger frame bounds are not permission to exceed service or item payload limits. The process transport allows 1024 undrained operations and 256 queued events per worker; large events have an additional aggregate budget of twice `MAX_EVENT_FRAME_BYTES`. Oversized operations, queue overflow, or more than 32 ingress refusals in a one-second window can stop a worker. Worker stderr is discarded after reading up to the 1 MiB lifetime budget (plus at most one read buffer). Stderr is not a reply or reliable logging channel. Managed ingress can return `operation-denied` for malformed or forbidden operations; an operation rejected later by the host need not get an event.

## Guest messages

Operations use `op`, events use `event`, and both use kebab-case variants. Unknown fields are rejected by the typed schema. A guest should tolerate unknown event tags. `?` below denotes optional fields; `ProcessRef` is `{pid: u32, start: u64}`. `ProcessInfo` is `{process: ProcessRef, name, executable?}`; the last field is a path only when available. Guest output does not include a sender ID. See [host services](host-services.md#wire-envelope) for `service` submessages and [manifests](manifests.md#items-and-elements) for item and placement shapes.

| `op` | Fields | Admission/effect |
| --- | --- | --- |
| `upsert` | `item` | Add/replace an own item. Requires its placement grant, page choice for a workspace, and additional canvas checks where applicable. |
| `remove` | `id` | Remove an own item. |
| `set-cells` | `column`, `cells` | Replace cells of an own process column (`process-column`). Cell: `{process, text, tone?, busy?}`; `busy` defaults to false. |
| `set-application-tags` | `tags` | Replace this worker's tags (`application-tag`). Each is `{application, text}`, with one tag per application ID and at most 128 per message. Text must be nonblank, single-line, control-free, and at most 40 UTF-8 bytes. An empty list clears the worker's tags. |
| `read-process-count` | None | Request the latest aggregate sample (`process-data`). |
| `notify` | `message`, `severity?`, `lifetime?`, `reach?` | `notifications`; at most 1024 bytes of text. Severity: `info` (default), `success`, `warning`, `error`. Lifetime: `permanent` (default; the notification stays in the list until the person removes it, also after the worker stops) or `temporary` (announced for a few seconds, then dropped). Reach: `inside` (default; announced in the window only) or `outside` (while the window is not in front, the announcement is also shown for its few seconds in a small panel at the edge of the screen the person chose in Settings, with a close button that removes the notification and a press that brings the window forward; at most three at once, newest first). The panel exists on Linux with an X display (XWayland included); elsewhere, and after its announcement, an `outside` notification is an ordinary one, and any other `reach` value is refused. Repeating a message with the same severity adds a repeat count to its entry instead of a new entry, and the reach of the newest post decides how the repeat is announced. A worker generation can post six a minute; the list keeps at most eight notifications per extension and 32 in all, dropping the oldest first. Rust guests build them with `Operation::notify`, `Operation::notify_temporary` and `Operation::notify_outside`. |
| `set-setting` | `key`, `value` | Set an own setting that accepts the value; excludes workspace choices. A secret text write uses credential storage; settings events still expose only presence. |
| `override` | `element`, `with?`, `reset?` | `app-control`. Replace with an own item ID, hide when `with` is omitted, or restore with `reset: true` if the caller owns the override. |
| `layout` | `view`, `side`, `panel?` | `app-control`. Set or clear the named view edge's panel reference. |
| `command` | `name`, `args?` | `app-control`. Request a desktop command from `start.commands`; distinct from [CLI `call`](local-control.md#generic-commands). |
| `canvas-frame` | `frame` | `canvas` and a current, authorized mount; see [hosted pages and canvases](#hosted-pages-and-canvases). |
| `service` | `request` | An exact [host import and its method grants](host-services.md#host-methods), or an authorized [extension route](host-services.md#route-declarations) with `service-bridge`. Cancels are scoped to the caller's pending IDs. |

| `event` | Fields | Meaning |
| --- | --- | --- |
| `permissions` | `active`, `granted`, `revoked` | Authoritative grant snapshot for this worker generation. |
| `start` | `api`, `host_version`, `settings`, `elements`, `commands` | Initial state; elements are `{id, placement, label}`, commands `{name, description}`. |
| `settings` | `settings` | Map of setting keys to effective JSON values; secret fields are booleans. |
| `action` | `action`, `target?` | A declared action, after confirmation when required; omitted target means null. |
| `select` | `view`, `process?` (`ProcessInfo`) | Current selection or none (`inspector-tab`). |
| `view` | `view` | Current app view, whether or not the guest has page lifecycle access. |
| `page` | `page`, `mount`, `input` | Directed to the generation owning the mounted page or panel (`hosted-page`). |
| `device-selected` | `item` | Own card selected (`device-card`). |
| `panel` | `item`, `placements` | Actual locations for an own side panel (`side-panel`). Each placement is `{view, side}`; empty means hidden. |
| `attached-window` | `item`, `at` | Where an own attached window stands now (`attached-window`): `{side, offset}`, or null while it is not shown, because the person did not choose it, the desktop shows no attached windows or the Heresia window fills the screen. |
| `processes` | `reset?`, `added?`, `removed?` | `process-data`. `reset` (default false) starts a new set; `added` contains `ProcessInfo`, `removed` contains `ProcessRef`. Large changes arrive in batches. |
| `applications` | `applications` | `application-tag` only. Current active application groups, as `{id, name}`, in ID order (up to 128 entries). IDs longer than 256 UTF-8 bytes are omitted; names are shortened to 256 bytes without splitting a character. Delivered after `start` and when the list changes. No process IDs, executable paths, or service data are included. |
| `process-count` | `sample` | `{sequence: u64, total: u64}` or null before collection. Repeated sequence means the same sample, independent of the inventory batches. |
| `process-demand` | `visible?`, `selected?` | `process-data` plus `process_demand = true` in the manifest; never sent otherwise. The `ProcessRef`s of the process rows the user can see now, in on-screen order (at most 256, `MAX_DEMAND_ROWS`), and the selected process. Delivered once after `start` (empty until the window has published its first view), then only when the set changes and at most four times a second. Rows not listed are not on screen: defer per-row work (hashing, lookups, cells) for them. `processes` stays the complete inventory either way, and an extension that never opts in behaves exactly as before. |
| `service` | `delivery` | Routed delivery or correlated result. |
| `operation-denied` | None | Generic ingress refusal with no request data. |
| `stop` | None | Best-effort stop notice. |

The host sends `permissions` with `active: true` before `start`. Do not act on requested grants as if they were effective. A permission change detaches the previous generation, clears its routes, actions and queued effects, and attempts a final `permissions` with `active: false`, `granted: []` and the old grants in `revoked`. Discard cached access and stop work. Data already written cannot be recalled; a replacement gets its own snapshot and does not inherit pending requests.

An active snapshot with an empty `granted` set can still use declared clock methods. A terminal `active: false` snapshot does not authorize clock or any other work.

The [desktop dispatcher](../../crates/heresia-ui/src/app/plugin_view.rs) currently advertises `navigate` (`{view}`), `select-process` (`{pid,start}`), `open-settings` (selects a Settings section by name; the Extensions section answers to `"extensions"` and to its old name `"plugins"`), `refresh`, and `show-inspector` (optional `{tab}` for a selected process). Use `start.elements` as the available host element list rather than assuming that the set is fixed.

### Application tags

Use the exact `id` from the latest `applications` event; it identifies the application, not a process or a position in the table. IDs not in the current inventory are ignored. Tag writes replace only the sender's tags; the host clears tags when an application leaves the inventory or the worker stops or loses permission. Tags are plain text shown beside the application's name, separate from service badges, and their tooltip identifies the extension. Multiple extensions tagging the same app are summarized together.

```jsonl
{"event":"applications","applications":[{"id":"com.example.Editor.desktop","name":"Editor"}]}
{"op":"set-application-tags","tags":[{"application":"com.example.Editor.desktop","text":"test"}]}
```

## Hosted pages and canvases

With `hosted-page`, opening a published workspace starts a new mount, and so does showing a side panel that holds a canvas (a panel without one is never mounted). The window shows at most three pages at once, the workspace page and a panel at each side of it, so an extension can have up to three mounts open, each with its own `mount` and its own canvases: a frame, a size or an activation belongs to the mount it names and to no other. The opaque nonzero `mount` (`u64`) identifies that interval. Navigating away, withdrawing the page, taking the panel off the view or opening Settings over it, changing its canvas set, or retiring the worker ends the mount; a panel that stays on the view across a change of page keeps its mount. Treat `close` as best effort and never reuse a retired mount.

[`surface.rs`](../../crates/heresia-api/src/surface.rs) defines `page.input` (tag `type`): `open`, `close`, `resize {width,height}`, `focus {focused}`, `canvas-resize {canvas,width,height}` and `activate {canvas,point?}`. Dimensions are logical pixels bounded to `1..=8192`. Activation coordinates are local, normalized to `0..=10000`; keyboard/accessibility activation omits `point`. No global pointer positions, raw keystrokes, or renderer handles are part of the interface.

A `canvas-frame.frame` is `{page,mount,canvas,sequence,shapes}`. Positive `u64` sequences increase per canvas and mount; stale frames, wrong owners and unauthorized targets are discarded. Each frame replaces the display list; an empty list clears it. Up to 128 shapes are clipped to the canvas. All points are `{x,y}` in `0..=10000`; `rgba` is four straight-alpha bytes. `shape` is `rect` (`from,to`, strictly increasing on both axes), `line` (`from,to,width`, width `1..=1000`), or `circle` (`center,radius`, radius `1..=5000`). Width and radius are relative to the shorter axis.

```jsonl
{"event":"page","page":"plot","mount":7,"input":{"type":"canvas-resize","canvas":"graph","width":860,"height":252}}
{"op":"canvas-frame","frame":{"page":"plot","mount":7,"canvas":"graph","sequence":1,"shapes":[{"shape":"circle","center":{"x":5000,"y":4500},"radius":950,"rgba":[29,201,97,255]}]}}
```
