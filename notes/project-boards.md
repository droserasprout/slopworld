# Project boards

`application/boards/` stores every board in `boards.sqlite3`. No board operation controls a
session or a worktree. See the [Board guide](../docs/src/workspace/board.md) and the [API
contract](../docs/src/reference/api.md#project-boards).

## Boards and projects

A project ID identifies its board, and the accepted project configuration decides which
boards exist. SQLite owns the display name, the prefix and whether the board is enabled.
Disabling a board hides it and keeps its contents. Removing a project archives its board.

Agent permissions combine an access level with a dynamic project selection and explicit
board IDs. The daemon scopes reads, writes, mutation replies and reverse task lookups to
that selection. A session lease keeps project membership stable through the commit, even if
the client disconnects.

A column may hold a role: backlog, ready, in_progress, review, blocked or done. Land, prime
and `move-card --role` read roles, and nothing guesses one from a column's name. A role is
unique on its board. Giving a column a role that another one holds is refused, never moved.

## Cards

- Comments, activity, assignment, links, labels, checklists and pictures follow the internal
  card ID, so they survive a key change and leave with the card.
- Changing the prefix rekeys every card in one transaction. Each card keeps its latest
  outgoing key as its only alias. Prefix reservations and issued numbers survive the
  deletion of an archive.
- A move stays on its board. A move between columns records both column names; reordering
  within a column records nothing. An edit that changes nothing records no activity.
- `updated_ms` moves on activity, comment edits and checklist changes. Key changes, review
  heads and reorders do not touch it, because they are not updates a person sees.
- Pictures are BLOBs. Snapshots list only their metadata, and the attachment route serves
  the bytes. That route raises its body limit outside the buffering middleware.

**Links.** Card and worktree links are stored as IDs, whoever wrote them. The store resolves
a card by ID, key or former key on any board; the handler supplies the project's checkouts,
so a worktree resolves by ID, name or path. A new link to an unknown target or to the card
itself is refused. Card targets resolve outside a scoped agent's boards too, so a refusal
tells the agent that no such key exists anywhere. Task links hold task IDs, and the task API
owns their details.

**Archived cards** keep their column and position. Reads omit them unless asked, and then
list them in `archived_cards`, outside `cards`, so board views and drag code never meet one.
Every edit except restore and delete refuses an archived card, and no move may anchor before
one. Mutation replies never include them, so a client that shows them reads again. A
conditional read reuses only a catalog that was read the same way, with or without them.

**Review heads.** Entering a review-role column pins the HEAD of the card's worktree. The
handler authorizes the edit before any Git read. When the writer finds that it needs a head,
it rolls back and names the worktrees; the handler reads them outside the writer lock and
retries. A concurrent edit therefore cannot make it miss a new pin.

## Reading and writing

Each operation is one transaction, which also records its activity and its [flow
events](flows-journal.md). Edits use one writer connection. Reads use a second, query-only
connection, so they see the last commit instead of waiting for an edit's sync. A read that
finds a board to archive goes to the writer, as does every read when the database has no
write-ahead log. A copy of the database needs `boards.sqlite3-wal` too.

**Revisions.** Every transaction that changes rows bumps the persisted revision once, so an
equal revision means an equal snapshot, across restarts too. Triggers mark each changed card
and the bump stamps it with the new counter. Position and column are not content, so a
shifted card is placed again without being resent.

**Deltas.** A delta read answers an older revision with every board, column and card place,
but only the cards stamped after it. The client keeps the rest, and reads in full when a
place names a card it does not hold. A scoped read's revision names the agent's visible
boards, so a permission change is never answered as unchanged or as a delta.

**Card selection must stay indexed.** A snapshot picks its cards once, in a `WITH shown`
clause built from only the filters that the read sets, and every other query joins `shown`.
A shared filter such as `? IS NULL OR …` makes SQLite scan every card for every detail
query. `slopd --perf-bench` measures the read shapes on boards of a thousand cards.

**Who edited.** The editor's actor is resolved once, at admission (`flow_events::admitted`),
and carried through the operation. Landing, worktree creation and removal, and queued checks
carry theirs the same way. A name that is reused during an operation never takes over its
events.

**Flow runs** make their edits through `application/board_edits.rs`, as the HTTP handler
does. Their edits carry a write token (`application/boards/once.rs`) that is recorded in the
edit's own transaction, so a retried call gets the first attempt's result instead of editing
again. A refused edit records no token.

## Clients

The web catalog holds summaries without comments and activity, and follows deltas. An open
card reads itself in full with `?card=ID`. An edit's reply carries only the cards it
touched, so the client reads the catalog again after it. `slopctl` reads the cards a command
names, or summaries when it lists. No client command fetches every card's discussion.

`BoardView` polls only while it is open, and owns the card window. The selection follows the
card ID, so it survives a new snapshot and a visit to a linked task.
