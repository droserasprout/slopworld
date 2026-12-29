# Wire coordination

Clients send Protobuf requests over HTTP and receive events and terminal frames over one
WebSocket.

- `shared/slopworld.proto` owns messages. `shared/protocol.yaml` owns routes, mappings,
  enums and limits.
- `just generate-protocol` generates the Rust protocol constants, the TypeScript routes and
  the Rust HTTP dispatcher. `slopd/build.rs` generates the Rust messages.
- `just generate-api-docs` builds the [route
  reference](../docs/src/reference/api-routes.md). Its access column reads named middleware
  families, but the checks in handlers still decide access.
- `application/events.rs` owns event payloads and the encoding cache, and `api/events.rs`
  converts them. Application services own neither transport nor lifecycle policy.

## Schema rules

- Never reuse a field number. Keep optional presence where an omitted field selects a daemon
  default.
- Peers use the current schema. HTTP has no version negotiation.
- Unknown Protobuf fields stay readable, but an unexpected Serde key inside the daemon fails
  the conversion. Recovery fields of the storage must not leak into replies.
- A route marked `caller: true` resolves a task identity, which the client may name in the
  session header.

## Conditional reads

A polled reply may carry an opaque `revision`. A GET with `since=REVISION` then answers
`unchanged` with an empty body while it is current. Boards and the complete task list use
this. A view that depends on the caller must not be conditional. The one exception is a
board read scoped by an agent's permissions, whose
[revision](project-boards.md#reading-and-writing) names the visible boards.

## Live screens

A subscription with `row_delta` receives changed rows instead of complete frames
(`api/ws/deltas.rs`).

- `shift` in a delta is only the cheapest encoding; `scrolled` says how far the screen
  really scrolled.
- Commands and frames cross on the wire, so a delta may arrive after an unsubscribe or a new
  run. Clients keep one baseline per pane for the socket's lifetime and expand every live
  frame before they drop superseded ones. A base mismatch closes the socket.
- Clients subscribe a pane only while it is visible, because a subscription keeps its reader
  at the full draw rate.
- Deleting or renaming a session retires its subscriptions, and a reused name needs a new
  one. Stopping a retained session keeps them.

Terminal rows carry SGR and OSC styling and CHA columns. A scalar normally advances one
cell. The private `CSI <scalar-count>;<cell-width> z` introduces a cell made of several
scalars, and its count is bounded by the remaining payload. CHA after a wide glyph keeps its
occupied end even at a trimmed tail. Parsing, sprites, selection and copy must keep the
daemon's columns and the original text.

## Slow peers and backpressure

Live screens may coalesce. Replies and control events keep their order. Each socket drains
the shared event broadcast into its own outbox (`api/ws/outbound.rs`) without waiting for
its writer, and the capture reader publishes a frame only while some socket watches that
pane, so output that nobody watches cannot push a slow peer off the broadcast. A stalled
socket is closed, and the reconnect restores catalogs and screens.

Every close that the daemon decides on goes through `evict`, which logs the reason. Unless
the socket itself is blocked, `evict` also sends the reason with code 4000, and the client
shows it.

Kernel and proxy buffers accept frames much faster than a slow link drains them, so an echo
would wait behind seconds of other output. The client therefore acknowledges every message
it handled (`AckReq`, a running count), and the daemon starts no write while too much is
unacknowledged (`api/ws/flow.rs`).

The same acknowledgements prove that a peer is alive. WebSocket Ping cannot, since browsers
hide it and the desktop bridge answers only when it next writes. The hub replaces a silent
socket too, and looks twice, so messages that a waking page delivers late still count.

A connection queues four history captures and drops any beyond them without an answer, so
the client budgets its requests across panes. A capture must not block input or switching
panels.

**Compression.** `slopworld.protobuf.v2.deflate` compresses the daemon's messages as one
stream per socket, under the writer lock, so encoding order is wire order. A lost segment
closes the socket. tungstenite 0.24 rejects an offer list that contains spaces.

## Paste and keys

Paste and keys may carry a run ID. A paste for a stale run is dropped silently, since its
screen is gone. [Clipboard](daemon-clipboard.md) owns both directions of the clipboard.

`paste` and `paste_prompt` have no reply. When the daemon refuses one or cannot deliver it,
it sends `command_failed` on that socket and the pane shows it.

## Audio

- A poll can query tmux and dial ncspot, so a player whose session is gone is latched as
  exited until Open Spotify or Stop.
- The daemon resolves commands against its current selection and gain, under the player's
  transition guard. Selecting a source keeps the gain only with `keep_volume`.
- `active` includes an opening decoder, an output that is recovering and an open Spotify
  terminal, so Pause can cancel a source that is still silent.
- `audio_playback` comes from a cached probe of the host's output, so a newly attached
  device takes a moment to appear. It is separate from the relay, which works without a host
  output.
- A rejected command answers only its own socket, with the current state and `error` set. If
  that reply cannot be sent, the socket closes so that the client can try again.

The radio and Spotify relays use root-only media endpoints outside the Protobuf dispatcher,
documented in the [HTTP contract](../docs/src/reference/api.md#radio-relay). Every station
fetch connects only to public addresses (`audio/station_reach.rs`), unless the catalog URL
itself names a local host. An HTTP proxy in the daemon's environment resolves names itself
and bypasses that check.

## Browser sessions

Pairing exchanges a one-time code for an HttpOnly cookie on the same origin.
`application/browser_sessions.rs` owns sessions and `api/browser_auth.rs` cookies and
origins. Rotating the root token revokes every session.

**A browser session is equivalent to root.** It can rewrite `daemon.token` and run host
commands, and revoking it does not undo what it did.

A lease expires by wall-clock time, so suspending the host does not extend it. Requests
without a trusted `Origin` never renew it: the cookie's `Path` depends on the origin, and
the browser's copy must not expire before the lease. A revocation that cannot be saved
answers 500, because a restart would restore the session.

### What a cookie alone may do

`SameSite=Strict` still sends the cookie with same-site subresources and same-origin
navigation: an `<img>` in an agent's Markdown, another port on `localhost`, a clicked link.
`browser_auth::cookie_lease` therefore admits a cookie only with `Sec-Fetch-Site:
same-origin` and an expected destination. **A new route that is loaded as an element needs
an entry there,** and its URL must use `daemonPath` to match the cookie's `Path`.

Cookies also ignore ports. On loopback, every local server receives the cookie when the
browser visits it, including an agent's development server under `network = host`. The
cookie alone therefore opens only the element routes (`/media/*` and `/api/fonts/:hash`).
Everything else also needs the pairing proof, which the client keeps in `localStorage`,
bound to the port. A fetch outside the transport must use `clientHeaders()` to send it.
Clients still must not load loopback URLs as Markdown images or other automatic
subresources.

Behind a proxy path, the cookie's `Path` is the path of `SLOPD_WEB_URL`. **A proxy path is
not a boundary.** `localStorage` belongs to the origin, so a page at another path can read
the proof, and its fetches carry everything that the daemon checks. The docs therefore
require an origin of its own; slopd does not enforce it.

### WebSocket origins

Native clients send the token header and no `Origin`. A token socket that does send one
needs a trusted origin: loopback HTTP matching `Host`, or `SLOPD_WEB_URL`. An `Origin` that
merely equals `Host` is what a DNS-rebound page presents through a proxy that adds the
token. The development proxy therefore checks both itself and forwards no `Origin`
(`web/vite.config.ts`).

### Refusals

Statuses of `/pair/exchange` are a contract with `pairing/pair.js` and
`transport/pairing.ts`, which explain each one: 403 only for an untrusted origin, checked
before the code, which stays valid; 401 for a wrong or spent code; 409 for a full session
store.

A browser's 401 carries a reason. `browser-proof-missing` appears only when the cookie
matches a live session. Everything else gets `browser-session-ended`, so it learns nothing
about the cookie. The client never navigates away on a 401. It pairs again over the
workspace and keeps drafts.
