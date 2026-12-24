# Project worktrees

`worktrees/` owns records, validation, Git effects, and guards for uncommitted directories.
Application coordinates project policy, relocation, and publication; session adapters
supply identity and attachment checks. Validate project edits before Git effects and
retain identity through relocation/reference updates. See [projects](daemon-projects.md)
and [configuration](daemon-config-stores.md).

Acquire the session boundary, then `application/workspace.rs`'s worktree gate, then
persistence. Creation runs Git with neither held: it records an `Allocating` record
under the shared boundary and gate, runs `git worktree add` unguarded, then publishes
under them again. That record claims the ID and path; removal, rename and attachment
refuse it, and a second creation of the path is refused. A name picked from `base_name` is
not held before that record, so of two racing creations the second fails. Removal mirrors it: under the
exclusive boundary and gate it checks attachments and records `Removing`, runs Git checks
and the recursive delete with neither held, then retires the record under the shared
boundary and gate. Every other operation refuses a `Removing` record (config validation
refuses a session that selects one; rename refuses any recorded path), so its retirement
rereads the catalog rather than trusting a stored index. Project edits/removal use
exclusive access. Never upgrade while holding the gate. Retain guards through cancellation and
worker checkout rollback/handoff. Runtime reads use the accepted `WorktreeCatalog`,
so failed saves and offline edits cannot change live decisions.

Root catalog requests use host-user authority regardless of terminal headers. Base
previews use worker caller identity: a blank revision resolves the selected caller's
HEAD, as worker spawn does. Scoped callers retain project restrictions; host terminals
cannot own [workers](daemon-workers.md).
Project/worktree IDs are durable; branch and HEAD are state, not identity. Empty or
`main` selects the original checkout. Task completion, exit, and detachment never
commit or delete checkouts. Project removal cannot discard worktree records. External
registration captures that checkout's HEAD; removal deletes only its record unless the
request asks for its files.

Primary checkouts require a real `.git` directory or no Git metadata. Linked
checkouts must be registered as worktrees. Resolution carries the recorded repository
authority into launch; sandbox construction rechecks both gitdir and commondir before
granting writable metadata mounts. Checkout files never establish that authority.

Host-mode relative caches link to stable project storage; sidecars reject these links.
Launch verifies the link and reachable absolute source. Explicit sources do not move
with checkouts. Interrupted allocation accepts only verified cache links as untracked
changes and requires the checkout to be its own Git top level with metadata in the
recorded repository (managed: on its initial branch). Git walks up from a directory
without metadata, so an empty interrupted allocation would otherwise report the main
checkout's HEAD and status; removal forgets such an empty directory without asking Git.
At run time an `Allocating` record is a creation in progress, never an error, and the
listing does not run Git in it. Conflicting paths need recovery, never replacement. Checkout deletion leaves cache data intact. `sandbox/cache.rs` reports
new links for rollback; `config/transactions/cache.rs` reconciles them only for
projects whose directory or relative cache mounts change, plus the project the user
saved explicitly (`PreparedConfigChange::relink`, set by project update, keyed by id so
removals never relink), and skips a missing main checkout. Saving a project, even
unchanged, is the documented repair for its links. Other commits never touch links, so
a drifted link in one project cannot veto unrelated edits; launch reports it instead.
An occupied path still fails edits of its own project: that is the right owner.

Removal checks cleanliness and retained branches with helper execution blocked, then
removes only the selected checkout's files in the daemon. Cleanliness includes ignored
files and uses bounded empty/nonempty status capture, so large build-output inventories
report local files rather than an output-limit error. Registration cleanup never hands
Git the checkout path: the daemon deletes the validated `worktrees/ID` metadata directory
itself, as `git worktree prune` would, because `git worktree remove` deletes whatever
valid checkout stands at the path by then (one restored there after the rename, say).
Locked worktrees and submodules require manual resolution. Deletion
first renames the checkout to a hidden `.slopd-removing-ID` sibling, retires the
registration, then deletes that tombstone, so the checkout path is always intact or
gone, never half-deleted. A failure after the rename retains the record for
missing-checkout recovery, whose retry also deletes the tombstone.

