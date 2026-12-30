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

Root may use any registered project and template. An agent's `spawn` permission decides
which projects it may spawn in, with any template. Host terminals cannot own workers. A
template that runs a shell cannot spawn one, because the shell would run the worker's prompt
as code.

A worker gets its template's permissions, capped by its parent's, so it can spawn in turn
only if both allow that. In another project the parent's `Project` scopes do not count
(`AgentPermissions::elsewhere`), since the same word would there mean the worker's project.
For a root spawn the template alone decides. A spawned worker starts without the Land
permission, whatever its template says. The worker gets a fresh identity and
[credentials](agent-grants.md).

Permission edits apply to running workers at once; the parent's identity stays as captured.
Durable workers store the change in configuration, one-shot workers in a tmux snapshot
without credentials.

## Spawning

A spawn plans and reserves the name under the exclusive session boundary, allocates the
checkout with no boundary held, then rechecks and commits under the boundary again as an
owned operation. The durable record comes before reconciliation, and the task is stored
before the worker starts. A failed or abandoned spawn releases its name and removes its new
checkout.

A name grants neither project membership nor parent authority. A host or an agent gets the
requested name exactly, or fails. A flow's name is numbered when taken, since the same flow
spawns it on every run.

## The running-worker cap

`daemon.workers.max_running` caps busy workers across the daemon. The count leaves out
workers that wait on an open worker task of their own, so a nested spawn-and-wait cannot
deadlock on its own slot. It is approximate: a follow-up that reopens a task, or a parent
that spawns and keeps working, can push the total over the cap.

Over the cap, the spawn returns with its task `queued`, and `application/worker_queue.rs`
owns the new checkout until the start.

- The wait has no limit, so dispatch rechecks everything a new spawn would: the parent by
  identity, the root credential's generation and the current permissions.
- **A waiting worker has no access.** It is registered with none, and only a passed recheck
  grants some. A durable worker can leave the queue unstarted (refused, canceled, or the
  daemon restarted) and be started later, so its record must never hold access that nothing
  rechecked.
- What the user saves in the worker editor during the wait stays on the queue entry, as the
  most the recheck may grant. The editor keeps showing no access until the start.
- `agent start` skips the queue and the cap, not the recheck. The worker runs even if the
  recheck refuses it, but without access. The start request settles this before it answers.
  A flow run's worker gets its access at the next dispatch instead, because the run's grant
  cannot be read under the boundary.
- Renaming or removing the project of a queued worker is refused, because the queued request
  names the project.
- A flow run's grant may wait on an evaluation child, so dispatch reads it before it takes
  the boundary, and under it only checks that the flow files are unchanged.
- The queue lives in memory. After a restart, recovery fails the tasks of queued workers. At
  shutdown, only a detached task removes the new checkout of a queued one-shot, so that
  checkout can outlive the daemon.

## First message and briefing

A worker with [turn hooks](agent-tasks.md#worker-turns) starts with its whole task as the
prompt. `application/worker_prompt.rs` composes it from the task, the card, the project
instructions, the checkout and closing instructions on how to answer.

- **Submitted once.** The first start of a newly queued task composes the prompt, accepts
  the task and saves both together. A later start never submits it again.
- **Compaction.** After a compaction the session-start hook prints the saved prompt again,
  but only to the recipient of a task that is still open. A prompt over the briefing limit
  loses its middle and keeps the closing instructions. The gap names `slopctl
  worker-prompt`, which prints all of it.
- **Cards.** `slopctl worker spawn --card` reads the card with the sender's board access.
  After the spawn it links the task and the checkout to the card. It never moves the card or
  comments on it.
- **Launch.** The prompt reaches the agent through a private file and never through tmux
  input. The launcher passes it as one argument. A prompt too long for that is mounted
  read-only in the sandbox, and the argument names the file.

Any other worker gets `WORKER_PROMPT`, which points it to `slopctl task accept`. This text
is typed after the start, and a timeout may withhold it. Until typed startup text is
admitted, it is also kept in a tmux buffer, so the next daemon can queue it again. A stop
between paste and clear can paste the text twice, and a stop between paste and Enter leaves
it unsubmitted.

`application/briefing.rs` chooses the rules that prime prints, so an agent never reads a
rule it may not follow. `slopctl` keeps the whole briefing under the size at which Claude
Code stops showing hook output in full. A new section or limit must stay within that.

## Folder trust

A trust dialog would block an unattended start. For a direct Codex command,
`sandbox/codex.rs` passes trust for the allocated path at launch and edits no configuration.
Claude has no such option, so every sandboxed launch with the Claude profile marks the
project folder trusted in the profile's `.claude.json` (`profiles::trust_folder`). A running
Claude can rewrite that file from an older copy and drop a new entry. A project's worktrees
therefore share their repository's entry, which later launches find and do not write again.
Trusting `.worktrees` would have no effect: in a Git checkout Claude looks no higher than
the checkout's top, and then at the main repository. Outside Git, any trusted parent counts.

## Never type into a dialog

Startup text, auto-resume and follow-ups are never typed into an agent's selection dialog.
The paste would be dropped, and Enter would pick the highlighted option.
`session/dialogs.rs` recognizes the dialogs of Claude and Codex on the live screen.

Startup delivery waits while a dialog is shown. A follow-up fails and names the dialog. The
input consumer checks the screen again before a follow-up's Enter, because a dialog may have
opened after the paste.

## Follow-ups

A follow-up sends text to the agent that has a task, whether or not it is a worker. It is
prepared under session admission, waits for readiness outside it, and then rechecks
authority, task state and run. If readiness is lost there, the follow-up fails instead of
waiting again. The foreground command is checked before the paste and before Enter, so
nothing is typed into a shell after the agent has exited.

The text is delivered as written. For tasks without turn hooks, reopening also appends a
fixed notice asking for `accept`, which prints the task and its commands again.

## When a worker ends

Workers are durable by default. Neither kind autostarts or resumes by itself, removing a
parent does not remove its workers, and a checkout has [its own
lifetime](daemon-worktrees.md). A one-shot worker disappears on exit, and
`application/one_shot.rs` stops it once its tasks have ended.

Startup or delivery failure, stop, removal and a confirmed exit can fail unfinished work
(`session/worker_failures.rs`). Callers check the run and reader, and capture the task's
identity, before they leave live state. An outcome that is not yet written is kept by the
runtime, independent of live rows, and maintenance retries the write. This evidence lasts
for the daemon's lifetime.

## Recovery

After startup adoption, recovery fails each unfinished worker task whose pane is absent from
a successful tmux listing. A task survives only with an adopted live worker of matching task
and stable identity; a pane that merely reuses the name does not count.

- A failed listing, or a failure to store a task, aborts startup so that it can be retried.
- Ordinary reconciliation must not run task recovery, since a worker may be registering.
- A name that now belongs to another identity is rejected, and credentials are revoked
  before adoption. An invalid identity or a missing configuration retires the pane.
- Durable workers recover from saved configuration, one-shot workers from their tmux
  snapshot. Restart needs saved launch configuration, so it rejects one-shot workers.
