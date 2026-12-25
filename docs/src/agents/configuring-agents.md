# Configuring agents

An agent is a CLI, such as Claude Code or Codex, that SlopWorld starts in a project with
settings you choose: which command, which sandbox, which network.

<a id="project-assignment"></a>

## Agent settings

Choose **New > Agent**, then a template or **Custom…**. Pick the
[project](../workspace/configuring-projects.md), which provides the working directory and
[mounts](../workspace/project-mounts.md), and a [command
preset](../workspace/command-presets.md) for your CLI. When you save a new agent or a
duplicate, it starts and its terminal opens. If it cannot start, it is still saved, and its
terminal has buttons to edit it and to start it again.

If you override the command line, keep the preset selected. It tells the sandbox which
configuration the CLI needs. To add options only, use **Arguments**: `--model "my model"`
adds two arguments.

The remaining settings have defaults that work. The ones you are most likely to change are
the [network](#network), the switches on the **Sandbox** tab that give access to things like
[SSH or containers](../sandbox/sandbox-presets.md#global-preset-and-composition), and the
[permissions](agent-collaboration.md#parent-worker-access) for working with other agents.

## Preview and restart

The **Preview** tab shows exactly what the agent will get at its next start. A running agent
keeps its old settings, so restart it after you save changes to its command, sandbox,
network, limits or mounts.

**Auto-resume last conversation** continues the last conversation when a new process starts.
It works for Codex, Claude and Pi if they have a saved one. Other CLIs start fresh.

## Templates

A template saves an agent's settings for reuse. Choose **Save as template** in an agent's
editor, or create one in the Library. Your templates appear under **New > Agent**, and
[workers](agent-collaboration.md#worker-delegation) are always made from one.

- Changing a template does not change agents already made from it.
- Presets are different: agents refer to them by name and read them at every start. An agent
  does not start if one of its presets is gone.
- A template does not contain project mounts, labels, credentials or private state.
- A setting left at **Session default** is off for temporary storage, autostart and
  auto-resume. The default network is `private`, with the daemon's DNS resolver. A blank
  limit means no limit.

## Network {#network}

Set **Network** in the agent editor, then restart the agent.

- `private` is the default. The agent reaches the internet, but no services on the host's
  `127.0.0.1` except the daemon.
- `host` shares the host's network, including those services.
- `none` cuts the agent off completely. It cannot use `slopctl` either, so it cannot report
  on tasks.

For DNS and the details, see [Network and DNS](../sandbox/sandbox-presets.md#network).

## Workers {#workers}

A worker takes its sandbox switches and profile from its template, not from the agent that
started it. See [Parent-worker access](agent-collaboration.md#parent-worker-access). You can
cap how many run at once in [Settings](../customization/settings.md#workers).
