# Backup and recovery

Back up before running agents, including writable projects and mounts; see the
[Security model](../sandbox/security.md).

## Backup contents

On the daemon's machine, copy both roots whole; [Paths and files](../reference/paths.md)
covers overrides and sidecar locations.

- `~/.config/slopworld/`: `config.toml` with the authoritative daemon token, project
  records, libraries, presets, `agent_templates/`, `client-preferences.json`, jukebox
  stations.
- `~/.local/share/slopworld/`: agent and shell definitions, worktree and task records,
  `boards.sqlite3` and `events.sqlite3` with their `-wal` and `-shm` files, private
  state in `sessions/` with its trash, app `profiles/` (which hold CLI logins), Spotify
  sign-in, any `workspace.save-journal`.

Also copy projects, worktrees, cache mounts and credential sources, which live
outside these roots, and on each client machine its saved connections in
`<CONFIG>/endpoints/NAME.toml`. The daemon recreates `endpoints/local.toml`, and
`~/.cache/slopworld/` is disposable. Without `<DATA>/browser-sessions.json`, browsers
pair again.

## Backup procedure

1. Stop agents, host shells and other writers. Stopping the service leaves tmux
   running; see [Removing](updates.md#removing).
2. Stop the daemon: `systemctl --user stop slopd`, or for a sidecar
   `docker compose stop` in `docker/` (which also ends its tmux).
3. Copy everything above into one backup, preserving permissions and symlinks, then
   restart the daemon or container.

Never delete `workspace.save-journal` or mix files from different backups.

## Machine recovery

With writers and the daemon stopped as above, restore every location from one backup,
projects first. If `workspace.save-journal` is present, keep the original
`SLOPD_CONFIG_ROOT` and `SLOPD_DATA`: startup then finishes interrupted workspace
transactions (after a process interruption, not power loss). Start the daemon with
`systemctl --user start slopd` or as in [Sidecar mode](../installation/sidecar.md).
Agents with autostart start by themselves; start the rest from the sidebar.

## Agent private-state recovery

Reset or delete moves a configured agent's private state to trash for at least 14
days ([Session lifecycle](../agents/session-lifecycle.md#private-state-and-recovery)).
To restore it:

1. Stop the agent, and reset it if it has fresh private state.
2. In **Settings > Storage**, select **Restore** on its trash entry.

A deleted agent restores once its name is free and its project and mounts are valid.
Remove orphaned entries there too.
