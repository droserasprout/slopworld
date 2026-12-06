# Wire coordination

`shared/slopworld.proto` owns messages; `shared/protocol.yaml` owns routes, mappings,
enums, and limits. `just generate-protocol` generates Rust protocol constants, TypeScript routes and the Rust HTTP
dispatcher; `slopd/build.rs` generates Rust messages. `just generate-api-docs` builds
the [API route reference](../docs/src/reference/api-routes.md) from router/type mappings. Its access
inventory reads named middleware families; handler checks still determine effective
access. Generators reject unresolved routes and inconsistent inventories. A route marked
`caller: true` resolves a task identity: the client may name one in the session header,
and a contract test keeps the marks in step with the handlers that read it.

Never reuse field numbers. Preserve optional presence when omission selects a daemon
default. Peers use the current v2 schema: HTTP has no version negotiation, while
WebSockets negotiate `slopworld.protobuf.v2` and carry binary frames. Clients may also offer
`slopworld.protobuf.v2.deflate`, which compresses daemon messages as one stream per
socket (`shared/socket_deflate.rs`). The daemon compresses under the writer lock so encode order is
wire order. A lost segment or decode error desynchronizes the stream and closes the
socket. tungstenite 0.24 rejects offer lists that contain spaces.

A subscription with `row_delta` opts that pane into live row deltas on this socket,
once the subscription is authorized. `api/ws/deltas.rs` keeps the last delivered live
frame per pane and stages each projection under the writer lock, committing it only
after the sink accepts the message. Subscriptions change outside that lock, so a
(re)subscribe or unsubscribe discards a staged frame of its pane. A delta carries `base_seq`, an upward `shift`, and the changed rows. The `shift` is only
the cheapest encoding; how far the screen scrolled is `scrolled`. History
replies, geometry changes, and the first frame after (re)subscribing stay complete.
Deltas may still arrive after an unsubscribe or a new run, because commands and frames
cross on the wire. Clients therefore keep one baseline per pane for the socket's
lifetime and expand every live frame, shown or not, before dropping superseded
frames. A base mismatch closes the socket. Clients subscribe a pane only while it is
shown on a shown page: inactive group tabs and background browser tabs unsubscribe,
keep their last screen, and subscribe again when shown, which returns a complete
screen. A subscription keeps its reader at the watched (60 Hz) draw rate, so a hidden
one would cost full rate for nothing. Unknown Protobuf
fields remain readable; unexpected internal Serde keys fail conversion. Storage-only
recovery fields must not leak into responses.

`application/events.rs` owns payloads and the encoding cache; `api/events.rs` converts
to Protobuf. Application services do not own transport or lifecycle policy. Live screens
may coalesce; replies/control events retain ordering. A connection queues four
history captures; a request beyond them is dropped unanswered, like a capture with no
screen, and the client budgets its requests across panes. History capture must not block
input or panel switching. The WebSocket connection owns both intake and outbound
pumping. Writer completion stops new intake and cancels commands waiting for admission;
admitted commands retain their guards through effects and cleanup before the socket and
terminal subscriptions are released. Each socket drains the shared event broadcast
into its own outbox (`api/ws/outbound.rs`) without waiting for its writer: frames of
panes it does not watch are dropped on receipt, and watched panes keep only their
latest frame between control events, so a slow peer is not pushed off the ring by
other panes' output. Send timeout/failure, broadcast lag, and more than 256 control
events waiting for one socket close it so reconnect restores catalogs as well as
terminal state; every write, the lag close included, has the same deadline.
Deleting or renaming a session retires its watch generation and wakes socket intake to release
the subscription. A reused name requires a fresh subscription; stopping a retained
session preserves its subscriptions.

Terminal rows carry SGR/OSC styling and CHA columns. Scalars normally advance one
cell; private `CSI <scalar-count>;<cell-width> z` introduces a complete multi-scalar cell; counts
are bounded by remaining payload, not a fixed cluster size. CHA after a wide glyph
retains its occupied end even at a trimmed tail. Parsing, sprite joins, selection,
and copy preserve daemon columns and original text.

Application OSC 52 copies use root-only `clipboard` control events, filtered by current
terminal subscriptions and carrying a run ID. The client writes its desktop selection.
These events retain order and are never part of reconnect snapshots.

