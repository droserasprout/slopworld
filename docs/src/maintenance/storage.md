# Storage and caches

Open **Settings > Storage** to inspect agent private state and shared caches,
restore trash, or remove unused state.

## Private state

Agent private state holds tool configuration, history, and private copies of
files, separate from the project checkout. Restarting an agent reuses it;
resetting or deleting a configured agent moves it to trash. See
[Session lifecycle](../agents/session-lifecycle.md) for each action and
[Backup and recovery](backup-and-recovery.md#agent-private-state-recovery) to restore trash.

## Shared caches

Cache mounts let checkouts share build data. **Settings > Storage** shows their
paths and sizes. Removing a cache mount removes checkout links but keeps the
cached files. See [Project access](../workspace/project-mounts.md#shared-cache-mounts) for setup,
conflicts, and removal.

## Files and saves

Projects, worktrees, external mounts, and credentials live outside agent private
state, so resetting it does not undo project edits. See
[Paths and files](../reference/paths.md) for locations and
[Backup contents](backup-and-recovery.md#backup-contents) for what to preserve.
