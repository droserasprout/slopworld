# Backup and recovery

Back up your data before running agents, including writable project directories,
worktrees, and other mounted data. See the [Security model](../sandbox/security.md)
for sandbox limits.

## Backup contents

The table lists default locations for an installation without a sidecar. If the
daemon runs remotely, back up its configuration and data on that machine. On client
machines, also back up saved connections in
`<CONFIG>/endpoints/`. See
[Paths and files](../reference/paths.md) for overrides, XDG locations, and sidecar paths.

| Data | Default location | Include |
| --- | --- | --- |
| Configuration and catalogs | `~/.config/slopworld/` | `config.toml`, project records, user libraries, presets, `client-preferences.json` (client settings), and the entire `agent_templates/` directory including its index and generations. |
| Workspace records and authority | `~/.local/share/slopworld/` | Agent definitions and permissions, host-shell definitions, worktree/task records, `boards.sqlite3` with any `boards.sqlite3-wal` and `boards.sqlite3-shm`, `timer-state.json`, `notifications.json`, and any pending workspace recovery journal. |
| Agent private state | `~/.local/share/slopworld/sessions/` | Tool state, history, configuration copies, and recoverable trash. |
| App profiles | `~/.local/share/slopworld/profiles/` | Each profile's agent CLI login, settings, skills, and MCP servers. Contains credentials. |
| Jukebox | `~/.config/slopworld/jukebox/`, `~/.local/share/slopworld/jukebox.toml` and `~/.local/share/slopworld/librespot/` | Stations, liked songs, and the cached Spotify sign-in. |
| External data | Your project, worktree, cache-mount, and credential-source paths | These are not backed up by copying SlopWorld's roots. |

Preserve `config.toml`, which contains the authoritative daemon token.
The daemon recreates its `endpoints/local.toml` descriptor; it cannot replace that
configuration. Saved client connections in `endpoints/NAME.toml` must be backed up.
Daemon caches, including activity, are disposable.
`<DATA>/browser-sessions.json` may be left out; browsers then pair again.

## Backup procedure

1. Stop agents, host shells, and other tools writing to the data being copied.
   Stopping the systemd service alone leaves tmux and its processes running;
   stop them from the sidebar or with `tmux -L slopworld kill-server`
   (see [Removing](updates.md#removing)).
2. On the daemon's machine, stop its service with `systemctl --user stop slopd`.
   For a sidecar, run
   `docker compose stop` in `docker/`; this also ends the container's tmux
   and agent processes.
3. Copy the locations listed above, including any path overrides, into one backup.
   Preserve permissions and symlinks. Keep all writers stopped until copying ends,
   then start the daemon or container again.

Keep any `workspace.save-journal` with the same backup's configuration and data
files. Do not delete the journal or combine files from different backup revisions.

## Machine recovery

Stop writers and stop the daemon or container as in
[Create a backup](#backup-procedure). Restore configuration, data, private state,
and external data from the same backup to their configured
locations. Finish restoring projects before starting agents that reference them.

If `workspace.save-journal` is present, restore the original `SLOPD_CONFIG_ROOT` and
`SLOPD_DATA` mapping before starting the daemon. Startup
recovers interrupted workspace transactions before loading records. This recovery
covers process interruption, not power-loss durability.

To start the daemon's systemd service, run this on its machine:

```sh
systemctl --user start slopd
```

For containers, follow [Sidecar mode](../installation/sidecar.md). Agents with autostart enabled start automatically.
Start other agents from the sidebar. The daemon recreates its endpoint descriptor
from the saved configuration.

## Agent private-state recovery

Resetting or deleting a configured agent moves its state to recoverable trash,
retained for at least 14 days. Temporary-agent state is removed instead.
See [Private state](../agents/configuring-agents.md#private-state) for the lifecycle of
restart, reset, and deletion.

To restore a trash entry:

1. Stop the agent.
2. If it has fresh private state, reset it.
3. Open **Settings > Storage**.
4. Select **Restore** on the agent's trash entry.

A deleted agent can be restored when its name is available and its saved project
and mounts remain valid. Restore the project configuration first if needed.
Configured agents retain their private state while Down. Remove unwanted orphaned
entries through **Settings > Storage**.
