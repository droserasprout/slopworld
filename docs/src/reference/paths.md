# Paths and files

The application roots and their overrides; see [Environment variables](environment.md)
for which process reads each one.

| Environment variable | Default directory |
| --- | --- |
| `SLOPD_DATA` | `~/.local/share/slopworld` |
| `SLOPD_CONFIG_ROOT` | `~/.config/slopworld` |
| `SLOPD_CACHE` | `~/.cache/slopworld` |

The defaults follow `XDG_DATA_HOME`, `XDG_CONFIG_HOME`, and `XDG_CACHE_HOME`
when set to absolute paths. Mode `0600` below means owner read and write only.
Directories the daemon creates for these files get mode `0700`; existing directories
keep theirs.

## Daemon configuration

| Path | Description |
| --- | --- |
| `<CONFIG>/config.toml` | Machine settings, seeded on first run. Mode `0600`. Saves keep your comments and formatting. |
| `<CONFIG>/endpoints/local.toml` | Local daemon URL and token while it runs. Mode `0600`. Override: `SLOPD_ENDPOINT`. |
| `<CONFIG>/endpoints/<name>.toml` | Saved peer URL and key, managed with `slopctl endpoint add` and selected with `--endpoint NAME`. Mode `0600`. |
| `<CONFIG>/projects/<id>.toml` | Project definitions. |
| `<CONFIG>/prompts/<name>.toml` | Personal prompt library items, one definition per file. |
| `<CONFIG>/file_actions/<name>.toml` | Personal file-action library items, one definition per file. |
| `<CONFIG>/shell_scripts/<name>.toml` | Personal shell-script library items, one definition per file. |
| `<CONFIG>/agent_templates/` | Personal agent templates; copy the entire directory for backup. |
| `<CONFIG>/sandbox_presets/<name>.toml` | User sandbox definitions, one definition per file. Mode `0600`, since `setenv` values may hold keys. |
| `<CONFIG>/app_presets/<name>.toml` | User app definitions, one definition per file. Mode `0600`. |
| `<CONFIG>/jukebox/<name>.toml` | User-defined radio stations, mode `0600`. SlopWorld includes no stations. |
| `<CONFIG>/client-preferences.json` | Client settings shared by every client of this daemon: themes, keybindings and per-device layers. |

## Data

| Path | Description |
| --- | --- |
| `<DATA>/agents/<state-id>.toml` | Durable agent definitions. |
| `<DATA>/host_shells/<id>.toml` | Host-shell definitions and remembered directories. |
| `<DATA>/worktrees/<id>.toml` | Registered checkout records and phases. |
| `<DATA>/tasks/<id>.toml` | Complete task records. |
| `<DATA>/boards.sqlite3` | Project boards and archives. |
| `<DATA>/credentials.toml` | Agent identity credentials, mode `0600`. |
| `<DATA>/browser-sessions.json` | Paired browser sessions as token hashes, mode `0600`. Deleting it signs every browser out. |
| `<DATA>/workspace.save-journal` | Pending transaction recovery; do not delete. |
| `<DATA>/sessions/<state-id>/` | Per-agent private state. The daemon assigns the opaque state ID at creation. |
| `<DATA>/sessions/.trash/` | Recoverable private-state trash. |
| `<DATA>/sessions/.deleting/` | Private state detached for deletion; the daemon removes it, also after a crash at startup. |
| `<DATA>/profiles/<app>/<name>/` | App profiles: named copies of an agent CLI's configuration home (such as `~/.claude`, `~/.claude.json`, `~/.codex`) mounted into agents. Each holds that profile's agent CLI login; protect it like `credentials.toml`. Claude profiles keep each persistent project's shared auto memory in `project-memory/<project-id>/.claude/memory/`. |
| `<DATA>/librespot/` | Spotify sign-in cached by librespot (`credentials.json`), mode `0700`. Deleting it signs the jukebox out of Spotify. |
| `<DATA>/notifications.json` | Pending notifications. |
| `<DATA>/timer-state.json` | Timer state. |
| `<DATA>/host/avatar` | Uploaded host avatar picture. |
| `<project_path>/.worktrees/<worktree-name>/` | Default managed checkout path. With `project.worktree_root` set, `<root>/<project-name>/<worktree-name>/`. |
| `<DATA>/jukebox.toml` | Jukebox likes (`[[like]]` tables), mode `0600`. |

See [Backup and recovery](../maintenance/backup-and-recovery.md) for backup scope.

## Cache

Everything under `<CACHE>` is disposable: the daemon recreates or refetches it.

| Path | Description |
| --- | --- |
| `<CACHE>/mounts/<project-id>/` | Shared managed cache data. |
| `<CACHE>/librespot/` | librespot audio cache, mode `0700`. |
| `<CACHE>/browser-fonts/` | Fonts served to the browser client. |
| `<CACHE>/session-activity.toml` | Fallback agent activity ages. |
| `<CACHE>/.anthropic-usage-<hash>.json`, `.lock` | Cached Anthropic usage response and backoff, stored with a hash of the access token, never the token. |

## Logs

A daemon running as a systemd user service logs to the journal:
`journalctl --user -u slopd`. `slopctl logs` reads it; `SLOPWORLD_DAEMON_UNIT`
names another unit.

## tmux

The default named socket is `slopworld`. `SLOPD_TMUX_SOCKET` overrides the name;
`TMUX_TMPDIR` changes the socket directory. See
[Attaching to tmux](../terminals/terminal.md) for commands to run on the daemon's machine.

## Sidecar host storage

Sidecar storage lives beneath the application roots. Only `slopctl --sidecar`
selects sidecar paths; an endpoint override does not.

| Path | Description |
| --- | --- |
| `<CONFIG>/sidecar/` | Sidecar configuration, catalogs, and `endpoints/local.toml`. |
| `<DATA>/sidecar/daemon/` | Persistent container daemon state. |

The container writes its descriptor in the mounted sidecar configuration directory;
`SLOPD_ENDPOINT` overrides it for clients in either mode.
`slopctl --sidecar paths endpoint` prints its host location, and `paths config` and
`paths data` print the other host paths, without starting Docker or creating
directories.

`docker/compose.yaml` mounts the default host config and daemon-data directories at
`/home/slop/.config/slopworld` and `/home/slop/.local/share/slopworld` inside the
container. If you set `SLOPD_CONFIG_ROOT` or `SLOPD_DATA` for `slopctl`, change the
two volumes to match. Container cache is temporary and disappears with the container.
