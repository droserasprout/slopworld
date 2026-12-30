# Flows engine

A flow is a durable Starlark program (`slopd/src/flows/`).
[Flows](../docs/src/workspace/flows.md) is the user guide, and [flows
journal](flows-journal.md) covers events and outboxes. The headers of `flows/mod.rs` and
`flows/engine/mod.rs` list the modules, and most modules explain their own stages. This note
covers what spans them.

## Ownership

- Every workspace call of a script goes through `api/call.rs` to a `CallHandler`.
- The **engine** (`engine/`) owns replay, the run journal, waits, limits and scheduling. It
  never touches the workspace, and reaches the daemon only through `EngineHost`.
- The **executor** (`executor/`) owns what each call does to the workspace and how a wait is
  checked again. It never writes the run journal. `exec.rs` is the only contract between the
  two.
- `application/flows.rs` coordinates the flow store: files, settings, approval and
  publication. Its header states the lock order and how changes commit.

A run acts as `flow:NAME#RUN`, through the same store calls and permission checks as an
agent.

## Flow store

A project's flows are files in `<CONFIG>/flows/<project-id>/`. Their mode and approval live
in `ProjectCfg.flows`, outside the project and config views on the wire.

Nothing takes the session boundary under the store's write lock, and nothing that may wait
on an evaluation child runs under the exclusive boundary.

A start is admitted on one snapshot of the flow, and the run pins its sources and limits. A
newer version of the flow never changes a live run.

**No free child.** A check that finds no free evaluation child is not a verdict. Requests
answer 503 and approvals wait for the next tick. It never fails a run, drops an event,
pauses a schedule or loses an approval. A flow whose file was deleted does fail its run, as
does a run without pinned limits.

**A child out of time** is a verdict, but a loaded host may be to blame. A failed check or
load of this kind is therefore kept only for a while and then read again, with a longer wait
after each timeout (`isolate::Kept`). Until a read succeeds, the flow is held like one that
does not parse, and its live runs retry their step.

## Replay

Starlark cannot suspend an evaluation, so a run never stays in the interpreter. Between
steps it is only rows. Each step runs `main` from the top, and each API call takes the next
journal entry. The first call without an entry stops the evaluation. A recorded call that
does not match is a divergence and fails the run.

This is deterministic because Starlark has no clock, randomness or I/O, and because a run
replays against the hashes of the files it pinned, including every `load()`ed one. Each new
call replays all earlier ones, so a run costs O(n²) lookups: keep recorded results small.

The journal places a call by file and line, and so do the nodes of the diagram. They match
only when both come from the same versions, so a run's page reads the flow with `?run=ID`,
which takes the texts from the run's pins.

## Isolation

A Starlark builtin can allocate or loop without end inside one operation, so no budget
inside the process can bound it. **The daemon itself never parses flow text.** Everything
that does runs in a `slopd flows-eval` child with memory, CPU and time limits
(`engine/isolate.rs`), and diagrams and the list of loaded files come back from it. Checks
against live workspace state run in the parent, on the call sites that the child returns.

## Waits

A waiting call parks the run with a `WaitSpec`.

- The executor's `check` reads state, not the event that woke it, so a task that has already
  finished satisfies a task wait.
- A send with `wait=True` leaves the task unfinished before it returns, so the next wait
  cannot see the previous result. It returns the task however it ends, with `ok` false
  unless it passed ([finish gate](agent-tasks.md#finish-gate)).
- A timeout is the call's error and fails the run. The state is read once more first, so
  whatever happened while no step ran wins. An unavailable read keeps the wait parked, even
  past its deadline.
- `on_timeout="return"` makes the timeout a value: the executor's `expire` reads what the call
  waited for as it stands, with the timeout as the error of each unfinished part. Nothing is
  cancelled.
- Replay compares arguments, so a new optional argument is recorded only when the script gives
  it. Otherwise live runs from before it diverge (`with_on_timeout` in `api/call.rs`).

## Uncertain calls

The engine records `started` before a call and its outcome afterward, so a call runs at most
once. After a crash, a `started` entry without an outcome runs again only if the executor
calls it repeatable (reads, waits and board edits, whose [write token](project-boards.md)
makes a retry apply once). Otherwise the run becomes `uncertain`, and an Inbox decision
offers retry, skip or cancel.

An answer in the Inbox can race a route or a deadline, and the answer that was stored first
wins. A route or a deadline therefore withdraws the decision before it acts.

## Ending a run

What one outcome changes commits in one transaction. An end that leaves work behind writes
the final status together with a `cleanups` row, and the run's lane retries that cleanup
until it is done (`engine/actions.rs`).

A cancel and a step share the run's lock, so a call either never starts or had started
before the cancel returned. Effects that an executor issues after its first suspension are
not covered; the cleanup must undo those.

## Removing runs

Removing ended runs is root-only, unlike the other run routes, because an agent must not
erase the record of what its flows did. It resets no start or worker quota.

- A run's row keeps its trigger from starting the flow twice. When the row goes, `fired`
  takes over until the outbox position or schedule mark has passed that trigger.
- An event whose causing run was removed starts a new chain, counted from 1.
- The commit is not synced, because the user waits for it. A power loss may bring the runs
  back, with their triggers, and nothing else. Every other write to `flows.sqlite3` stays
  synced, because a run's journal must not go back in time.

## Safety

**Approval bounds what agents write.** Flows have no owner, and a run has full permissions
in its project, narrowed only by the flow's `limits`. So an agent's save turns the flow, and
every flow that loads the file, Off until the user approves the exact versions.
`flows/access.rs` states the policy. Three points are easy to break:

- Whether a flow awaits approval is derived from the files it reads
  (`access::effective_settings`), never from stored settings alone. A load that no save has
  marked still holds the flow.
- A file that does not parse counts as loading everything. That guess may only hold a flow,
  never approve one.
- Approving a flow approves the files it loads.

**Grants are read late.** `access::run_grant` is read at every step, right before each call
and before success, after every await and with the clock last.

**Dry runs** read for real with the run's grant, so an agent or a run may not dry-run a flow
that awaits approval. The user may.

**Card text is untrusted** input to prompts and commands. The trigger event and the
wall-time deadline live under the reserved `$engine` input, which views and evaluation
strip. Agents passed to child flows resolve by stable identity within the child's scope.
