# Backup and recovery

Agents can write to your projects and to much of your home, so keep backups of both. This
page is about backing up SlopWorld itself.

## Backup contents

Copy these two directories from the daemon's machine, in full:

- `~/.config/slopworld/` has the settings, the daemon's token, projects, the Library,
  presets and templates.
- `~/.local/share/slopworld/` has agents and shells, worktree and task records, boards, flow
  runs, private state with its trash, and the profiles with your CLI logins.

If you moved them, or use a sidecar, see [Paths and files](../reference/paths.md).

These are stored elsewhere, so back them up too:

- projects, worktrees and shared caches;
- credentials that you share with agents from other places;
- on each client machine, saved connections in `<CONFIG>/endpoints/`. You can skip
  `local.toml`, which the daemon creates again.

You do not need `~/.cache/slopworld/`. If you lose `browser-sessions.json`, browsers have to
pair again.

## Backup procedure

1. Stop your agents and host shells. Stopping the daemon does not stop them;
   [Removing](updates.md#removing) shows how to stop all of them at once.
2. Stop the daemon with `systemctl --user stop slopd`. For a sidecar, run
   `docker compose stop` in `docker/`.
3. Copy everything with its permissions and symlinks. Then start the daemon again.

To copy a board while the daemon runs, use the SQLite backup API on `boards.sqlite3`. A
plain copy can miss recent changes, which are in `boards.sqlite3-wal`.

> [!WARNING]
> Never delete `workspace.save-journal`, and never mix files from different backups.

## Machine recovery

1. Stop agents, shells and the daemon.
2. Restore everything from the same backup, projects first.
3. Start the daemon with `systemctl --user start slopd`, or as in [Sidecar
   mode](../installation/sidecar.md#start-the-sidecar).
4. Start the agents that do not start by themselves.

If the backup has a `workspace.save-journal`, the daemon was interrupted while saving. Keep
`SLOPD_CONFIG_ROOT` and `SLOPD_DATA` as they were, and the daemon finishes the save when it
starts. This does not help after a power loss.

## Agent private-state recovery

When you reset or remove an agent, its [private
state](../agents/session-lifecycle.md#private-state-and-recovery) stays in the trash for at
least 14 days. To bring it back:

1. Stop the agent. If it has collected new private state since, reset it.
2. In **Settings > Storage**, choose **Restore** on the entry in the trash.

A removed agent comes back too, if no other agent has its name and its project and mounts
still exist.
