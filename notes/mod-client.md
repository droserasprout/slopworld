# Mod client ownership

> **Retired 2026-12-05.** The mod code this note describes was deleted after the TS client in `web/` reached verified parity. Its rules now live in `web/src/` (see the module headers there); keep this note only as history until the mod is gone.

`Client/SessionHub/` owns connection lifetime, cross-service subscriptions, and rename
handoffs. Feature services own their state and operations. Catalog models receive
collections from callers rather than reading the hub. `Endpoint` reads the selected
descriptor (by default `endpoints/local.toml`) independently of game settings. Remote descriptors support
HTTP and HTTPS. The descriptor path supplies the common prefix for HTTP routes
and the WebSocket handshake. The endpoint scheme selects plain or TLS WebSockets. TLS
authenticates the endpoint hostname before sending credentials.

`DaemonClient` is the static facade; `DaemonHttpTransport` owns admission, deadlines,
protocol I/O, and completions. Its pooled `HttpClient` disables proxy routing and automatic redirects so credentials
stay at the selected endpoint. The deadline includes admission and response-body reads. Failures prefer the daemon's
bounded Protobuf explanation. The facade retains one transport for the host lifetime;
other owners must settle callbacks before disposing theirs. Release request resources
and admission slots before exposing completion. Capture the endpoint and credential
snapshot when submitting a request, before background admission: queued mutations
must not follow a later endpoint switch. `MainThreadCompletions` delivers
callbacks without loss under per-frame budgets; Root.Update pumps it before the hub.
Old callback batches cannot spill into a new connection. Capabilities reset to unknown
on reconnect. An explicit unavailable Landlock capability queues a one-time popup
after loading finishes; unknown capability availability does not warn. Local socket
acceptance is not daemon acknowledgement.
The platform supplies endpoint resolution, HTTP client construction and the
asynchronous socket through IHubSocket. The browser host supplies credentials
on its same-origin bridge. The hub owns cancellation and generation checks for
connect results, including results that arrive after a replacement attempt.
Native shutdown radio commands use a bounded FIFO writer barrier before engine teardown.
It includes an in-flight write, reports timeout/disconnection, and does not claim a
daemon acknowledgement. Ordinary disconnect still discards pending input.

`DaemonConfigStore` owns shared endpoint-scoped configuration publication for both
hub refreshes and Settings reads. Request order and save boundaries reject stale
publication; page drafts settle their own operations independently. Shared accepted
config is isolated from mutable page drafts. Endpoint changes reset shared values.

Catalog pushes trigger authoritative HTTP reads rather than overwriting newer edits.
`SnapshotRequest` owns refresh revision checks and waiter settlement; services publish
snapshots. Refresh callers share the winning HTTP/push result. Launch handoffs wait
for a snapshot containing the session; older queued pushes cannot settle the handoff
or supersede its HTTP read. Rename keeps a temporary mapping until HTTP settlement,
preserving pawn, terminal, and selection without retaining removed sessions.

Rename, process `run_id`, and connection generation invalidate different identities.
Control/history/replies retain lossless backpressure; unsolicited screens may coalesce.
Subscriptions and input must not wait for earlier history capture. Services receive
clocks and error reporting from the coordinator rather than logging through the game.

See [wire](protocol-wire.md), [terminal](mod-terminal.md), [readers](mod-file-readers.md),
[Settings](ui-settings.md), and [C# tests](test-csharp.md) for feature and test boundaries.
