# Host services and extension routing

Source: [`service_bus.rs`](../../crates/heresia-api/src/service_bus.rs), [`host/broker.rs`](../../crates/heresia-plugins/src/host/broker.rs), [`host/services.rs`](../../crates/heresia-plugins/src/host/services.rs), and [`service.rs`](../../crates/heresia-plugins/src/service.rs). These messages travel inside the [guest operation and event transport](module-abi.md#guest-messages), not the local CLI socket.

## Route declarations

`heresia` is the reserved host provider. It exposes methods only, with version `1`. Each call requires an exact import and only the grants listed for that method; `service-bridge` is not required. For example, add `storage` to `capabilities` and declare:

```toml
[[imports]]
provider = "heresia"
service = "storage"
version = 1
methods = ["get", "put", "delete", "list"]
```

`[[imports]]` holds `provider`, `service`, positive `version` (`u32`), and optional `methods` and `events` arrays. The tuple `(provider, service, version)` is unique, self-imports are refused, and at least one member is required. Use the exact reserved spelling `heresia` for host imports. Each host method must be known and its required capabilities must be declared in the manifest.

`[[exports]]` holds `service`, positive `version`, `description`, and optional `consumers`, `methods`, and `events`. Its `(service, version)` pair is unique. `methods` and `events` are maps keyed by member ID, each value having `description` and optional `capability` (a grant required of the **consumer**). The descriptions are nonblank, at most 280 bytes, and contain no control characters. The manifest permits at most 32 imports and 32 exports, 64 distinct IDs per method or event list/map, and 64 distinct consumer IDs per export. An export needs at least one method or event; an empty consumer list is private.

An extension-to-extension call or subscription needs a matching import, a matching export and named consumer, and the exact provider, version, and member. Both live generations must hold `service-bridge`; the consumer must also hold the member's optional grant. Publish derives the provider ID from the sending channel and delivers only to still-authorized live subscriptions. A route names a provider, not a caller.

## Wire envelope

Guest `{"op":"service","request":{...}}` uses `request.kind`; host `{"event":"service","delivery":{...}}` uses `delivery.kind`. `route` is `{provider, service, version, member}`; `id` (local request ID) and `ticket` (broker-issued provider handle) are unsigned 64-bit integers. Payloads and reply values are JSON. Do not reuse an ID while pending; a duplicate is not another request and does not receive another reply.

| Request kind | Fields |
| --- | --- |
| `call` | `id`, `route`, `payload` |
| `reply` | `ticket`, `value` (only the routed provider generation may answer) |
| `cancel` | `id` (only the caller generation can cancel its pending host or extension call; no separate grant) |
| `subscribe`, `unsubscribe` | `route` |
| `publish` | `service`, `version`, `member`, `payload` |

| Delivery kind | Fields |
| --- | --- |
| `call` | `caller` (stamped by the broker), `ticket`, `route`, `payload` |
| `reply` | `id`, `result` (`{"Ok": value}` or `{"Err": "reason"}`) |
| `cancelled` | `ticket` |
| `published` | `route`, `payload` |

Example call and reply on an empty namespace:

```jsonl
{"op":"service","request":{"kind":"call","id":1,"route":{"provider":"heresia","service":"storage","version":1,"member":"list"},"payload":{}}}
{"event":"service","delivery":{"kind":"reply","id":1,"result":{"Ok":{"keys":[]}}}}
```

Unauthorized calls receive a correlated `Err` with `service route not available or not permitted` (`ROUTE_DENIED`), with no provider data. Ingress can refuse the call without delivering it to the provider. Malformed operation JSON and unauthorized one-way ingress operations receive `{"event":"operation-denied"}` instead; the refusal includes no request data. Subscriptions have no success acknowledgement. An over-quota subscription is not added.

The extension broker admits up to 128 pending extension calls and 128 subscriptions, independently limited to 24 per calling/subscribing generation. Extension calls have an eight-second expiry. Other route outcomes include `service broker is busy`, `service provider cannot receive the call`, `service provider stopped`, and `service call timed out`. Cancelling an outstanding extension call notifies its provider with `cancelled`, without a reply to the caller. Expiry notifies the provider and returns a timeout to the caller. Retirement clears subscriptions and calls on both sides; a live provider may receive `cancelled`, or a live caller `service provider stopped`. A stale generation cannot answer an old ticket. Do not loop on a route refusal.

## Host methods

The table shows `request.payload` and the value inside `result.Ok`. Every row requires an exact import. The grant column lists the permissions needed for that method; `time.now` and `time.sleep` need none.

| Route (`provider = "heresia"`, `version = 1`) | Required grants | Payload | Success value |
| --- | --- | --- | --- |
| `http.request` | `network`; multipart upload also needs `executable-read` and a one-use authorization | `{"method":"GET","url":"https://api.example.com/example"}` plus optional `headers` and `body` | `{"status":200,"headers":{},"body":"example"}` |
| `files.sha256` | `process-data`, `executable-read` | `{"pid":42,"start":123}` | `{ "sha256": "<64 lowercase hex digits>", "size": <byte count> }` (shape) |
| `storage.get` | `storage` | `{"key":"state"}` | `{"value":null,"revision":0}` if absent, otherwise the stored JSON `value` and its positive `revision` |
| `storage.put` | `storage` | `{"key":"state","value":{"seen":true},"expect":0}` (`expect` optional) | `{"revision":1}` (new positive revision, `u64`) |
| `storage.delete` | `storage` | `{"key":"state"}` (optional `expect`) | `{"revision":1}` (consumed revision, or `0` if the key was absent) |
| `storage.list` | `storage` | `{}` | `{"keys":["state"]}` (sorted) |
| `history.read` | `history` | `{"from_ms":1000,"to_ms":601000,"metrics":["cpu/utilization"],"points":60}` | `{"from_ms":1000,"to_ms":601000,"step_ms":10000,"oldest_ms":1000,"traces":[…],"gaps":[[21000,31000]]}` (see [`history`](#history)) |
| `time.now` | None | `{}` | `{"unix_ms":123}` (host wall clock) |
| `time.sleep` | None | `{"ms":250}` | `{"unix_ms":373}` (wall-clock time when the timer became ready) |

HTTP, files, storage, and history share a pool of up to 32 active jobs. Per plugin ID and resource, HTTP permits 2 simultaneous jobs and 30 starts per rolling minute; files and storage each permit 1 simultaneous job and 256 starts per rolling minute; history permits 1 simultaneous job and 30 starts per rolling minute. Rates are keyed by plugin ID, not reset by worker replacement. The ledger holds at most 1024 IDs with recent starts. Each job has a 30-second deadline. The timer is separate.

## `http.request`

[`host/http.rs`](../../crates/heresia-plugins/src/host/http.rs) accepts `GET`, `POST`, and `PUT` (uppercase). A URL is limited to 8192 bytes. It must use an exact origin listed in `[network].origins`, with a DNS domain, no userinfo or fragment, and no literal whitespace, controls, or backslashes. The host makes the request without a proxy and does not follow redirects. HTTP status codes, including redirects and errors with a valid response, are returned as `status`, not converted into service errors.

Optional `headers` maps names to strings or secret-setting bindings, e.g. `{"x-example-credential":{"secret":"access_key"}}`. There are at most 16 names, up to 128 bytes per name and 1024 bytes per value, without control characters. Names are checked case-insensitively; duplicate names and `host`, `connection`, `content-length`, `transfer-encoding`, `trailer`, `te`, `upgrade`, `proxy-connection`, `proxy-authorization`, `expect`, and `keep-alive` are refused. Each binding must name a declared secret text setting from the requesting plugin. The host resolves it on the service worker. A bound value is never sent to the guest; a response is refused if its UTF-8 body or any returned header contains the bound string.

- Omit `body` for no request body. `{"text":"example"}` sends UTF-8 text up to 512 KiB.
- `{"executable":{"pid":42,"start":123},"field":"file","file_name":"sample.bin"}` sends one multipart part. Use `POST` or `PUT` and omit `content-type` (the host creates the boundary). `field` is 1–64 ASCII letters, digits, `-`, `_`, or `.`; `file_name` is 1–255 bytes without control characters, quotes, or path separators. It is the multipart filename, not a path to open. The executable limit is 650 MiB.
- An upload requires a delivered action that declared both `executable = "upload"` and `confirm` and was confirmed for that exact process and current plugin generation. The prompt lists the reviewed destinations. An authorization is single-use, expires after 120 seconds, and is no longer available once taken for the request, even if the request later fails. At most eight authorizations may be pending per generation. [`host.rs`](../../crates/heresia-plugins/src/host.rs) and the [action dispatcher](../../crates/heresia-app/src/plugin_host/action.rs) own this decision.
- The response header block is limited to 32 KiB; only `retry-after`, `content-type`, and `location` are returned when convertible to text. The body must be UTF-8 and at most 2 MiB before JSON encoding.

## `files.sha256`

[`host/executables.rs`](../../crates/heresia-plugins/src/host/executables.rs) hashes the regular executable of a process already delivered to the current generation and still known to the host. A `ProcessRef` holds `pid` (`u32`) and `start` (`u64`); PID alone is not identity. The host rechecks the process and image when opening it; it does not accept a guest path. The hash limit is 512 MiB. The guest receives the lowercase SHA-256 and the file size in bytes, not the bytes of the executable. Hashing does not create an upload authorization.

Digests are shared by every extension and process. [`host/hash_cache.rs`](../../crates/heresia-plugins/src/host/hash_cache.rs) keys them by the identity of the opened image (device, inode, size, modification and change time), so processes running one file, and a second extension asking about it, are answered from memory without reading it; a replaced or modified file has another identity and is hashed again. Images not yet known are hashed one at a time by a worker thread at the lowest ordinary CPU and disk priority, using at most about 3% of one core (it pauses after each 256 KiB chunk), so a burst of requests never becomes a burst of CPU use. Because of that pacing a request may wait for the hashing lane and for the file itself; its deadline is 180 seconds rather than 30, and a request that outlives it fails with `host service request timed out`, which is not a verdict on the file. Request only the rows that matter: with `process_demand` the rows on screen.

## `storage`

[`host/storage.rs`](../../crates/heresia-plugins/src/host/storage.rs) scopes the namespace to the authenticated plugin ID inside the selected application profile. Keys are 1–64 ASCII lowercase letters, digits, `.`, `_`, or `-`. Values are JSON, limited to 512 KiB serialized per value, 8 MiB serialized across the namespace, and 256 keys. Each operation uses an exclusive OS file lock for its namespace; acquiring the lock is bounded by two seconds and the request's deadline. Successful uninstall removes only that profile's private storage rather than moving it to package recovery.

Access additionally requires the exact reviewed program revision that owns the namespace; reviewing a different program with the same ID does not transfer existing data. The installer authorizes transfer only to a verified Store successor. The successor must pass its own permission review and receive the storage grant before it can access those values.

Each successful put assigns and returns a positive `u64` revision from one increasing serial per plugin, across **all** keys. `get` distinguishes a stored JSON null (positive revision) from absence (`revision: 0`). Omit `expect` or pass JSON null for an unconditional put/delete. Give an unsigned revision for compare-and-set, or `0` to require absence; a mismatch is `storage revision conflict`. A successful delete returns the revision it removed, not a new revision; an absent key returns `0` if `expect` is omitted, null, or `0`. A put reply can be used directly for the next conditional update. On conflict, read and reconcile the current value before retrying.

## `history`

`history.read` answers from what the application recorded of its measurements (the last hour in memory and, when the person keeps a history on disk, the recorded days): the same record the Performance page shows. It never tells a process, and it reads; nothing an extension sends is recorded.

The payload holds `from_ms` and `to_ms` (milliseconds since the Unix epoch, `from_ms` before `to_ms`, at most 31 days apart), `metrics` (1–16 measurement identifiers of at most 128 bytes each, without control characters, such as `cpu/utilization` or `memory/used`; they are the identifiers `heresia performance` lists) and `points` (`1..=240`, how many points each trace has). Unknown fields are refused. A question outside these bounds is refused before anything is read.

The reply repeats `from_ms` and `to_ms` and gives `step_ms` (the time one point covers), `oldest_ms` (the start of the oldest record there is, or null), `traces` and `gaps`. A trace is `{"metric","device","name","unit","maximum","points"}`: `device` and `name` are the names the application shows, `unit` is one of the application's units in snake case (such as `percent`, `bytes`, `bytes_per_second`, `celsius`), `maximum` is a number or null, and `points` has one entry per point, `[mean, highest]` or null where nothing was recorded. A measurement never recorded in the time asked about has no trace; the traces keep the order asked. `gaps` lists at most the 256 most recent times nothing at all was recorded, as `[from_ms, to_ms]`. Where the application records nothing (a command-line run), the call fails with `host service unavailable`.

## `time`

[`host/clock.rs`](../../crates/heresia-plugins/src/host/clock.rs) reports milliseconds since the Unix epoch (`0` when unavailable or before the epoch). Do not use wall-clock replies as monotonic timestamps. `sleep` accepts an integer `ms` in `1..=3_600_000`, uses a monotonic deadline, and allows 8 pending timers per generation and 256 in the host. The 30-second job deadline does not cap these timers.

## Host errors, cancellation, and revocation

| Error | Meaning |
| --- | --- |
| `host service request refused` | Invalid payload, target or operation; this does not identify a missing resource. |
| `host service data exceeds limits` | Body, value or quota-by-size exceeds an applicable bound. |
| `host service quota exhausted` | Job concurrency or rate limit reached. |
| `host service request timed out` | Job deadline or transport timeout. |
| `host service unavailable` | Host job setup/control failed. |
| `host service reply exceeds limits` | The encoded host reply cannot fit. |
| `host service request cancelled` | Internal revoked-job outcome; explicit cancellation suppresses its reply. |
| `request credential unavailable` | Binding is undeclared or could not be resolved to a valid nonempty header. |
| `HTTPS request failed`, `invalid HTTPS response` | Transport/read failure, or refused response (including invalid UTF-8 or a reflected bound value). |
| `private storage unavailable`, `storage revision conflict` | Storage access/lock/record failure, or compare-and-set mismatch. |
| `host timer unavailable`, `host timer quota exhausted` | Timer setup/state failure or pending quota reached. |

`cancel` drops a pending job's reply or removes a timer. Retirement cancels all of the plugin's outstanding host jobs, drops its timers and upload authorizations, and suppresses stale replies. For HTTP the host shuts down the request's agent; a remote server may already have received data. A storage commit that passed its final cancellation check is not rolled back. Cancellation or timeout does not certify that a side effect did not happen.
