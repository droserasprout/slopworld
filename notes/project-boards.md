# Project boards

`application/boards/` stores every board in `boards.sqlite3`. No board operation controls a
session or a worktree. See the [Board guide](../docs/src/workspace/board.md) and the [API
contract](../docs/src/reference/api.md#project-boards).

## Boards and projects

A project ID identifies its board, and the accepted project configuration decides which
boards exist. Disabling a board hides it and keeps its contents. Removing a project archives
its board.

Agent permissions combine an access level with a dynamic project selection and explicit
board IDs. The daemon scopes reads, writes, mutation replies and reverse task lookups to
that selection. A session lease keeps project membership stable through the commit, even if
the client disconnects.

A column may hold a role: backlog, ready, in_progress, review, blocked or done. Land, prime
and `move-card --role` read roles, and nothing guesses one from a column's name. Giving a
column a role that another one holds is refused, never moved.

## Cards

- Everything attached to a card follows its internal ID, so it survives a key change.
- Changing the prefix rekeys every card in one transaction. Each card keeps its latest
  outgoing key as its only alias. Prefix reservations and issued numbers survive the
  deletion of an archive.
- `updated_ms` moves on activity, comment edits and checklist changes. Key changes, review
  heads and reorders do not touch it, because they are not updates a person sees.
- Pictures are BLOBs. Snapshots list only their metadata, and the attachment route serves
  the bytes. That route raises its body limit outside the buffering middleware.

**Links.** Card and worktree links are stored as IDs, whoever wrote them. A new link to an
unknown target is refused. Card targets resolve outside a scoped agent's boards too, so a
refusal tells the agent that no such key exists anywhere.

**Archived cards** keep their column and position. Reads omit them unless asked, and then
list them in `archived_cards`, outside `cards`, so board views and drag code never meet one.
Mutation replies never include them, so a client that shows them reads again.

**Review heads.** Entering a review-role column pins the HEAD of the card's worktree. The
handler authorizes the edit before any Git read. When the writer finds that it needs a head,
it rolls back and names the worktrees; the handler reads them outside the writer lock and
retries.

## Reading and writing

Each operation is one transaction, which also records its activity and its [flow
events](flows-journal.md). Edits use one writer connection, and reads use a query-only one,
so they see the last commit instead of waiting for an edit's sync. A copy of the database
needs `boards.sqlite3-wal` too.

**Revisions.** An equal revision means an equal snapshot, across restarts too. Position and
column are not content, so a shifted card is placed again without being resent.

**Deltas.** A delta read answers an older revision with every board, column and card place,
but only the cards changed after it. The client keeps the rest, and reads in full when a
place names a card it does not hold. A scoped read's revision names the agent's visible
boards, so a permission change is never answered as unchanged or as a delta.

**Card selection must stay indexed.** A shared filter such as `? IS NULL OR …` makes SQLite
scan every card for every detail query. Add only the filters that the read sets to the `WITH
shown` clause. `slopd --perf-bench` measures the read shapes on boards of a thousand cards.

**Who edited.** The editor's actor is resolved once, at admission (`flow_events::admitted`),
and carried through the operation. Landing, worktree creation and removal, and queued checks
carry theirs the same way. A name that is reused during an operation never takes over its
events.

**Flow runs** make their edits through `application/board_edits.rs`, as the HTTP handler
does, with a write token (`application/boards/once.rs`) that makes a retried call apply
once.

## Clients

The web catalog holds summaries without comments and activity, and follows deltas. An open
card reads itself in full with `?card=ID`. An edit's reply carries only the cards it
touched, so the client reads the catalog again after it. `slopctl` reads the cards a command
names, or summaries when it lists. No client command fetches every card's discussion.
