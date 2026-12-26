# Architecture

| Component | Owns | Source |
| --- | --- | --- |
| Client | Panels, terminal rendering and input, in browsers and the Tauri desktop shell | [`web/`](https://github.com/droserasprout/slopworld/tree/main/web) |
| Daemon (`slopd`) | Sessions, tmux, projects, files, Git, tasks, workers, sandboxes, terminal capture | [`slopd/src/`](https://github.com/droserasprout/slopworld/tree/main/slopd/src) |
| Host tools | `slopctl` | [`slopd/src/bin/`](https://github.com/droserasprout/slopworld/tree/main/slopd/src/bin) |
| Shared protocol | Protobuf messages | [`shared/`](https://github.com/droserasprout/slopworld/tree/main/shared) |
| Sidecar | Container image and compose file | [`docker/`](https://github.com/droserasprout/slopworld/tree/main/docker) |

In the daemon, `api/` owns transport, `application/state.rs` composes API state,
and `session/runtime.rs` coordinates live sessions and their operation guards.
Most daemon modules open with a comment that says what they own: start from
[`main.rs`](https://github.com/droserasprout/slopworld/blob/main/slopd/src/main.rs).
For the client, start from the
[client map](https://github.com/droserasprout/slopworld/blob/main/web/README.md).

The client sends Protobuf requests over HTTP and receives live events and terminal
frames over WebSocket; see the [API reference](../reference/api.md) and
[route inventory](../reference/api-routes.md). The daemon captures tmux output into
a terminal emulator and publishes cells; the client renders them and sends input back.

The daemon runs locally, on a remote Linux machine, or in a container next to the
client ([Sidecar mode](../installation/sidecar.md)). Replacing the container ends its
tmux sessions; persistent private state can remain.
