# Diagnostics

[slopctl](../docs/src/reference/slopctl.md) documents the log and status commands, and
[troubleshooting](../docs/src/resources/troubleshooting.md) covers connections.
[Capture](daemon-terminal-capture.md) owns exit evidence and reader recovery.

## Is the daemon healthy?

`slopctl doctor` reports host readiness from the daemon's own environment (`doctor.rs`,
`GET /api/doctor`). Its probes are read-only and limited in time, and its verdicts are pure
functions of the facts gathered. The exit status is a contract with the installer and
container health checks: 1 on any `fail`. Keep `fail` for what stops agents from starting or
the daemon from being reached, and use `warn` for the rest.

The systemd unit is `Type=simple`, so readiness means a listener, not an active unit. The
unit sets `SLOPD_LOG`, and an export in a shell does not change it. Sidecar logs combine
both Docker output streams, including in JSON.

## Slow requests

Every API reply carries `Server-Timing` with disjoint phases: `lock` (waiting for the
session boundary), `reload` (configuration), `body` (buffering the request), `app`
(everything else) and `total`. A boundary taken in a spawned task counts as `app`. See
`request_timing.rs`.

- Slow requests log at info under `slopd::requests`, and `SLOPD_LOG=slopd::requests=debug`
  logs all of them. A request dropped before its reply logs as `cancelled request`.
  `slopctl` gives up after 60 s, so a hang shows up there.
- With `SLOPWORLD_DEBUG=1`, `perf` aggregates `http` and `http-lock` per route.
- The browser client keeps its own times (`web/src/transport/requestTiming.ts`) in
  development builds or with `localStorage["slopworld.requestTiming"] = "1"`. Read them with
  `slopRequests.summary()`. When the client's time is much longer than the daemon's, the
  request waited in the network or the browser.
- Long session holds log under `slopd::boundary` with their owner. Every scoped request
  waits behind an exclusive hold, and behind a shared one once an exclusive caller queues.
  Look here first when scoped reads stall but `app` is small.

## CPU

The daemon's CPU time mixes Tokio's capture and input work with dedicated audio threads, so
a busy runtime thread does not identify an agent. Tmux, its control clients and the
sandboxes are separate processes. A pane's PID identifies an agent's process tree. Resource
limits add a systemd scope that accounts for descendants; a session without limits has no
such boundary.

The unit gives `slopd` a higher `CPUWeight` than the tmux service, which holds every agent.
Weights apply only under CPU pressure (`/proc/pressure/cpu`).

Trace timers measure elapsed time and not thread CPU. Counters measure work. Use CPU samples
and stacks to attribute load.

## Panics and faults

A panic hook logs every panic with its thread name. What happens next depends on what broke:

- When a daemon-wide loop ends, or a panic poisons a store's lock in the middle of an
  update, the daemon stops serving and exits non-zero (`fatal.rs`). The service manager
  restarts it, and startup adopts the sessions.
- A control reader that panics drops its mirror and attaches again after the retry delay.
- Latches that a task normally clears at its end (the redraw queue, the audio opener and the
  Spotify feed) are cleared on unwind too.

API failures carry the whole `anyhow` chain to the client. 5xx replies and `ack_result`
failures are logged.

## Audio

Audio warnings cover output errors that CPAL reports and the daemon's own source queue.
PipeWire can miss graph deadlines without either noticing, so compare `pw-profiler` or
`pw-top` with the daemon's logs before you rule out glitches. When comparing runs, note how
long the output connection has been open and whether the host was suspended: a fresh
connection can behave differently from an old one.

The ignored test `compares_sound_server_bridges` plays the soundtrack, muted, over both ALSA
server paths through the production format negotiation and queue. `SLOPD_AUDIO_TEST_SOURCE`
selects another source. Its direct PipeWire output is only for diagnosis and bypasses the
supported-device policy.