`checkout::RemovalOptions` widens one removal: external files, the checked-out branch,
and `force` (local files, a lock, commits no other local branch contains; never
submodules). Every refusal but one precedes the first deletion. The branch comes from Git's
registration, so a missing checkout still yields it, and is deleted against the tip
that was judged. Removals hold no gate, so two whose branches share an unmerged tip both
pass the early retention check; the gate-free `branch_deletion` mutex rechecks retention
next to `update-ref -d`, and the late refusal keeps the branch after the files are gone. The handler admits `force` and `delete_files` for root only.
Selectors resolve as worker spawn's do: an ID, then a unique name. Globs and
several targets are `slopctl` conveniences over single-worktree requests.

Persist relocation intent before Git effects. Publish project/reference and checkout
changes together or reverse movement. A failed move whose checkouts all return to
their sources restores `Ready` records. Failed reversal retains pending intent, never a
ready record for an unverified path.
Startup recovery settles intent when exactly one of the two paths is a directory
(`git worktree repair`, record moves there); with both or neither, a forced removal
forgets the record and touches neither tree nor Git. Final cache
reconciliation uses prepared checkout paths. User procedures belong to
[Project worktrees](../docs/src/workspace/project-worktrees.md).

Landing (`application/landing.rs` coordinates, `worktrees/land.rs` runs Git) fast-forwards
the original checkout's current branch to a worktree's HEAD, records it on linked cards,
then removes the worktree and its branch through the ordinary removal, which sweeps
ignored files once `Removing` is recorded, so no session starts among them. A land may wait
long for its turn: its admission (credential, worktree management and Land, or the run still
live) is rechecked when its turn comes, right before the merge and before the removal. The
one before the merge comes after land's last Git reads: a credential or run that ends during
them stops the land. It holds the gate-free `landing` mutex, not the session boundary or
gate, so one lander runs at a time and Git runs unguarded. It reports every blocker at once; only
`checklist_open` and `review_moved` are overridable, and only by root. It never stashes:
any dirty or untracked file in the main checkout is `target_dirty`. The merge rechecks the
target ref, the symbolic HEAD and the worktree tip just before `merge --ff-only`
(hooks off, autostash off), so a concurrent commit refuses instead of being overwritten.
Land records a successful fast-forward on the worktree before recording cards or cleaning
up. A rerun with that recorded tip on the same target skips the merge and resumes the
remaining steps. If Git completed but the receipt could not be saved, a rerun refuses
the contained tip and board and checkout cleanup need manual recovery. Entering a review-role
column pins the worktree HEAD per card (`reviewed_heads`); a moved or rewritten branch is
`review_moved`. A flow can also pin an exact tip with `wt.land(expected_head=...)`.
A mismatch blocks the merge even without linked cards. The Land permission is never
inherited by spawned workers.
Attachment is configuration (a session's `worktree`), not a running process, so
`stop_sessions` stops the other attached sessions (each rechecked for lifecycle access and
no unfinished task) but cannot detach them: the land goes through and the worktree is
kept until they are moved or removed. Cleanup rechecks attachments before sweeping.
Land never runs checks: with `[project.land] require_checks` (default on) every check the
range needs must have a passed run recorded for this worktree, the tip's tree and the
check's current command (`checks::verdicts`); a run on a dirty worktree records no tree,
so it never counts. Root may skip them with a reason, which goes on the cards.
`require_signed` (default off) refuses commits without a signature header, and a range
longer than the 100 commits land inspects.

Rebase (`application/worktrees.rs` `rebase_worktree` coordinates, `worktrees/rebase.rs`
runs Git) replays a ready worktree's branch onto another commit for a flow's
`wt.rebase(onto=)`. It runs as an owned operation and takes the same gate-free `landing`
mutex with neither the session boundary nor the gate held, so it never overlaps a land.
A dirty tree, detached HEAD, unknown target, conflict or timeout is an `ok: false` outcome.
A stopped replay is aborted; on timeout Git first gets a SIGTERM grace to drop its locks,
and files its stopped checkout had begun to add are removed. Only a rebase that moved the
branch appends `worktree.rebased`. Rewritten commits are unsigned.

A worktree moves (its own rename, or its project's) only while nothing uses its path without a
guard. A land or rebase claims its worktree with `WorktreeState::occupy`, and check runs are
queued under the gate; `Worktrees::ensure_idle` refuses the move for either. Queueing is an
owned operation: a dropped request would otherwise leave a queued run that nothing runs or
cancels, and a worktree that cannot move.
