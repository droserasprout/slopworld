# Agent shells

An agent shell runs in the same kind of sandbox as an agent. Use it to see what the agent
sees, or to try a command under its restrictions. For a shell without a sandbox, open a
[host shell](host-shells.md).

## Open a sandbox shell

Right-click an agent and choose **Shell**. The shell has the agent's sandbox presets,
network, limits and mounts. It does not share the agent's private files or its `/tmp`: it
gets its own, which are deleted when the shell ends.

## Choose the agent's tool shell

Agents run their commands in a shell too. Set which one under
**Settings > Commands > Defaults > Agent shell**; the default is `bash`. Restart an agent to
apply it. An agent can still ask for another shell in a single command. The setting does not
affect your own shells.

## Shell configuration

Agents see your shell's configuration files but cannot change them, except for fish's
`~/.config/fish/fish_variables`. The **Startup files** switch makes them writable.

Your shell history looks empty to them and cannot be written, unless you turn on **Secrets
and tokens**. Both switches are described in [Sandbox
presets](../sandbox/sandbox-presets.md#global-preset-and-composition).
