# Task-owned workers

`application/workers.rs` owns project/template policy, checkout allocation/rollback,
and task/startup coordination. `session/workers.rs` supplies caller identity,
reservations, and live registration. Application commits durable records before
reconciliation. Spawn plans and reserves the name under the exclusive session boundary,
allocates a new checkout with no session boundary held, then rechecks policy, checkout
and name before an owned commit under the exclusive boundary. Registration guards remain held through task creation,
startup, and cleanup, including after requester cancellation; a failed or abandoned
spawn releases its name and removes its new checkout.

Templates supply configuration copies. Workers receive fresh private
identities and identity credentials; callers supply parent and task ownership. Root may use
any registered project and template. Scoped callers stay in their own project and
use templates allowed by their agent policy. Host terminals cannot own workers, and
templates that run a shell (`Config::runs_shell`) cannot spawn them: the worker prompt
would run as shell code. See
[templates](daemon-agent-templates.md) and [grants](agent-grants.md).

Board assignments and worker links are independent of spawning.

## Admission

`daemon.workers.max_running` caps busy workers daemon-wide (`workers::occupied`): rows
holding a process (`SessionRuntime::running_worker_rows`) whose own task is open, minus
those that sent an open worker task. Nothing stops a worker when its task ends, because a
follow-up reopens the task on the running worker; the slot frees by the count instead, and a
reopen counts again (brief overshoot accepted). Excluding parents with an open
child keeps nested spawn-and-wait from deadlocking on its own slot. It is an approximation:
a parent that spawns and keeps working instead of waiting also stops counting, so each such
parent can push the running count one over the cap.

