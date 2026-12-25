# Sandboxing

Every agent runs in a [Bubblewrap](https://github.com/containers/bubblewrap) sandbox. It
sees your real system, so compilers, caches and local tools work as usual, but some things
are hidden or read-only.

By default, an agent:

- can read and write its project;
- can use the rest of the host as your user can;
- cannot see your SSH and GPG keys, tokens, password stores, browser profiles or other
  projects;
- cannot change your shell and desktop startup files;
- can reach the internet, but not services on the host's `127.0.0.1`.

This protects you from accidents. It does not stop an agent that tries to get out. Read the
[Security model](security.md) before you give an agent something you do not trust.

## Configure access

| To change | Go to |
| --- | --- |
| Which paths agents in a project see | The project's [Access](../workspace/project-mounts.md) tab |
| One agent's network, limits, and access to things like SSH, containers or the desktop | The [agent editor](../agents/configuring-agents.md) |
| The lists of hidden and read-only paths, for all agents | [Sandbox presets](sandbox-presets.md) |

## Preview and apply

The agent editor's **Preview** tab shows what the agent will get at its next start. A
running sandbox does not change, so save and then restart the agent.

## Inspect a launch

```sh
slopctl sandbox inspect AGENT
```

This prints what the daemon set up at the last start: the command, mounts, environment and
network, without secrets. It also works for an agent that failed to start. It shows the
plan, not proof of what the running process can do. See
[Diagnostics](../reference/slopctl.md#diagnostics).
