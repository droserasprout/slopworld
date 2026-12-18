# Agent shells

An agent shell runs commands with an agent's sandbox settings; a
[host shell](host-shells.md) runs them outside.

## Open a sandbox shell

Right-click an agent in **Agents** and choose **Shell**. The shell gets the agent's
presets, network, DNS, limits, persistent `/tmp` setting and mounts, but its own
private copies and `/tmp`, removed when the shell stops or exits.

## Choose the agent's tool shell

**Settings > Commands > Defaults > Agent shell** (default `bash`) sets `SHELL` for
tools inside sandboxed agents; restart the agent to apply. Host panes, shell errands
(which use **User shell**) and explicit tool-call overrides ignore it.

## Shell configuration

Agents see your host dotfiles. With **Startup files** off, shell rc files are
read-only, except fish's `~/.config/fish/fish_variables`. With **Secrets and tokens**
off, shell histories read as empty and cannot be written. See
[Sandbox presets](../sandbox/sandbox-presets.md#global-preset-and-composition).
