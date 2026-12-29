# Sandbox presets

A sandbox preset is a list of paths and variables to hide from agents, or to give them. The
defaults come from supplied presets. The switches in the agent editor, such as **SSH** or
**Containers**, turn others on. This page describes what they contain and how to write your own.

## Edit presets

| To edit | Go to |
| --- | --- |
| The switches | **Settings > Sandbox** |
| Sandbox presets | **Settings > Sandbox > Presets**, or files in `~/.config/slopworld/sandbox_presets/` |
| App presets | **Settings > Commands > Apps**, or files in `~/.config/slopworld/app_presets/` |

A preset of yours replaces the supplied one of the same name until you delete it. The daemon
rereads the files every two seconds, and an agent uses them at its next start. The directories
can be [moved](../reference/paths.md).

## Example

One preset per file, named `<name>.toml`, here
`~/.config/slopworld/sandbox_presets/my-tools.toml`:

```toml
name = "my-tools"
description = "My tool's credentials hidden, its settings writable, its token passed"
hide = ["~/.my-tool/credentials"]
rw = ["~/.config/my-tool"]
env = ["MY_TOOL_TOKEN"]

[setenv]
MY_TOOL_MODE = "local"
```

Paths expand `~` and `$VARIABLE`; an unset variable drops the path (in `shared`, it
fails validation). Expanded paths must be absolute and literal, without `*`. In
`hide`, `ro`, `rw` and `dev`, `${VAR:paths}` expands a colon-separated list. Missing
paths are skipped; an invalid project directory prevents launch. No path can name
the daemon's configuration, records or private state.

## Path fields

| Kind | Behavior |
| --- | --- |
| `hide` | A directory looks empty, a file reads as empty. |
| `ro` | Read-only: protects a path, or exposes it inside a hidden one. |
| `rw` | Writable: exposes a path inside a hidden or read-only one. |
| `dev` | Bind a host device node with `--dev-bind`. |
| `private` | Per-session copy under the state root; works even when the host path is gone. |
| `profile` | Mount from the agent's [SlopWorld profile](#agent-configuration), not the host. |
| `seed` | Copy into private state on first start. |
| `shared` | Mount a host file read-write inside private state, for rotating credentials. |
| `skip` | Leave out of the first copy into private state. |

Rules on a symlink apply to its target. Legacy `cache` paths act as `rw`.

## App features

Features are named launch tweaks in an app preset, on unless `enabled = false`.
Toggle them under **Settings > Commands > Apps** after copying a system app to user
presets. `~/.config/slopworld/app_presets/my-agent.toml`:

```toml
name = "my-agent"
kind = "agent"
cmd = "my-agent"
sandbox = ["my-agent"]
settings_flag = "--settings"

[[features]]
name = "quiet"
description = "No startup banner"
args = "--quiet"

[[features]]
name = "privacy"
enabled = false
settings = '{"telemetry":false}'
```

The daemon runs `cmd` plus each enabled feature's `args`. Their `settings` (JSON in
the CLI's format) merge, objects by key and lists joined, and pass once after
`settings_flag`; conflicting values are rejected.

Supplied `codex` and `claude` features:

