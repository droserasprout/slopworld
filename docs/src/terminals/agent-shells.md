# Agent shells

Use an agent shell to run commands with an agent's sandbox settings. For commands
outside the sandbox, use a [host shell](host-shells.md).

## Open a sandbox shell

In the **Agents** sidebar, right-click an agent and choose **Shell**.
The shell inherits the agent's sandbox presets, network mode, DNS, resource limits,
persistent `/tmp` setting, and project/worktree mounts. It has its own private
copies and, when enabled, its own persistent `/tmp`; it does not share the agent's
private state. The shell is temporary: stopping it or exiting removes its private
state, including persistent `/tmp`.
See [Input and panes](terminal-interface.md) for terminal controls.

## Choose the agent's tool shell

**Settings > Commands > Defaults > Agent shell** chooses the shell advertised to
tools inside sandboxed agent sessions through the `SHELL` environment variable.
It defaults to `bash`. Restart the agent after changing it.

This setting is separate from the **User shell** default used by shell errands.
It does not change host panes, shell errands, or explicit tool-call shell overrides.
See [Command presets](../workspace/command-presets.md) for managing available commands.

## Shell configuration

Agents see your host dotfiles. While the **Startup files** switch under
**Settings > Sandbox** is off, the startup files that `protect-startup` lists are
read-only: shell rc files such as `~/.bashrc` and `~/.config/fish`, session and
window manager startup, and Git and tmux configuration. The rest of `~/.config`
and other data files stay writable. fish's universal variables
(`~/.config/fish/fish_variables`) stay writable, so fish needs no extra setup.

While the **Secrets and tokens** switch is off, shell history files read as empty
and cannot be written, so agent shells keep no history across sessions. See
[Sandbox presets](../sandbox/sandbox-presets.md#global-preset-and-composition).
