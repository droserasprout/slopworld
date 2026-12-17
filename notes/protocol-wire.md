# Wire coordination

`shared/slopworld.proto` owns messages; `shared/protocol.yaml` owns routes, mappings,
enums, and limits. `just generate-protocol` generates Rust protocol constants, TypeScript routes and the Rust HTTP
dispatcher; `slopd/build.rs` generates Rust messages. `just generate-api-docs` builds
the [API route reference](../docs/src/reference/api-routes.md) from router/type mappings. Its access
inventory reads named middleware families; handler checks still determine effective
access. Generators reject unresolved routes and inconsistent inventories. A route marked
`caller: true` resolves a task identity: the client may name one in the session header,
and a contract test keeps the marks in step with the handlers that read it.

Polled HTTP reads may be conditional: a reply carries an opaque `revision`, and a GET
with `since=REVISION` answers `unchanged` with an empty body while it is current. The
client keeps its held value for such a reply. Boards (`BoardCatalog`, revision stored in
SQLite) and the complete task list (`TasksReply`, per-process revision) use it. A board
read scoped by an agent's permissions folds its visible boards into the revision; other
views that depend on the caller's identity or permissions are never conditional. A board
read with `delta` answers an older revision with only the changed cards (see
[Project boards](project-boards.md)).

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
Deltas may arrive after an unsubscribe or a new run, since commands and frames cross
on the wire, so clients keep one baseline per pane for the socket's lifetime and
expand every live frame before dropping superseded ones. A base mismatch closes the
socket. Clients subscribe a pane only while it is visible: a subscription keeps its
reader at the watched (60 Hz) draw rate. Hidden panes keep their last screen and
resubscribe for a complete one. Unknown Protobuf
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
terminal subscriptions are released. The capture reader publishes a frame on the shared
event broadcast only while some socket watches that pane; unwatched panes keep rendering
for activity and update only the retained screen a later subscribe reads, so the ring's
rate follows what clients watch, not how many sessions run. Each socket drains the
shared event broadcast into its own outbox (`api/ws/outbound.rs`) without waiting for
its writer: frames of panes it does not watch are dropped and watched panes keep only their latest frame between
control events, so other panes' output cannot push a slow peer off the ring. Send
timeout/failure, broadcast lag, and more than 256 queued control events close the
socket so reconnect restores catalogs and terminal state; every write, the lag close
included, has the same deadline.
Kernel and proxy buffers accept frames far faster than a slow link drains them, so
coalescing alone never engages there and an echo queues behind seconds of other panes'
output. A client whose daemon reports `frame_acks` therefore acknowledges every message it
has handled (`AckReq`, a running count per socket), and the pump stops starting writes while
64 KiB is unacknowledged (`api/ws/flow.rs`); frames keep replacing each other in the outbox
meanwhile. Writes record their size before they go out, in wire order, so a count never
names an unrecorded message. A socket that has not acknowledged yet is never paced (older
clients); one that stops acknowledging for 15 s is closed.
Liveness rides on the same acknowledgements, not on WebSocket Ping: browsers hide Pings,
and the desktop bridge answers them only when it next writes. The pump sends a `Heartbeat`
event after 20 s without another write, and intake closes a socket that has received
nothing for 50 s, so a ghost peer gives up notification ownership, terminal sizes and
watches. The hub replaces a socket that has received nothing for 45 s, judged at two
looks 5 s apart so messages a waking page delivers late still count (`hub/liveness.ts`).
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

`paste` and `paste_prompt` have no reply. When the daemon refuses or cannot deliver one (no
image mount, stopped session, unknown prompt), it sends `command_failed` on that socket only,
after the terminal guard is released; the terminal pane shows it as feedback. A paste for a
stale run ID is dropped silently, since its screen is gone.

Jukebox stop requests may carry a unique `stop_token`. The daemon echoes it as
`stop_ack` only after both audio and ncspot have stopped under the transition guard.
A client requires its current token before starting local OST playback. Broadcast
playback snapshots do not retain acknowledgments. A failed direct reply closes the socket
so the client can repeat its handoff after reconnecting.
Broadcast audio snapshots come from a poll that runs only while a root WebSocket is
connected (a new one reads state in its initial snapshot): every 500 ms while playing,
2 s otherwise, and at once after any selection. Each poll can query tmux and dial ncspot,
so a player whose session is gone is latched as exited until Open Spotify or Stop.

