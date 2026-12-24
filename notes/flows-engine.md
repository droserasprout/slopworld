# Flows engine

Flows are durable Starlark programs (`slopd/src/flows/`). The user guide is
[Flows](../docs/src/workspace/flows.md); events and outboxes are in
[flows journal](flows-journal.md).

## Ownership

| Module | Owns |
| --- | --- |
| `api/` | The typed Starlark surface: globals, namespaces, value types with strict attributes, `flow(...)` declarations, journal call names and their argument JSON. `call.rs` is the one door out: every workspace call goes through `invoke*` to a `CallHandler`. |
| `engine/evaluate.rs` | The step function and its per-evaluation guards (operation limit, journal cap). |
| `engine/replay.rs` | The `CallHandler` that answers from a run's journal. |
| `engine/check.rs`, `engine/testing.rs` | The save-time check pipeline and `NAME_test.star` runs. |
| `engine/isolate.rs` | Every evaluation of flow text in a `slopd flows-eval` child. |
| `engine/runs.rs`, `store/` | Run tables in `flows.sqlite3`; `store` owns the schema and opening. |
| `engine/capacity.rs` | Worker limits: the `reservations` table and every capacity decision over it, serialized per flow. |
| `engine/service.rs` | The loop: one lane per run (steps serialized), at most 8 runs stepping, outbox reads, deadlines, 15 s re-checks, schedules, shutdown drain. |
| `engine/step.rs`, `starts.rs`, `triggers.rs`, `actions.rs`, `dry.rs`, `views.rs` | One step; admitting a run (guards, inputs, key, caps); event and schedule dispatch; cancel/retry/skip/reassign and removing ended runs; dry runs that store nothing; run views for the routes. |
| `engine/host.rs`, `engine/daemon.rs` | `EngineHost`, all the engine needs from the daemon (flow store, grants, outboxes, Inbox, clock); `DaemonHost` implements it, the tests fake it (`engine/harness.rs`). |
| `exec.rs` | The engine/executor boundary: `Executor`, `RunContext`, `Checked`, `ChildRuns`. |
| `executor/` | What each call does to the workspace, per namespace, and how each wait is re-checked. |
| `decisions.rs` | Inbox decisions: validation, lifecycle, thread folding (a run's thread is its call site, not its journal index; a retried ask also takes its open question on the `run:<id>:<idx>` thread of earlier daemons). `application::inbox` owns notices, card activity and pushes. |
| `diagram.rs` | The diagram, pure over the AST of the flow and the files it loads; drawn in the check's child. |
| `filter.rs` | Whether an event matches a trigger; shared by trigger dispatch and `wait_event`. |
| `templates.rs`, `templates/` | Built-in templates (Deliver) served in `FlowsReply.templates`, copied into projects, never linked. |
| `library.rs` | The flow files (`<CONFIG>/flows/<project-id>/`): reads, change builders for the config journal, and the source copies kept by hash in `flows.sqlite3`. |
| `access.rs` | Flow policy, pure: who reads and changes flows, what a save or settings change does to mode and approval, and a run's grant. |
| `workspace.rs` | The live workspace checks of the check pipeline (templates, agents, prompts, columns). |

The executor never journals and the engine never touches the workspace: `exec.rs` is the
only contract between them.

## Flow store

`application/flows.rs` coordinates the store. Lock order everywhere: the session boundary
first (shared for reads and starts, exclusive where configuration is written), then the store's
write lock; nothing takes the boundary under the write lock, and nothing that may wait on an
evaluation child runs under the exclusive boundary. A save, settings change or approval
settlement prepares outside every lock (loads, checks and tests in children, kept by text);
then save, delete, settings change and settlement each commit as one owned task
(`Flows::exclusive`) holding the exclusive boundary and the write lock through revalidation
(texts unchanged since preparation, or prepare again), commit and publication, so a cancelled
request cannot release them early. Replies are built after both are released; a tick with
only open approval requests takes neither. The router admits save and settings staged,
holding no boundary while they prepare (the commit rechecks the credential, 401, and the
caller, 403, under the boundary), and delete
exclusively (`flow_request`). It commits a save's files and its settings in one config
recovery journal (the reply is the prepared files' view), runs the
maintenance tick (disk edits reloaded as the user's, approval requests settled) and
serves the engine's flow reads (`engine::daemon::DaemonHost`). The engine admits a start (explicit, trigger, schedule,
`flows.start`) or a dry run on one snapshot of the flow, read under the write lock: files,
settings, approval and the grant that version's limits leave. The starter is
authorized against that snapshot, a flow awaiting approval never starts On, and the run pins
the snapshot's sources and `limits()` (run meta). A trigger start re-matches what fired (the
event, or the schedule it carries) against that snapshot; a version that no longer declares it
starts nothing, and the event or firing counts as consumed. The commit holds the write lock
again (`hold`) and needs the flow to still exist, so a delete, which refuses while runs are
live, never passes a start; the hold moves into the blocking admission, so a dropped start
releases it only after its row is in. Each step's grant is `access::run_grant` of the pinned limits: a newer
version of the flow never changes a live run's. A deleted file fails the run; a run with no
pinned limits fails rather than act unnarrowed. A saved file whose check declares no flow is `Gone::Undeclared`. Check
results are kept in memory only, so after a restart the engine's reads run checks again; a
check that finds no free child (`CheckParts.settled` false) makes `saved` and `active` an
`Err` (typed `EvalUnavailable`, so start, dry run, check and test answer 503), and an approval
wait for the next tick: never a failed run, a dropped event, a paused
schedule or a lost approval. Settings live in `ProjectCfg.flows` (mode, `approval`,
`approval_request`), off the project and config wire views. An agent's request
to turn on a flow that needs approval is an Inbox decision (`application/flows_approval.rs`,
`about` a `flow` reference, `PROJECT/NAME`, which the Inbox opens on the flow page); a save
withdraws it.

## Replay

starlark-rust cannot suspend an evaluation, so a run never stays in the interpreter.
`evaluate(sources, entry, inputs, event, handler)` runs `main` from the top. Each API call
takes the next journal entry: a recorded call must match by name and arguments and answers
its recorded outcome; the first unrecorded call stops evaluation as `Step::Next(call)`. A
mismatch is a divergence and fails the run. Between steps a run is only rows.

Determinism rests on Starlark (no clock, randomness, I/O; ordered dicts) and on pinning:
a run keeps the hashes of its entry file and every `load()`ed file, and replays against
those texts. Editing a flow never moves live runs. Each new call replays every earlier
one, so a run costs O(n²) lookups; keep recorded results small.

The journal places a call by file and line (`evaluate::Place`), in a loaded file too, and the
diagram's nodes carry the same pair. They match only when both come from the same versions:
a run's page reads the flow with `?run=ID`, which takes the entry and the loads from the run's
pins, not from what is saved now. `Evaluation::line` stays the entry's line, for messages and
`run_flow`.

`print` output is kept only from evaluations that produced a new call, so replays do not
repeat log lines.

## Isolation

Builtins can allocate or loop inside one operation (`[0] * 2000000000`), so no
in-process budget bounds them. Checks, tests, steps and dry runs run in `slopd flows-eval`
children under `RLIMIT_AS`, `RLIMIT_CPU` and a wall-clock deadline, at most
`min(CPUs, 4)` at once. A child that hits a limit is a diagnostic or a failed step
(`Limit`); one the host could not run is retried (`Unavailable`). Live workspace checks
need daemon state, so the parent runs them on the call sites the child returns. The daemon
never parses flow text: diagrams come back with the check, and what each file loads (review
hashes, loaders) is read in a child and kept by text hash (`library.rs`).

## Waits

A waiting call parks the run with a `WaitSpec`. The executor's `check` reads state, not
the event that woke it: a task already finished satisfies a task wait. The engine calls
`check` with the waking event and, on every maintenance tick, with none; event waits then
scan the outboxes from their own positions (`executor/scans.rs`). A send with `wait=True`
leaves the task unfinished before it returns, so the next wait cannot see the previous
result. A timeout is the call's error and fails the run; the state is read once more first, so
what happened while no step ran wins. An unavailable read leaves the wait parked even
past its deadline. Interrupted checks resume under their original IDs (`Checks::requeue`)
only while the wait has time left and the current grant allows worktrees.

## Uncertain calls

The engine records `started` before `execute` and the outcome after, so a call runs at
most once. A `started` entry without an outcome after a restart re-executes when the
executor calls it repeatable (reads, waits, board edits); otherwise the run turns `uncertain`
and an Inbox decision asks "CALL may or may not have happened" (retry, skip, cancel). Retry
and skip also come through `POST /api/runs/:id`; both run in the run's lane. Board edits carry a write token (`RUN:INDEX:N`), so their
retry applies once. The route withdraws the decision first; an Inbox answer stored before
that wins and the route is refused (409). A decision wait past its deadline is the same race:
the engine withdraws, and an answer stored first (also one a restart found unread) is the
call's outcome instead of the timeout. A run's ask without a default carries its deadline on
the decision too, so the Inbox expires it (unanswered, `decision.withdrawn`) in the same
transition that would refuse a late answer; the engine also compares the stored answer time.
An answer the engine cannot read yet leaves the wait parked. A withdrawal that fails refuses
the route's retry or skip and keeps the wait. A retried `ask.host` waits on its question when
that is still open. During shutdown a run stops before its next call, which stays clean to
start again.

What one outcome changes (journal entry, wait, status, a spawn's reservation) commits in one
transaction, so a crash never leaves a parked ask `running`. A cancel, or any end that leaves
open reservations, writes the terminal status and a `cleanups` row together; the run's lane
(after any call of it returned) settles those reservations against the flow's live workers,
runs the executor's cleanup for a cancel (decisions, open tasks) and deletes the row. A
failed cleanup bumps `attempts`, and the lane, restart and the 15 s re-check retry it.

A cancel ends the run under the run's lock (`Engine::run_locks`). A step holds that lock from
its final guard (grant read, run still live, clock) until the executor's future has been
polled once, so a call either never starts or started before the cancel returns. Effects an
executor issues after its first suspension are not covered: the `Executor` contract has no
"dispatched" point, so those are the cleanup's to undo.

## Removing runs

Ended runs stay until the user removes them (`POST /api/runs/remove`, `runs::remove_runs`). The
route is root-only, unlike the other run routes: an agent with the `flows` permission must not
erase the record of what its flows did. Three kinds of run are kept:

- a live run;
- an ended run with a `cleanups` row: deleting it would cascade that mark away and leave its
  tasks and questions open;
- a run whose `parent` is live: the parent's `run.wait` reads its row.

Children of a removed run lose their `parent` and are named in its push, since their rows changed;
its decisions stay without a run. `counters` stay, so removing runs resets no start or worker
quota.

A run's row is also what keeps its trigger from starting the flow twice. The trigger can be read
again after the removal: another flow's failing start holds the outbox position back, or a
schedule's mark was not saved. `fired` keeps it until the position or mark passes it.

An event whose causing run was removed starts a new chain: the depth counts from 1 again.

The user waits for a removal, so it must not wait for a busy disk or hold anyone else up. With a
WAL, its commit is not synced (`store::without_sync`): a power loss may bring the runs back, with
their triggers, and nothing else. Every other write to `flows.sqlite3` stays synced, since a run's
journal must not go back in time. The route takes no session boundary (`root_io_routes`).

## Safety

- A run acts as `flow:NAME#RUN` with full permissions in its project narrowed by the
  flow's `limits` (`access::run_grant`), read at every step and again right before each call
  executes and before success, after every await (grant first, clock after): the flow gone, or
  the wall time passed, fails the run there. `host_commands` is exactly the flow's
  `limits(host_commands=)`.
- Flows have no owner. What bounds an agent-written flow is the user's approval: an agent's
  save of a flow, or of a file it loads (a flow whose loads cannot all be read counts as
  loading every file), turns it Off with `FlowApproval::Pending`, and only the
  user approves, by review hash. The user's save or settings change of a flow that loads a
  pending file marks it the same way, and approving a flow approves the files it loads. A load no save has marked
  (written on disk, or older than the marking) holds the flow all the same: starts, the active
  flows and views derive the approval from the files they read (`access::effective_settings`),
  never from the stored settings alone. A stored Approved parent of a pending file is not
  grandfathered: earlier daemons approved the parent alone and kept no hash of what was
  reviewed. Approving it again changes only the loaded files' settings. The guess that an
  unparsable file loads everything only ever holds flows; it never grants. Approvals write to
  `ProjectFiles::resolved_loads` alone, and `access::change_settings` refuses one while a file
  the flow reaches does not parse, for the routes and for a settled Inbox question (which then
  raises a notice). A library without `flow()` parses, so it stays approvable. Nothing else narrows a run to its author's permissions.
- A flow's `key` input admits one live run per value (409 `live run RUN holds key KEY`).
- The trigger event's value and the wall-time deadline are fixed at start and kept under
  the reserved `$engine` inputs key (`engine/meta.rs`); views and evaluation strip it.
- `host.run` resolves the program on the daemon's PATH, runs it without a shell, refuses
  `PATH`, loader and shell-startup variables, and caps output.
- Chain depth (`MAX_CHAIN_DEPTH = 5`) comes from event causes; a flow ignores its own
  effects unless `self_trigger=True`.
- Caps: 1000 journal entries per run, one operation limit per evaluation, wall time 7 days,
  20 live runs and 60 starts a minute per flow by default; `workers_per_day` and
  `live_workers` fail the `worker.spawn` call that would pass them (`engine/capacity.rs`).
  Every capacity decision of a flow runs under its lock (`Engine::flow_locks`): read the
  open reservations, then the host's live workers, then one transaction binds live workers
  that no reservation names to their run's open reservation (a crash cut the spawn off),
  decides, and journals and reserves the call or records the refusal. In use = open
  reservations + live workers + agents bound since the read, deduplicated by agent identity;
  per day = workers charged in the last day + open reservations. A reservation is `open`
  until its spawn's outcome or wait binds it to the agent (charging the day, once) or an
  error, a refused retry, an end before execution or the cleanup releases it. Only live runs,
  and ended runs with a `cleanups` row, hold open reservations. A retried uncertain spawn
  reuses its open attempt, or opens the next one when its original worker turned out to
  exist; its limits come from a replay that reached it.
- Dry-run previews and recorded dry starts read with the run's grant, so an agent or a run
  may not dry-run a flow awaiting approval; the user may.
  Typed agent inputs to child flows resolve by stable identity within the child's scope.
- Dry runs read for real and answer writes with placeholders; a wait on a placeholder is
  satisfied at once (`executor/dry.rs`).
- Card text is untrusted input to prompts and commands.
