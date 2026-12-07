# Sandbox presets

## Edit presets

Edit sandbox presets under **Settings > Sandbox** and app presets under
**Settings > Commands > Apps**. Both reload without a rebuild. The daemon checks
preset directories every two seconds. For machine settings and workspace records,
see [Applying changes](../customization/settings.md#applying-changes).

Sandbox preset files default to `~/.config/slopworld/sandbox_presets/`.
See [Paths and files](../reference/paths.md) for overrides. A user preset replaces
a supplied preset with the same name; deleting an override restores the supplied one.

## Example

Save one preset definition per file:

```toml
name = "my-tools"
description = "My tool's credentials hidden, its settings writable"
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

In `hide`, `ro`, `rw`, and `dev`, a whole entry such as `${KUBECONFIG:paths}` expands
an environment variable containing a colon-separated path list.
Empty entries are ignored. Each remaining entry must be absolute and pass the
same protected-path checks as an ordinary bind. Missing files are skipped.
Ordinary `$VARIABLE` expansion still selects one path, including any literal colons.

## Path fields

| Kind | Behavior |
| --- | --- |
| `hide` | Hide an existing path: a directory looks empty, a file reads as empty. |
| `ro` | Show an existing path read-only: protects it, or exposes it inside a hidden path. |
| `rw` | Show an existing path writable: exposes it inside a hidden or read-only path. |
| `cache` | Create a shared host directory at launch, then mount it read-write. Creation failures prevent launch. |
| `dev` | Bind an existing host device node with `--dev-bind`. |
| `private` | The daemon stores one copy per session under the state root. It mounts the copy at the configured path. |
| `seed` | Copy selected files or directories into private state on first start. |
| `shared` | Mount a host-owned file read-write inside private state without copying it. Use this mode for rotating credentials. |
| `skip` | Exclude listed paths from the initial copy into private state. |

The daemon omits `hide`, `ro`, `rw` and `dev` rules when their paths do not exist.
A rule on a symlink applies to its target.
`cache` directories are created at launch; previewing a preset does not create them. A `private` bind can use
an existing session copy when its host path is missing.

## App features

An app preset can define features: named pieces of launch tuning that are on unless
`enabled = false`. Toggle them under **Settings > Apps**; copy a system app to user
presets first.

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
  `--no-daemon` because SlopWorld owns the session lifecycle.
- **Claude Code**: `inline-transcript` selects the classic renderer, `calm-ui` sets
  reduced motion and no spinner tips, `privacy` turns off telemetry, error reporting,
  and session quality surveys, and `no-attribution` removes Claude attribution
  (`Co-Authored-By` trailers, PR footers, and session links) from commits and pull
  requests. These flag settings override `/tui fullscreen` and the shared and
  private settings files.

With `inline-transcript`, the transcript stays in terminal scrollback, so SlopWorld
scrolls, selects, and copies it. Restart running agents to apply a changed command.

## Global preset and composition

Every sandbox starts from the whole host. The implicit `global` preset protects
shell startup files, `~/.gitconfig`, `~/.config`, `~/.local/bin`, and user
services and desktop entries, and requires the default hidden lists:

| Preset | Hides |
| --- | --- |
| `hide-ssh` | `~/.ssh` |
| `hide-gpg` | `~/.gnupg` |
| `hide-secrets` | Password stores, keyrings, `.netrc`, Git, PostgreSQL, PyPI, npm and Cargo credentials |
| `hide-cloud` | AWS, Azure, Google Cloud, Kubernetes, Docker, DigitalOcean and Terraform credentials |
| `hide-dev-tokens` | GitHub, GitLab and 1Password CLI state |
| `hide-agents` | Claude Code, Codex, OpenCode and pi state |
| `hide-browsers` | Browser and mail profiles |
| `hide-sockets` | `$XDG_RUNTIME_DIR` (session bus, agent sockets), the system bus and the Docker socket |

Each app and capability preset exposes what it needs again: `claude` exposes
`~/.claude`, `ssh` exposes `~/.ssh/config` and known hosts, `wayland` its socket,
`dbus` the session bus.

For each path, the narrowest rule wins: hiding `~/.ssh` and exposing
`~/.ssh/config` leaves only the config visible. For the same path, the later preset
wins: `global` and its lists first, then the app's presets, then the agent's own.
Other projects' directories are hidden as well; add one to a project's
[access rows](../workspace/project-mounts.md) to expose it.

To drop one default list, override that preset with an empty `hide` list, for
example `~/.config/slopworld/sandbox_presets/hide-cloud.toml`:

```toml
name = "hide-cloud"
hide = []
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

The `claude` and `codex` presets mount `~/.claude`, `~/.claude.json`, and `~/.codex`
read-write from the host. Logins, settings, skills, plugins, prompts, and MCP servers
are shared by the host and every agent: renew a login once, on the host or in any
agent, and edits made in one agent apply to the others. The directories, and an
empty `~/.claude.json`, are created on first launch, so setup completed inside an
agent is kept.

Conversations stay private per agent, so resume picks the agent's own conversation:
`~/.claude/projects` for Claude, and `~/.codex/sessions`, `~/.codex/archived_sessions`
and the thread index (`CODEX_SQLITE_HOME`) for Codex. Claude Code's auto memory lives
under `projects` and is private too.

Both presets carry a **Host control** warning. Hooks, MCP servers and notify commands
are commands that agents can edit; they run in every agent and in host CLIs outside
the sandbox. To isolate an agent's configuration, copy the preset and use `private`
for those paths instead.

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

For example, `aws`, `gh`, `kube`, and `psql` expose credentials and show sensitive
access. Docker, Podman, D-Bus, systemd, X11, and `slopworld-debug` show host control.
`android-dev` shares writable Gradle initialization scripts and shows host control.
`android-debug` also inherits host control through X11. Warnings describe capabilities;
they do not add or remove sandbox permissions.

## Android development

Use `android-dev` for builds and `android-debug` for connected devices and emulators.
Both share the host's writable `~/.android` and `~/.gradle` directories, creating
these directories at launch if needed. This keeps ADB device keys, emulator state,
Gradle configuration and caches consistent with host tools. SDK and NDK mounts
are read-only; install or update toolchains on the host.

`android-debug` also forwards ADB server and device selection variables and exposes
paths selected by `ADB_VENDOR_KEYS`. With shared networking, host and sandbox
clients can use the same ADB server. Restarting that server affects both clients.
Private networking does not expose a host loopback ADB server.

Preset changes apply to new agent processes. Restart the agent to change its
mounts; an existing process retains its original Android directory.

## SlopWorld development

Use `slopworld-dev` for editing, builds, and tests. It provides read-only user
fonts, Git configuration, Node, Python and Rust tooling, the Playwright browser cache,
and shared compiler caches. Rust access comes through `rust-sccache`, including writable installed
toolchains from `rust-cache`. The project directory supplies write access for
source and build outputs.

`slopworld-debug` depends on `slopworld-dev` and adds installation and live debugging:
writable host installation directories, desktop services,
Docker, host terminals, and the daemon root credential. Select it only when those
host-control capabilities are needed. The base preset does not grant them;
other selected presets and the implicit global preset still contribute access.

## Tool configuration

The `dotnet` preset mounts user-installed SDKs and tools under `~/.dotnet`
read-only. It sets `DOTNET_CLI_HOME` to `/tmp/slopworld-dotnet-cli`, backed by
persistent private session state, so CLI writes do not change the host installation.
Selected NuGet configuration and plugin mounts are also available read-only beneath
that CLI home. With `nuget-cache`, its package and download paths use the shared
host caches there as well; without it, NuGet caches remain private to the session.

The `kube` preset mounts `~/.kube` and each existing file listed in the daemon's
`KUBECONFIG` read-only. Configuration references to credentials or executables
outside mounted paths require additional mounts.

Preset mounts beneath `/tmp`, including X11 sockets, remain available when the
agent enables persistent `/tmp`. Private preset copies still take precedence.

## SSH agents {#ssh-agents}

Select `ssh` for SSH configuration and known hosts. Add `ssh-agent` to expose the
socket named by the daemon's `SSH_AUTH_SOCK`, or `1password` when your SSH config
selects `~/.1password/agent.sock`.

An explicit `IdentityAgent` in `~/.ssh/config` overrides `SSH_AUTH_SOCK`.
Selecting `ssh-agent` does not change that configuration or make the 1Password
socket available when `SSH_AUTH_SOCK` points to another agent. Use `ssh -G HOST`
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

## Environment

Bubblewrap (`bwrap`) starts with `--clearenv`.
The daemon forwards `PATH`, `LANG`, `USER`, `LOGNAME`, and `SHELL`, plus all `LC_*` variables.
It sets `TERM` and `COLORTERM` explicitly.
Preset `env` forwards named variables from the daemon.
Preset `setenv` values override forwarded variables.
The daemon then sets `SHELL` to the agent's configured shell.

Default presets do not forward configuration-root variables such as `CODEX_HOME`.
The Codex preset sets `CODEX_SQLITE_HOME` to keep its thread index private.
