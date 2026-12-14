# Benchmarks

`just BUILD=release bench-run SUITE --run NAME` builds `slopd` once and runs a suite:
`daemon`, `http`, or `all` (three repetitions). `just bench-report --run NAME` renders the
saved CSVs; add `--baseline OLDER --mode relative` to compare. Results live under the
ignored `bench/results/NAME/`. Comparisons need the same build and host.

## Daemon suite

`slopd --perf-bench` (`slopd/src/benchmark/`). Warmed, in-process microbenchmarks: terminal
emulator feed and render, frame hashing, WebSocket encoding, storage scaling, board reads
(full, summary, delta and one card, on boards of 500 and 5,000 cards), and Git status.
Values are microseconds per operation, p50/p95 over batches. The Git cases run the real
`git` children of `GET /api/git` on fixture repositories, so they include process startup
and depend on host load. Use them to locate cost, not as request latency.

## HTTP suite

`bench/http_load.py` starts a throwaway `slopd` with a private data root, configuration and
tmux server, registers fixture checkouts as projects, and sends requests through a pool of
six keep-alive connections, like a browser over HTTP/1.1. Scenarios:

- `idle`: one request at a time over the read routes, the floor per route.
- `polling`: the web client's periodic reads (Git per checkout, boards, tasks, worktrees),
  sped up by `BENCH_HTTP_SPEED` (default 5) for `BENCH_HTTP_SECONDS` (default 15).
- `polling-writes`: the same plus Git stage/unstage and preference saves, which hold the
  exclusive session boundary.
- `busy-output`: polling while four host shells print about a megabyte per second each
  (`BENCH_HTTP_NOISY_SHELLS`).
- `busy-cpu`: polling while one busy-loop process per CPU runs. It occupies the whole host
  for `BENCH_HTTP_SECONDS`; do not run it on a machine someone is using.

Each route reports, in milliseconds:

- `client`: the round trip to the last body byte.
- `queue`: how long a scheduled request waited for a free connection.
- `server-*`: the daemon's `Server-Timing` phases (see [diagnostics](../notes/ops-diagnostics.md)).

`slow-requests.log` in the raw output keeps the daemon's slow-request lines. The fixtures
are small, and boards and tasks are empty. The suite shows contention and per-route cost,
not the latency of a real workspace.
