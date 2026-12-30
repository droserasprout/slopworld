# Sandbox presets

A sandbox preset is a list of paths and variables that agents get or that are hidden from
them. The defaults come from presets that ship with SlopWorld. The switches in the agent
editor, such as **SSH** or **Containers**, turn others on. This page describes what they
contain and how to write your own.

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

Each preset is a file named `<name>.toml`, here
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

In paths, `~` and `$VARIABLE` are expanded. The result must be an absolute, literal path,
without `*`. If a variable is not set, the path is dropped, except in `shared`, where the
preset is rejected. In `hide`, `ro`, `rw` and `dev`, `${VAR:paths}` stands for a
colon-separated list of paths.

Paths that do not exist are skipped, but an agent does not start if its project directory is
invalid. No path can name the daemon's configuration, records or private state.

## Path fields

| Kind | Behavior |
| --- | --- |
| `hide` | A directory looks empty, and a file reads as empty. |
| `ro` | Read-only. Protects a path, or shows it inside a hidden one. |
| `rw` | Writable. Opens a path inside a hidden or read-only one. |
| `dev` | Gives access to a device node of the host. |
| `private` | Gives each agent its own copy, kept in its private state. Works even when the host path is gone. |
| `profile` | Comes from the agent's [SlopWorld profile](#agent-configuration), not from the host. |
| `seed` | Is copied into private state on the first start. |
| `shared` | Puts a writable host file inside private state, for credentials that the CLI renews. |
| `skip` | Is left out of the first copy into private state. |

A rule on a symlink applies to its target. `cache` is an old field that acts as `rw`.

## App features

Features are options in an app preset that change how the CLI starts. They are on unless the
preset says `enabled = false`. To switch them in **Settings > Commands > Apps**, first copy
the supplied app to your presets. Here is an app preset with two features,
`~/.config/slopworld/app_presets/my-agent.toml`:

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

The daemon runs `cmd` with the `args` of each enabled feature. The features' `settings`,
JSON in the CLI's own format, are merged and passed once after `settings_flag`. Objects
merge by key and lists are joined. Conflicting values are rejected.

The supplied `codex` and `claude` presets both have these features:

