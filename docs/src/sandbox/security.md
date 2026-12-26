# Security model

The sandbox prevents mistakes, such as an agent deleting the wrong files or copying a token
into a transcript. It does not contain a malicious agent, or one that was talked into
something by text it read. Run agents you do not trust in a VM or on a machine you can wipe,
and [keep backups](../maintenance/backup-and-recovery.md).

## What isolation provides

An agent can write anywhere your account can, except:

- Hidden paths, which look empty. These are SSH and GnuPG keys, password stores, keyrings,
  credential files, shell histories, cloud and Git hosting tokens, browser profiles, other
  projects, the state of other agents, and the directory with your session bus.
- Startup files such as `~/.bashrc`, which are read-only unless you turn on the **Startup
  files** switch. The [switch table](sandbox-presets.md#global-preset-and-composition) lists
  them.
- The daemon's configuration and data, which no setting can expose.

An agent cannot see other agents' processes or their tokens. It also cannot reach your
session bus to start programs on the host, unless you turn on **Desktop services**.

## What it does not protect

- **Secrets it does not know about.** Add them to the project's [hidden
  paths](../workspace/project-mounts.md#hidden-paths) or to a preset.
- **Your home and projects.** This includes `.git` hooks and most of `~/.config`.
- **Programs you run later.** `~/bin` and `~/.local/bin` are writable, so an agent can put a
  script there that runs instead of a host command.
- **Shared logins.** Agents on one [profile](sandbox-presets.md#credentials) write to the
  same credential files. If an agent deletes the directory around them, repair the files or
  [reset its private state](../agents/session-lifecycle.md#private-state-and-recovery).
- **Anything behind a switch marked Host control.** Those switches let an agent run commands
  on the host, and so read the daemon's root token. This applies to workers too, except for
  [SlopWorld control](#slopworld-control), which workers never get.

[Warnings](sandbox-presets.md#access-warnings) on switches help, but they do not list every
way a secret can leak.

### Files that get replaced

Protection of a single file, such as `~/.gitconfig` or `~/.claude.json`, ends when a program
on the host replaces the file instead of writing into it. `git config --global`, Claude Code
and many editors do that. The agent may then write to the new file, or keep working with an
old copy. `slopctl sandbox inspect NAME` marks such files `lapsed`. Restart the agent to fix
it.

## Daemon API authority

The root token, `daemon.token` in the [settings file](../reference/config.md), controls
everything, including shells on the host. Agents get tokens limited by their
[permissions](../agents/agent-collaboration.md#parent-worker-access).

### SlopWorld control {#slopworld-control}

The **SlopWorld control** switch lets an agent run SlopWorld as you do, with its own token:
every agent and host terminal, projects, templates, settings, files and Git, whatever its
permissions say. `slopctl` in the agent then works as it does in your shell. The switch
applies at once, without a restart. The agent's changes carry its name, and its access ends
when you turn the switch off or remove the agent.

Some things stay yours:

- answering questions in the [Inbox](../workspace/inbox.md)
- approving flows
- pairing browsers and signing them out
- changing the root token

The switch does not hand over the root token, but it does not guard it either: the agent can
run commands on the host, and those can read it. Change the token if you think an agent did.
Agents, templates and settings it created stay after you turn the switch off.

Any agent that may type into this agent's terminal can use its access. By default that is
every agent of the project. For those you trust less, lower **Type in terminals** in their
[permissions](../agents/agent-collaboration.md).

Workers never get SlopWorld control, whatever their template or the default for all agents
says.

### Provider logins

The daemon itself reads provider logins outside the sandbox if you turn on [usage
polling](../agents/usage.md#usage-polling).

## Limits

There is no system call filter and no disk quota per agent. [Resource
limits](sandbox-presets.md#resource-limits) keep a runaway build in check but are not a
security boundary.
