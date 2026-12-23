# Flows journal

Two journals feed flows. The **event journal** records what happened in the workspace,
for triggers and waits. The **run journal** records every call a run made, for replay
([flows engine](flows-engine.md)).

## Outboxes

Events are facts, not commands. Each store appends its own, durably, after or with its
own commit:

| Outbox | Where | Writers |
| --- | --- | --- |
| `board` | `flow_events` in `boards.sqlite3` | The board store, in the edit's own transaction (`application/boards/outbox.rs`). A rolled-back edit leaves no event. |
| `workspace` | `events` in `events.sqlite3` | Tasks after their disk sync, check runs and worktrees when final, decisions and runs (`application/flow_events/`). An append failure is logged and never fails the change. |

`flows/events.rs` owns the kinds, the payload encoding and the table schema;
`application/flow_events/outbox.rs` owns the SQL shared by both tables. Each outbox has
its own strictly increasing sequence. `FlowEvents::appended` wakes the engine after
either grows.

## Event kinds

`EventKind::name` is the dotted name trigger filters match: `card.created`, `card.moved`,
`card.assigned`, `card.labeled`, `card.commented`, `card.checked`, `card.linked`,
`card.updated`, `card.archived`, `card.removed`; `task.sent`, `task.status`,
`task.finished`, `task.removed`; `check.finished`; `worktree.created`, `worktree.removed`,
`worktree.landed`, `worktree.rebased`; `decision.asked`, `decision.answered`,
`decision.withdrawn`; `run.started`, `run.finished`.

Payloads hold identities and small values (card ID and key, column ID, name and role,
labels), never card text or logs. A task update that keeps its status is no event.
`filter.rs` matches a payload against a trigger; a filter it does not know never matches,
so a newer trigger cannot fire more widely than written.

## Positions

The engine keeps one read position per outbox in `flows.sqlite3` (`positions`), so events
during downtime are handled after a restart. Each new page reads the active triggers again
so flows enabled while draining a backlog can receive newly appended events. The engine
prunes what every consumer has read. Retention in `application/flow_events` also caps each
outbox so an absent engine cannot grow it without bound. Waits recheck live state to
recover from missed events. Parked event waits keep their own scan positions in the
executor (`executor/scans.rs`), seeded from their `WaitSpec` after a restart. At the deadline,
an event wait that rejects its waking event scans the outboxes before timing out.

## Actors and causes

Every event names its `Actor`: `host`, an agent (stable identity and name), a run
(`flow:NAME#RUN`) or `slopd`. Stores that record authors as text (board activity, task
senders, worker parents) write the label; `Actor::run_label` parses it back into the
event's `Cause`. The engine reads the cause's run depth to stop chains at
`MAX_CHAIN_DEPTH` and to skip a flow's own effects.