- `briefing` gives standing agents their [briefing](../reference/slopctl.md#agent-briefing)
  and returns a spawned worker's last message to its sender. For Codex it adds
  `--dangerously-bypass-hook-trust`, so every enabled hook in the
  [profile](#agent-configuration) runs without review.
- `calm-ui` turns off decorative motion and spinner tips.
- `inline-transcript` keeps the transcript in the terminal's scrollback. For Claude this is
  the classic renderer.

`codex` also has `auto-approve`, which adds `--yolo`. The command itself always includes
`--no-daemon`.

`claude` also has:

- `privacy`: no telemetry, error reports or surveys.
- `no-attribution`: no `Co-Authored-By` trailers, PR footers or session links.
- `shared-memory`: agents with the same profile and project share Claude's auto memory. It
  is mounted at `~/.claude/memory` from the profile's
  `project-memory/<project-id>/.claude/memory/`. It survives renaming the project, and a new
  project with an old name starts fresh. Temporary projects and host errands do not get it.

The settings of these features win over Claude's own settings files and over
`/tui fullscreen`.

## Global preset and composition

The `global` preset always applies. It consists of:

| Preset | Hides |
| --- | --- |
| `hide-agents` | Claude Code, Codex, OpenCode and pi state |
| `hide-sockets` | `$XDG_RUNTIME_DIR` (session bus, agent sockets; `/run/user/<uid>` is hidden even without the variable), the system bus and the Docker socket; `DISPLAY`, `XAUTHORITY`, `WAYLAND_DISPLAY`, `DBUS_SESSION_BUS_ADDRESS`, `DOCKER_HOST`, `CONTAINER_HOST` |
| `hide-ssh` | `~/.ssh`, `SSH_AUTH_SOCK`, `SSH_AGENT_PID` |
| `hide-gpg` | `~/.gnupg`, `GPG_AGENT_INFO` |

Every switch is off unless you turn it on. While it is off, the protection in the **Off**
column applies. Turning it on removes that protection or adds access:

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

The presets of apps and switches show again what they need, such as `~/.claude` and
`ANTHROPIC_API_KEY` for `claude`. `protect-startup` covers only the paths it lists, such as
`~/.bashrc`, `~/.config/fish`, `~/.config/systemd`, `~/.config/autostart`, `~/.gitconfig`
and `~/.tmux.conf`. Protect others with `ro`.

A preset that belongs to a switch works only through the switch. If an app or agent lists
one itself, the entry is ignored and the daemon logs a warning.

### Which rule wins

The narrowest path wins: if `~/.ssh` is hidden and `~/.ssh/config` is allowed, only the
config is visible. For the same path, the later preset wins: first `global`, then the app's
presets, then the agent's. Other projects stay hidden unless [access
rows](../workspace/project-mounts.md) show them.

`requires` adds other presets. You cannot save a preset whose requirements are missing or go
in a circle.

Every sandbox has its own `/proc`, `/dev` and `/tmp`. A persistent `/tmp` is kept in the
agent's private state. What presets mount under `/tmp`, such as X11 sockets, still works.

### Override a supplied preset

To drop one of the default lists, override it with empty lists, for example in
`~/.config/slopworld/sandbox_presets/hide-cloud.toml`:

```toml
name = "hide-cloud"
hide = []
hide_env = []
```

To override `global`, copy `slopd/presets/global.toml` from the source. Remove the
`[[sandbox]]` header, and keep `name = "global"` at the top level and the `requires` list.

## Private copies and credentials {#credentials}

When a `private` directory is first created, it gets copies of the regular files directly in
its source and of the `seed` paths, except those in `skip` and `shared`. Symlinks are
skipped, and if the source itself is a symlink, the agent does not start. Later starts do
not copy again; see [Backup and recovery](../maintenance/backup-and-recovery.md).

Private directories cannot be inside each other, even if they come from different presets.
Use one with `seed` entries instead.

`shared` files are the host's own files: the agent and the host both see each other's
changes. See the [Security model](security.md).

### Agent configuration

Agents never use this computer's `~/.claude`, `~/.claude.json` or `~/.codex`. These are
`profile` paths, which come from the agent's SlopWorld profile. That is `default` unless you
name another in the agent editor.

Manage profiles under **Settings > Storage > App profiles**. A new one is empty or imported
from this computer. An import leaves out logins, transcripts, auto memory and state that
belongs to the machine.

Agents on one profile share its logins, settings, skills, plugins, prompts, MCP servers,
hooks and notify commands. Hooks run inside each agent's own sandbox. To keep an agent
apart, give it a profile of its own.

When a Claude agent starts, its project is marked as trusted in the profile's
`~/.claude.json`, and startup prompts wait until Claude can take input. A worktree shares
the entry of its repository, and temporary projects outside Git share the one of
`/tmp/slopworld`.

Conversations stay private to each agent. For Claude that is `~/.claude/projects`, with the
default auto memory. For Codex it is `~/.codex/sessions`, `~/.codex/archived_sessions` and
the thread index (`CODEX_SQLITE_HOME`).

## Access warnings

**Sensitive access** (yellow) marks credentials, devices or remote services. **Host
control** (deep orange) marks access that can run processes outside the sandbox as your
user. A preset shows the highest level among itself and the presets it `requires`. Warnings
do not change what an agent may do, and a preset without one is not necessarily safe.

In your own presets, set `warning_level` to `none` (the default), `sensitive` or
`host_control`, and describe the danger in `escapes`. You can edit both in Settings too.
Presets with `tmux` or `daemon_config` always show host control.

| Level | Supplied presets |
| --- | --- |
| Sensitive access | `forges`, `cloud`, `gpg`, `audio`, `devices` |
| Host control | `ssh`, `containers`, `desktop`, `x11` |

## Android development

Agents use the host's SDK, NDK, `~/.android` and `~/.gradle`. The **Devices** switch gives
access to `/dev/dri`, `/dev/kfd`, `/dev/bus/usb` and `/dev/kvm`. To show an emulator window,
turn on Wayland or X11 too. The host's ADB server is reachable only with the `host`
[network](#network).

## SlopWorld development

Working on SlopWorld itself needs no preset. `just` uses `sccache` if it is installed.

Debugging a live daemon needs the Containers, Desktop services and SlopWorld control
switches. Each of them lets the agent run commands on the host, for example with
`systemd-run` or `docker run`.

To reach the daemon's tmux server from inside the sandbox, add a preset of your own with
`tmux = true`. To read its settings file, use `daemon_config = true`, which also reveals the
root token. Workers get neither.

## Tool configuration

With **Cloud** on, `~/.kube` and the files in `KUBECONFIG` are writable. This preset makes
them read-only. Add it only to agents with Cloud on, because with Cloud off its `ro` would
reveal what `hide-cloud` hides:

```toml
name = "kube-readonly"
ro = ["~/.kube", "${KUBECONFIG:paths}"]
```

## SSH agents {#ssh-agents}

The **SSH** switch gives an agent your SSH agent (`SSH_AUTH_SOCK`), `~/.1password` and a
writable list of known hosts. It can read `~/.ssh/config` and `config.d`. Your keys and
`authorized_keys` stay hidden.

An `IdentityAgent` in `~/.ssh/config` takes precedence over `SSH_AUTH_SOCK`. To see which
one is used, run `ssh -G HOST`; `ssh-add -l` does not show it.

## Network and DNS {#network}

| Mode | Behavior |
| --- | --- |
| `none` | No network. DNS settings are ignored. |
| `private` | `pasta` provides DNS and outbound access. On the host itself, the agent reaches only the daemon's TCP port, and only when the daemon listens on `127.0.0.1` or on all IPv4 interfaces. |
| `host` | The host's network, including local services. |

With DNS set to `resolved`, agents use the daemon's current resolver. You can set one or two
IPv4 servers instead. Changes apply at the next start.

## Resource limits

Set limits in the [agent editor](../agents/configuring-agents.md). When an agent goes over
its memory limit, the kernel kills the largest process, usually a build, and the agent
survives.

When the whole host runs out of memory and tmux is built with systemd support, systemd stops
everything in the pane, the agent included. To prevent that, add `OOMPolicy=continue` under
`[Scope]` in `~/.config/systemd/user/tmux-spawn-.scope.d/oom.conf`.

## Environment

Agents inherit the environment of the daemon's service, with the current desktop variables
of your login. In a preset, `hide_env` hides variables, and `*` in it matches any text, as
in `*_TOKEN`. `env` shows them again, and the later preset wins. `setenv` sets a value.

The daemon never passes on its own service, shell and terminal variables, such as
`NOTIFY_SOCKET`, `INVOCATION_ID`, `PWD`, `SHLVL` and `TMUX`, nor its `SLOPD_URL` and
`SLOPD_TOKEN`. It sets `HOME`, `TERM`, `COLORTERM`, `SLOPWORLD_*`, the agent's credentials
and, last, `SHELL`.

The daemon never passes its own service, shell and terminal variables
(`NOTIFY_SOCKET`, `INVOCATION_ID`, `PWD`, `SHLVL`, `TMUX` and similar), `SLOPD_URL` or
`SLOPD_TOKEN`. It sets `HOME`, `TERM`, `COLORTERM`, `SLOPWORLD_*` and credentials,
then `SHELL` last.
