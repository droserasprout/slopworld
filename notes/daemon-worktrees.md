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
- Registering an external checkout records its HEAD. Removing it deletes only the record,
  unless the request asks for the files.
- Runtime reads use the accepted `WorktreeCatalog`, so failed saves and offline edits cannot
  change a live decision.
- A primary checkout has a real `.git` directory or no Git metadata. A linked checkout must
  be registered as a worktree. The recorded repository travels into the launch, and the
  sandbox checks the gitdir and commondir again before it mounts metadata writable. Files in
  a checkout never establish that authority.

Requests for the catalog as root act for the host user, whatever the terminal headers say. A
preview of the base uses the selected caller's identity, and a blank revision means that
caller's HEAD, as in a [worker spawn](daemon-workers.md).

## Locks

Take the session boundary first, then the worktree gate in `application/workspace.rs`, then
persistence. Never upgrade a lock while holding the gate. Keep the guards through
cancellation, and through the rollback or handoff of a worker's checkout. Project edits and
removal use exclusive access.

Git runs with neither the boundary nor the gate held. A record in the catalog claims the ID
and path instead:

- **Creation** stores an `Allocating` record, runs `git worktree add`, and publishes.
  Removal, rename, attachment and a second creation of the path refuse it. A name picked
  from `base_name` is not held before the record exists, so of two racing creations the
  second fails. While the daemon runs, `Allocating` means a creation in progress and is
  never an error, and listings do not run Git in it.
- **Removal** checks attachments and stores a `Removing` record, runs its checks and the
  delete, and then retires the record. Every other operation refuses such a record, so
  retirement rereads the catalog and does not trust an index it saved earlier.

A worktree moves, by its own rename or its project's, only while nothing uses its path
without a guard. Land and rebase claim it with `WorktreeState::occupy`, check runs are
queued under the gate, and `Worktrees::ensure_idle` refuses the move for either. Queueing a
check is an owned operation. Otherwise a dropped request would leave a run that nothing runs
or cancels, and a worktree that can never move.

## Interrupted creation and relocation

An interrupted allocation is accepted only if the checkout is its own Git top level, its
metadata is in the recorded repository, a managed one is still on its initial branch, and
its only untracked changes are verified cache links. Git walks up from a directory without
metadata, so an empty allocation would otherwise report the status of the main checkout.
Removal forgets such an empty directory without asking Git. A conflicting path needs
recovery and is never replaced.

A relocation persists its intent before Git changes anything. It publishes project,
references and checkouts together, or moves everything back. When all checkouts are back at
their sources, the records become `Ready` again. If the way back fails, the intent stays; a
record is never ready for a path that was not verified.

Startup recovery settles the intent when exactly one of the two paths is a directory. It
runs `git worktree repair`, and the record moves there. With both paths or neither, only a
forced removal forgets the record, and it touches neither files nor Git.

## Cache links

In host mode, a relative cache is a link from the checkout to stable project storage.
Sidecars reject these links. Launch verifies the link and that its absolute source is
reachable. An explicit source does not move with the checkout, and deleting a checkout
leaves the cache data alone.

`config/transactions/cache.rs` reconciles links only for a project whose directory or
relative cache mounts changed, and for the project the user just saved
(`PreparedConfigChange::relink`). Saving a project, even unchanged, is therefore the
documented repair. Other commits never touch links, so a drifted link in one project cannot
block unrelated edits; launch reports it instead. An occupied path does fail edits of its
own project. A missing main checkout is skipped. `sandbox/cache.rs` reports new links for
rollback.

## Removal

Removal checks that the checkout is clean and that its commits are kept, with helpers
blocked. Clean includes ignored files. Locked worktrees and submodules need manual
resolution.

It renames the checkout to a hidden `.slopd-removing-ID` sibling, retires the registration
and deletes the renamed tree. The checkout's path is therefore always intact or gone, never
half deleted. A failure after the rename keeps the record, and a retry also deletes the
renamed tree.

Retiring the registration never gives Git the checkout's path. The daemon deletes the
validated `worktrees/ID` metadata directory itself, as `git worktree prune` would.
`git worktree remove` deletes whatever valid checkout stands at the path by then, which
could be one restored after the rename.

`checkout::RemovalOptions` widens one removal: external files, the checked-out branch, and
`force`. Force covers local files, a lock and commits that no other local branch contains,
but never submodules. The handler admits `force` and `delete_files` for root only.

The branch name comes from Git's registration, so a missing checkout still yields it. The
branch is deleted against the tip that was judged. Two removals whose branches share an
unmerged tip can both pass the early check, so the `branch_deletion` mutex checks again
right before `update-ref -d`. That is the only refusal that can come after files are gone,
and it keeps the branch.

Selectors resolve as in a worker spawn: an ID, then a unique name. Globs and several targets
are conveniences of `slopctl` over requests for one worktree.

## Land

Land fast-forwards the original checkout's current branch to a worktree's HEAD, records that
on the linked cards, and then removes the worktree and its branch through the ordinary
removal. `application/landing.rs` coordinates, and `worktrees/land.rs` runs Git. Both
headers describe their stages.

- One lander runs at a time, on the `landing` mutex, which is taken with neither the session
  boundary nor the gate held.
- A land may wait long for its turn. Its admission is rechecked right before the merge,
  after its last Git reads, and again before the removal. A credential or run that has ended
  stops it.
- It reports every blocker at once. Only `checklist_open` and `review_moved` can be
  overridden, and only by root.
- It never stashes. Any dirty or untracked file in the main checkout is `target_dirty`.
- The merge checks the target ref, the symbolic HEAD and the worktree's tip again just
  before `merge --ff-only`, so a concurrent commit refuses the land and is never
  overwritten.
- The tip pinned when a card entered a [review column](project-boards.md) must still be the
  branch's tip, or the land is `review_moved`. A flow can pin a tip with
  `wt.land(expected_head=...)`, which also blocks without linked cards.
- Land never runs checks. With `[project.land] require_checks`, every check that the range
  needs must have a passed run for this worktree, the tip's tree and the check's current
  command. A run on a dirty worktree records no tree, so it never counts. Root may skip them
  with a reason, which goes on the cards.
- `require_signed` refuses commits without a signature header, and ranges longer than the
  number of commits that land inspects.
- The Land permission is never inherited by spawned workers.

The fast-forward is recorded on the worktree before the cards and the cleanup. A rerun with
that tip on the same target skips the merge and finishes the rest. If Git finished but the
record could not be saved, a rerun refuses the contained tip, and the board and checkout
need manual cleanup.

An attachment is configuration (a session's `worktree`), not a running process.
`stop_sessions` can stop the other attached sessions, but it cannot detach them. The land
then goes through, and the worktree stays until they are moved or removed. Ignored files are
swept only once `Removing` is recorded, so no session starts among them.

## Rebase

A flow's `wt.rebase(onto=)` replays a worktree's branch onto another commit
(`worktrees/rebase.rs`). It is an owned operation and shares the `landing` mutex, so it
never overlaps a land. A dirty tree, a detached HEAD, an unknown target, a conflict or a
timeout is an `ok: false` outcome and leaves the worktree as it was. Rewritten commits are
unsigned. Only a rebase that moved the branch appends `worktree.rebased`.
