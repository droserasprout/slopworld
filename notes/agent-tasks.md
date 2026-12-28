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
  so a recipient that tidies up cannot delete a result its parent has not read. Root may
  also remove unfinished work.
- Removal deletes the record and its history for both sides. The ID stays reserved until the
  daemon exits.
- A task's `project_id` is fixed at creation: the recipient's project, else the sender's,
  else empty. A flow run's project is its flow's. Moving an agent later does not change it.
  Flow triggers and event waits match it exactly.

## Persistence

The application and the runtime share one store. One writer serializes validation and disk
commit, then publishes into the accepted index after the sync. Reads take only the index, so
they never wait for a sync. Allocating an ID still reads on the writer.

The I/O worker keeps the authorization lease through the write and its publication, even if
the requester goes away. A failed write leaves the accepted state unchanged. A worker's exit
checks task and session identity, so it cannot recreate a deleted record, and it never
replaces a terminal result. See the [I/O tests](../slopd/src/tasks/io_tests.rs).

Bulk changes validate the whole selection first and then stop at the first I/O failure. They
are not one transaction: the reply has an outcome per item, and the client applies the
confirmed ones and may retry. History follows commit order, whatever its timestamps say, and
keeps each sender's label as it was at the time.

After each sync the writer reports the change to its `TaskObserver`, which appends a [flow
event](flows-journal.md). Every write carries a `tasks::Writer`: the authenticated
participant, or `Writer::Daemon` for the store's own writes. The event's actor comes from
that identity and never from a name in the history, so renames, supervised cancellations and
an agent that happens to be called `slopd` are attributed correctly.

## Changing status

- A recipient may cancel only a queued or accepted task.
- A recipient never returns a finished task to an unfinished status. A stray `progress`
  after `finish` would otherwise let the worker's later exit fail the result.
- Only the recipient may replace `done` with `failed` or the reverse. Root does so by acting
  as that session.
- Only a follow-up from the sender or root reopens a task. The store moves it to `queued`
  inside the owned delivery operation, before submission.
- Supervised cancellation checks the caller's current cancel scope against each target. It
  covers any unfinished task, and the caller need not be the sender. Root's forced cancel
  works the same way. Cancellation keeps the latest result note and refuses later updates
  from the recipient. It does not stop the process.

If a follow-up cannot be delivered, the previous result comes back unless the task changed
meanwhile. If the worker exits while the reopen is still the latest update, slopd restores
the previous status and notes that the follow-up went unanswered, instead of failing the
task.

## Finish gate

In a project with checks, `task finish` sets the task to `checking` until one round of
checks has run. `application/finish_gate.rs` is the only writer of that status. The `gate`
record keeps the recipient's result, the project and the worktree, so a restart can run the
round again after the recipient has gone, without counting another attempt.

- `settle_gate` applies only while the task is `checking` on exactly that round's runs. A
  watcher left over from a cancel, a failure or a restart changes nothing.
- No event follows the end of a round's runs, so a settle or a hand-back record whose write
  fails is written again until it is saved or the task leaves the round.
- While a task is `checking`, its recipient may only fail it. A worker's exit sets
  `worker_exited` and the round then settles the task. A round that cannot start fails it.
- A failed round returns the task to `working` before the worker hears about it, so the
  worker's next finish is not refused. The record keeps the failure's text (`hand_back`)
  until delivery, so a restart sends it again.
- Delivery waits for a busy worker, or one held by a dialog, for as long as its run lives.
  It therefore checks at submission that the task still owes that failure. Any other
  delivery error fails the task.
- `round` names the finish that a failure belongs to. `attempts` cannot do that, because it
  starts again after a follow-up.
- `hold_gate` gates a task whose sender will wait on the verdict, such as a flow's
  `wait=True`. Only the sender sets it. The waiter reads `passed` as `ok` and `reason` as
  the headline of the failure. Never parse the note for these: it also carries the worker's
  own result, and a restore rewrites it.

### Follow-ups and the gate

A follow-up reopen clears `fields`, `passed`, `reason` and `attempts`, so a stale answer
never reads as the new one and the next finish has all its retries. They are kept in
`set_aside` and restored if the recipient exits without taking the follow-up. Any other
status change drops them.

A follow-up to a `checking` task also drops the round's runs. Its watcher then cancels them,
and no verdict on the earlier work settles the task. If that delivery fails, the restore
puts the task on a new round without runs in the same write, and the caller starts the round
(`FinishGates::restart`). If the recipient exits first, the unchecked result fails the task.

## Structured results

A sender may declare result fields when it creates the task or spawns the worker. The
recipient's `finish` must then supply every field. `tasks/result.rs` parses and checks them
before the gate runs, and the store keeps them in `fields`.

## slopctl

`slopctl task wait` polls by ID and is how an orchestrator learns that work has ended. After
the first answer it treats connection failures, timeouts, gateway pages, 5xx and unknown
statuses as transient, and rereads the endpoint descriptor. On a 401 it rereads the
descriptor for a bounded time, because the daemon publishes a rotated token before it
rewrites the descriptor. A refusal ends the wait.

`SLOPWORLD_TASK_ID` is fixed at launch, but a durable agent can receive more tasks. Without
an ID, `show`, updates and `prime` resolve to the caller's one open received task. They fall
back to the launch task when none is open, and refuse to choose between several. `wait`,
`cancel` and `remove` never use a default, since a worker waiting on its own task would
never finish.

## Client

`web/src/app/services/tasks.ts` polls the mailbox only while something shows it, since task
records have no push. Its `taskCanCancel` decides where the client offers Cancel. The card
window and the task reader (`web/src/views/tasks/`) merge board activity with linked task
histories. Removing a task entry there only hides it, through the shared preference
`taskFeedDismissals`; the daemon keeps the history.
