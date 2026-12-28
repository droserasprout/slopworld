# Flows engine

A flow is a durable Starlark program (`slopd/src/flows/`).
[Flows](../docs/src/workspace/flows.md) is the user guide, and [flows
journal](flows-journal.md) covers events and outboxes. The headers of `flows/mod.rs` and
`flows/engine/mod.rs` list the modules, and most modules explain their own stages. This note
covers what spans them.

## Ownership

- Every workspace call of a script goes through `api/call.rs` to a `CallHandler`.
- The **engine** (`engine/`) owns replay, the run journal, waits, limits and scheduling. It
  never touches the workspace.
- The **executor** (`executor/`) owns what each call does to the workspace and how a wait is
  checked again. It never writes the run journal. `exec.rs` is the only contract between the
  two.
- The engine reaches the daemon only through `EngineHost` (`engine/host.rs`), which tests
  replace.
- `application/flows.rs` coordinates the flow store: files, settings, approval and
  publication.

A run acts as `flow:NAME#RUN`, through the same store calls and permission checks as an
agent.

## Flow store

A project's flows are files in `<CONFIG>/flows/<project-id>/`. Their mode and approval live
in `ProjectCfg.flows`, outside the project and config views on the wire. Check results are
kept in memory only.

**Lock order.** Take the session boundary first (shared for reads and starts, exclusive to
write configuration), then the store's write lock. Nothing takes the boundary under the
write lock, and nothing that may wait on an evaluation child runs under the exclusive
boundary.

**Changes.** A save, a settings change or an approval prepares outside every lock, then
commits as one owned task that checks the texts again. A save commits its files and settings
in one recovery journal. The header of `application/flows.rs` has the details.

**Starts.** A start or dry run is admitted on one snapshot of the flow: files, settings,
approval and grant. The starter is authorized against it, and the run pins its sources and
limits. A newer version of the flow never changes a live run. A trigger is matched again
against the snapshot, and if that version no longer declares it, the event counts as
consumed. The commit holds the write lock again, so it cannot pass a delete, which refuses
while runs are live.

**No free child.** A check that finds no free evaluation child is not a verdict. Requests
answer 503 and approvals wait for the next tick. It never fails a run, drops an event,
pauses a schedule or loses an approval. A flow whose file was deleted does fail its run, as
does a run without pinned limits.

## Replay

Starlark cannot suspend an evaluation, so a run never stays in the interpreter. Between
steps it is only rows. Each step runs `main` from the top, and each API call takes the next
journal entry. A recorded call must match by name and arguments, and returns its recorded
outcome. The first call without an entry stops the evaluation. A mismatch is a divergence
and fails the run.

This is deterministic because Starlark has no clock, randomness or I/O, and because a run
replays against the hashes of the files it pinned, including every `load()`ed one. Each new
call replays all earlier ones, so a run costs O(n²) lookups: keep recorded results small.

The journal places a call by file and line, and so do the nodes of the diagram. They match
only when both come from the same versions, so a run's page reads the flow with `?run=ID`,
which takes the texts from the run's pins.

`print` output is kept only from evaluations that produced a new call, so replays do not
repeat it.

## Isolation

A Starlark builtin can allocate or loop without end inside one operation, so no budget
inside the process can bound it. Checks, tests, steps and dry runs therefore run in
`slopd flows-eval` children with memory, CPU and time limits (`engine/isolate.rs`). A child
that hits a limit is a diagnostic or a failed step. One that the host could not run is
retried.

The daemon itself never parses flow text. Diagrams and the list of loaded files come back
from a child. Checks against live workspace state run in the parent, on the call sites that
the child returns.

## Waits

A waiting call parks the run with a `WaitSpec`.

- The executor's `check` reads state, not the event that woke it, so a task that has already
  finished satisfies a task wait. The engine also calls it on every maintenance tick without
  an event, and event waits then scan the outboxes from their own positions.
