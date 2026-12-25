# Wire coordination

Clients send Protobuf requests over HTTP and receive events and terminal frames over one
WebSocket.

- `shared/slopworld.proto` owns messages. `shared/protocol.yaml` owns routes, mappings,
  enums and limits.
- `just generate-protocol` generates the Rust protocol constants, the TypeScript routes and
  the Rust HTTP dispatcher. `slopd/build.rs` generates the Rust messages.
- `just generate-api-docs` builds the [route
  reference](../docs/src/reference/api-routes.md). Its access column reads named middleware
  families, but the checks in handlers still decide access. Generators reject unresolved
  routes and inconsistent inventories.
- `application/events.rs` owns event payloads and the encoding cache, and `api/events.rs`
  converts them. Application services own neither transport nor lifecycle policy.

## Schema rules

- Never reuse a field number. Keep optional presence where an omitted field selects a daemon
  default.
- Peers use the current schema. HTTP has no version negotiation. WebSockets negotiate
  `slopworld.protobuf.v2`.
- Unknown Protobuf fields stay readable, but an unexpected Serde key inside the daemon fails
  the conversion. Recovery fields of the storage must not leak into replies.
- A route marked `caller: true` resolves a task identity, which the client may name in the
  session header. A contract test keeps the marks in step with the handlers.

## Conditional reads

A polled reply may carry an opaque `revision`. A GET with `since=REVISION` then answers
`unchanged` with an empty body while it is current, and the client keeps its value. Boards
and the complete task list use this. A board read scoped by an agent's permissions folds its
visible boards into the revision. No other view that depends on the caller may be
conditional. Board [deltas](project-boards.md) build on the same revision.

## Live screens

A subscription with `row_delta` receives changed rows instead of complete frames.
`api/ws/deltas.rs` keeps the last delivered frame per pane, stages each projection under the
writer lock, and commits it only after the sink accepts the message. Subscriptions change
outside that lock, so subscribing again or unsubscribing discards a staged frame.

- A delta carries `base_seq`, an upward `shift` and the changed rows. `shift` is only the
  cheapest encoding; `scrolled` says how far the screen really scrolled.
- History replies, geometry changes and the first frame after a subscription are always
  complete.
- Commands and frames cross on the wire, so a delta may arrive after an unsubscribe or a new
  run. Clients keep one baseline per pane for the socket's lifetime and expand every live
  frame before they drop superseded ones. A base mismatch closes the socket.
- Clients subscribe a pane only while it is visible, because a subscription keeps its reader
  at the full draw rate. A hidden pane keeps its last screen and subscribes again for a
  complete one.
- Deleting or renaming a session retires its subscriptions, and a reused name needs a new
  one. Stopping a retained session keeps them.

Terminal rows carry SGR and OSC styling and CHA columns. A scalar normally advances one
cell. The private `CSI <scalar-count>;<cell-width> z` introduces a cell made of several
scalars, and its count is bounded by the remaining payload. CHA after a wide glyph keeps its
occupied end even at a trimmed tail. Parsing, sprites, selection and copy must keep the
daemon's columns and the original text.

## Slow peers and backpressure

Live screens may coalesce. Replies and control events keep their order.

Each socket drains the shared event broadcast into its own outbox (`api/ws/outbound.rs`)
without waiting for its writer. It drops frames of panes it does not watch and keeps only
the latest frame of the others between control events. The capture reader publishes a frame
only while some socket watches that pane. Output that nobody watches therefore cannot push a
slow peer off the broadcast. A send that times out, broadcast lag or too many queued control
events close the socket, and the reconnect restores catalogs and screens. Every write has
the same deadline, including the one that closes a lagging socket.

Kernel and proxy buffers accept frames much faster than a slow link drains them. Coalescing
alone would never start there, and an echo would wait behind seconds of other output. The
client therefore acknowledges every message it handled (`AckReq`, a running count), and the
pump starts no write while too much is unacknowledged (`api/ws/flow.rs`). A write records
its size before it goes out, so a count never names an unknown message. A socket that never
acknowledged is not paced; one that stops acknowledging is closed.

The same acknowledgements prove that a peer is alive. WebSocket Ping cannot, since browsers
hide it and the desktop bridge answers only when it next writes. The pump sends a
`Heartbeat` after a silence, and the daemon closes a socket from which it receives nothing,
so a dead peer gives up notification ownership, terminal sizes and watches. The hub replaces
a silent socket too. It looks twice, so messages that a waking page delivers late still
count (`web/src/hub/liveness.ts`).

The connection task owns both directions. When the writer ends, intake stops and commands
that wait for admission are cancelled. Admitted commands keep their guards through their
effects and cleanup before the socket and its subscriptions are released.

A connection queues four history captures and drops any beyond them without an answer, so
the client budgets its requests across panes. A capture must not block input or switching
panels.

**Compression.** A client may offer `slopworld.protobuf.v2.deflate`, which compresses the
daemon's messages as one stream per socket (`shared/socket_deflate.rs`). The daemon
compresses under the writer lock, so encoding order is wire order. A lost segment
desynchronizes the stream and closes the socket. tungstenite 0.24 rejects an offer list that
contains spaces.

## Paste and keys

