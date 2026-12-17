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

Within the daemon, `api/` owns transport and request handling,
`application/state.rs` composes API state and feature dependencies, and
`session/runtime.rs` coordinates live sessions and their operation guards.
Configuration, persistence, sandbox construction, Git operations, and terminal
emulation have separate owners. Start implementation work from the
[daemon source map](https://github.com/droserasprout/slopworld/blob/main/notes/daemon-files.md)
or the [client map](https://github.com/droserasprout/slopworld/blob/main/web/README.md).

## Requests and live updates

The client talks to the daemon in Protobuf messages: HTTP carries requests and
responses, WebSocket carries live events and terminal traffic. The client keeps
views of daemon state, coordinates connections and renders the workspace; host
operations and session management belong to the daemon.

See the [API reference](../reference/api.md) for authentication and transport
contracts, and the [route inventory](../reference/api-routes.md) for available
operations.

## Sessions and terminals

The daemon manages tmux sessions and builds agent sandboxes. Its terminal capture
pipeline feeds a terminal emulator and publishes the resulting state to clients,
which render the cells and send input back. For user-facing behavior, see
[Session lifecycle](../agents/session-lifecycle.md),
[Input and panes](../terminals/terminal-interface.md), and the
[Security model](../sandbox/security.md) for sandbox boundaries.

## Daemon deployment

The daemon runs on the client's machine or on a remote Linux machine. In sidecar
mode, the client runs on the host and connects to a container running the daemon,
tmux, and agent sandboxes; workspace paths must match between host and container.
Replacing the container ends its tmux processes, while persistent private state can
remain. See [Sidecar mode](../installation/sidecar.md).