- A send with `wait=True` leaves the task unfinished before it returns, so the next wait
  cannot see the previous result. It returns the task however it ends, with `ok` false
  unless it passed ([finish gate](agent-tasks.md#finish-gate)).
- A timeout is the call's error and fails the run. The state is read once more first, so
  whatever happened while no step ran wins. An unavailable read keeps the wait parked, even
  past its deadline.
- Interrupted checks resume under their original IDs, only while the wait has time left and
  the current grant allows worktrees.

## Uncertain calls

The engine records `started` before a call and its outcome afterward, so a call runs at most
once. After a crash, a `started` entry without an outcome runs again only if the executor
calls it repeatable (reads, waits and board edits, whose [write token](project-boards.md)
makes a retry apply once). Otherwise the run becomes `uncertain`, and an Inbox decision
offers retry, skip or cancel. During shutdown a run stops before its next call.

An answer in the Inbox can race a route or a deadline, and the answer that was stored first
wins:

- `POST /api/runs/:id` withdraws the decision before a retry or skip. If an answer was
  already stored, or the withdrawal fails, the route is refused.
- A decision wait past its deadline is withdrawn too, and a stored answer becomes the
  outcome instead of the timeout. An answer that cannot be read yet keeps the wait parked.
- An ask without a default carries its deadline on the decision, so the Inbox expires it in
  the same step that would refuse a late answer.
- A retried `ask.host` waits on its earlier question if that is still open.

## Ending a run

What one outcome changes commits in one transaction. An end that leaves work behind writes
the final status together with a `cleanups` row. The run's lane then settles worker
reservations, withdraws questions and, for a cancel, cancels the tasks the run sent and the
checks it started. A `checks.run` that times out cancels its checks too. The cleanup
retries until all of that is done (`engine/actions.rs`).

A cancel takes the run's lock. A step holds the same lock from its final checks until the
executor's future has been polled once, so a call either never starts or had started before
the cancel returned. Effects that an executor issues after its first suspension are not
covered; the cleanup must undo those.

## Removing runs

Ended runs stay until the user removes them (`POST /api/runs/remove`). The route is
root-only, unlike the other run routes, because an agent must not erase the record of what
its flows did. `runs::remove_runs` keeps a run that is live, one whose cleanup is pending,
and one whose parent is live and may still read it.

- Removing runs resets no start or worker quota.
- A run's row keeps its trigger from starting the flow twice. When the row goes, `fired`
  takes over until the outbox position or schedule mark has passed that trigger.
- An event whose causing run was removed starts a new chain, counted from 1.
- The user waits for this route, so its commit is not synced (`store::without_sync`) and it
  takes no session boundary. A power loss may bring the runs back, with their triggers, and
  nothing else. Every other write to `flows.sqlite3` stays synced, because a run's journal
  must not go back in time.

## Safety

**Approval bounds what agents write.** Flows have no owner, and a run has full permissions
in its project, narrowed only by the flow's `limits`. So an agent's save turns the flow, and
every flow that loads the file, Off until the user approves the exact versions.
`flows/access.rs` states the policy. Three points are easy to break:

- Whether a flow awaits approval is derived from the files it reads
  (`access::effective_settings`), never from stored settings alone. A load that no save has
  marked still holds the flow.
- A file that does not parse counts as loading everything. That guess may only hold a flow,
  never approve one, and approval is refused while a file the flow reaches does not parse.
- Approving a flow approves the files it loads.

**Grants are read late.** `access::run_grant` is read at every step, right before each call
and before success, after every await and with the clock last. A run whose flow is gone or
whose wall time has passed fails there.

**Dry runs** read for real and answer writes with placeholders; a wait on a placeholder is
satisfied at once. They read with the run's grant, so an agent or a run may not dry-run a
flow that awaits approval. The user may.

**Chains.** Depth comes from the causes of events and is limited by `MAX_CHAIN_DEPTH`. A
flow ignores its own effects unless it sets `self_trigger=True`.

**Limits.** `engine/mod.rs` holds the default caps on journal entries, wall time, live runs
and starts per minute. A `key` input admits one live run per value. Worker limits are
decided under the flow's lock from reservations, which also cover a spawn that a crash cut
off (`engine/capacity.rs`).

**Host commands.** `limits(host_commands=)` lists exactly what `host.run` may run. It
resolves the program on the daemon's `PATH`, uses no shell, refuses `PATH`, loader and
shell-startup variables, and caps the output.

**Card text is untrusted** input to prompts and commands. The trigger event and the
wall-time deadline live under the reserved `$engine` input, which views and evaluation
strip. Agents passed to child flows resolve by stable identity within the child's scope.
