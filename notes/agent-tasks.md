# Agent task mailboxes

A task is a record shared by its sender and its recipient. `tasks/service.rs` owns policy
and participant authority; `tasks/io.rs` owns serialized persistence and accepted state.
Session and API adapters resolve callers. Sandboxes use the API and never see task files.

Sending a task does not wake an agent, and reading one does not consume it. A follow-up is
what reaches a running agent, through [worker delivery](daemon-workers.md#follow-ups).
Planning and informational assignments belong to the [board](project-boards.md). The user
guide is [Agent collaboration](../docs/src/agents/agent-collaboration.md), and
[slopctl](../docs/src/reference/slopctl.md) lists the commands.

## Authority

- Authority follows stable session IDs. A rename keeps it; a new session under the same name
  does not get it. It is separate from [agent permissions](agent-grants.md).
- Scoped callers, and root acting as an agent, read only tasks they take part in. Root
  acting as the host reads all of them. Authority to change a task is separate.
- A result belongs to its sender. Only the sender or root removes or prunes a finished task,
  so a recipient that tidies up cannot delete a result its parent has not read.
- A task's `project_id` is fixed at creation: the recipient's project, else the sender's,
  else empty. A flow run's project is its flow's. Moving an agent later does not change it.
  Flow triggers and event waits match it exactly.

## Persistence

The application and the runtime share one store. The I/O worker keeps the authorization
lease through the write and its publication, even if the requester goes away. A worker's
exit checks task and session identity, so it cannot recreate a deleted record, and it never
replaces a terminal result.

Bulk changes validate the whole selection first and then stop at the first I/O failure. They
are not one transaction: the reply has an outcome per item, and the client applies the
confirmed ones and may retry.

Every write carries a `tasks::Writer`, and the actor of its [flow event](flows-journal.md)
comes from that identity and never from a name in the history. An agent that happens to be
called `slopd` is therefore attributed correctly.

## Changing status

- A recipient may cancel only a queued or accepted task.
- A recipient never returns a finished task to an unfinished status. A stray `progress`
  after `finish` would otherwise let the worker's later exit fail the result.
- Only the recipient may replace `done` with `failed` or the reverse. Root does so by acting
  as that session.
- Only a follow-up from the sender or root reopens a task. The store moves it to `queued`
  inside the owned delivery operation, before submission.
- Supervised cancellation checks the caller's current cancel scope against each target. It
  covers any unfinished task, and the caller need not be the sender. It refuses later
  updates from the recipient but does not stop the process.

If a follow-up cannot be delivered, the previous result comes back unless the task changed
meanwhile. If the worker exits while the reopen is still the latest update, slopd restores
the previous status and notes that the follow-up went unanswered, instead of failing the
task.

## Finish gate

In a project with checks, `task finish` sets the task to `checking` until one round of
checks has run. `application/finish_gate.rs` is the only writer of that status. The `gate`
record keeps the recipient's result, the project and the worktree, so a restart can run the
round again after the recipient has gone, without counting another attempt.

- While a task is `checking`, its recipient may only fail it. A worker's exit lets the round
  settle the task. A round that cannot start fails it.
- No event follows the end of a round's runs, so a settle or a hand-back record whose write
  fails is written again until it is saved or the task leaves the round.
- A failed round returns the task to `working` before the worker hears about it, so the
  worker's next finish is not refused. The record keeps the failure's text until delivery,
  so a restart sends it again. Delivery waits for a busy worker for as long as its run
  lives.
- `round` names the finish that a failure belongs to. `attempts` cannot do that, because it
  starts again after a follow-up.
- `hold_gate` gates a task whose sender will wait on the verdict, such as a flow's
  `wait=True`. The waiter reads `passed` as `ok` and `reason` as the headline of the
  failure. Never parse the note for these: it also carries the worker's own result, and a
  restore rewrites it.

A follow-up reopen clears the previous verdict and result fields, so a stale answer never
reads as the new one. They are set aside and come back if the recipient exits without taking
the follow-up. A follow-up to a `checking` task also cancels the round's runs. If that
delivery fails, the task gets a new round.

## slopctl

`slopctl task wait` polls by ID and is how an orchestrator learns that work has ended. After
the first answer it treats connection failures, timeouts, gateway pages, 5xx and unknown
statuses as transient. On a 401 it rereads the endpoint descriptor for a bounded time,
because the daemon publishes a rotated token before it rewrites the descriptor.

The wait also ends, with exit status 3, when the task cannot end by itself. The daemon
decides that (`stalled` on a task read by ID), and slopctl waits until several reads in a
row agree, so one odd read never ends it. A paused worker is never stalled, not even while
its background work holds a dialog, because its pending answer settles the task.

`SLOPWORLD_TASK_ID` is fixed at launch, but a durable agent can receive more tasks. Without
an ID, `show`, updates and `prime` resolve to the caller's one open received task. They fall
back to the launch task when none is open, and refuse to choose between several. `wait`,
`cancel` and `remove` never use a default, since a worker waiting on its own task would
never finish.

## Client

`web/src/app/services/tasks.ts` polls the mailbox only while something shows it, since task
records have no push. Removing a task entry from a card's feed only hides it, through the
shared preference `taskFeedDismissals`; the daemon keeps the history.

## Worker turns

A worker whose launch command has the [turn hooks](daemon-presets.md#app-features) need not
run `task finish`: the last message of its turn becomes the result. Only the task that
launched the worker is bound to its turns, and the binding is saved with the task.

The hidden `slopctl worker-hook` reports each prompt submit, each Stop and each StopFailure.
`application/worker_turn.rs` matches them to the task under exclusive session admission.

- A Stop counts only for the turn whose submit was bound, so a late one cannot answer a
  reopened task.
- The first submit after a reopen also accepts the task, in the same write. If the worker
  exits before that submit, its previous answer comes back.
- A turn started by a follow-up about another task does not answer the launch task.
- A manual finish or failure and a round of checks drop the binding. The worker hears about
  failed checks through the [finish gate](#finish-gate), as for any other task.
- A task with declared result fields still needs `task finish`. The first Stop without
  it sends the worker a reminder, and the second fails the task.
- A Stop while Claude still has background work only holds the message. It becomes the
  result after a long idle time, unless a final Stop brings a newer one first. Startup
  resumes this wait.
- Any new turn drops the held message, also one that background work started. If that turn
  ends in a provider error, the message must not become the result: it only said what the
  worker was waiting for.
- Codex starts no turn when a background command ends, and tells no hook that one runs. Its
  Stop hook therefore reads the process list, and slopd holds the first Stop of a turn that
  left commands running, with their names. The next Stop counts, so a server left running
  never holds the task. The first message is dropped, since the turn goes on. This attempt
  and the reminder for missing fields are separate. An unreadable list holds nothing.
- Codex's commands, hooks, MCP servers and helpers are all direct children of `codex`. Only
  `CODEX_TOOL_CALL_ID` in the environment tells a command from the others: a hook also has
  its own session and no terminal (`commands/codex_commands.rs`).
- A StopFailure keeps the task open and records the error for the reader's warning, until
  the next submit or follow-up. Codex 0.180 has no such event: a turn that ends in a
  provider error, such as a usage limit, runs no hook at all, and only idleness shows it.
- Claude's StopFailure does not name background work, which can still start a turn with a
  result. The task stalls anyway: ending a wait early costs one more wait, while a server
  left running would delay every report of a usage limit.

The hook retries for a bounded time while the daemon is unavailable, with one delivery ID
for all its attempts. The daemon uses the ID to recognize a repeat after a lost reply.
Counting an event twice would spend the reminder, or bind a turn that belongs to another
task. A refusal ends the hook at once.

If no Stop arrives, the task stays open. Reading that single task then shows a warning once
the worker has been idle for a while, and marks the task `stalled`. A worker that has not
submitted its prompt yet gets longer, since a slow start also looks idle.
