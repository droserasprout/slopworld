# Sandboxing

SlopWorld runs agents in Linux sandboxes built by the daemon, `slopd`.
Bubblewrap (`bwrap`) creates isolated namespaces and binds the whole host into
them, writable as far as your own permissions allow. Access rules then hide
paths (keys, tokens, browser profiles, other projects), make others read-only
(listed shell, session and Git startup files), and expose narrower paths again
where a tool needs them. Toolchains and local services work without extra setup.
The sandbox keeps agents from damaging your computer by mistake; it is not a
barrier against an agent that tries to escape. See the [Security model](security.md).

An agent's [network mode](sandbox-presets.md#network) gives it no network, a
private network where `pasta` supplies outbound access and DNS, or the host network.

Before starting an agent, the daemon builds a launch plan containing its command,
environment, mounts, network setup, and optional resource limits. It runs the
resulting command in tmux, which provides the agent's terminal. When resource
limits are configured, a systemd user scope wraps the launch so they apply to the
process tree. The daemon saves a sanitized version of the plan for inspection.

## Configure access

The launch plan combines settings from three places:

- [Project access](../workspace/project-mounts.md) hides paths for one project,
  protects or exposes others, mounts folders elsewhere, and shares caches.
- [Agent settings](../agents/configuring-agents.md) choose the command, network
  mode, DNS, and resource limits.
- [Sandbox presets](sandbox-presets.md) hold the default hidden and protected
  paths, and add environment variables, private configuration copies, shared
  credentials, and optional host capabilities.

Writable project files and shared credentials remain host data, and some presets
expose capabilities beyond the sandbox. Read the [Security model](security.md)
when deciding which access to grant.

## Preview and apply

The agent editor's **Preview** tab shows the resolved rules, project mounts,
network mode and presets for the next start. Editing settings does not rebuild a
running sandbox: save, then restart the agent. See
[Preview and apply](../agents/configuring-agents.md#preview-and-restart).

## Inspect a launch

After a launch attempt, inspect the agent by name:

```sh
slopctl sandbox inspect AGENT
```

The saved plan shows the command, mounts, environment, and network setup the daemon
prepared. It survives process exit and daemon restart, so it also helps diagnose a
failed launch, but it does not prove the running process enforces it. See
[Diagnostics](../reference/slopctl.md#diagnostics) for the output.
