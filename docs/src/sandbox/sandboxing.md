# Sandboxing

The daemon runs each agent in a Bubblewrap (`bwrap`) sandbox that binds the whole
host, writable as far as your account allows. Access rules hide some paths (keys,
tokens, browser profiles, other projects), make others read-only, and expose narrower
paths again where a tool needs them, so toolchains and local services work unchanged.
The sandbox prevents accidents, not deliberate escapes; see the [Security model](security.md).

The daemon builds a launch plan (command, environment, mounts, [network mode](sandbox-presets.md#network),
resource limits) and runs it in tmux. Resource limits wrap the launch in a systemd user scope.

## Configure access

- [Project access](../workspace/project-mounts.md): hidden, protected and exposed
  paths, extra mounts and shared caches for one project.
- [Agent settings](../agents/configuring-agents.md): command, network mode, DNS,
  resource limits.
- [Sandbox presets](sandbox-presets.md): default hidden and protected paths,
  environment, private copies, shared credentials, host capabilities.

## Preview and apply

The agent editor's **Preview** tab shows the rules for the next start. A running
sandbox is not rebuilt: save, then restart the agent. See
[Preview and restart](../agents/configuring-agents.md#preview-and-restart).

## Inspect a launch

```sh
slopctl sandbox inspect AGENT
```

This prints the sanitized plan the daemon saved: command, mounts, environment and
network. It survives process exit and daemon restart, so it helps diagnose a failed
launch, but it does not prove the running process enforces it. See
[Diagnostics](../reference/slopctl.md#diagnostics).
