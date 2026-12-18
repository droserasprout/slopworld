# Command presets

A command preset names an installed CLI and its configuration paths, initial state
and environment. Manage presets in **Settings > Commands > Apps**.

<a id="agent-clis"></a>

## Choose a command

**Settings > Commands > Defaults** sets the **Agent**, **Agent shell** and **User
shell** defaults; see [agent shells](../terminals/agent-shells.md#choose-the-agents-tool-shell).
An [agent](../agents/configuring-agents.md) with a raw `cmd` and no preset is still
sandboxed but gets no CLI-specific configuration.

## Custom presets

Definitions in `~/.config/slopworld/app_presets/` ([overrides](../reference/paths.md))
replace supplied apps of the same name. The required `kind` is `agent` or `shell`,
choosing the Settings list it appears in.

<a id="shell-configuration"></a>
<a id="agent-shell"></a>
<a id="android-tools"></a>

## Sandbox access

[Sandbox presets](../sandbox/sandbox-presets.md) control which host files and tools a
command reaches; host dotfiles are in
[Shell configuration](../terminals/agent-shells.md#shell-configuration).

<a id="related-workflows"></a>
<a id="usage-polling"></a>
<a id="library-items-and-errands"></a>
<a id="host-terminals"></a>
<a id="host-shells"></a>
