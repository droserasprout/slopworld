# Configuring agents

Projects provide the workspace and shared mounts. Agents choose commands and
runtime settings; templates supply initial agent settings. See
[Settings](../customization/settings.md#applying-changes) for save and restart behavior.

## Project assignment

Choose a project when adding an agent. Create the project first if needed; see
[Project setup](../workspace/configuring-projects.md#project-setup). The project supplies the
working directory and shared mounts. Configure access on the project's
[Access tab](../workspace/project-mounts.md).

## Agent settings

Open **+ > Agent** to create an agent, or open an existing agent's settings to edit it.
Each agent belongs to a project and names a command preset. The command preset
identifies the software so the sandbox can mount its configuration paths.

Keep a command preset selected when overriding its command line so the agent
retains the preset's sandbox dependencies. A raw command without a preset receives
no CLI-specific configuration.

Use **Arguments** in the agent or template editor to extend the command without replacing it.
For example, `args = '--model "my model"'` adds two arguments to the preset command.
Templates copy these arguments into both agents and workers. Blank arguments leave the command unchanged.

See [Command presets](../workspace/command-presets.md),
and [Agent shells](../terminals/agent-shells.md). [Sandbox presets](../sandbox/sandbox-presets.md#network)
explains network, DNS, sandbox additions, and resource limits.

## Templates

Open **+ > Agent** and select a template or **Custom**. Edit the copied settings as
needed. To create a template from an agent, select **Save as template**; this uses
saved settings, not unsaved changes.

Templates appear in Library. Click one to edit it, or use
**+ > Library > Agent template** to create one. Right-click to duplicate or delete.
A new agent copies the template's settings once; later template edits do not change it.
Templates and agents name their command and sandbox presets, and every start uses
the presets as they are then, including the implicit
[global preset](../sandbox/sandbox-presets.md#global-preset-and-composition).
A name that matches no preset fails the start. Templates do not store project mounts,
labels, credentials, or private-state identities.

Templates store the **Access** switches and the app profile like agents do, and an
agent created from a template starts with them, and so does a worker spawned from it.

**Session default** leaves persistent temporary storage, autostart, and auto-resume
unspecified; new agents default to `false`. Omitted network and DNS use `private`
and the daemon's current resolver. Blank limits mean no cap; set limits to positive
whole numbers. **Daemon default** uses the daemon's default command;
**Custom command** specifies a command line.

For per-agent delegation and worker templates, see
[Worker settings](../customization/settings.md) and [Agent collaboration](agent-collaboration.md).

## Preview and restart

The Preview tab shows settings and project mounts for the next start.
Save your changes, then restart the agent to apply command, sandbox, network,
DNS, limit, or mount changes.

**Auto-resume last conversation** applies only to a fresh process. A daemon restart
that adopts an existing terminal does not submit the resume command again. Codex, Claude,
and Pi resume only when their private state contains a nonempty transcript. Other commands
start fresh. If resume times out, the daemon dismisses the picker and logs a warning.

## Private state

See [Session lifecycle](session-lifecycle.md) for restart, reset, and deletion
behavior, and [Backup and recovery](../maintenance/backup-and-recovery.md) for restoring trash.

## Network {#network}

Choose network and DNS in the agent editor. See
[Network and DNS](../sandbox/sandbox-presets.md#network) for modes and resolver behavior.

## Workers {#workers}

Configure delegation and allowed templates in **Edit agent > Permissions**, or save
those choices in a template. Delegation is disabled by default. The global
[Worker settings](../customization/settings.md#workers) customize the initial prompt.
Workers use the same agent settings and need daemon API access for tasks.
A worker's **Access** switches and profile come from the template it is spawned from, not from the agent that spawned it.
