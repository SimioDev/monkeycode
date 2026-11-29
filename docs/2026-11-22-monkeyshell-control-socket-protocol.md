# MonkeyShell Control Socket Protocol — 2026-11-22

Own protocol, not a replica of `cmux`'s or `kitty`'s remote-control wire format.
Same spirit (an external agent reads/controls MonkeyShell without parsing raw
screen bytes), different concrete design, built for this project's actual
`Tab`/`Pane`/`Vt` model. Implements Task 35 of
`docs/superpowers/plans/2026-11-22-monkeyshell-m2-agent-native.md`.

## Transport

- One Unix domain socket per running MonkeyShell window, at
  `$XDG_RUNTIME_DIR/monkeyshell/control-<pid>.sock`, falling back to
  `~/.local/state/monkeyshell/control-<pid>.sock` if `XDG_RUNTIME_DIR` is
  unset. The containing directory is created with mode `0700`, the socket
  file itself is `chmod`ed to `0600` right after `bind()`.
- `<pid>` is this MonkeyShell process's own PID. Rationale: unique while the
  process is alive (two live MonkeyShell windows always have different PIDs),
  and trivially discoverable by anything that already knows which MonkeyShell
  process it wants to talk to (`ps`/`pgrep`, or a parent process that spawned
  MonkeyShell and knows its PID directly). No separate lock/registry file
  needed. A stale socket file from a previous crashed instance that happened
  to reuse the same PID is removed unconditionally at startup before
  `bind()` — safe, because if a file at that exact path exists when *this*
  process starts, it cannot belong to a still-running instance (that would
  require this same PID to be in use twice, which the kernel does not allow).
- On clean or signal-driven exit, the socket file is removed.
- Wire format: JSON Lines. Every request is exactly one JSON object
  terminated by `\n`; every response/event is exactly one JSON object
  terminated by `\n`. No batching, no streaming within a single JSON value.

## Security (non-negotiable, see the task's own framing)

Immediately after `accept()`, before a single byte of the connection is
read, the server reads the peer's credentials via `SO_PEERCRED`
(`getsockopt(..., SOL_SOCKET, SO_PEERCRED, ...)`, through
`nix::sys::socket::{getsockopt, sockopt::PeerCredentials}` — a safe wrapper,
no new `unsafe` code in this module) and compares the peer's UID against
`nix::unistd::Uid::current()` (this process's own UID). On any mismatch, or
if the credential lookup itself fails, the connection is dropped without
reading or writing anything. No message is ever parsed before this check
passes.

`std::os::unix::net::UnixStream::peer_cred()` was considered first (it does
exactly this, see below) but is `#[unstable(feature =
"peer_credentials_unix_socket")]` on today's stable toolchain (confirmed by
reading the standard library's own source under the active sysroot) — not
usable from a stable-channel build. `nix`'s `getsockopt`/`PeerCredentials`
wrapper covers the identical mechanism with a stable, safe API, matching
what the plan asked for ("vía el crate `nix` que ya está en el workspace").

File permissions (`0700` directory, `0600` socket) are defense in depth, not
the actual security boundary — the UID check is. A world-writable directory
with a `0600` socket inside it would still be safe against other users
because of the UID check; the permissions exist so a misconfigured
`XDG_RUNTIME_DIR` fallback can't make the socket group/world-accessible by
accident.

## Request verbs

Each request is a JSON object with an `"op"` field selecting the verb, plus
verb-specific fields. One connection may send any number of requests before
`subscribe` (see below).

### `list_tabs`

```json
{"op": "list_tabs"}
```

No fields. Response:

```json
{"ok": true, "result": {"tabs": [
  {"tab_id": 0, "name": "1", "focused_pane_id": 3}
]}}
```

`tab_id` is the tab's 0-based position in MonkeyShell's current tab list at
the moment of the call — **not** a stable handle. It can point at a
different tab (or nothing) after an earlier tab closes and later tabs shift
down. Valid only for immediate use against the same `list_tabs` snapshot;
re-list before issuing `list_panes` if time has passed. (`pane_id`, below,
has no such problem: it is a monotonically-allocated, globally-unique
handle for the pane's entire lifetime, independent of tab position.)

### `list_panes`

```json
{"op": "list_panes", "tab_id": 0}
```

Response:

```json
{"ok": true, "result": {"panes": [
  {"pane_id": 3, "title": "zsh", "agent_status": "idle"}
]}}
```

`title` is the pane's OSC 0/2 window title if the program running inside it
has ever set one (`null` otherwise). `agent_status` is one of
`"idle"`/`"working"`/`"done"`/`"blocked"`/`"error"` (Task 33). Unknown
`tab_id` → `{"ok": false, "error": "tab not found"}`.

### `read_pane`

```json
{"op": "read_pane", "pane_id": 3, "lines": 200}
```

`lines` is optional; when omitted, the full current viewport (the pane's
current row count) is returned. Response:

```json
{"ok": true, "result": {"text": "...\n..."}}
```

`text` is the last `lines` rows of the pane's buffer (trailing whitespace
trimmed per row, rows joined with `\n`), read directly from the terminal
grid's own absolute line addressing — independent of whatever the pane's
*own* scrollback viewport is currently scrolled to in the real window (a
user mid-scrollback there does not change what an agent reading over the
socket sees; there is no shared, mutated scroll cursor between the two).
`lines` is clamped to however many rows the grid actually retains (current
screen plus however much scrollback history is kept) — asking for more than
that returns everything available, not an error. Unknown `pane_id` →
`{"ok": false, "error": "pane not found"}`.

### `read_block`

```json
{"op": "read_block", "pane_id": 3, "block_id": 128}
```

`block_id` is a `Block`'s `start_line` (an absolute, monotonically
increasing line number in the pane's buffer — see `monkeyshell_vt::Block`,
Task 34), **not** a position/index into the pane's block list. Blocks are
kept in a bounded ring (`MAX_TRACKED_BLOCKS` = 10,000 per pane); using
`start_line` instead of a list index means a request for an evicted block
simply resolves to "not found" rather than silently reading whatever block
has since slid into that index. Response:

