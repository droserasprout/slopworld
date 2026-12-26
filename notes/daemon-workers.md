# Task-owned workers

A worker is an agent that a spawn creates for one task. `application/workers.rs` owns
project and template checks, the checkout and its rollback, and the coordination of task and
startup. `session/workers.rs` supplies caller identity, name reservations and live
registration. `application/worker_tasks.rs` authorizes follow-ups and cancellation. Board
assignments are independent of spawning.

See [Agent collaboration](../docs/src/agents/agent-collaboration.md) and
[slopctl](../docs/src/reference/slopctl.md) for use, [tasks](agent-tasks.md) for the task
record, and `web/src/sidebar/tree/` for how the client nests workers.

## Who may spawn what

Root may use any registered project and template. An agent's `spawn` permission decides which
projects it may spawn in, with any template. Host terminals cannot own workers. A template that
runs a shell (`Config::runs_shell`) cannot spawn one, because the shell would run the
worker's prompt as code.

A worker gets its template's permissions, capped by its parent's, so it can spawn in turn only
if both allow that. In another project the parent's `Project` scopes do not count
(`AgentPermissions::elsewhere`), since the same word would there mean the worker's project.
For a root spawn the template alone decides. The spawn captures the parent's state ID and the
child's first permissions, and the worker gets a fresh identity and
[credentials](agent-grants.md).

Permission edits apply to running workers at once; the parent's identity stays as captured.
The root-only worker editor changes the worker's own permissions, and compares the task
ID to reject a stale editor. Durable workers store the change in
configuration, one-shot workers in a tmux snapshot without credentials.

## Spawning

1. Under the exclusive session boundary, plan the spawn and reserve the name.
2. With no session boundary held, allocate the new checkout.
3. Recheck policy, checkout and name, then commit under the exclusive boundary as an owned
   operation. The durable record comes before reconciliation, and the task is stored before
   the worker starts.

The registration guards last through task creation, startup and cleanup, even after the
requester has gone. A failed or abandoned spawn releases its name and removes its new
checkout.

Names are reserved across live sessions, saved agents, host tabs and spawns in flight. A
name grants neither project membership nor parent authority. A host or an agent gets the
requested name exactly, or fails. A flow's name is a base that is numbered when taken, since
the same flow spawns it on every run.

## The running-worker cap

`daemon.workers.max_running` caps busy workers across the daemon. `workers::occupied` counts
the workers with a process whose own task is open, and leaves out those that sent an open
worker task. Leaving out such parents keeps a nested spawn-and-wait from deadlocking on its
own slot.

The count is approximate. Nothing stops a worker when its task ends, and a follow-up that
reopens the task counts it again. A parent that spawns and keeps working does not count, so
each one can push the total over the cap by one.

The commit decides admission after the task and session exist. Over the cap, or behind a
queue, the spawn returns with its task `queued`, and `application/worker_queue.rs` owns the
new checkout until the start. Each maintenance tick runs `Workers::dispatch_queued` while
the queue is not empty. It checks first without the boundary, so a full queue does not take
it every tick, and then again under it.

- Queue entries are found by session identity, so renaming the worker is harmless. Renaming
  or removing its project is refused, because the queued request names the project. A
  cancelled or removed entry leaves from anywhere in the queue; only the head starts.
- The wait has no limit, so dispatch rechecks everything: the parent by identity, since its
  name may have been reused; the root credential's generation, for a root spawn; and the
  current permissions. A refusal, or a parent that is gone, fails the task.
- A flow run's grant may wait on an evaluation child, so dispatch reads it before it takes
  the boundary, and under it only checks that the flow files are unchanged. If they changed,
  or the grant could not be read, the entry stays queued for the next tick.
- The worker starts with access computed from the current permissions. One that the worker
  editor changed during the wait keeps its edited value, capped by that access, so an edit
  can only narrow it.
- `agent start` on a queued worker bypasses the cap, and dispatch then delivers its first
  message.
- The queue lives in memory. After a restart, recovery fails the tasks of queued workers,
  because their panes never existed. At shutdown, only a detached task removes the new
  checkout of a queued one-shot, so that checkout can outlive the daemon.

## First message and briefing

