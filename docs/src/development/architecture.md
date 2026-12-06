# Architecture

SlopWorld is a workspace for coding agents. The TypeScript client presents
sessions in the browser or desktop app; the Rust daemon, `slopd`, manages the processes
and host resources behind them.

## Components and ownership

| Component | Responsibility | Source |
| --- | --- | --- |
| Client | Workspace panels, terminal rendering, and user input in browsers and the Tauri desktop shell | [`web/`](https://github.com/droserasprout/slopworld/tree/main/web) |
| Daemon | Session lifecycle, projects, files, Git operations, tasks, workers, sandbox configuration, and terminal capture | [`slopd/src/`](https://github.com/droserasprout/slopworld/tree/main/slopd/src) |
| Host tools | `slopctl` access to daemon operations | [`slopd/src/bin/`](https://github.com/droserasprout/slopworld/tree/main/slopd/src/bin) |
| Shared protocol | Protobuf messages exchanged by the daemon and clients | [`shared/`](https://github.com/droserasprout/slopworld/tree/main/shared) |
| Sidecar | Container image and compose file for the daemon and its runtime dependencies | [`docker/`](https://github.com/droserasprout/slopworld/tree/main/docker) |

Within the daemon, `api/` owns transport and request handling, while
`application/state.rs` composes API state and application feature dependencies.
`session/runtime.rs` coordinates live sessions and their operation guards. Configuration,
persistence, sandbox construction, Git operations, and terminal emulation have
separate owners. The [daemon source map](https://github.com/droserasprout/slopworld/blob/main/notes/daemon-files.md)
and [client map](https://github.com/droserasprout/slopworld/blob/main/web/README.md)
identify the focused entry points for implementation work.

## Requests and live updates

The client talks to the daemon over HTTP and WebSocket using Protobuf messages.
HTTP carries requests and responses; WebSocket carries live events and terminal
traffic. The client maintains views of daemon state and renders them in the
workspace. Connection coordination and presentation belong to the client;
host operations and session management belong to the daemon.

See the [API reference](../reference/api.md) for authentication and transport
contracts, and the [route inventory](../reference/api-routes.md) for available
operations.

## Sessions and terminals

The daemon manages tmux sessions and builds agent sandboxes. Its terminal capture
pipeline feeds a terminal emulator and publishes the resulting state to clients.
The client renders terminal cells and sends user input back.

Session lifecycle and terminal display are separate concerns.
For their user-facing behavior, see [Session lifecycle](../agents/session-lifecycle.md)
and [Input and panes](../terminals/terminal-interface.md). Sandbox access boundaries are described
in the [Security model](../sandbox/security.md).

## Daemon deployment

The daemon can run directly on the client's machine or on a remote Linux machine.
The client connects to the selected daemon over HTTP and WebSocket.

In sidecar mode, the client runs on the host and connects to a Docker container
running the daemon, tmux, and agent sandboxes. Workspace paths must match between
the host and container. Container tooling lives in `docker/`.

Replacing the container ends its tmux processes, while persistent private state
can remain. See [Sidecar mode](../installation/sidecar.md) for setup and lifecycle procedures.