Optional run IDs on paste/keys protect clipboard round trips in addition to queue
identity checks. Optional `paste.image_data` uploads bounded image bytes; it requires
root authority and a current run ID, and takes precedence over text. Text paste never
imports daemon-host files. [Clipboard](daemon-clipboard.md) owns import policy;
[grants](agent-grants.md) owns access.

Jukebox stop requests may carry a unique `stop_token`. The daemon echoes it as
`stop_ack` only after both audio and ncspot have stopped under the transition guard.
A client requires its current token before starting local OST playback. Broadcast
playback snapshots do not retain acknowledgments. A failed direct reply closes the socket
so the client can repeat its handoff after reconnecting.

WebSocket audio decoding maps the Protobuf command directly into a music change and its reply metadata.
Rejected commands pass through the same admission check before a caller receives an error.
Browser server controls require both `audio_playback` and `shared_audio_transport`
in the connection's capabilities. An older v2 peer can interpret an unknown
transport action as a volume-only write. Desktop volume and selection writes
default to zero when the scalar is absent. Browser source selections explicitly
set `keep_volume`. Play, pause and navigation always preserve gain.
The daemon resolves these commands against its current selection and gain under
the player transition guard. Audio snapshots include the resumable selection,
including after pause. The `active` flag includes an opening decoder, output
recovery, or an open Spotify terminal, so Pause can cancel a silent source.
A browser Spotify selection can carry a `request_id`. Only the requesting socket
receives that ID in its success or failure reply. Reconnect snapshots omit it.
Relay capability is independent of host output capability.

The radio and Spotify relays use four root-only media endpoints (each stream and its
title) outside the Protobuf dispatcher.
Root-token rotation retires opening and active relay listeners.
The host forwards the station media type and supplies its daemon credential.
A response owns its upstream read and listener-scoped ICY title through disconnect.
Every station fetch (relay, shared player, recognition) connects only to public
addresses, checked after DNS for each redirect hop and playlist entry
(`audio/station_reach.rs`), unless the catalog URL itself names a local host. An HTTP
proxy from the daemon environment resolves targets itself and bypasses that check.
[HTTP contract](../docs/src/reference/api.md#radio-relay) covers the query fields.

Browser pairing exchanges a one-time code on the same origin for an HttpOnly
cookie. Cookie sessions persist in `browser-sessions.json` (token hashes only) and
survive restarts while the root token is unchanged; rotating it revokes them all.
Leases expire by wall-clock time, so host suspend does not extend them. A revocation
the file cannot record answers 500, because a restart would restore the session.
A full session table answers pairing with 409. The WebSocket checks Origin on
browser upgrades and closes live sockets when their session expires or is revoked.
Native clients continue to present the daemon token header. Browser session
administration requires that root token header.

A browser session is root-equivalent: it can rewrite configuration, including
`daemon.token`, and run host commands. Revoking it does not undo access already used.
Two traps follow from the cookie's reach:

- `SameSite=Strict` still sends the cookie on same-site subresources and same-origin
  navigations: an `<img>` in agent-written Markdown, a page on another `localhost`
  port, a clicked link. `browser_auth::cookie_lease` therefore admits a cookie request
  only with `Sec-Fetch-Site: same-origin` and the client's own destination: `empty`
  (fetch, in `cors` or `same-origin` mode, which refuses `<a ping>`), plus
  `audio`/`video` on `/media/*` and `font` on `/api/fonts/:hash`. Engines without
  Fetch Metadata (Safari before 16.4, Firefox before 90) send no `Sec-Fetch-Site` at
  all; they prove a fetch with `content-type: application/x-protobuf`, which every
  client fetch sends (font catalog and JSON routes included), and an element GET with
  a same-origin `Referer`. A request that carries any other `Sec-Fetch-Site` is
  refused. The WebSocket upgrade keeps its own Origin check. Any new route that the
  browser loads as an element needs an entry there, and element URLs must be built
  with `daemonPath` so the cookie's sub-path `Path` matches.
- Cookies ignore ports. On a loopback host every other local server, including an
  agent's dev server under `network = host`, receives the cookie when the browser
  requests it, and can replay it with forged headers. Clients must not load
  loopback URLs as Markdown images or other automatic subresources. Behind a proxy
  path, the cookie's `Path` is the `SLOPD_WEB_URL` path, so other apps on that origin
  do not receive it.
