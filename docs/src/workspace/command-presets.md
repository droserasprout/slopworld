# Command presets

A command preset tells SlopWorld how to run a CLI in the sandbox: which command to start,
where the CLI keeps its configuration, and which environment it needs. There are presets for
Claude Code, Codex, OpenCode and pi. They are listed in **Settings > Commands > Apps**.

<a id="agent-clis"></a>

## Choose a command

You pick a preset when you create an [agent](../agents/configuring-agents.md). Set the one
to use by default under **Settings > Commands > Defaults**, along with the shell you use and
the [shell agents use](../terminals/agent-shells.md#choose-the-agents-tool-shell).

An agent can also run a plain command without a preset. It is still sandboxed, but it does
not get the CLI's configuration.

## Custom presets

To add a CLI, or to replace a supplied preset, put a TOML file in
`~/.config/slopworld/app_presets/`. A preset with the name of a supplied one replaces it.
`kind` is required and is either `agent` or `shell`. [App
features](../sandbox/sandbox-presets.md#app-features) has an example.

<a id="shell-configuration"></a>
<a id="agent-shell"></a>
<a id="android-tools"></a>

## Sandbox access

If the CLI needs host files or tools that are hidden, add a [sandbox
preset](../sandbox/sandbox-presets.md). For your shell's dotfiles, see [Shell
configuration](../terminals/agent-shells.md#shell-configuration).

<a id="related-workflows"></a>
<a id="usage-polling"></a>
<a id="library-items-and-errands"></a>
<a id="host-terminals"></a>
<a id="host-shells"></a>
