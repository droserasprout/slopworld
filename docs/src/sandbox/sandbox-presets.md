# Sandbox presets

## Edit presets

Turn sandbox switches on and off under **Settings > Sandbox**. Edit sandbox presets
under **Settings > Sandbox > Presets** and app presets under
**Settings > Commands > Apps**. Both reload without a rebuild. The daemon checks
preset directories every two seconds. For machine settings and workspace records,
see [Applying changes](../customization/settings.md#applying-changes).

Sandbox preset files default to `~/.config/slopworld/sandbox_presets/` and app
presets to `~/.config/slopworld/app_presets/`.
See [Paths and files](../reference/paths.md) for overrides. A user preset replaces
a supplied preset with the same name; deleting an override restores the supplied one.

## Example

Save one preset definition per file, named after the preset: the file name without
`.toml` must equal `name`, or the file is rejected. This one goes in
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

Paths expand `~` and environment variables. An unset variable omits the whole path,
except in `shared`, where it fails validation.
Nonempty paths must be absolute after expansion; relative preset paths are rejected.
Paths are literal: wildcards such as `*` are rejected, so list each path.
Missing paths are skipped; an invalid project directory prevents launch.
The daemon's configuration, records and private state stay hidden whatever the
presets say, and path fields cannot name them.

In `hide`, `ro`, `rw`, and `dev`, a whole entry such as `${MY_TOOL_CONFIGS:paths}`
expands an environment variable containing a colon-separated path list.
Empty entries are ignored. Each remaining entry must be absolute and pass the
same protected-path checks as an ordinary bind. Missing files are skipped.
Ordinary `$VARIABLE` expansion still selects one path, including any literal colons.

## Path fields

| Kind | Behavior |
| --- | --- |
| `hide` | Hide an existing path: a directory looks empty, a file reads as empty. |
| `ro` | Show an existing path read-only: protects it, or exposes it inside a hidden path. |
| `rw` | Show an existing path writable: exposes it inside a hidden or read-only path. |
| `dev` | Bind an existing host device node with `--dev-bind`. |
| `private` | The daemon stores one copy per session under the state root. It mounts the copy at the configured path. |
| `profile` | Mount the path from the agent's [SlopWorld profile](#agent-configuration) instead of the host. |
| `seed` | Copy selected files or directories into private state on first start. |
| `shared` | Mount a host-owned file read-write inside private state without copying it. Use this mode for rotating credentials. |
| `skip` | Exclude listed paths from the initial copy into private state. |

The daemon omits `hide`, `ro`, `rw` and `dev` rules when their paths do not exist.
A rule on a symlink applies to its target.
A `private` bind can use an existing session copy when its host path is missing.
Older preset files may still list `cache` paths; they apply as `rw`.

## App features

An app preset can define features: named pieces of launch tuning that are on unless
`enabled = false`. Toggle them under **Settings > Commands > Apps**; copy a system app to user
presets first. This one goes in `~/.config/slopworld/app_presets/my-agent.toml`:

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

The daemon launches `cmd`, then the `args` of each enabled feature in order. `settings`
is a JSON object in the CLI's own format: the daemon merges the settings of all
enabled features and passes them once after `settings_flag`. Objects merge by key and
lists are joined. Two enabled features that set the same value differently are
rejected when the preset is saved or loaded. With every feature disabled, the app
runs `cmd` unchanged.

The supplied `codex` and `claude` apps carry SlopWorld tuning as features:

- **Codex**: `auto-approve` adds `--yolo`, `inline-transcript` keeps the transcript
  inline, and `calm-ui` turns off decorative effects. The command itself keeps
  `--no-daemon` because SlopWorld owns the session lifecycle. `briefing` runs
  `slopctl prime` as a session-start hook. Codex skips hooks it has not been told to
  trust, so this feature also passes `--dangerously-bypass-hook-trust`, which runs
  every enabled hook for that launch without review, including hooks any agent added
  to the agent's [profile](#agent-configuration).
- **Claude Code**: `inline-transcript` selects the classic renderer, `calm-ui` sets
  reduced motion and no spinner tips, `privacy` turns off telemetry, error reporting,
  and session quality surveys, and `no-attribution` removes Claude attribution
  (`Co-Authored-By` trailers, PR footers, and session links) from commits and pull
  requests. `briefing` runs `slopctl prime` as a session-start hook.
  These flag settings override `/tui fullscreen` and the shared and
  private settings files.

With `inline-transcript`, the transcript stays in terminal scrollback, so SlopWorld
scrolls, selects, and copies it. Restart running agents to apply a changed command.

## Global preset and composition

Every sandbox starts from the whole host. The implicit `global` preset holds what
no setting turns off:

| Preset | Hides |
| --- | --- |
| `hide-agents` | Claude Code, Codex, OpenCode and pi state |
| `hide-sockets` | `$XDG_RUNTIME_DIR` (session bus, agent sockets), the system bus and the Docker socket; `DISPLAY`, `XAUTHORITY`, `WAYLAND_DISPLAY`, `DBUS_SESSION_BUS_ADDRESS`, `DOCKER_HOST`, `CONTAINER_HOST` |
| `hide-ssh` | `~/.ssh`, `SSH_AUTH_SOCK`, `SSH_AGENT_PID` |
| `hide-gpg` | `~/.gnupg`, `GPG_AGENT_INFO` |

Sandbox switches add the rest. A switch that is off applies its protection, one
that is on applies its access instead:

| Switch | Off | On |
| --- | --- | --- |
| SSH | nothing (keys stay hidden by `global`) | `ssh`: the agent socket, `~/.1password`, `~/.ssh/config` and `config.d` read-only, known hosts writable |
| GPG | nothing (keys stay hidden by `global`) | `gpg`: the agent sockets, configuration and public keyring |
| GitHub and GitLab | `hide-forges` | `forges` |
| Cloud | `hide-cloud` | `cloud` |
| Secrets and tokens | `hide-secrets`: password stores, keyrings, `.netrc`, registry tokens, shell and database client histories, `*_TOKEN`, `*_KEY`, `*_PAT`, `*_AUTH`, `*_CREDENTIALS` and similar variables | nothing |
| Browser profiles | `hide-browsers` | nothing |
| Startup files | `protect-startup`: the listed shell, session, window manager, Git and tmux startup files read-only | nothing |
| Containers, desktop services, X11, Wayland, audio, devices, SlopWorld control | nothing | the matching preset |

Each app and capability preset exposes what it needs again: `claude` exposes
`~/.claude` and `ANTHROPIC_API_KEY`, `ssh` exposes `~/.ssh/config` and known hosts,
`wayland` its socket and `WAYLAND_DISPLAY`, `desktop` the session bus.

`protect-startup` protects only the paths it lists, such as `~/.bashrc`,
`~/.config/fish`, `~/.config/systemd`, `~/.config/autostart`, `~/.gitconfig` and
`~/.tmux.conf`. The rest of `~/.config` is writable, and so are `~/bin` and
`~/.local/bin`, so an agent can add a script that shadows a host command on your
`PATH`. A tool whose configuration runs commands and is not on the list stays
writable too; add it to a preset's `ro` list.

Only switches apply the presets they own (`ssh`, `gpg`, `containers`, `desktop`,
`x11`, `wayland`, `audio`, `devices`, `forges`, `cloud`, `slopworld-control`,
`hide-forges`, `hide-cloud`, `hide-secrets`, `hide-browsers` and
`protect-startup`). App and agent preset lists cannot name them: the daemon ignores
such a name with a warning in its log. Turn on the switch instead.

For each path, the narrowest rule wins: hiding `~/.ssh` and exposing
`~/.ssh/config` leaves only the config visible. For the same path, the later preset
wins: `global` and its lists first, then the app's presets, then the agent's own.
Other projects' directories are hidden as well; add one to a project's
[access rows](../workspace/project-mounts.md) to expose it.

To drop one default list, override that preset with empty `hide` and `hide_env`
lists, for example `~/.config/slopworld/sandbox_presets/hide-cloud.toml`:

```toml
name = "hide-cloud"
hide = []
hide_env = []
```

The other lists keep updating with SlopWorld. To change the protected paths,
override `global` the same way: copy the shipped `slopd/presets/global.toml`,
remove the `[[sandbox]]` header, keep `name = "global"` at the top level, and keep
its `requires` list.

Sandboxes have their own `/proc`, `/dev`, and `/tmp`, which uses private session
state when persistent `/tmp` is enabled. `requires` adds other presets. Missing
or cyclic dependencies are rejected when saving; required presets appear as
disabled controls in the editor.

Use the agent editor's Preview tab to check the resolved rules. See
[Sandboxing](sandboxing.md) for preview and inspection workflows.

## Private copies and credentials {#credentials}

A new private directory copies regular files directly inside the source and
configured `seed` paths, except those excluded by `skip` or `shared`. Seeding omits
symlinks and seed paths with symlinked parents inside the private source. A symlink
at the private source root prevents initialization and launch.

Private roots cannot contain another selected private root, including roots from
different presets. Use one private root with `seed` entries for its subdirectories.

Existing copies are retained and are not reseeded on restart. See [Paths and files](../reference/paths.md)
for state locations and [Backup and recovery](../maintenance/backup-and-recovery.md) for reset and restore.

### Agent configuration

Agents never use this computer's own `~/.claude`, `~/.claude.json`, or `~/.codex`.
The `claude` and `codex` presets list them as `profile` paths, and each agent gets
them from its SlopWorld profile: a named copy of the app's configuration home, chosen
in the agent editor (`default` unless it names another). Manage profiles under
**Settings > Storage > App profiles**, either empty or imported from this computer;
import skips logins, transcripts, and per-machine state. Logins, settings, skills,
plugins, prompts, and MCP servers are shared by the agents on one profile: renew a
login once in any of them, and edits made in one apply to the others.

Each sandboxed Claude launch marks its project folder trusted in the profile's
`~/.claude.json`, so Claude skips its "Do you trust this folder?" question: the sandbox
already limits what the agent can reach. Temporary projects share one entry for
`/tmp/slopworld`. Startup prompts are never typed into that question or another Claude
choice dialog; they wait for the composer instead.

Conversations stay private per agent, so resume picks the agent's own conversation:
`~/.claude/projects` for Claude, and `~/.codex/sessions`, `~/.codex/archived_sessions`
and the thread index (`CODEX_SQLITE_HOME`) for Codex. Claude Code's auto memory lives
under `projects` and is private too.

Hooks, MCP servers and notify commands are commands that agents can edit; they run
in every agent on the same profile, inside its sandbox, never on the host. Give an
agent its own profile to keep it apart.

`shared` mounts existing host credential files read-write inside private directories.
Host updates reach the sandboxes, and agents can overwrite those files in place.
Treat them as writable host data; see the [Security model](security.md).

## Access warnings

Yellow **Sensitive access** marks credentials, devices, or services outside project
files. Deep orange **Host control** marks access that can run processes outside the
sandbox or control host applications. Host control includes access as your user;
it does not require system root privileges. Sensitive credentials can still authorize
high-impact changes to remote services.

Preset selectors show the highest warning level inherited through `requires`, with
the responsible presets in the explanation. The selected configuration also includes
the global preset. Warnings remain visible on required and inherited presets.
An unmarked preset has no declared warning; this is not a guarantee of safety.

Use `warning_level = "sensitive"` or `warning_level = "host_control"` and an
`escapes` explanation in custom presets, or edit **Warning level** and **Access
warning** in Settings. The default is `none`; `escapes` supplies explanatory text
without changing that level. The `tmux` and `daemon_config` capabilities
always show host control, regardless of the declared warning level.

The supplied switch presets declare these levels:

| Level | Presets |
| --- | --- |
| Sensitive access | `forges`, `cloud`, `gpg`, `audio`, `devices` |
| Host control | `ssh`, `containers`, `desktop`, `x11`, `slopworld-control` |

Warnings describe capabilities; they do not add or remove sandbox permissions.

## Android development

Agents use the host's SDK, NDK, `~/.android` and `~/.gradle` directly, so ADB device
keys, emulator state and Gradle caches stay consistent with host tools, and the SDK,
NDK, Java and ADB variables come from the daemon's environment. Turn on the
**Devices** switch for connected devices and emulators: it binds `/dev/dri`,
`/dev/kfd`, `/dev/bus/usb` and `/dev/kvm`, skipping any that are missing. Emulator
windows also need the Wayland or X11 display switch. With the `host` network mode,
host and sandbox clients can use the same ADB server. Restarting that server
affects both clients. The `private` mode does not expose a host loopback ADB server.

Switch and preset changes apply to new agent processes. Restart the agent to change
its mounts.

## SlopWorld development

No preset is needed. Toolchains, caches, fonts and build variables come from the host
as they are, and `just` sets `RUSTC_WRAPPER=sccache` when `sccache` is installed. Live
debugging needs the host switches it uses: Containers, Desktop services and SlopWorld
control. With any of them on, the agent can run commands outside the sandbox when
it means to (`systemd-run`, `docker run`); the other switches still apply inside it.

## Tool configuration

Tool configuration in your home directory is host data, visible and writable
unless a switch hides it. With the **Cloud** switch off, `hide-cloud` hides `~/.kube`
and `KUBECONFIG` with the other cloud credentials. With it on, `cloud` passes the
variables through, and `~/.kube` and the files `KUBECONFIG` names are writable like
the rest of your home directory. To keep them read-only, add a user preset to
agents that have the switch on. On an agent with it off, the preset's `ro` rule
would show the files that `hide-cloud` hides.

```toml
name = "kube-readonly"
ro = ["~/.kube", "${KUBECONFIG:paths}"]
```

Preset mounts beneath `/tmp`, including X11 sockets, remain available when the
agent enables persistent `/tmp`. Private preset copies still take precedence.

## SSH agents {#ssh-agents}

Turn on the **SSH** switch. It exposes the socket named by the daemon's
`SSH_AUTH_SOCK`, `~/.1password` for the 1Password agent, `~/.ssh/config` and
`~/.ssh/config.d` read-only, and known hosts writable. Private keys and
`authorized_keys` stay hidden. The `ssh` preset cannot be added to an app or agent
preset list; only the switch applies it.

An explicit `IdentityAgent` in `~/.ssh/config` overrides `SSH_AUTH_SOCK`.
The switch does not change that configuration. Use `ssh -G HOST`
to check the effective `identityagent` setting. `ssh-add -l` queries the agent
named by `SSH_AUTH_SOCK`, so its success alone does not prove SSH uses that agent.

## Network and DNS {#network}

Agents own their network mode:

| Mode | Behavior |
| --- | --- |
| `none` | The agent has a private network namespace with no network access. |
| `private` | `pasta` provides synthetic DNS and outbound access. It forwards only the daemon TCP port back to the host when the daemon listens on `127.0.0.1` or all IPv4 interfaces. |
| `host` | Uses the host network and can reach local services. |

With `private`, `pasta` routes DNS requests. `resolved` uses the daemon's current resolver.
An explicit `dns` value supplies one or two IPv4 servers to `pasta`.

With `host`, `resolved` uses the host resolver. The daemon writes explicit server addresses to a
resolver file and mounts it in the sandbox. With `none`, the sandbox has no network access. DNS
settings have no effect.
Network and DNS changes take effect on the next agent start.

## Resource limits

Set process limits in the [agent editor](../agents/configuring-agents.md).
Limits do not provide an isolation boundary.

When the agent's processes exceed the memory limit, the kernel kills the largest one,
usually a build or test, and the agent keeps running and sees that command fail.

With tmux built with systemd support, each pane also runs in its own `tmux-spawn-*.scope`,
which SlopWorld does not configure. A host-wide out-of-memory kill in a pane then stops
the whole pane under systemd's default policy. To keep the pane, add a user drop-in
`~/.config/systemd/user/tmux-spawn-.scope.d/oom.conf` with `[Scope]` and
`OOMPolicy=continue`.

## Environment

Agents inherit the daemon's environment, like its filesystem, minus the variables
presets hide. Preset `hide_env` hides variables; `*` matches any run of characters,
so `*_TOKEN` hides every token. Preset `env` re-exposes variables an earlier preset
hid, with the same patterns; as for paths, the later preset wins. Preset `setenv`
values override inherited ones.

The daemon never passes its own service, shell and terminal variables (`NOTIFY_SOCKET`,
`INVOCATION_ID`, `PWD`, `SHLVL`, `TMUX` and similar) or `SLOPD_URL` and `SLOPD_TOKEN`,
and nothing re-exposes them. It sets `HOME`, `TERM`, `COLORTERM`, the `SLOPWORLD_*`
variables and the agent's credentials itself, and sets `SHELL` to the agent's
configured shell last.

The daemon's environment is its service environment, refreshed with the desktop
variables of the current login; set variables for agents there.
The Codex preset sets `CODEX_SQLITE_HOME` to keep its thread index private.
