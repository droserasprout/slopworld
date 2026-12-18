# Security model

The sandbox prevents mistakes, such as deleting the wrong files or copying a token
into a transcript. A malicious or prompt-injected agent can escape it: run untrusted
agents in a VM or on a machine you can wipe, and [keep backups](../maintenance/backup-and-recovery.md).

## What isolation provides

Agents can write anywhere your account can, except:

- Hidden paths, which look empty: SSH and GnuPG keys, password stores, keyrings,
  credential files, shell histories, cloud and forge tokens, other agents' state,
  browser profiles, other projects, and the user runtime directory with the session bus.
- `protect-startup` paths, read-only while the **Startup files** switch is off; see
  the [switch table](sandbox-presets.md#global-preset-and-composition). `~/bin`,
  `~/.local/bin` and the rest of `~/.config` stay writable, so a script there can
  shadow a host command.
- The daemon's configuration and data directory, which nothing can expose.

Hide any other secret with a preset's `hide` list or the project's
[hidden paths](../workspace/project-mounts.md#hidden-paths). Rules resolve at start.

Single-file rules (`~/.gitconfig`, `~/.claude.json`) lapse when the host replaces
the file by rename, as `git config --global`, many editors and Claude Code do: agents
then see the new host file writable, or keep an old profile or shared copy.
`slopctl sandbox inspect NAME` marks these `lapsed`; restart the agent.

Agents get their own process namespace, so they cannot read other agents' tokens
in `/proc`, and `/sys/fs/cgroup` is read-only. The session bus is hidden unless
Desktop services is on, so agents cannot ask systemd to run host commands.

## What can reach host data

- Home and project directories, including `.git` hooks and config.
- [Shared credentials](sandbox-presets.md#credentials): writes reach every sandbox
  using them. Deleting a parent directory recursively can remove private files next
  to them; repair them or [reset private state](../agents/session-lifecycle.md#private-state-and-recovery).
- SlopWorld control: the root token and slopd's tmux server, which can run host
  commands and type into any pane. Workers never get these; they get scoped
  credentials. Other host-control switches still let a worker run host commands
  and read the root token.

Warnings do not list every secret exposure. [Usage polling](../agents/usage.md#usage-polling)
reads host credentials outside the sandbox.

## Daemon API authority

The root token (`daemon.token`, see [Settings file](../reference/config.md)) controls
host sessions and configuration. Agent credentials are authorized by their saved
permissions; see [Agent collaboration](../agents/agent-collaboration.md).

## Limits

No seccomp policy or per-agent disk quota. [Resource limits](../agents/configuring-agents.md)
are not an isolation boundary.
