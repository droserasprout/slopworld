# Paths and files

See [Environment variables](environment.md) for which process reads each override
and for connection, logging, and runtime controls.

The application roots have these environment overrides and defaults:

| Environment variable | Default directory |
| --- | --- |
| `SLOPD_DATA` | `~/.local/share/slopworld` |
| `SLOPD_CONFIG_ROOT` | `~/.config/slopworld` |
| `SLOPD_CACHE` | `~/.cache/slopworld` |

The defaults follow `XDG_DATA_HOME`, `XDG_CONFIG_HOME`, and `XDG_CACHE_HOME`
when set to absolute paths. Settings and catalogs live under `<CONFIG>`;
private session state lives under `<DATA>/sessions`. Endpoint discovery follows these roots unless their explicit overrides below select another path.
File mode `0600` gives read and write access only to the owner.

Project boards and archives share the SQLite database at `<DATA>/boards.sqlite3`.

## Daemon configuration

| Path | Override | Description |
| --- | --- | --- |
| `<CONFIG>/config.toml` | under `SLOPD_CONFIG_ROOT` | Machine settings, seeded on first run. |
| `<CONFIG>/endpoints/local.toml` | `SLOPD_ENDPOINT` | Effective local daemon URL and token while running. Mode `0600`. |
| `<CONFIG>/endpoints/<name>.toml` | `--endpoint NAME`, then `SLOPD_ENDPOINT` | Saved peer URL and key, managed with `slopctl endpoint add`. Mode `0600`. |
| `<CONFIG>/projects/<id>.toml` | under `SLOPD_CONFIG_ROOT` | Project definitions. |
| `<CONFIG>/prompts/<name>.toml` | under `SLOPD_CONFIG_ROOT` | Personal prompt library items, one definition per file. |
| `<CONFIG>/file_actions/<name>.toml` | under `SLOPD_CONFIG_ROOT` | Personal file-action library items, one definition per file. |
| `<CONFIG>/shell_scripts/<name>.toml` | under `SLOPD_CONFIG_ROOT` | Personal shell-script library items, one definition per file. |
| `<CONFIG>/agent_templates/` | under `SLOPD_CONFIG_ROOT` | Personal agent templates; copy the entire directory for backup. |
| `<CONFIG>/sandbox_presets/<name>.toml` | under `SLOPD_CONFIG_ROOT` | User sandbox definitions, one definition per file. |
| `<CONFIG>/app_presets/<name>.toml` | under `SLOPD_CONFIG_ROOT` | User app definitions, one definition per file. |
| `<CONFIG>/jukebox/<name>.toml` | under `SLOPD_CONFIG_ROOT` | User-defined radio stations. SlopWorld includes no stations. |
| `<CACHE>/mounts/<project-id>/` | under `SLOPD_CACHE` | Shared managed cache data. |

## Data

| Path | Override | Description |
| --- | --- | --- |
| `<DATA>/agents/<state-id>.toml` | under `SLOPD_DATA` | Durable agent definitions. |
| `<DATA>/host_shells/<id>.toml` | under `SLOPD_DATA` | Host-shell definitions and remembered directories. |
| `<DATA>/worktrees/<id>.toml` | under `SLOPD_DATA` | Registered checkout records and phases. |
| `<DATA>/tasks/<id>.toml` | under `SLOPD_DATA` | Complete task records; no runtime task journal. |
| `<DATA>/credentials.toml` | under `SLOPD_DATA` | Agent identity credentials, mode `0600`. |
| `<DATA>/workspace.save-journal` | under `SLOPD_DATA` | Pending transaction recovery; do not delete. |
| `<DATA>/sessions/<state-id>/` | under `SLOPD_DATA` | Per-agent private state. The daemon assigns the opaque state ID at creation. |
| `<DATA>/sessions/.trash/` | under `SLOPD_DATA` | Recoverable private-state trash. |
| `<project_path>/.worktrees/<worktree-name>/` | `project.worktree_root` | Default managed checkout path. An explicit root uses `<root>/<project-name>/<worktree-name>/`. |
| `<DATA>/jukebox.toml` | under `SLOPD_DATA` | Jukebox likes (`[[like]]` tables). |

See [Backup and recovery](../maintenance/backup-and-recovery.md) for backup scope.

## Logs

| Path | Used by | Override | Description |
| --- | --- | --- | --- |
| `journalctl --user -u slopd` | Daemon | `SLOPWORLD_DAEMON_UNIT` for `slopctl logs` | Daemon log when it runs as a systemd user service. |

## tmux

The default named socket is `slopworld`. `SLOPD_TMUX_SOCKET` overrides the name;
`TMUX_TMPDIR` changes the socket directory. See
[Attaching to tmux](../terminals/terminal.md) for commands to run on the daemon's machine.

## Sidecar host storage

Sidecar storage lives beneath the application roots listed above.
`slopctl --sidecar` selects sidecar defaults explicitly.
Setting an endpoint override does not select sidecar mode.

| Path | Override | Description |
| --- | --- | --- |
| `<CONFIG>/sidecar/` | under `SLOPD_CONFIG_ROOT` | Sidecar configuration, catalogs, and `endpoints/local.toml`. |
| `<DATA>/sidecar/daemon/` | under `SLOPD_DATA` | Persistent container daemon state. |

`SLOPD_ENDPOINT` overrides descriptor discovery for clients in either mode.
The container writes its descriptor in the mounted sidecar configuration directory.
`slopcar paths endpoint` prints that host location; `paths config`, `data`, and `cache`
print the other resolved host paths without starting Docker or creating directories.
`slopctl` offers the same `paths` command;
add `--sidecar` to select these defaults.

The host config and daemon-data directories are mounted at
`/home/slop/.config/slopworld` and `/home/slop/.local/share/slopworld` inside the
container. Host root overrides select mount sources; they are not forwarded as
container paths. Container cache is temporary and disappears with the container.