A worker's first message is fixed (`WORKER_PROMPT`). It names one command,
`slopctl task accept`, which prints the task, how to report on it, and a pointer to
`slopctl prime` for apps without session-start hooks. The app [`briefing`
features](daemon-presets.md#app-features) run prime at session start.

`application/briefing.rs` chooses the rules that prime prints from the caller's permissions,
the global settings and the project, so an agent never reads a rule it may not follow.
`shared/briefing.rs` holds the built-in texts and limits. `slopctl` (`commands/prime.rs`)
keeps the whole briefing under the size at which Claude Code stops showing hook output in
full. A new section or limit must stay within that.

Prompts are delivered asynchronously, and a timeout may withhold them. Until it is admitted,
startup text is also kept in a tmux buffer named by the session option
`@slopworld_startup_input`, so the next daemon can queue it again. Every delivery outcome
clears the record. Only a previous daemon's records are queued again (the buffer's name
carries the writer's instance), because autostart already queues this daemon's own. A stop
between paste and clear can paste the text twice, and a stop between paste and Enter leaves
it unsubmitted.

## Folder trust

A trust dialog would block an unattended start. For a direct Codex command,
`sandbox/codex.rs` passes trust for the allocated path at launch and edits no configuration.
Claude has no such option, so every sandboxed launch with the Claude profile marks the
project folder trusted in the profile's `.claude.json` (`profiles::trust_folder`). The entry
uses the physical path, and temporary projects share the entry for `TEMP_ROOT`.

## Never type into a dialog

Startup text, auto-resume and follow-ups are never typed into an agent's selection dialog.
The paste would be dropped, and Enter would pick the highlighted option.
`session/dialogs.rs` recognizes the dialogs of Claude and Codex on the live screen. A
transcript that quotes a dialog has the composer below it, so it never holds input.

Startup delivery waits while a dialog is shown. A follow-up fails and names the dialog. The
input consumer checks the screen again before a follow-up's Enter, and holds it if a dialog
opened after the paste. The view of an open task carries `recipient_held`, so `task show`
and `task wait` can say why nothing moves.

## Follow-ups

A follow-up sends text to the agent that has a task, be it a worker's task or an ordinary
one. It is prepared under session admission, waits for readiness outside it, and then
rechecks authority, task state and run. Exclusive admission spans the submission. If
readiness is lost there, the follow-up fails instead of waiting again. The foreground
command is checked before the paste and before Enter, so nothing is typed into a shell after
the agent has exited.

The text is delivered as written. A follow-up that reopens a finished task also appends a
fixed notice asking for `accept`, which prints the task and its commands again.

## When a worker ends

Workers are durable by default. Neither kind autostarts or resumes by itself, removing a
parent does not remove its workers, and a checkout has [its own
lifetime](daemon-worktrees.md).

A one-shot worker disappears on exit, and `application/one_shot.rs` stops it once its tasks
have ended. Each finish starts a fresh grace period. Another open task keeps the worker
alive, and the reaper tracks it by stable identity so that the end of that task prompts
another check. The last read of the tasks runs on the task writer, after the finish observer
has seen every published end. The startup sweep takes the task ID from each adopted worker,
so it also catches removed tasks.

## Failure

Startup or delivery failure, stop, removal and a confirmed exit can fail unfinished work.
`session/worker_failures.rs` owns that policy. Callers check the run and reader, and capture
the task's identity, before they leave live state.

An outcome that is not yet written is kept by the runtime with its task and session
identities, independent of live rows and private state, and maintenance retries the write.
This evidence lasts for the daemon's lifetime. An explicit stop reports a failed write after
cleaning up its resources. Repeated cleanup keeps the terminal result and the detailed exit
evidence.

## Recovery

After startup adoption, recovery fails each unfinished worker task whose pane is absent from
a successful tmux listing. A task survives only with an adopted live worker of matching task
and stable identity; a pane that merely reuses the name does not count. A saved worker
without a reader needs matching worker metadata in its pane before adoption.

- A failed listing, or a failure to store a task, aborts startup so that it can be retried.
- Ordinary reconciliation must not run task recovery, since a worker may be registering.
- A name that now belongs to another identity is rejected, and credentials are revoked
  before adoption. An invalid identity or a missing configuration retires the pane.
- Durable workers recover from saved configuration, one-shot workers from their tmux
  snapshot. Restart needs saved launch configuration, so it rejects one-shot workers and
  runtime-only viewers before it stops them.
- Stop, forget and restart hold their guards through cleanup, even after a disconnect.
