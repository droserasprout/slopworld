# Daemon Git boundary

`slopd/src/git/` owns host-side inspection and restricted Git execution. Inspection
must not execute repository helpers or mutate repository/global configuration.
Required filters or unavailable enforcement can make inspection fail. Agent launch
policy is separate; see [sandbox](sandbox-isolation.md).

Inspections, worktree operations and land start Git through `git/exec.rs`: the daemon
spawns its own running image (`/proc/self/exe`) in a wrapper mode that a pre-main hook
catches. The wrapper applies the seccomp filter (no new processes) to itself, then execs
Git. Worktree mutations run under the same filter with no write confinement: refusing
writes through agent-planted metadata symlinks would guard against a deliberate attack,
which is outside the sandbox threat model. The exception is the Code screen's root-only
actions (`git/mutation.rs`: stage, unstage, discard, commit), which start `git` directly
and unfiltered, because they are the user's own Git and commit hooks must run. Never
restrict a Git child with `pre_exec`: std then forks the whole daemon instead of using
`posix_spawn`, which stalls every daemon thread for milliseconds per child and grows with
the daemon's memory.

Inspection paths are literal filesystem identities, not Git pathspec expressions.
Unsupported UTF-8 paths fail explicitly rather than becoming replacement-character
paths on the wire. Status parsing owns the row cap; shared process helpers bound
stderr, and both readers remain owned by the request until child cleanup.

Status requests never take `index.lock` (`GIT_OPTIONAL_LOCKS=0`): creating it can wait for
the disk for tens of seconds under load, and blocks Git commands in the checkout meanwhile.
Only the startup warmup saves Git's untracked cache.

Nested repositories remain boundary rows; parent status does not recurse into their
contents. Capped status exposes a lower-bound changed-path total and omits line
counts, with completeness false. Optional count failure leaves status available.

`git/stamp.rs` stamps each status. The client's poll sends the stamp back; while it still
matches, the reply carries no rows and the client does not ask for counts again. Anything
new that the reply or its counts depend on must move the stamp, or clients keep stale rows.

`git/patch.rs` serves the diff pane's bounded unified patch on a route outside the
session boundary. Git failures carry its stderr to the pane. Untracked files must
resolve inside the repository, and symlinks are diffed as links, never followed.
Working-tree patches (`working`, `unstaged`) add untracked files with intent-to-add to
a temporary copy of the index, so one diff covers them; the repository's index is
never written.

[Worktrees](daemon-worktrees.md) own checkout allocation/removal and metadata
coordination. The Git UI (`web/src/views/browse/CheckoutTree.tsx`, `web/src/views/git/`) owns presentation and interpreting partial replies. Root-only POST /api/git resolves the configured checkout and verifies the expected repository root. Rust owns stage, unstage, discard and commit arguments, rename sources and current status validation.
Mutations run the repository's hooks, so they get minutes, not seconds; a timeout sends
SIGTERM before SIGKILL. They run in their own task, so a dropped request never kills
a commit mid-hook. The worktree gate is held only while the checkout is resolved.

`git/watch.rs` follows a checkout so the Code screen reads status only after a change. It
watches every folder status would look into, asking `check-ignore` which to skip, plus
`HEAD`, the index, refs and the shared folder of a linked worktree; that folder's index is
the main worktree's, so writes to it stay silent. `git/checkout_watches.rs` keeps one watch
per checkout path for the whole daemon, shared by every socket that asks for it.
Anything that can change the set of folders (ignore rules, a nested `.git`, queue
overflow) walks the checkout again. Constant writes ask
`check-ignore` at most every two seconds; an index change asks again about the skipped
folders, which may hold tracked files now. Unwatched checkouts stay polled: more than 10,000
folders, or no watches left in the kernel. Those two failures cost a walk, so the checkout
is walked again only ten minutes later (doubling), or at once when the root is replaced.
The registry keeps that backoff per path past the last subscriber: clients drop every
checkout when a page is hidden and on reconnect. Its randomized test compares reading on
reports with reading every time; `SLOPWORLD_WATCH_FUZZ=SEEDSxSTEPS` lengthens it.
