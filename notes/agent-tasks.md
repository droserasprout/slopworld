# Agent task mailboxes

`tasks/service.rs` owns policy and participant authority; `tasks/io.rs` owns serialized
persistence and accepted state. Session/API adapters resolve callers. Sandboxes use
APIs, never task files. Arrival does not wake an agent, and reads do not consume tasks.
Explicit follow-ups use [worker delivery](daemon-workers.md). They leave open tasks
unchanged and reopen finished ones (see Cancellation below).

Authority follows stable session IDs: rename preserves it, replacement under the same
name does not. It is separate from [terminal grants](agent-grants.md). Participants
can remove terminal tasks; root can remove unfinished work. Removal deletes the
shared record and history for both sides. IDs remain reserved until daemon exit.
Root acting as host can read all tasks. Scoped callers and root acting as an agent
can read only participating tasks. Mutation authority is separate.

Application and runtime share one store. Its I/O worker retains the authorization
lease through disk writes and publication after requester cancellation. Failed writes
leave accepted state unchanged. Summary and worker-exit completions check task and
session identity and cannot recreate deleted records. Summaries cannot replace accepted
summaries; exit updates preserve terminal results.
See [I/O tests](../slopd/src/tasks/io_tests.rs).

Bulk changes validate the whole selection before writing, then stop at the first I/O
failure. Partial completion returns per-item outcomes; clients apply confirmed changes
and can retry. Task batches are not one workspace transaction. History follows commit
order, independently of timestamps, with sender labels captured at update time.
Every task record requires a history array, empty when there are no updates.

`application/task_summaries.rs` uses the shared [title provider](agent-titles.md) with
separate task policy. See [workers](daemon-workers.md) for startup and failure,
[slopctl](../docs/src/reference/slopctl.md) for commands. Open task readers register polling demand with `TaskStore` and release it on close.

Project planning and informational assignments belong to [Board](project-boards.md).

`slopctl task wait` polls by ID and is the orchestrator's completion signal. After the
first answer it treats connection failures, timeouts, gateway pages, daemon 5xx, and
unknown statuses as passing and keeps waiting, re-reading the descriptor in case the
daemon moved; an unreachable first contact fails fast. On 401 it re-reads the file
descriptor for a bounded window: the daemon publishes a rotated token before it
rewrites the descriptor. Daemon refusals end it. `wait` and `cancel` never default to `SLOPWORLD_TASK_ID`.

## Cancellation

Supervised cancellation checks the caller's current cancel scope against each target
and carries that selection into the task store. It can cancel unfinished tasks,
including ordinary working project tasks, without requiring sender participation.
Recipients can cancel only queued or accepted tasks, including through generic task updates.
A recipient's own update never returns a finished (`done`/`failed`) task to an
unfinished status: a stray `progress` after `finish` would reopen it, and the later
worker exit would fail the completed result. A recipient may replace a finished result
with another terminal status. A follow-up is the sender's explicit reopen: the store
moves a finished task to `queued` (history records the follow-up sender) inside the
owned delivery operation, before submission, so the worker can accept, progress and
finish it again and `task wait` blocks for the new result. Failed delivery restores
the previous result unless the task changed meanwhile. Only the sender or root reopens;
another caller's follow-up leaves the status alone. Worker exit or stop while the reopen
is still the latest update (the worker never accepted it) keeps the previous status
instead of failing it: slopd appends an entry with that status and a note that the
follow-up was not answered and which result was kept. The reopen stays in history.
Cancellation preserves the latest result note and prevents subsequent recipient
updates. It does not stop the process.

The host task reader and task menus share this policy through `TaskInfo.CanCancel`.

The card panel and fullscreen task reader share the board feed. Board permissions govern comments and activity, and the visible task mailbox supplies linked task histories. The fullscreen reader owns its own card selection and comment draft.
