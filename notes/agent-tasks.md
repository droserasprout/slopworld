# Agent task mailboxes

`tasks/service.rs` owns policy and participant authority; `tasks/io.rs` owns serialized
persistence and accepted state. Writes serialize on one writer and publish into the
accepted index only after their disk sync; reads take the index alone, so they never
wait on a write's sync. Identity allocation still reads on the writer. Session/API adapters resolve callers. Sandboxes use
APIs, never task files. Arrival does not wake an agent, and reads do not consume tasks.
Explicit follow-ups use [worker delivery](daemon-workers.md); a sender's follow-up
reopens a finished task (see Cancellation).

Authority follows stable session IDs: rename preserves it, replacement under the same
name does not. It is separate from [terminal grants](agent-grants.md). Participants
can remove terminal tasks; root can remove unfinished work. Removal deletes the
shared record and history for both sides. IDs remain reserved until daemon exit.
Root acting as host can read all tasks. Scoped callers and root acting as an agent
can read only participating tasks. Mutation authority is separate.

Application and runtime share one store. Its I/O worker retains the authorization
lease through disk writes and publication after requester cancellation. Failed writes
leave accepted state unchanged. Worker-exit completions check task and session
identity and cannot recreate deleted records; exit updates preserve terminal results.
See [I/O tests](../slopd/src/tasks/io_tests.rs).

After each disk sync the writer tells its `TaskObserver`, the flow event journal, which appends `task.sent`, `task.status`, `task.finished` or `task.removed` to `events.sqlite3`. Every write carries a `tasks::Writer`: the authenticated participant (identity and current name) or `Writer::Daemon` for the store's own writes (finish-gate verdicts, failing a gone worker). The event's actor comes from that identity, never from matching names in the history, so renames, supervised cancellations and an agent named `slopd` stay attributed correctly. A failed append is logged and never fails or undoes the task change; consumers re-read the task.

Bulk changes validate the whole selection before writing, then stop at the first I/O
failure. Partial completion returns per-item outcomes; clients apply confirmed changes
and can retry. Task batches are not one workspace transaction. History follows commit
order, independently of timestamps, with sender labels captured at update time.
Every task record requires a history array, empty when there are no updates.

See [workers](daemon-workers.md) for startup and failure,
[slopctl](../docs/src/reference/slopctl.md) for commands. Open task readers register polling demand with `TaskStore` and release it on close.

Project planning and informational assignments belong to [Board](project-boards.md).

A task's `project_id` is fixed at creation: the recipient's project then, otherwise the
sender's (a run's is its flow's), empty when neither is in one. Moving an agent later does
not change it. Task events carry it, or the finish gate's project once a round ran; flow
triggers and event waits match it exactly. Records from before the field have none.

The finish gate (`application/finish_gate.rs`, SW-518) is the only writer of `checking`.
It keeps the recipient's result in the task's persisted `gate` record while one round of
checks runs, along with the project and worktree IDs, so a restart can rerun the round
even after the recipient exits, without counting another attempt. A round that cannot
start fails the task. `settle_gate` applies only while the task is `checking` on exactly that
round's runs; a watcher left over from a cancel, a fail or a restart changes nothing.
The recipient may only fail a `checking` task. A worker exit marks `worker_exited`
instead of failing the task; the round then settles it. A failed round returns the task
to `working` before the failure is delivered, so the worker's next finish is not refused
as `checking`; the record keeps the failure's text (`hand_back`) until it is delivered, so a
restart sends it again. A busy worker, or one a dialog holds, is waited for as long as its run
lives (`FollowupNotReady`); if delivery fails otherwise, the task fails. The wait can be long,
so under the submission's admission the delivery checks that the task still owes that
failure, and drops it otherwise. `round` names the finish it belongs to: `attempts` starts
again after a follow-up, so it cannot tell a late delivery from the next finish's first
failure.

Structured results (`tasks/result.rs`): a sender may declare result fields when it creates
or spawns (`--result name=text|int|bool|a|b`). The recipient's `finish` must then supply
every field (`--field name=value`); the store checks them before the gate runs and keeps
them in `fields`. A follow-up reopen clears `fields` and the gate's verdict (`passed`,
`reason`) and `attempts`, so a stale answer never reads as the new one and the next finish
has all the retries; it keeps them in `set_aside` and restores them when the recipient exits without taking the follow-up (any other status change drops them).
A follow-up also reopens a `checking` task and drops its round's runs, so the watcher cancels
them and no verdict on the earlier work settles the task. If the delivery fails, the
restore puts the task on a new round without runs, attempts kept, in the same write, so the old
watcher cannot settle it; the caller then cancels the old runs and starts the round
(`FinishGates::restart`); if the recipient exits first, the
unchecked result fails the task. `hold_gate` (set by the sender only, e.g. a flow's
`wait=True`, before a follow-up delivers; a finished task can be held for its next finish) gates the task when the project has checks; the gate record's `passed` says
whether the round passed, which is what a gated waiter reads as `ok`, and its `reason` keeps
the headline of a failing verdict, which a flow's `Task.error` reads (the note also carries the
worker's kept result, and a restore rewrites it, so the note is never parsed for it); a flow's `wait=True`
call returns the task on any end, with `ok` false unless it passed.

Flow runs act through `flows/executor/` with the same store calls and permission checks as
an agent, sending as `flow:NAME#RUN`. Their board edits carry a `run:index:seq` token
recorded in `flow_writes` inside the edit transaction, so a replayed call never edits twice.

`slopctl task wait` polls by ID and is the orchestrator's completion signal. After
the first answer, connection failures, timeouts, gateway pages, 5xx and unknown
statuses are transient; it keeps waiting and re-reads the descriptor. On 401 it
re-reads it for a bounded window, because the daemon publishes a rotated token before
rewriting the descriptor. Refusals end it. `wait`, `cancel` and `remove` never default
to `SLOPWORLD_TASK_ID`, since a worker waiting on its own task would never finish.
A result belongs to its sender: only the sender (or root) removes or prunes a terminal
task, so a recipient tidying up cannot delete a result its parent has not read.
`SLOPWORLD_TASK_ID` is fixed at launch, but a durable agent can receive more tasks.
Id-less `show` and updates, and `prime`, therefore resolve in slopctl to the caller's one
open received task, use the launch task only when none is open, and refuse to choose
between several.

## Cancellation

Supervised cancellation checks the caller's current cancel scope against each target
and carries that selection into the task store. It can cancel unfinished tasks,
including ordinary working project tasks, without requiring sender participation.
Root's forced cancel covers any unfinished task in the same way.
Recipients can cancel only queued or accepted tasks, including through generic task updates.
A recipient's update never returns a `done`/`failed` task to an unfinished status:
a stray `progress` after `finish` would let the later worker exit fail the result.
Only the recipient, the session that owns the work, may replace `done` with `failed` or
the reverse; root does so only by acting as that session. Only the sender's (or root's)
follow-up reopens: inside the owned delivery operation, before submission, the store
moves the task to `queued`, a `checking` one too. Failed delivery restores the previous result unless the
task changed meanwhile. If the worker exits while the reopen is still the latest
update, slopd appends the previous status with a note that the follow-up went
unanswered, instead of failing the task.
Cancellation preserves the latest result note and prevents subsequent recipient
updates. It does not stop the process.

The host task reader and task menus share this policy through `TaskInfo.CanCancel`.

The card panel and fullscreen task reader share the board feed. Board permissions govern comments and activity, and the visible task mailbox supplies linked task histories. The fullscreen reader owns its own card selection and comment draft.