Commit decides admission under the worker guard and exclusive boundary, after the task and
session exist: over the cap, or with anyone already queued, the spawn returns with its task
`queued` and its entry joins `application/worker_queue.rs`, which owns the new checkout until
start. Maintenance runs `Workers::dispatch_queued` each tick while the queue is non-empty;
checks run without the boundary first so a full queue does not take it every tick, then again
under it. Entries are found by session identity (renames are harmless). Cancelled or removed
entries leave from anywhere in the queue (one-shot rows forgotten, checkout removed). Only
the head starts, after the SW-305-style recheck the unbounded wait needs: the parent by
identity (a reused name is a different agent), the pinned root generation for root spawns,
then `prepare` with current policy; the worker gets that access (`set_access`) before
`launch`. Each permission or delegation setting the worker editor changed during the wait
(it differs from the queued access; the template allowlist counts as one, and so does seeing
the worker's own project board, whether by the checkbox or an explicit grant) keeps its saved
value capped by that fresh access, so an edit only narrows current policy; unedited
settings take the fresh value.
A refusal or a vanished parent (for example an exited one-shot orchestrator) fails
the task. A direct `agent start` of a queued worker bypasses the cap; dispatch then delivers
its first message. The queue is in memory only: recovery after a restart fails queued
workers' tasks because their panes never existed, and a queued one-shot's new checkout is
removed only by a detached task at shutdown, so it can outlive the daemon.

## Startup and recovery

Tasks persist before startup. `session/worker_failures.rs` owns failure policy;
callers check delayed run/reader identity and capture task identity before leaving
live state. Runtime-owned pending outcomes retain captured task/session identities before
retirement, independently of live rows and private state. Maintenance retries failed
writes; cancellation leaves pending evidence available for retry. Explicit stop reports
persistence failure after resource cleanup. The store preserves terminal results and
detailed exit evidence across repeated cleanup. Pending evidence lasts for the daemon
lifetime; startup recovery handles unfinished tasks after a daemon restart. Lifecycle
owns retention, resource cleanup, and credential revocation.
Startup/delivery failure, stop, removal, or confirmed exit can fail unfinished work.
After startup adoption, recovery fails unfinished worker tasks whose panes are absent
from a successful tmux listing, including one-shot workers without saved sessions.
Survival requires an adopted live worker with matching task and stable identity; a
pane reusing the task’s original session label does not establish ownership.
Readerless saved workers require matching pane worker metadata before adoption.
Listing failures during adoption or recovery, and task persistence failures, abort
startup for retry. Ordinary configuration reconciliation must not run task recovery
while a worker is being registered.

Worker names are reserved across live sessions, saved agents, host tabs, and other
in-flight spawns until commit, before task creation. Names confer neither project membership nor
parent authority. Host and agent spawns take a requested name exactly or fail; a flow run's
name is a base that is numbered when taken, since the same flow spawns it on every run.
Naming options belong to [slopctl](../docs/src/reference/slopctl.md).

Workers are durable by default; one-shot workers disappear on exit, and the daemon stops them
once their tasks end (`application/one_shot.rs`). The startup sweep takes the spawn task ID
from each adopted temporary worker, so it also catches removed tasks. If another
task keeps the worker alive, the reaper tracks its stable identity so finishing or removing
even an ordinary task prompts another check. Each new finish replaces the worker's timer
and starts a fresh ten-second grace period. The final task read runs on the task writer
so the finish observer has seen every published end before the reaper checks its timer.
Neither autostarts
nor auto-resumes, and parent deletion does not cascade. Checkout lifetime is
[independent](daemon-worktrees.md). Configured prompts are delivered asynchronously
through `session/delivery.rs`; timeout may withhold them. Until admitted, startup text
(worker prompt, errand text, initial Library Prompt) is also kept in a tmux buffer named
by the session option `@slopworld_startup_input`; every delivery outcome clears it.
Daemon startup re-queues only a previous daemon's records (the buffer name carries the
writer's instance), since autostart already queues this daemon's own. Auto-resume is not
recorded. The record clears after admission: a stop between paste and clear can paste the
text twice, and a stop in the paste/Enter gap leaves it unsubmitted.
For direct Codex commands, `sandbox/codex.rs` supplies launch-only trust for the
allocated project/worktree path so fresh private state does not block startup on
the folder-trust dialog. Host configuration and templates are not edited.
Claude has no launch-only form: every sandboxed launch with the Claude profile preset
marks the project folder trusted in the profile's `.claude.json` (`profiles::trust_folder`),
keyed on the physical path; temporary projects share the `TEMP_ROOT` entry.
Automated input (startup, auto-resume, follow-ups) is never typed into an
agent selection dialog: `session/dialogs.rs` recognises Claude's permission, question,
plan-approval and trust lists (a `❯ N.` option row with no composer row below it, or a
confirm/select/cancel footer as the last line) and Codex's numbered `›` overlays. The paste
would be dropped and Enter would pick the highlighted option. Delivery waits instead, and
the input consumer rechecks the screen before a follow-up's Enter, holding
it (with a warning) if a dialog opened during the paste/Enter gap (SW-573); a
follow-up fails naming the dialog, and an open task's view
carries `recipient_held` so `task show` and `task wait` say why nothing moves. Transcript
quoting a dialog has the composer below it and never holds input. SW-498 plans screen
rules as data to replace this module.

Recovery rejects a name reassigned to another identity and revokes credentials before
adoption. Durable workers use saved configuration; one-shot workers use credential-free
tmux snapshots. Invalid identity or missing configuration retires the pane.
Restart requires saved launch configuration and rejects one-shot workers and runtime-only
viewers before stopping them. Stop, forget, and restart retain guards through cleanup
after disconnect.

See [redeploy](daemon-redeploy.md) for adoption, `web/src/sidebar/tree/` for hierarchy,
[Instructions settings](../docs/src/customization/settings.md#instructions) for the briefing rules,
and [slopctl](../docs/src/reference/slopctl.md) for commands.

## Delegation and permissions

`config/worker_policy.rs` owns portable delegation settings. Delegation is opt-in
per agent or template. The caller's policy controls spawning;
the child template may narrow inherited delegation, permissions, and template selection.
A worker's first message is fixed (`WORKER_PROMPT` in `application/workers.rs`) and names
one command, `slopctl task accept`, which prints the task, how to report on it, and a
pointer to `slopctl prime` for apps without session-start hooks. The app `briefing`
features run prime on session start, so it returns after compaction. Spawn captures the
parent state ID and the child’s initial policy.
`application/briefing.rs` chooses the rules prime prints from the caller's permissions,
the global settings and its project, so an agent never reads a rule it may not follow;
`shared/briefing.rs` holds the built-in texts and limits, and `slopctl`
(`commands/prime.rs`) lays them out below the size at which Claude Code stops showing
hook output whole. A new limit or section must keep the longest briefing within that.
`config/permissions.rs` owns current CLI/API action scopes. Permission edits apply to
existing workers immediately. Parent identity remains captured. Worker spawning and template restrictions remain independent.

`session/caps.rs` checks current caller policy. Own workers means direct children;
project agents excludes host terminals. The root-only worker editor updates the
worker's own permissions and spawning policy, comparing the task ID to reject stale
editors. Durable changes use configuration; one-shot changes use the credential-free
tmux snapshot. WebSocket publication rechecks current terminal access before sending.

`application/worker_tasks.rs` owns follow-up and cancellation authorization. Session owns identity and delivery; the task store owns mutation
policy. Authorized follow-ups support both worker assignments and ordinary tasks
addressed to existing agents. Follow-ups prepare under session admission, wait for readiness outside it,
then revalidate authority, task state, and run identity. Exclusive admission spans
submission; lost readiness fails without another wait. Delivery rechecks
the foreground command before paste and Enter to avoid sending input to a shell
after agent exit. Follow-ups deliver the supplied text directly. One that reopens a
finished task ([tasks](agent-tasks.md)) appends a fixed notice asking for accept, which
prints the task and its reporting commands again.
