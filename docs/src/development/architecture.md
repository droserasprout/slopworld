# Architecture

SlopWorld is a daemon that runs the agents and a client that shows them. The daemon runs on
your machine, on a remote Linux machine or in a [container](../installation/sidecar.md).

| Component | Owns | Source |
| --- | --- | --- |
| Client | Panels, terminal rendering and input, in browsers and the Tauri desktop shell | [`web/`](https://github.com/droserasprout/slopworld/tree/main/web) |
| Daemon (`slopd`) | Sessions, tmux, projects, files, Git, tasks, workers, sandboxes, terminal capture | [`slopd/src/`](https://github.com/droserasprout/slopworld/tree/main/slopd/src) |
| Host tools | `slopctl` | [`slopd/src/bin/`](https://github.com/droserasprout/slopworld/tree/main/slopd/src/bin) |
| Shared protocol | Protobuf messages | [`shared/`](https://github.com/droserasprout/slopworld/tree/main/shared) |
| Sidecar | Container image and compose file | [`docker/`](https://github.com/droserasprout/slopworld/tree/main/docker) |

## Data flow

The client sends Protobuf requests over HTTP and receives live events and terminal frames
over a WebSocket. The daemon feeds the output of tmux into a terminal emulator and publishes
the cells. The client draws them and sends input back. See the [API
overview](../reference/api.md) and the [API routes](../reference/api-routes.md).

## Where to start reading

In the daemon, start from
[`main.rs`](https://github.com/droserasprout/slopworld/blob/main/slopd/src/main.rs). Most
modules open with a comment that says what they own. `api/` handles transport,
`application/state.rs` puts the API's state together, and `session/runtime.rs` coordinates
live sessions and guards the operations on them.

In the client, start from the [client
map](https://github.com/droserasprout/slopworld/blob/main/web/README.md).
