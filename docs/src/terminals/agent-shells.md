# Agent shells

An agent shell runs commands with an agent's sandbox settings. For commands
outside the sandbox, use a [host shell](host-shells.md).

## Open a sandbox shell

In the **Agents** sidebar, right-click an agent and choose **Shell**.
The shell inherits the agent's sandbox presets, network mode, DNS, resource limits,
persistent `/tmp` setting, and project/worktree mounts, but not its private state:
it gets its own private copies and, when enabled, its own persistent `/tmp`.
Stopping or exiting the shell removes that state.

## Choose the agent's tool shell

**Settings > Commands > Defaults > Agent shell** sets the `SHELL` environment
variable that tools inside sandboxed agent sessions see. It defaults to `bash`.
Restart the agent after changing it. It does not change host panes, shell errands
(which use the **User shell** default), or explicit tool-call shell overrides.

## Shell configuration

Agents see your host dotfiles. While the **Startup files** switch under
**Settings > Sandbox** is off, the startup files that `protect-startup` lists are
read-only: shell rc files such as `~/.bashrc` and `~/.config/fish`, session and
window manager startup, and Git and tmux configuration. The rest of `~/.config`
and other data files stay writable, as does fish's `~/.config/fish/fish_variables`.

While the **Secrets and tokens** switch is off, shell history files read as empty
and cannot be written, so agent shells keep no history across sessions. See
[Sandbox presets](../sandbox/sandbox-presets.md#global-preset-and-composition).
