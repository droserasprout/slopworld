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

## Retired Timers

Timers were a Library kind; flows' `schedule()` triggers replace them. `config/timer_trigger.rs`
stays as the schedule and duration parser the flow API uses. A config root that still has a
`timers/` directory loads: `config::catalog::warn_retired_timers` logs one warning per file
and the files stay on disk.
