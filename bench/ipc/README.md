# IPC codec benchmark

Run `just BUILD=release bench-run ipc --run <name>` for one focused run.
`just BUILD=release bench-run gamefree --run <name>` includes IPC and daemon benchmarks
in one three-run result. `just bench-report --run <name>` renders saved CSVs;
`just bench-report --run <name> --baseline <older> --mode relative` compares them. Raw IPC CSVs and the
normalized metrics live under ignored `bench/results/<name>/`. The benchmark
starts no daemon service. You need Rust and protoc, plus the normal repository build
dependencies.

The benchmark measures Protobuf encode and decode of daemon events with prost 0.14.4,
the codec the daemon uses. Fixtures cover plain text, ANSI escape sequences, Unicode,
and a larger viewport. The benchmark asserts decoded data and re-encodes each fixture.
The four tracked `.textproto` fixtures are encoded with protoc into the run's temporary
directory; round-trip files are written there too. Successful runs remove that scratch
directory.

Each lane warms up for 300 operations, then records 21 batches of 1,000 operations.
p50/p95 are percentiles of batch averages, not individual-message tail latency. Fixture
construction is outside timed regions. The main report builds once. It reports the median
and min–max range of three run p50s/p95s.

These are codec measurements. They exclude kernel IPC, WebSocket framing and compression,
HTTP, terminal capture/rendering and cold configuration projection costs. They establish no
end-to-end latency claim. Git ignores the shared results directory, generated fixtures,
and compiler output.
