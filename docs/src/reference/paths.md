# Paths and files

SlopWorld keeps its files under three directories. A variable can move each of them;
[Environment variables](environment.md) says which process reads it.

| Root | Override | Default |
| --- | --- | --- |
| `<DATA>` | `SLOPD_DATA` | `~/.local/share/slopworld` |
| `<CONFIG>` | `SLOPD_CONFIG_ROOT` | `~/.config/slopworld` |
| `<CACHE>` | `SLOPD_CACHE` | `~/.cache/slopworld` |

If `XDG_DATA_HOME`, `XDG_CONFIG_HOME` or `XDG_CACHE_HOME` is set to an absolute path, the
default is under it. The daemon creates these directories with mode `0700` and does not
change the mode of existing ones.

## Daemon configuration

| Under `<CONFIG>` | Description |
| --- | --- |
| `config.toml` | Machine settings, seeded on first run; saves keep comments. `0600`. |
| `endpoints/local.toml` | Running local daemon's URL and token (`SLOPD_ENDPOINT` overrides). `0600`. |
| `endpoints/<name>.toml` | Peer URL and key: `slopctl endpoint add`, `--endpoint NAME`. `0600`. |
| `projects/<id>.toml` | Projects; each flow's mode and approval too. |
| `flows/<project-id>/<name>.star` | A project's flows; `<name>_test.star` holds a flow's tests. Edits here count as the user's. |
| `prompts/<name>.toml` | Personal prompts. |
| `file_actions/<name>.toml` | Personal file actions. |
| `shell_scripts/<name>.toml` | Personal shell scripts. |
| `agent_templates/` | Personal agent templates; back up the whole directory. |
| `sandbox_presets/<name>.toml` | User sandboxes. `0600` (`setenv` may hold keys). |
| `app_presets/<name>.toml` | User apps. `0600`. |
| `jukebox/<name>.toml` | Radio stations (none ship). `0600`. |
| `client-preferences.json` | Client settings shared across clients: themes, keybindings, per-device layers. |

## Data

| Under `<DATA>` | Description |
| --- | --- |
| `agents/<state-id>.toml` | Agent definitions. |
| `host_shells/<id>.toml` | Host shells, remembered directories. |
| `worktrees/<id>.toml` | Registered checkouts and phases. |
| `tasks/<id>.toml` | Task records. |
| `boards.sqlite3` | Project boards and archives. |
| `flows.sqlite3` | Flow runs and their journals, every saved flow version by hash, Inbox decisions. `0600`. |
| `events.sqlite3` | Recent workspace events for flows: tasks, checks, worktrees, decisions. `0600`. |
| `credentials.toml` | Agent identity credentials. `0600`. |
| `browser-sessions.json` | Paired browsers' token hashes. `0600`. Delete to sign all browsers out. |
| `workspace.save-journal` | Pending transaction recovery; do not delete. |
| `sessions/<state-id>/` | Per-agent private state, by opaque daemon-assigned ID. |
| `sessions/.trash/` | Recoverable private-state trash. |
| `sessions/.deleting/` | State being deleted; cleared at startup after a crash. |
| `profiles/<app>/<name>/` | Agent CLI config homes (`~/.claude`, `~/.claude.json`, `~/.codex`) mounted into agents, logins included: protect like `credentials.toml`. Claude ones hold persistent projects' auto memory in `project-memory/<project-id>/.claude/memory/`. |
| `librespot/` | librespot Spotify sign-in (`credentials.json`). `0700`. Delete to sign the jukebox out. |
| `notifications.json` | Pending notifications. |
| `host/avatar` | Uploaded host avatar. |
| `jukebox.toml` | Jukebox likes (`[[like]]`). `0600`. |

Worktrees that SlopWorld creates are in `<project_path>/.worktrees/<worktree-name>/`. If the
project sets `worktree_root`, they are in `<root>/<project-name>/<worktree-name>/`. For what
to back up, see [Backup and recovery](../maintenance/backup-and-recovery.md).

## Cache

You can delete the cache. The daemon builds it again.

| Under `<CACHE>` | Description |
| --- | --- |
| `mounts/<project-id>/` | Shared managed cache data. |
| `librespot/` | librespot audio cache. `0700`. |
| `browser-fonts/` | Fonts served to the browser. |
| `session-activity.toml` | Fallback agent activity ages. |
| `.anthropic-usage-<hash>.json`, `.lock` | Anthropic usage response and backoff, named by an access-token hash, never the token. |

## Logs

The systemd user service logs to the journal. Read it with `slopctl logs` or
`journalctl --user -u slopd`. If your unit has another name, set `SLOPWORLD_DAEMON_UNIT` for
`slopctl`.

## tmux

The daemon's tmux server uses a socket named `slopworld`. `SLOPD_TMUX_SOCKET` changes the
name, and `TMUX_TMPDIR` the directory it is in. See [Attaching to
tmux](../terminals/terminal.md).

## Sidecar host storage

Only `slopctl --sidecar` uses these paths. Commands with an endpoint override do not.

| Path | Description |
| --- | --- |
| `<CONFIG>/sidecar/` | Configuration, catalogs, and `endpoints/local.toml` written by the container (`SLOPD_ENDPOINT` overrides it in either mode). |
| `<DATA>/sidecar/daemon/` | Persistent container daemon state. |

`slopctl --sidecar paths endpoint`, `paths config` and `paths data` print them, without
starting Docker or creating directories.

`docker/compose.yaml` mounts the default host directories at `/home/slop/.config/slopworld`
and `/home/slop/.local/share/slopworld`. If you set `SLOPD_CONFIG_ROOT` or `SLOPD_DATA` for
`slopctl`, change both volumes to match. The container's cache is lost with the container.
