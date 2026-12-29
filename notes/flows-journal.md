# Flows journal

Two journals feed flows. The **event journal** records what happened in the workspace, for
triggers and waits. The **run journal** records every call a run made, for replay ([flows
engine](flows-engine.md#replay)). This note covers the event journal.

## Outboxes

Events are facts, not commands. Each store appends its own events durably.

| Outbox | Table | Writers |
| --- | --- | --- |
| `board` | `flow_events` in `boards.sqlite3` | The board store, in the edit's own transaction. |
| `workspace` | `events` in `events.sqlite3` | Tasks, check runs, worktrees, decisions and runs, after their own record commits. |

A failure to append to the workspace outbox is logged and never fails or undoes the change.
Consumers therefore reread live state and never rely on having seen an event.

`flows/events.rs` owns the event kinds, the payloads and the table schema, and
`application/flow_events/` the shared SQL, retention and the wake-up. Payloads hold
identities and small values, never card text or logs.

## Read positions

The engine keeps one position per outbox in `flows.sqlite3`, so events from a downtime are
handled after a restart. Reading does not remove events, so dry runs can replay them. The
active triggers are read again for each page, so a flow enabled while a backlog drains can
receive new events. Parked event waits keep their own positions (`executor/scans.rs`).

## Actors and causes

Every event names its actor: `host`, an agent by stable identity and name, a run
(`flow:NAME#RUN`) or `slopd`. `flow_events::admitted` resolves the actor once, when the
change is admitted, and long operations such as landing carry it along. A name reused in the
meantime therefore never takes over an event.

Stores that keep authors as text, such as board activity, write the label.
`Actor::run_label` parses it back into the event's `Cause`. The engine reads the run depth
from the cause to stop long chains and to skip a flow's own effects.
