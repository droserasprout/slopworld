# Storage and caches

**Settings > Storage** lists agent private state and shared caches, restores trash and
removes unused state.

- Private state holds an agent's tool configuration, history and file copies, apart
  from the project. Restart reuses it; reset or delete moves it to trash
  ([Session lifecycle](../agents/session-lifecycle.md),
  [restore](backup-and-recovery.md#agent-private-state-recovery)).
- Cache mounts share build data between checkouts. Removing one drops the checkout
  links but keeps the files ([setup](../workspace/project-mounts.md#shared-cache-mounts)).
- Projects, worktrees, mounts and credentials live elsewhere, so a reset keeps
  project edits ([what to back up](backup-and-recovery.md#backup-contents)).
