# Daemon source map

Paths are relative to `slopd/src/`. Module declarations own the file inventory, and each
module's `//!` header states what it owns.

| Area | Responsibility |
| --- | --- |
| `main.rs`, `application/startup.rs` | Service startup and recovery ordering. |
| `application/` | Feature coordination, accepted configuration, catalogs and shared services. Session adapters supply identity and guards; the API owns wire encoding. |
| `application/workspace.rs` | Configuration transactions, endpoint publication and the worktree gate. |
| `api/` | Routing, authentication, HTTP and Protobuf conversion, and the WebSocket. See [wire](protocol-wire.md). |
| `session/` | Live identity, lifecycle, input, capture, activity and client views. The runtime receives focused service handles, not application containers. See [state](daemon-session-state.md) and [lifecycle](daemon-session-lifecycle.md). |
| `emu/`, `tmux/` | Terminal mirror and tmux transport. See [capture](daemon-terminal-capture.md) and [tmux](daemon-tmux.md). |
| `config/`, `storage/` | Validation, accepted records, persistence and recovery. See [configuration stores](daemon-config-stores.md). |
| `files/`, `git/` | Host file operations and restricted Git. See [file access](daemon-file-access.md) and [Git](daemon-git.md). |
| `worktrees/` | Checkout records, Git effects and rollback guards. See [worktrees](daemon-worktrees.md). |
| `checks/`, `application/checks.rs` | Project check runs. A check's command comes only from the daemon config, never from checkout files. One run at a time across the host. |
| `tasks/`, `application/finish_gate.rs`, `credentials.rs` | Task policy and persistence, the checks a finish waits for, and agent credentials. See [tasks](agent-tasks.md) and [permissions](agent-grants.md). |
| `sandbox/`, `presets.rs`, `presets/`, `profiles.rs` | Sandbox construction, private state, preset catalogs and app profiles. See [sandbox](sandbox-isolation.md) and [presets](daemon-presets.md). |
| `agent_templates/`, `prompt/` | Portable templates and prompt composition. See [templates](daemon-agent-templates.md) and [library](daemon-library.md). |
| `application/boards/` | Boards, cards and their SQLite store. See [boards](project-boards.md). |
| `flows/`, `application/flows.rs`, `application/flow_events/` | Flows, their store and the event journal. See [engine](flows-engine.md) and [journal](flows-journal.md). |
| `application/inbox.rs`, `application/notifications.rs` | Decisions, alerts and notification policy. See [notifications](agent-notifications.md). |
| `doctor.rs` | Read-only host checks behind `GET /api/doctor`. See [diagnostics](ops-diagnostics.md). |
| `desktop.rs` | Snapshots of the desktop environment for sandbox sockets and variables. |
| `music/`, `audio/`, `jukebox.rs` | Playback transitions, audio output and stations. The client side is `web/src/views/jukebox/`. |
| `usage/` | Provider polling. See [usage](daemon-usage.md). |
| `shared/`, `process.rs`, `paths.rs`, `clock.rs`, `digest.rs` | Shared wire types, bounded child processes, filesystem helpers, epoch time and content hashes. Latency uses its own monotonic clock. |
| `bin/` | `slopctl`. |

Worker coordination is in [workers](daemon-workers.md). Test and coverage guidance is in
[build boundaries](build-commands.md).

## slopctl

`bin/slopctl/cli.rs` owns the command tree, and command modules own their arguments and
remote execution. The binary answers help, completions, paths and logs before it loads
credentials.

Clap parses options before task text, so the positionals of a task update are always its
note. The task comes from `--id` or the injected task ID.
