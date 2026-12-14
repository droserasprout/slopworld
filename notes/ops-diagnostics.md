# Diagnostics

[slopctl](../docs/src/reference/slopctl.md) owns log/status commands;
[troubleshooting](../docs/src/resources/troubleshooting.md) owns connection diagnosis.
[Capture](daemon-terminal-capture.md) owns exit evidence and reader recovery.

`slopctl doctor` reports host readiness from the daemon's own environment
(`doctor.rs`, `GET /api/doctor`): probes are read-only and time-boxed, and verdicts are pure
functions of the gathered facts. Its exit status (1 on any `fail`) is a contract for the
installer and container healthchecks; keep `fail` for checks that stop agents from starting
or the daemon from being reached, and use `warn` otherwise.

The `slopd` systemd service uses `Type=simple`: readiness requires a listener, not active status.
Its unit sets `SLOPD_LOG`; shell exports do not change the service filter. Sidecar logs
format both Docker output streams, including stderr in JSON and combined output.

Daemon CPU mixes Tokio capture/input work and dedicated audio threads. A busy runtime
thread cannot identify an agent. Tmux, control clients, and sandbox process trees have
separate accounting. Pane PIDs identify agent trees; configured resource limits add
systemd scopes that account for descendants. Unrestricted sessions lack that boundary.

Every API response carries `Server-Timing` (`request_timing.rs`): `lock` (session boundary
wait), `reload` (configuration reload), `body` (request buffering), `app` (the rest) and
`total`. The phases are disjoint. A boundary taken in a spawned task counts as `app`.
Requests over one second log at info under `slopd::requests`; `SLOPD_LOG=slopd::requests=debug`
logs every request. A request dropped before its response (client timeout, closed tab,
aborted fetch) logs as `cancelled request`, at info once it passed one second; slopctl gives
up after 60 s, so a hang shows up there. With `SLOPWORLD_DEBUG=1`, `perf` aggregates `http` and `http-lock` per route.
The browser client keeps its own wall times beside these phases
(`web/src/transport/requestTiming.ts`), on in development builds or with
`localStorage["slopworld.requestTiming"] = "1"`, and records aborted or failed fetches with
status 0 and an `outcome`. Read them with `slopRequests.summary()`. A
large client-minus-server gap means network or browser connection queueing, not daemon work.

Session holds of half a second or more log at info under `slopd::boundary`
with `shared`, their owner (call site, or the owned operation's type) and, inside an API
request, `request` (`METHOD route`); nested holds are not reported again. Every scoped
request waits behind an exclusive hold, and behind a shared one once an exclusive caller
queues, so check these lines first when scoped reads stall but `app` time is small.
The unit gives `slopd` `CPUWeight=400` against the tmux service's default, which holds
every agent. Weights only apply under CPU pressure (`/proc/pressure/cpu`).

A panic hook logs every panic through tracing with its thread name. Supervision is per
class (`fatal.rs`): a daemon-wide loop that ends, or a store lock poisoned mid-update (tasks,
client preferences), stops serving gracefully and exits non-zero, so the service manager
restarts the daemon and startup adopts the sessions. A panicking control reader drops its
mirror and reattaches after the capture retry delay. Latches cleared only at a task's normal
end (redraw queue, audio opener, Spotify feed) are cleared on unwind too. API failures carry
the whole `anyhow` chain to the client; 5xx replies and `ack_result` failures are logged.

Trace timers measure elapsed time, not thread CPU; counters measure work. Use CPU
samples and stacks for attribution. [Redeploy](daemon-redeploy.md) owns service
lifetimes; [sandbox](sandbox-isolation.md) owns resource limits.

Audio health warnings cover CPAL-reported output errors and the daemon's source queue.
PipeWire graph deadline misses can remain invisible to both; compare `pw-profiler`
or `pw-top` counters with the daemon logs before ruling out playback glitches.
Capture output-connection lifetime and suspend/resume when comparing runs: a fresh
connection can behave differently from a long-lived one under the same graph quantum.
The ignored `compares_sound_server_bridges` audio test drives both ALSA server paths
with muted OST through the production format negotiation and queue; set
`SLOPD_AUDIO_TEST_SOURCE` to reproduce a particular stream format. Its direct PipeWire
output is diagnostic-only and bypasses the supported-device policy. External graph
counters remain necessary.