- `briefing`: briefs standing agents and returns a spawned worker’s last message to its sender. Codex also gets
  `--dangerously-bypass-hook-trust`, so every enabled hook in the
  [profile](#agent-configuration) runs unreviewed.
- `calm-ui`: no decorative motion or spinner tips.
- `inline-transcript`: transcript in terminal scrollback (Claude's classic renderer).
- Codex `auto-approve`: `--yolo`. The command keeps `--no-daemon`.
- Claude `privacy`: no telemetry, error reports or surveys. `no-attribution`: no
  `Co-Authored-By` trailers, PR footers or session links. Both override
  `/tui fullscreen` and the settings files.
- Claude `shared-memory`: `autoMemoryDirectory` is `~/.claude/memory`, mounted from the
  profile's `project-memory/<project-id>/.claude/memory/` and shared per profile and
  persistent project; it survives renames, and a reused name starts fresh. Temporary
  projects and host errands omit it.

## Global preset and composition

The implicit `global` preset always applies:

| Preset | Hides |
| --- | --- |
| `hide-agents` | Claude Code, Codex, OpenCode and pi state |
| `hide-sockets` | `$XDG_RUNTIME_DIR` (session bus, agent sockets; `/run/user/<uid>` is hidden even without the variable), the system bus and the Docker socket; `DISPLAY`, `XAUTHORITY`, `WAYLAND_DISPLAY`, `DBUS_SESSION_BUS_ADDRESS`, `DOCKER_HOST`, `CONTAINER_HOST` |
| `hide-ssh` | `~/.ssh`, `SSH_AUTH_SOCK`, `SSH_AGENT_PID` |
| `hide-gpg` | `~/.gnupg`, `GPG_AGENT_INFO` |

Every switch is off unless you turn it on. Off applies the protection in its column; On
removes that protection or adds access:

| Switch | Off | On |
| --- | --- | --- |
| SSH | keys stay hidden by `global` | [`ssh`](#ssh-agents) |
| GPG | keys stay hidden by `global` | `gpg`: agent sockets, configuration, public keyring |
| GitHub and GitLab | `hide-forges` | `forges` |
| Cloud | `hide-cloud` | `cloud` |
| Secrets and tokens | `hide-secrets`: password stores, keyrings, `.netrc`, registry tokens, shell and database client histories, `*_TOKEN`, `*_KEY`, `*_PAT`, `*_AUTH`, `*_CREDENTIALS` and similar variables | `hide-secrets` is off; other presets still hide what they list, such as `hide-cloud` |
| Browser profiles | `hide-browsers` | profiles are visible to the agent |
| Startup files | `protect-startup`: shell, session, window manager, Git and tmux startup files read-only | these files are writable |
| Containers, desktop services, X11, Wayland, audio, devices | no access added | the matching preset |
| SlopWorld control | no access added | no preset: the agent's token gets [authority over the daemon](security.md#slopworld-control) |

App and capability presets re-expose what they need, such as `~/.claude` and
`ANTHROPIC_API_KEY` for `claude`. `protect-startup` covers only the paths it lists,
such as `~/.bashrc`, `~/.config/fish`, `~/.config/systemd`, `~/.config/autostart`,
`~/.gitconfig` and `~/.tmux.conf`; protect others with `ro`. App or agent presets
that list a switch-owned preset (the presets named above) get a warning in the
daemon log, and the entry is ignored.

Per path, the narrowest rule wins: hiding `~/.ssh` and exposing `~/.ssh/config` shows
only the config. For one path, the later preset wins: `global`, then the app's,
then the agent's. Other projects stay hidden unless [access rows](../workspace/project-mounts.md)
expose them. `requires` adds presets; missing or cyclic ones are rejected on save.

To drop one default list, override it with empty lists, for example in
`~/.config/slopworld/sandbox_presets/hide-cloud.toml`:

```toml
name = "hide-cloud"
hide = []
hide_env = []
```

To override `global`, copy the shipped `slopd/presets/global.toml`, remove the
`[[sandbox]]` header, and keep `name = "global"` at top level and its `requires` list.

Sandboxes have their own `/proc`, `/dev` and `/tmp`. Persistent `/tmp` lives in
private state; preset mounts under it, such as X11 sockets, still work.

## Private copies and credentials {#credentials}

A new private directory copies the regular files directly inside its source and
`seed` paths, minus `skip` and `shared`, and skips symlinks; a symlink at the source
root prevents launch. Private roots cannot nest, even across presets: use one root
with `seed` entries. Copies are not reseeded on restart; see
[Backup and recovery](../maintenance/backup-and-recovery.md). `shared` files are
writable host data in both directions; see the [Security model](security.md).

### Agent configuration

Agents never use this computer's `~/.claude`, `~/.claude.json` or `~/.codex`: they
are `profile` paths, taken from the agent's SlopWorld profile (`default` unless the
agent editor names another). Manage profiles under **Settings > Storage > App
profiles**, empty or imported (without logins, transcripts, auto memory or
per-machine state). Agents on one profile share logins, settings, skills, plugins,
prompts, MCP servers, hooks and notify commands; hooks run inside each agent's
sandbox. Give an agent its own profile to isolate it.

Claude launches mark their project trusted in the profile's `~/.claude.json`
(worktrees share their repository's entry, and temporary projects outside Git share
`/tmp/slopworld`); startup prompts wait for the composer.
Conversations stay private per agent: `~/.claude/projects` (with default auto
memory), `~/.codex/sessions`, `~/.codex/archived_sessions` and the thread index
(`CODEX_SQLITE_HOME`).

## Access warnings

**Sensitive access** (yellow) marks credentials, devices or remote services.
**Host control** (deep orange) marks access that can run processes outside the
sandbox as your user. Selectors show the highest level inherited through `requires`.
Warnings change no permissions, and no warning does not mean safe.

Custom presets set `warning_level` (`none`, `sensitive`, `host_control`; default
`none`) and an `escapes` text, also editable in Settings. The `tmux` and
`daemon_config` capabilities always show host control.

| Level | Supplied presets |
| --- | --- |
| Sensitive access | `forges`, `cloud`, `gpg`, `audio`, `devices` |
| Host control | `ssh`, `containers`, `desktop`, `x11` |

## Android development

Agents use the host's SDK, NDK, `~/.android` and `~/.gradle`. **Devices** binds
`/dev/dri`, `/dev/kfd`, `/dev/bus/usb` and `/dev/kvm`; emulator windows also need
Wayland or X11. `host` network shares the host's ADB server; `private` cannot reach it.

## SlopWorld development

No preset is needed; `just` uses `sccache` when installed. Live debugging needs Containers, Desktop services and SlopWorld
control, each of which lets the agent run host commands (`systemd-run`, `docker run`).
To reach the daemon's tmux server or read its settings file from inside the sandbox, add a
custom preset with `tmux = true` or `daemon_config = true`; the latter reveals the root
token. Workers get neither.

## Tool configuration

With **Cloud** on, `~/.kube` and `KUBECONFIG` files are writable. To keep them
read-only, add this preset only to agents with Cloud on (with it off, `ro` would
reveal what `hide-cloud` hides):

```toml
name = "kube-readonly"
ro = ["~/.kube", "${KUBECONFIG:paths}"]
```

## SSH agents {#ssh-agents}

The **SSH** switch exposes the daemon's `SSH_AUTH_SOCK`, `~/.1password`, and
`~/.ssh/config` and `config.d` read-only, and known hosts writable; keys and
`authorized_keys` stay hidden. An `IdentityAgent` in `~/.ssh/config` overrides
`SSH_AUTH_SOCK`: check with `ssh -G HOST`, not `ssh-add -l`.

## Network and DNS {#network}

| Mode | Behavior |
| --- | --- |
| `none` | No network; DNS settings are ignored. |
| `private` | `pasta` provides DNS and outbound access, forwarding back only the daemon's TCP port when it listens on `127.0.0.1` or all IPv4 interfaces. |
| `host` | Host network, including local services. |

DNS `resolved` uses the daemon's current resolver; an explicit `dns` value sets one
or two IPv4 servers (through `pasta`, or a resolver file mounted with `host`).
Changes apply at the next start.

## Resource limits

Set limits in the [agent editor](../agents/configuring-agents.md). Over the memory
limit, the kernel kills the largest process, usually a build; the agent survives.
With systemd-enabled tmux, a host-wide out-of-memory kill stops the whole pane's
`tmux-spawn-*.scope`; to prevent it, add `OOMPolicy=continue` under `[Scope]` in
`~/.config/systemd/user/tmux-spawn-.scope.d/oom.conf`.

## Environment

Agents inherit the daemon's service environment, refreshed with the login's desktop
variables. `hide_env` hides variables (`*` matches any run, as in `*_TOKEN`), `env`
re-exposes them (later preset wins), and `setenv` overrides values.

The daemon never passes its own service, shell and terminal variables
(`NOTIFY_SOCKET`, `INVOCATION_ID`, `PWD`, `SHLVL`, `TMUX` and similar), `SLOPD_URL` or
`SLOPD_TOKEN`. It sets `HOME`, `TERM`, `COLORTERM`, `SLOPWORLD_*` and credentials,
then `SHELL` last.
