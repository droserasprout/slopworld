# Daemon library

`config/library.rs` owns definitions/validation; `config/catalog.rs` prepares catalog
transactions. `application/library.rs` owns mutations and publication. Session adapters supply guarded commits; API handlers own HTTP.
[Agent templates](daemon-agent-templates.md) have their own catalog.

## Launch and delivery

`application/launch.rs` resolves saved and explicit launches into `session/launch.rs`
requests. `application/launch_sessions.rs` prepares configuration and host records;
`session/errands.rs` reserves identities and publishes live state under the operation
guard. `application/errands.rs` owns copied settings and executable/label policy.
Validation precedes allocation. File-action scope belongs to
`application/file_actions.rs`; planning must not allocate sessions.

Prompts supply reusable text; errands also require a host or template.
Text-only Prompts need no project. File actions execute on the daemon host through
`files/actions/`.
`config/library.rs` owns the directory classification shared by catalog discovery and
storage target admission.
`prompt/` owns Library lookup and contextual composition for manual and startup input: inserted values are literal and never scanned again. Session adapters
resolve the target project/worktree before composition. Errand launch text is
delivered verbatim. Manual insertion does not submit; launch callers compose errand/worker prompts before delivery.

`session/delivery.rs` owns readiness and ordered prompt input. Creation may return
before delivery; timeout withholds input. Temporary errands disappear on stop/exit
and clean private state. Errand names are reserved against configured and live names
under the session boundary.
Delivery rechecks readiness at admission. Codex startup banners can enable bracketed
paste before accepting input, so delivery also requires a cursor on the composer row.
[Saved host tabs](daemon-host-terminals.md) have a different persistence contract.

[Configuration stores](daemon-config-stores.md) owns revision checks and recovery.
Ordinary library operations exclude root settings and workspace records. Project
renames update library references in the shared journaled transaction, retaining
library revision checks. User procedures belong to
[Library items and errands](../docs/src/workspace/library.md).

## Timer files

`config_root/timers/*.toml` is not loaded: `config::catalog::warn_retired_timers` logs one
warning per file at startup and leaves the files on disk. A save journal an older daemon
left mid-rename still names `timers/*.toml`: `storage::target` admits that directory for
undo recovery only (`Purpose::Recovery`), so startup restores it before warning; no new
commit may write there. `config/timer_trigger.rs` is the schedule and duration parser for
flows.
