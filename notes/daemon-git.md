# Daemon Git boundary

`slopd/src/git/` owns inspection of repositories on the host and restricted Git execution.
An inspection must never run a helper that the repository selects, and must never change
repository or global configuration. It may therefore fail when a repository requires a
filter, or when the restriction cannot be enforced. The policy for agents' own Git is in
[sandbox](sandbox-isolation.md).

## Starting Git

Inspections, worktree operations and land start Git through `git/exec.rs`, which applies a
seccomp filter against new processes.

- **Never restrict a Git child with `pre_exec`.** The standard library then forks the whole
  daemon instead of using `posix_spawn`. That stalls every daemon thread for milliseconds
  per child, and longer as the daemon's memory grows.
- Worktree changes run under the same filter without confining writes. Refusing writes
  through metadata symlinks that an agent planted would guard against a deliberate attack,
  which is outside the sandbox's threat model.
- The Code screen's own actions (`git/mutation.rs`) are the exception. They are root-only
  and start `git` unfiltered, because they are the user's Git and commit hooks must run.
  Each runs in its own task, so a dropped request never kills a commit in the middle of a
  hook.

## Status and diffs

Paths are literal identities, not Git pathspecs. A path that is not UTF-8 fails explicitly
instead of arriving with replacement characters.

Status never takes `index.lock`. Creating that file can wait for the disk for tens of
seconds under load, and blocks Git in the checkout meanwhile. Patches never write the
repository's own index either.

A capped status gives a lower bound of the changed paths, omits line counts and says it is
incomplete. Nested repositories stay single rows.

`git/stamp.rs` stamps each status, and a poll whose stamp still matches gets no rows.
**Anything new that the reply or its counts depend on must move the stamp,** or clients keep
stale rows.

## Watching a checkout

`git/watch.rs` follows a checkout so that the Code screen reads status only after a change,
and `git/checkout_watches.rs` shares one watch per checkout between all sockets. The index
in the shared folder of a linked worktree belongs to the main worktree, so writes to it stay
silent.

A checkout with too many folders, or a kernel out of watches, stays polled. Finding that out
costs a walk, so the retry backs off. The backoff outlives the last subscriber, because
clients drop every checkout when a page is hidden and on reconnect.

The randomized test compares reading on reports with reading every time.
`SLOPWORLD_WATCH_FUZZ=SEEDSxSTEPS` lengthens it.
