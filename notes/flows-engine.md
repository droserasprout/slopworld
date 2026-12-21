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
| `engine/service.rs` | The loop: one lane per run (steps serialized), at most 8 runs stepping, outbox reads, deadlines, 15 s re-checks, schedules, shutdown drain. |
| `engine/step.rs`, `starts.rs`, `triggers.rs`, `actions.rs`, `dry.rs`, `views.rs` | One step; admitting a run (guards, inputs, key, caps); event and schedule dispatch; cancel/retry/skip/reassign; dry runs that store nothing; run views for the routes. |
| `engine/host.rs`, `engine/daemon.rs` | `EngineHost`, all the engine needs from the daemon (flow store, grants, outboxes, Inbox, clock); `DaemonHost` implements it, the tests fake it (`engine/harness.rs`). |
| `exec.rs` | The engine/executor boundary: `Executor`, `RunContext`, `Checked`, `ChildRuns`. |
| `executor/` | What each call does to the workspace, per namespace, and how each wait is re-checked. |
| `decisions.rs` | Inbox decisions: validation, lifecycle, thread folding. `application::inbox` owns notices, card activity and pushes. |
| `diagram.rs` | The diagram, pure over the AST. |
| `filter.rs` | Whether an event matches a trigger; shared by trigger dispatch and `wait_event`. |
| `templates.rs`, `templates/` | Built-in templates (Deliver) served in `FlowsReply.templates`, copied into projects, never linked. |
| `library.rs` | The flow files (`<CONFIG>/flows/<project-id>/`): reads, change builders for the config journal, and the source copies kept by hash in `flows.sqlite3`. |
| `access.rs` | Flow policy, pure: who reads and changes flows, what a save or settings change does to mode, owner and approval, and a run's grant. |
| `workspace.rs` | The live workspace checks of the check pipeline (owner, templates, agents, prompts, columns, permissions). |

The executor never journals and the engine never touches the workspace: `exec.rs` is the
only contract between them.

## Flow store

`application/flows.rs` coordinates the store: it holds one write lock from a change's reads to
its commit, commits a save's files and its settings in one config recovery journal, runs the
maintenance tick (disk edits reloaded as the user's, approval requests settled, flows of
departed owners turned Off) and is the engine's `FlowCatalog` (`StoreCatalog`, which `main`
passes to `engine::daemon::spawn`). A run's grant is the owner's permissions narrowed by the
saved declaration's limits, with the owner's raw `host_commands` (empty for the user); the
engine applies `host::host_commands`. A saved file whose check declares no flow is
`Gone::Undeclared`, never the owner's unnarrowed grant. Check results are kept in memory
only, so after a restart the engine's reads run checks again; a check that finds no free
child (`CheckParts.settled` false) makes `saved`, `active` and `run_grant` an `Err`, which the
engine retries: never a failed run, a dropped event or a paused schedule. Settings live in `ProjectCfg.flows` (mode, owner, `approved`,
`needs_review`, `approval_request`), off the project and config wire views. An agent's request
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

`print` output is kept only from evaluations that produced a new call, so replays do not
repeat log lines.

## Isolation

Builtins can allocate or loop inside one operation (`[0] * 2000000000`), so no
in-process budget bounds them. Checks, tests, steps and dry runs run in `slopd flows-eval`
children under `RLIMIT_AS`, `RLIMIT_CPU` and a wall-clock deadline, at most
`min(CPUs, 4)` at once. A child that hits a limit is a diagnostic or a failed step
(`Limit`); one the host could not run is retried (`Unavailable`). Live workspace checks
need daemon state, so the parent runs them on the call sites the child returns.

## Waits

A waiting call parks the run with a `WaitSpec`. The executor's `check` reads state, not
the event that woke it: a task already finished satisfies a task wait. The engine calls
`check` with the waking event and, on every maintenance tick, with none; event waits then
scan the outboxes from their own positions (`executor/scans.rs`). A send with `wait=True`
leaves the task unfinished before it returns, so the next wait cannot see the previous
result. A timeout is the call's error and fails the run.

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
the route's retry or skip and keeps the wait.

What one outcome changes (journal entry, wait, status, worker counter) commits in one
transaction, so a crash never leaves a parked ask `running`. A cancel writes the terminal
status and a `cleanups` row together; the run's lane (after any call of it returned) settles
spawns nothing executes any more, runs the executor's cleanup (decisions, open tasks) and
deletes the row. A failed cleanup bumps `attempts`, and the lane, restart and the 15 s
re-check retry it.

## Safety

- A run acts as `flow:NAME#RUN` with its owner's current permissions intersected with the
  flow's `limits`, re-read at every step and again right before each call executes and
  before success, after every await (grant first, clock after): an owner or flow gone, or the
  wall time passed, fails the run there.
  `host_commands` is the flow's `limits(host_commands=)` for a host-owned flow and the owning
  agent's `host_commands` ∩ those limits for an agent-owned one (`host::host_commands`).
- A flow's `key` input admits one live run per value (409 `live run RUN holds key KEY`).
- The trigger event's value and the wall-time deadline are fixed at start and kept under
  the reserved `$engine` inputs key (`engine/meta.rs`); views and evaluation strip it.
- `host.run` resolves the program on the daemon's PATH, runs it without a shell, refuses
  `PATH`, loader and shell-startup variables, and caps output.
- Chain depth (`MAX_CHAIN_DEPTH = 5`) comes from event causes; a flow ignores its own
  effects unless `self_trigger=True`.
- Caps: 1000 journal entries per run, one operation limit per evaluation, wall time 7 days,
  20 live runs and 60 starts a minute per flow by default; `workers_per_day` and
  `live_workers` fail the `worker.spawn` call that would pass them. A spawn's `started`
  journal row is its reservation, counted in the transaction that writes it, until its
  outcome is recorded or it parks spawned, whatever happens to its run (a cancel's lane or
  cleanup settles it, counting a worker that may exist). An uncertain spawn keeps it, and its
  retry is checked again against the limits of a replay that reached it. The host's live
  workers are read after the reservation commits and reconciled by run and agent identity, so
  a worker visible both live and as a reservation counts once.
- Dry runs read for real and answer writes with placeholders; a wait on a placeholder is
  satisfied at once (`executor/dry.rs`).
- Card text is untrusted input to prompts and commands.
