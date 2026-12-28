# Project worktrees

`worktrees/` owns checkout records, validation, Git effects and the guards that protect
uncommitted files. `application/worktrees.rs` coordinates project policy, relocation and
publication. Session adapters supply identity and attachment checks. [Project
worktrees](../docs/src/workspace/project-worktrees.md) is the user guide.

## Model

- Project and worktree IDs are durable. Branch and HEAD are state, not identity. An empty
  selection or `main` means the original checkout.
- Task completion, exit and detachment never commit or delete a checkout. A project with
  worktree records cannot be removed.
- Runtime reads use the accepted `WorktreeCatalog`, so failed saves and offline edits cannot
  change a live decision.
- A primary checkout has a real `.git` directory or no Git metadata. A linked checkout must
  be registered as a worktree. The sandbox checks its metadata again before it mounts it
  writable. Files in a checkout never establish that authority.
- An attachment is configuration (a session's `worktree`), not a running process.

Requests for the catalog as root act for the host user, whatever the terminal headers say.

## Locks

Take the session boundary first, then the worktree gate in `application/workspace.rs`, then
persistence. Never upgrade a lock while holding the gate. Keep the guards through
cancellation, and through the rollback or handoff of a worker's checkout. Project edits and
removal use exclusive access.

Git runs with neither the boundary nor the gate held. A record in the catalog claims the ID
and path instead:

- **Creation** stores an `Allocating` record, runs `git worktree add`, and publishes. While
  the daemon runs, `Allocating` means a creation in progress and is never an error, and
  listings do not run Git in it.
- **Removal** checks attachments and stores a `Removing` record, runs its checks and the
  delete, and then retires the record. Retirement rereads the catalog and does not trust an
  index it saved earlier.

A worktree moves, by its own rename or its project's, only while nothing uses its path
without a guard. Land and rebase claim it with `WorktreeState::occupy`, check runs are
queued under the gate, and `Worktrees::ensure_idle` refuses the move for either. Queueing a
check is an owned operation. Otherwise a dropped request would leave a run that nothing runs
or cancels, and a worktree that can never move.

## Interrupted creation and relocation

Git walks up from a directory without metadata, so an empty allocation would report the
status of the main checkout. An interrupted allocation is therefore verified as its own Git
top level before it is accepted, and an empty one is forgotten without asking Git.

A relocation persists its intent before Git changes anything. It publishes project,
references and checkouts together, or moves everything back. If the way back fails, the
intent stays; a record is never ready for a path that was not verified. Startup recovery
settles the intent when exactly one of the two paths is a directory. With both or neither,
only a forced removal forgets the record, and it touches neither files nor Git.

## Cache links

In host mode, a relative cache is a link from the checkout to stable project storage.
Sidecars reject these links. An explicit source does not move with the checkout, and
deleting a checkout leaves the cache data alone.

Saving a project, even unchanged, is the documented repair for a drifted link. Other commits
never touch links, so a drifted link in one project cannot block unrelated edits; launch
reports it instead.

## Removal

Removal checks that the checkout is clean and that its commits are kept, with helpers
blocked. Clean includes ignored files. Locked worktrees and submodules need manual
resolution.

It renames the checkout aside before it deletes anything, so the checkout's path is always
intact or gone, never half deleted. A failure after the rename keeps the record, and a retry
also deletes the renamed tree.

**Never give Git the checkout's path.** `git worktree remove` deletes whatever valid
checkout stands at the path by then, which could be one restored after the rename. The
daemon deletes the validated `worktrees/ID` metadata directory itself, as `git worktree
prune` would.

`force` covers local files, a lock and commits that no other local branch contains, but
never submodules. The handler admits `force` and `delete_files` for root only.

## Land

Land fast-forwards the original checkout's current branch to a worktree's HEAD, records that
on the linked cards, and then removes the worktree and its branch through the ordinary
removal. The headers of `application/landing.rs` and `worktrees/land.rs` describe the
stages.

- One lander runs at a time, on the `landing` mutex, which is taken with neither the session
  boundary nor the gate held. A land may wait long for its turn, so its admission is
  rechecked right before the merge and again before the removal.
- Only `checklist_open` and `review_moved` can be overridden, and only by root.
- It never stashes. Any dirty or untracked file in the main checkout is `target_dirty`.
- The tip pinned when a card entered a [review column](project-boards.md) must still be the
  branch's tip, or the land is `review_moved`. A flow can pin a tip with
  `wt.land(expected_head=...)`, which also blocks without linked cards.
- Land never runs checks. With `[project.land] require_checks`, every check that the range
  needs must have a passed run for this worktree, the tip's tree and the check's current
  command. A run on a dirty worktree records no tree, so it never counts.
- The Land permission is never inherited by spawned workers.

A rerun with a recorded tip on the same target skips the merge and finishes the rest. If Git
finished but the record could not be saved, a rerun refuses the contained tip, and the board
and checkout need manual cleanup.

`stop_sessions` can stop the other attached sessions, but it cannot detach them. The land
then goes through, and the worktree stays until they are moved or removed.

## Rebase

A flow's `wt.rebase(onto=)` (`worktrees/rebase.rs`) shares the `landing` mutex, so it never
overlaps a land. Expected failures are `ok: false` outcomes and leave the worktree as it
was. Rewritten commits are unsigned.
