# Daemon library

The Library holds prompts, errands and file actions. [Library items and
errands](../docs/src/workspace/library.md) is the user guide. [Agent
templates](daemon-agent-templates.md) have their own catalog.

| Module | Owns |
| --- | --- |
| `config/library.rs` | Definitions, validation, and which directories belong to the catalog |
| `config/catalog.rs` | Catalog transactions |
| `application/library.rs` | Changes and publication |
| `prompt/` | Prompt lookup and composition |
| `files/actions/` | Running file actions on the daemon's host |

[Configuration stores](daemon-config-stores.md) owns revision checks and recovery. Ordinary
Library operations never include root settings or workspace records. A project rename
updates Library references in the shared transaction and still checks Library revisions.

## Launching

`application/launch.rs` resolves saved and explicit launches into `session/launch.rs`
requests. `application/errands.rs` owns copied settings and the executable and label policy.
`application/launch_sessions.rs` prepares configuration and host records.
`session/errands.rs` reserves identities and publishes live state under the operation guard.

- Validate before allocating. Planning a file action (`application/file_actions.rs`) must
  not allocate a session.
- Errand names are reserved against configured and live names under the session boundary.
- An errand needs a host or a template. A text-only prompt needs no project.
- A temporary errand disappears on stop or exit and cleans up its private state. [Saved host
  tabs](daemon-host-terminals.md) do not.

## Composing prompts

Values inserted into a prompt are literal and are never scanned again. Session adapters
resolve the target project and worktree first. An errand's launch text is delivered
verbatim. Inserting a prompt by hand does not submit it. Launch callers compose errand and
worker prompts before delivery.

`session/delivery.rs` owns readiness and ordered input. Creation may return before delivery,
and a timeout withholds the input. Delivery rechecks readiness at admission. A Codex startup
banner can enable bracketed paste before Codex accepts input, so readiness also needs the
cursor on the composer row.

## Timer files

The daemon does not load `timers/*.toml` under the configuration root:
`config::catalog::warn_retired_timers` logs a warning per file at startup and leaves them on
disk. A save journal may still name these files, so `storage::target` admits the directory
for undo recovery only (`Purpose::Recovery`). `config/timer_trigger.rs` parses the schedules
and durations of flows.