WebSocket audio decoding maps the Protobuf command directly into a music change and its reply metadata.
Rejected commands pass through the same admission check before a caller receives an error.
Browser server controls require both `audio_playback` and `shared_audio_transport`
in the connection's capabilities. With no shared output open, `audio_playback` comes from a
host output probe cached for 30 s, so a newly attached device can take that long to appear.
Scoped (agent) sockets never receive capabilities and do not compute them. An older v2 peer can interpret an unknown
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
Leases expire by wall-clock time, so host suspend does not extend them. A lease
slides: a request carrying a trusted `Origin` (every write and socket upgrade) renews a
session past half its 30-day TTL and re-issues the cookie with a fresh `Max-Age` in
the same response. Requests without `Origin` never renew, since the cookie's `Path`
depends on the origin and the browser's copy must not expire before the lease. Live
leases watch the session's expiry, so an open socket follows a renewal. A revocation
the file cannot record answers 500, because a restart would restore the session.
A full session table answers pairing with 409. The WebSocket checks Origin on
browser upgrades and closes live sockets when their session expires or is revoked.
Native clients continue to present the daemon token header and send no Origin. A
token socket that does send one needs the same trusted Origin as a browser (loopback
http matching Host, or `SLOPD_WEB_URL`): Origin equal to Host alone is what a
DNS-rebound page presents through a token-injecting proxy. The dev proxy therefore
checks Host and Origin itself and forwards no Origin (`web/vite.config.ts`). Browser session
administration requires that root token header.

A browser session is root-equivalent: it can rewrite `daemon.token` and run host
commands. Revoking it does not undo access already used. Two traps:

- `SameSite=Strict` still sends the cookie on same-site subresources and same-origin
  navigations (an `<img>` in agent Markdown, another `localhost` port, a clicked
  link). `browser_auth::cookie_lease` admits a cookie only with
  `Sec-Fetch-Site: same-origin` and an expected destination: `empty` (fetch in `cors`
  or `same-origin` mode, which excludes `<a ping>`), `audio`/`video` on `/media/*`,
  and `font` on `/api/fonts/:hash`. Without Fetch Metadata (Safari < 16.4,
  Firefox < 90), a fetch must send `content-type: application/x-protobuf`, as every
  client fetch does, and an element GET a same-origin `Referer`. Any other
  `Sec-Fetch-Site` is refused. The WebSocket keeps its own Origin check. A new route
  loaded as an element needs an entry there, and element URLs must use `daemonPath`
  so the cookie's sub-path `Path` matches.
- Cookies ignore ports: on loopback every local server, including an agent's dev
  server under `network = host`, receives the cookie when the browser requests it.
  The cookie alone therefore opens only the element routes (`/media/*`,
  `/api/fonts/:hash`). Every other route and the WebSocket also need the pairing
  proof: `/pair/exchange` returns it in the body, `pairing/pair.js` keeps it in
  `localStorage` (bound to the origin, port included), and
  `transport/browserProof.ts` sends it as `x-slop-browser-proof`, or on the socket as
  the subprotocol `x-slop-browser-proof.<proof>`. A client fetch outside the transport
  must use `clientHeaders()`. Clients still must not load loopback URLs as Markdown
  images or other automatic subresources.
- `/pair/exchange` statuses are a contract with `pairing/pair.js` and the client's
  in-place prompt (`transport/pairing.ts`), which explain each one: 403 only for an
  untrusted origin (checked before the code, which stays valid), 401 a wrong or spent
  code, 409 a full session store.
- A browser's 401 from `auth` carries an `Error` whose `error` is a reason code
  (`browser_auth::refusal`): `browser-proof-missing` only when the cookie matches a
  live session, else `browser-session-ended`. Requests refused before the cookie is
  read (other sites, elements, writes without a trusted Origin) always get the
  latter, so they learn nothing about the cookie. The client never navigates away on
  a 401: the hub waits `unpaired` and `ui/pairing/PairAgain.tsx` pairs over the
  workspace, keeping drafts.
- For the same reason, daemons on one host name (native on 7717, sidecar on 7718, a
  tunnelled remote) would replace each other's cookie under a shared name. The name
  carries the port from `Host` (`slopworld_browser_7717`; no suffix on a default port,
  where a proxy path scopes it). A sibling port can still plant same-name cookies with
  longer paths, which browsers list first, so `cookie_lease` tries up to 16 values of
  its name before refusing. Behind a proxy path, the cookie's `Path` is
  the `SLOPD_WEB_URL` path.
- A proxy path is not a boundary. `localStorage` is per origin, so a page at another
  path on the `SLOPD_WEB_URL` origin reads the proof, and its same-origin fetches to
  the client's path carry the cookie, `Sec-Fetch-Site: same-origin` and the trusted
  Origin. The docs therefore require an origin of its own (SW-385); slopd does not
  enforce it.
