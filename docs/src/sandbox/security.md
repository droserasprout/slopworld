# Security model

The sandbox guards against accidents and mistakes: an agent that deletes the wrong
files, overwrites a config, or copies a token into its transcript. It does not
protect against a malicious agent, or one steered by a prompt injection, that
works to escape on purpose. Such an agent can get around the sandbox. Run agents
and inputs you do not trust in a virtual machine or on a machine you can wipe.

Back up writable projects and mounted data; see
[Backup and recovery](../maintenance/backup-and-recovery.md).

## What isolation provides

Agents see the whole host and can write anywhere your account can, except:

- Hidden paths, which look empty: SSH and GnuPG keys, password stores and
  keyrings, credential files, shell histories, cloud and forge tokens, other
  agents' state, browser profiles, other projects, and the user runtime directory
  with its session bus.
- Protected paths, which are read-only while the **Startup files** switch is off:
  the startup files `protect-startup` lists, such as shell rc files, autostart
  entries, user services and desktop entries, window manager configs, and Git and
  tmux configuration. Only the listed paths are protected. The rest of `~/.config`
  stays writable, and so do `~/bin` and `~/.local/bin`, where scripts are expected.
  A script an agent puts there can shadow a host command on your `PATH`. See the
  [switch table](sandbox-presets.md#global-preset-and-composition).
- The daemon's configuration and its whole data directory (records, the board
  database and every agent's private state), which no preset or project setting
  can expose.

A secret stored anywhere else is visible. Add its path to a preset's `hide` list
or to the project's [hidden paths](../workspace/project-mounts.md#hidden-paths).
Rules resolve when the agent starts: a hidden path created later stays visible
until the agent restarts. See [Global preset and composition](sandbox-presets.md#global-preset-and-composition).

A rule on a single file (`~/.gitconfig`, `~/.bashrc`, `~/.git-credentials`) and a
profile or shared file (`~/.claude.json`) hold only until the host replaces that
file. `git config --global`, many editors and Claude Code save by writing a new
file and renaming it over the old one. When the file under a rule is replaced,
running agents see the host file as it is, writable; when the source of a
profile or shared file is replaced, they keep reading the old copy. Directory
rules are not affected. `slopctl sandbox inspect
NAME` lists such files as `lapsed`; restart the agent to apply its rules again.

Each agent has its own process namespace, so it cannot read other agents' tokens
from `/proc`. Hiding the session bus keeps agents from asking systemd or the
secret service to run commands outside the sandbox; the Desktop services switch
exposes it deliberately.

Network mode determines whether an agent has no access, private outbound access,
or the host network. Only private mode uses `pasta`. See
[Network and DNS](sandbox-presets.md#network) for configuration.

## What can reach host data

Your home directory and project directories, including `.git`, are writable.
Agents can change Git configuration and install hooks, or delete files by mistake.
Protect paths with read-only rows where appropriate, and keep backups.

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
read-only access does not restrict credential use. Workers never get either of these
two, whether the switch reaches them through defaults or a template preset asks for
them; they receive scoped credentials instead. Other host-control switches, such as
Desktop services or Containers, still let a worker run commands on the host, and from
there read the root token. Escape warnings do not enumerate every secret exposure.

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