```json
{"ok": true, "result": {
  "text": "...",
  "exit_code": 0,
  "in_progress": false
}}
```

`exit_code` is `null` if the command has not finished (or finished without a
captured exit code). `in_progress` is `true` for the pane's current, still
running command block. `text` covers `[start_line, end_line)` — the block's
own rows, stopping *before* `end_line` (which, per `monkeyshell_vt::Block`'s
own tracking, is the line the *next* block's prompt starts on, not this
block's own last row) — so it never includes a leading row of whatever ran
next. An `in_progress` block (`end_line: null`) reads through to the pane's
current last row instead. Unknown `pane_id`/`block_id` →
`{"ok": false, "error": "pane not found"}` /
`{"ok": false, "error": "block not found"}`.

### `send_input`

```json
{"op": "send_input", "pane_id": 3, "bytes": "bHMgLWxhCg=="}
```

`bytes` is standard base64 (RFC 4648, with padding) of the raw bytes to
write to the pane's PTY — base64, not a raw JSON string, because terminal
input is arbitrary bytes (escape sequences, control characters), not
guaranteed valid/printable UTF-8 text. The pane must exist (looked up by
`pane_id` against the live, current pane table on the main thread at the
moment the request is processed — never a cached/stale snapshot). Response
on success: `{"ok": true, "result": {}}`. Unknown `pane_id` →
`{"ok": false, "error": "pane not found"}`. Invalid base64 →
`{"ok": false, "error": "invalid base64: ..."}`.

### `subscribe`

```json
{"op": "subscribe", "pane_id": 3}
```

**Terminal for the connection**: once a connection sends `subscribe`, the
server replies with one acknowledgement line, then the connection becomes a
pure event stream until the pane closes or the client disconnects — no
further requests are read or answered on that connection. This is a
deliberate simplification over interleaving synchronous request/response
with an asynchronous event stream on one connection (which would need
request IDs and a more complex framing the plan did not ask for and this
project does not need yet); a client that wants to `subscribe` to one pane
and still issue other verbs opens a second connection for those.

Acknowledgement (always sent, success or failure, before any event):

```json
{"ok": true, "result": {}}
```

or `{"ok": false, "error": "pane not found"}` (connection then closes).

Events, one JSON object per line, for as long as the connection stays open:

```json
{"event": "agent_status_changed", "pane_id": 3, "status": "working"}
{"event": "block_finished", "pane_id": 3, "block_id": 128, "exit_code": 0}
{"event": "pane_closed", "pane_id": 3}
```

`agent_status_changed` fires whenever `Vt::agent_status()` changes (Task
33). `block_finished` fires when a block transitions out of
`in_progress` (Task 34), i.e. its `CommandFinished` OSC 133 `D` mark has
been seen. `pane_closed` is always the last event on a subscription — sent
once, immediately before the server closes its end of the connection, when
the subscribed pane closes (user closed it, its shell exited, the tab
closed, …). After `pane_closed`, nothing else is sent and the socket is
closed from the server side.

If the client disconnects first (closes its end, or the process dies), the
server's next attempt to deliver an event to that subscription fails
(`mpsc::Sender::send` returns `Err` because nothing is left to receive
into), and the server drops that subscription immediately — the mirror case
of `pane_closed`, so a dead client is never kept “subscribed” past its own
disconnect, and the *reverse* case (pane closes first) is handled by the
explicit `pane_closed` event above plus an immediate drop of that
subscription's channel on the server side, so neither direction leaves a
phantom entry.

## Error responses, general shape

Any request-verb response (everything except raw `subscribe` events) is
always one of:

```json
{"ok": true, "result": { ... }}
{"ok": false, "error": "<human-readable message>"}
```

A line that fails to parse as a known request at all (malformed JSON,
unknown `"op"`, missing required field) gets
`{"ok": false, "error": "invalid request: ..."}` and the connection stays
open for the next line (this is the one case that is not tied to a specific
verb, since the verb itself could not be determined).

## Known limitations (accepted scope, not bugs)

- `tab_id` is positional, not a stable handle (see `list_tabs` above).
- `read_pane` only reaches as far back as the terminal grid's own retained
  scrollback (the same content a human scrolling up in that pane could see
  today) — it does not walk a separate unbounded log.
- One `subscribe` per connection; no verb interleaving on a subscribed
  connection (see `subscribe` above).
- No authentication beyond same-UID — by design (Global Constraints: same
  user only, never cross-user, never network-reachable). There is
  deliberately no API-key/token layer on top, since the UID check already
  is the complete trust boundary this feature is scoped to.
