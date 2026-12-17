# Configuring agents

Projects provide the workspace and shared mounts. Agents choose commands and
runtime settings; templates supply initial agent settings. See
[Settings](../customization/settings.md#applying-changes) for save and restart behavior.

## Project assignment

Choose a project when adding an agent; create it first if needed, as in
[Project setup](../workspace/configuring-projects.md#project-setup). The project supplies the
working directory and shared mounts. Configure access on the project's
[Access tab](../workspace/project-mounts.md).

## Agent settings

Open **+ > Agent** to create an agent, or open an existing agent's settings to edit it.
Each agent names a command preset, which identifies the software so the sandbox can
mount its configuration paths. Keep the preset selected when overriding its command
line, so the agent keeps the preset's sandbox dependencies; a raw command without a
preset receives no CLI-specific configuration.

Use **Arguments** in the agent or template editor to extend the command without replacing it.
For example, `args = '--model "my model"'` adds two arguments to the preset command.
Templates copy these arguments into both agents and workers.

See [Command presets](../workspace/command-presets.md) and
[Agent shells](../terminals/agent-shells.md). [Sandbox presets](../sandbox/sandbox-presets.md#network)
explains network, DNS, sandbox additions, and resource limits.

## Templates

Open **+ > Agent** and select a template or **Custom**, then edit the copied settings.
To create a template from an agent, select **Save as template**; this uses saved
settings, not unsaved changes.

Templates appear in Library. Click one to edit it, or use
**+ > Library > Agent template** to create one. Right-click to duplicate or delete.
A new agent copies the template's settings once, including the **Access** switches and
app profile; later template edits do not change it. Templates and agents name their
command and sandbox presets, and every start uses the presets as they are then,
including the implicit [global preset](../sandbox/sandbox-presets.md#global-preset-and-composition).
A name that matches no preset fails the start. Templates do not store project mounts,
labels, credentials, or private-state identities.

In the template editor, **Session default** leaves persistent temporary storage,
autostart, and auto-resume unspecified; new agents default to `false`. Omitted network
and DNS use `private` and the daemon's current resolver. Blank limits mean no cap; set
limits to positive whole numbers. **Daemon default** uses the daemon's default command;
**Custom command** specifies a command line.

## Preview and restart

The Preview tab shows settings and project mounts for the next start.
Save your changes, then restart the agent to apply command, sandbox, network,
DNS, limit, or mount changes.

**Auto-resume last conversation** applies only to a fresh process. A daemon restart
that adopts an existing terminal does not submit the resume command again. Codex, Claude,
and Pi resume only when their private state contains a nonempty transcript. Other commands
start fresh. If resume times out, the daemon dismisses the picker and logs a warning.

## Private state

See [Session lifecycle](session-lifecycle.md#private-state-and-recovery) for restart,
reset, deletion, and restoring trash.

## Network {#network}

Choose network and DNS in the agent editor. See
[Network and DNS](../sandbox/sandbox-presets.md#network) for modes and resolver behavior.

## Workers {#workers}

Workers use the same agent settings, and need daemon API access for tasks. A worker's
**Access** switches and profile come from the template it is spawned from, not from the
agent that spawned it. Delegation and allowed templates are set in
**Edit agent > Permissions** or saved in a template; see
[Agent collaboration](agent-collaboration.md#parent-worker-access). The global
[Worker settings](../customization/settings.md#workers) customize the initial prompt.
