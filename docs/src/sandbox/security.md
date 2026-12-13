# Security model

SlopWorld provides more isolation than running agents directly on your desktop,
but does not guarantee security. Back up writable projects and mounted data;
see [Backup and recovery](../maintenance/backup-and-recovery.md).

## What isolation provides

The sandbox guards against agent mistakes, not against an agent that deliberately
works to escape. Run agents you do not trust in a virtual machine.

Agents see the whole host and can write anywhere your account can, except:

- Hidden paths, which look empty: SSH and GnuPG keys, password stores and
  keyrings, credential files, cloud and forge tokens, other agents' state, browser
  profiles, other projects, and the user runtime directory with its session bus.
- Protected paths, which are read-only: shell startup files, `~/.config`,
  `~/.local/bin`, and user services and desktop entries.
- The daemon's configuration, records and every agent's private state, which no
  preset or project setting can expose.

A secret stored anywhere else is visible. Add its path to a preset's `hide` list
or to the project's [hidden paths](../workspace/project-mounts.md#hidden-paths).
Rules resolve when the agent starts: a hidden path created later stays visible
until the agent restarts. See [Global preset and composition](sandbox-presets.md#global-preset-and-composition).

Each agent has its own process namespace, so it cannot read other agents' tokens
from `/proc`. Hiding the session bus keeps agents from asking systemd or the
secret service to run commands outside the sandbox; the Desktop services switch
exposes it deliberately.

Network mode determines whether an agent has no access, private outbound access,
or the host network. Only private mode uses `pasta`. See
[Network and DNS](sandbox-presets.md#network) for configuration.

## What can reach host data

Your home directory and project directories, including `.git`, are writable.
Agents can commit, branch and rewrite history, or delete files by mistake.
Protect paths with read-only rows where appropriate, and keep backups.

The files that make your own Git run code are read-only in every sandbox: the
repository's `hooks/` directory, its `config` and `config.worktree`, and for linked
worktrees the `.git` pointer file and each worktree's `commondir`. Otherwise a hook or
config entry an agent wrote would run outside the sandbox the next time you use Git in
that checkout. Agents therefore cannot install hooks (`pre-commit install`) or run
`git config --local`, `git remote add` or `git push -u`; do those from a host shell.
SlopWorld creates an empty `hooks/` directory when a repository has none, and refuses
to launch when one of these paths is a symbolic link. When Git on the host rewrites
`config`, the running agent can write it again until it restarts. Hooks configured
with `core.hooksPath` to a directory inside the checkout stay writable, as do nested
repositories and submodules.

Shared credentials are writable host files when the selected preset includes the
mount and the source exists. Refreshes and in-place writes reach other sandboxes
using that file. See [Credential mounts](sandbox-presets.md#credentials).
Usage polling reads host credentials separately; see [Usage polling](../agents/usage.md#usage-polling).

Shared credential mountpoints cannot be unlinked from inside the sandbox.
Recursive deletion of their parent directory can still remove neighboring private
files before failing at a mountpoint. Restart does not reseed an existing private
copy. Repair the missing files or [reset the agent's private state](../agents/configuring-agents.md#private-state).

Presets and switches can expose host capabilities. The SlopWorld control switch
exposes the root token in non-worker sessions through a read-only endpoint bind, and
slopd's tmux server, which can run commands on the host and type into every pane;
read-only access does not restrict credential use. Workers never get either, whether
the switch reaches them through defaults or a template preset asks for them; they
receive scoped credentials instead. Escape warnings do not enumerate every secret
exposure.

The cgroup tree under `/sys/fs/cgroup` is read-only in every sandbox, so an agent can
read its resource usage but cannot kill, freeze or re-limit slopd, the tmux server or
other agents through cgroup control files.

## Daemon API authority

Root authorization controls host sessions and configuration. Agent credentials
identify callers; their current saved permissions authorize actions; see [Agent collaboration](../agents/agent-collaboration.md).
`[daemon].token` must be nonempty and contain more than whitespace. Startup and
settings updates reject blank tokens. First startup generates and saves a secure
token when `config.toml` does not exist. Existing files must supply a token.

## Limits

Agent sandboxes have no general seccomp policy or per-agent disk quota.
[Resource limits](../agents/configuring-agents.md) apply only when configured and
do not create an isolation boundary. See [Sandbox presets](sandbox-presets.md)
for access rules, environment, and special access.
