# Daemon Git boundary

`slopd/src/git/` owns inspection of repositories on the host and restricted Git execution.
An inspection must never run a helper that the repository selects, and must never change
repository or global configuration. It may therefore fail when a repository requires a
filter, or when the restriction cannot be enforced. The policy for agents' own Git is in
[sandbox](sandbox-isolation.md).

## Starting Git

Inspections, worktree operations and land start Git through `git/exec.rs`. The daemon spawns
its own binary in a wrapper mode, which applies a seccomp filter against new processes to
itself and then execs Git.

- **Never restrict a Git child with `pre_exec`.** The standard library then forks the whole
  daemon instead of using `posix_spawn`. That stalls every daemon thread for milliseconds
  per child, and longer as the daemon's memory grows.
- Worktree changes run under the same filter without confining writes. Refusing writes
  through metadata symlinks that an agent planted would guard against a deliberate attack,
  which is outside the sandbox's threat model.
- The Code screen's own actions (`git/mutation.rs`: stage, unstage, discard, commit) are the
  exception. They are root-only and start `git` unfiltered, because they are the user's Git
  and commit hooks must run.

## Status

Paths are literal identities, not Git pathspecs. A path that is not UTF-8 fails explicitly
instead of arriving with replacement characters.

Status never takes `index.lock` (`GIT_OPTIONAL_LOCKS=0`). Creating that file can wait for
the disk for tens of seconds under load, and blocks Git in the checkout meanwhile. Only the
startup warmup saves Git's untracked cache.

Status parsing caps the rows. A capped status gives a lower bound of the changed paths,
omits line counts and says it is incomplete. A failure to count lines leaves the status
available. Nested repositories stay single rows; the parent does not look inside them.

`git/stamp.rs` stamps each status, and the client's poll sends the stamp back. While it
matches, the reply has no rows and the client does not ask for counts again. **Anything new
that the reply or its counts depend on must move the stamp,** or clients keep stale rows.

## Diffs

`git/patch.rs` serves the diff pane's bounded patch outside the session boundary, and a
failure carries Git's stderr to the pane. Untracked files must resolve inside the
repository. Symlinks are diffed as links and never followed. Working-tree patches add
untracked files with intent-to-add to a temporary copy of the index, so the repository's own
index is never written.

## Changes from the Code screen

`POST /api/git` is root-only. It resolves the configured checkout, verifies the repository
root, and builds the arguments in Rust from the current status. The worktree gate is held
only while the checkout is resolved.

These commands run the repository's hooks, so their time limit is minutes. A timeout sends
SIGTERM before SIGKILL. Each runs in its own task, so a dropped request never kills a commit
in the middle of a hook.

## Watching a checkout

`git/watch.rs` follows a checkout so that the Code screen reads status only after a change.
`git/checkout_watches.rs` keeps one watch per checkout path for the whole daemon, shared by
every socket.

It watches every folder that status would look into, asking `check-ignore` which to skip. It
also watches `HEAD`, the index, the refs and the shared folder of a linked worktree. The
index in that shared folder belongs to the main worktree, so writes to it stay silent.

- Anything that can change the set of folders walks the checkout again: ignore rules, a
  nested `.git`, or a queue overflow.
- Constant writes ask `check-ignore` at most every two seconds. An index change asks again
  about the skipped folders, which may now hold tracked files.
- A checkout with too many folders, or a kernel out of watches, stays polled. Finding that
  out costs a walk, so the retry backs off from ten minutes, or happens at once when the
  root is replaced. The backoff outlives the last subscriber, because clients drop every
  checkout when a page is hidden and on reconnect.

The randomized test compares reading on reports with reading every time.
`SLOPWORLD_WATCH_FUZZ=SEEDSxSTEPS` lengthens it.

[Worktrees](daemon-worktrees.md) own allocating and removing checkouts. The client side is
`web/src/views/browse/CheckoutTree.tsx` and `web/src/views/git/`.