Paste and keys may carry a run ID, which protects a clipboard round trip in addition to the
queue's identity check. A paste for a stale run is dropped silently, since its screen is
gone. `paste.image_data` takes precedence over text and needs root and a current run.
[Clipboard](daemon-clipboard.md) owns both directions of the clipboard.

`paste` and `paste_prompt` have no reply. When the daemon refuses one or cannot deliver it,
it sends `command_failed` on that socket, after releasing the terminal guard, and the pane
shows it.

## Audio

- Audio snapshots come from a poll that runs only while a root WebSocket is connected,
  faster while something plays. A selection also publishes at once. A poll can query tmux
  and dial ncspot, so a player whose session is gone is latched as exited until Open Spotify
  or Stop.
- The daemon resolves commands against its current selection and gain, under the player's
  transition guard. Play, pause and navigation keep the gain. Selecting a source keeps it
  only with `keep_volume`.
- `active` includes an opening decoder, an output that is recovering and an open Spotify
  terminal, so Pause can cancel a source that is still silent.
- `audio_playback` comes from a probe of the host's output that is cached while no output is
  open, so a newly attached device takes a moment to appear. It is separate from the relay,
  which works without a host output. Scoped sockets never receive capabilities.
- A stop may carry a `stop_token`, echoed as `stop_ack` once both audio and ncspot have
  stopped, and a Spotify selection may carry a `request_id`, echoed only to that socket.
  Snapshots carry neither. If such a reply cannot be sent, the socket closes so that the
  client can try again.

The radio and Spotify relays use root-only media endpoints outside the Protobuf dispatcher,
documented in the [HTTP contract](../docs/src/reference/api.md#radio-relay). Rotating the
root token ends their listeners. Every station fetch connects only to public addresses,
checked after DNS for each redirect and playlist entry (`audio/station_reach.rs`), unless
the catalog URL itself names a local host. An HTTP proxy in the daemon's environment
resolves names itself and bypasses that check.

## Browser sessions

Pairing exchanges a one-time code for an HttpOnly cookie on the same origin. Sessions
persist as token hashes in `browser-sessions.json` and survive restarts. Rotating the root
token revokes them all. Administering sessions requires the root token header.

**A browser session is equivalent to root.** It can rewrite `daemon.token` and run host
commands, and revoking it does not undo what it did.

A lease expires by wall-clock time, so suspending the host does not extend it. A request
with a trusted `Origin` renews a session past half of its lifetime and sends the cookie
again. Requests without one never renew: the cookie's `Path` depends on the origin, and the
browser's copy must not expire before the lease. An open socket follows a renewal and closes
when its session expires or is revoked. A revocation that cannot be saved answers 500,
because a restart would restore the session.

### What a cookie alone may do

`SameSite=Strict` still sends the cookie with same-site subresources and same-origin
navigation: an `<img>` in an agent's Markdown, another port on `localhost`, a clicked link.
`browser_auth::cookie_lease` therefore admits a cookie only with
`Sec-Fetch-Site: same-origin` and an expected destination. Browsers without Fetch Metadata
must send the Protobuf content type on a fetch, or a same-origin `Referer` for an element.
**A new route that is loaded as an element needs an entry there,** and its URL must use
`daemonPath` to match the cookie's `Path`.

Cookies also ignore ports. On loopback, every local server receives the cookie when the
browser visits it, including an agent's development server under `network = host`. The
cookie alone therefore opens only the element routes (`/media/*` and `/api/fonts/:hash`).
Everything else also needs the pairing proof:

- `/pair/exchange` returns the proof in its body, and `pairing/pair.js` keeps it in
  `localStorage`, which is bound to the port.
- `transport/browserProof.ts` sends it as the `x-slop-browser-proof` header, or as a
  subprotocol on the socket. A fetch outside the transport must use `clientHeaders()`.
- Clients still must not load loopback URLs as Markdown images or other automatic
  subresources.

Daemons on one host name would replace each other's cookie, so its name carries the port
from `Host` (`slopworld_browser_7717`), without a suffix on a default port. A sibling port
can still plant cookies of the same name with longer paths, which browsers send first, so
`cookie_lease` tries several values before it refuses. Behind a proxy path, the cookie's
`Path` is the path of `SLOPD_WEB_URL`.

**A proxy path is not a boundary.** `localStorage` belongs to the origin, so a page at
another path can read the proof, and its fetches carry everything that the daemon checks.
The docs therefore require an origin of its own; slopd does not enforce it.

### WebSocket origins

The socket checks `Origin` on browser upgrades. Native clients send the token header and no
`Origin`. A token socket that does send one needs a trusted origin: loopback HTTP matching
`Host`, or `SLOPD_WEB_URL`. An `Origin` that merely equals `Host` is what a DNS-rebound page
presents through a proxy that adds the token. The development proxy therefore checks both
itself and forwards no `Origin` (`web/vite.config.ts`).

### Refusals

Statuses of `/pair/exchange` are a contract with `pairing/pair.js` and
`transport/pairing.ts`, which explain each one: 403 only for an untrusted origin, checked
before the code, which stays valid; 401 for a wrong or spent code; 409 for a full session
store.

A browser's 401 carries a reason. `browser-proof-missing` appears only when the cookie
matches a live session. Everything else gets `browser-session-ended`, including requests
refused before the cookie is read, so they learn nothing about it. The client never
navigates away on a 401. It pairs again over the workspace (`ui/pairing/PairAgain.tsx`) and
keeps drafts.
