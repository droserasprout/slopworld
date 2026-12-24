# Daemon source map

Paths are relative to `slopd/src/`. Module declarations own the file inventory.

| Area | Responsibility |
| --- | --- |
| `main.rs`, `application/startup.rs` | Service startup and recovery ordering. `cli.rs` owns Clap syntax and help; main dispatches local CLI exits and benchmarks before loading configuration or starting services. |
| `application/` | Feature coordination, accepted configuration, catalogs, and shared services. Session adapters supply identity and operation guards; API owns wire encoding. |
| `application/workspace.rs` | Configuration transactions, endpoint publication, and the worktree mutation gate. |
| `api/` | Routing, authentication admission, HTTP/Protobuf conversion, and WebSocket transport. |
| `session/` | Live identity, lifecycle, input, capture, activity, and client views. The runtime receives focused service handles rather than application containers. |
| `config/`, `config/transactions/`, `storage/` | Configuration validation, accepted records, persistence, and recovery. See [configuration stores](daemon-config-stores.md). |
| `files/`, `git/` | Host file operations and restricted Git inspection. See [file access](daemon-file-access.md) and [Git](daemon-git.md). |
| `worktrees/` | Checkout records, Git effects, and rollback guards. Application coordinates operations; see [worktrees](daemon-worktrees.md). |
| `checks/` | Project check runs: records (`checks.json`, last 20 per worktree, and the rounds that run or just ended), the runner (process group, time limit, log tail) and the Git snapshot that fails a check which changed tracked files. `application/checks.rs` owns the one host-wide slot and the background run; `sandbox::prepare_check` the headless sandbox (worker identity, no credential or host control, no network unless asked, Git metadata read-only). Commands come from the daemon config only. |
| `application/finish_gate.rs` | The finish gate (SW-518): a recipient's `task finish` in a gated project's worktree sets the task `checking`, keeps the result in the task's `gate` record and queues the needed checks; a watcher settles the round (done with the verdict, back to `working` with the output as the worker's next input, or settled after `retries`). `tasks/service.rs` owns the transitions and refuses stale rounds; restart rearms `checking` tasks without counting an attempt. |
| `sandbox/`, `presets.rs`, `presets/` | Sandbox construction, private state, and preset catalogs. See [sandbox isolation](sandbox-isolation.md) and [presets](daemon-presets.md). |
| `agent_templates/`, `prompt/` | Portable templates and prompt substitution. Application owns catalog and launch coordination; see [templates](daemon-agent-templates.md) and [library](daemon-library.md). |
| `application/boards/` | [Project boards](project-boards.md), card operations and SQLite persistence. |
| `application/flow_events/` | The flow event journal: the workspace outbox (`events.sqlite3`), task, check, worktree and decision events, actor naming, retention and the wake-up the engine waits on. Card events are written by `application/boards/outbox.rs`. See [flows journal](flows-journal.md). |
| `flows/` | Flows: the Starlark API, step function, replay, checks, flow tests, evaluation children, the executor behind each call, decisions, diagram, templates, flow files (`library.rs`), flow policy (`access.rs`) and live checks (`workspace.rs`). See [flows engine](flows-engine.md). |
| `application/flows.rs` | The flow store: write lock, joint file and settings commits, the maintenance tick, approval requests through the Inbox (`flows_approval.rs`) and the engine's reads. See [flows engine](flows-engine.md#flow-store). |
| `tasks.rs`, `tasks/`, `credentials.rs` | Task policy/persistence and agent identity credentials. See [tasks](agent-tasks.md) and [grants](agent-grants.md). |
| `emu/`, `tmux/` | Terminal mirror and tmux transport. See [capture](daemon-terminal-capture.md). |
| `doctor.rs` | Read-only host readiness checks behind `GET /api/doctor`; `slopctl doctor` adds client checks and renders them. See [diagnostics](ops-diagnostics.md). |
| `desktop.rs` | Current desktop environment snapshots for sandbox socket mounts and inherited variables. |
| `music/`, `audio/`, `jukebox.rs` | Playback transitions, audio output, and station storage. The client view is `web/src/views/jukebox/`. |
| `usage/` | Provider polling. Application owns background publication. |
| `shared/`, `process.rs`, `paths.rs`, `clock.rs`, `digest.rs` | Shared wire types, bounded child execution, filesystem helpers, epoch timestamps, and SHA-256 content hashes. Latency uses its own monotonic clock. |
| `bin/` | `slopctl`. `slopctl/cli.rs` owns the command tree, generated help, project environment defaults, and task-ID resolution. Clap parses options before task text; task update positionals are always notes, with identity supplied by `--id` or the injected task ID. Command modules own reusable argument schemas and remote execution; the binary handles local help, completions, paths, and logs before loading credentials. `shared/cli_completions.rs` renders shell scripts from each client's command tree without runtime state. |

Start live-session changes with [state](daemon-session-state.md) and
[lifecycle](daemon-session-lifecycle.md). Worker coordination belongs to
[workers](daemon-workers.md); test and coverage guidance to [build commands](build-commands.md).

CLI parsers retain Clap's styled help and diagnostics until the binary writes them.
`shared/cli_styles.rs` owns the common help palette.
Anstream owns terminal detection and `NO_COLOR` handling for stdout and stderr
independently. Completions and machine-readable output use plain writers.
