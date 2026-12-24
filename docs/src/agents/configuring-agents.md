# Configuring agents

## Project assignment

Pick a project when adding an agent ([setup](../workspace/configuring-projects.md#project-setup));
it supplies the working directory and [mounts](../workspace/project-mounts.md).
Save and restart rules: [Settings](../customization/settings.md#applying-changes).

## Agent settings

Create an agent with **New > Agent**, from a template or **Custom…**. Its [command preset](../workspace/command-presets.md)
tells the sandbox which configuration to mount: keep it selected when overriding the
command line. **Arguments** extends the command: `args = '--model "my model"'` adds two
arguments. See [Sandbox presets](../sandbox/sandbox-presets.md#network) for network
and limits.

## Templates

A new agent copies the template picked in **New > Agent**. **Save as template** copies an agent's
saved settings. Library lists templates; **New > Library item or preset > Agent template** adds one.

- An agent copies its template once, with **Access** switches and app profile.
- Presets are named and resolved at each start, with the
  [global preset](../sandbox/sandbox-presets.md#global-preset-and-composition); an
  unknown name fails the start.
- Templates omit project mounts, labels, credentials and private-state identities.
- **Session default** leaves temporary storage, autostart and auto-resume to new
  agents' `false`. Omitted network is `private`, omitted DNS the daemon's resolver.
  Blank limits mean no cap.

## Preview and restart

Preview shows the next start. Restart after saving to apply command, sandbox, network,
DNS, limit or mount changes.

**Auto-resume last conversation** acts on a fresh process only, not an adopted one.
Codex, Claude and Pi resume when they have a saved transcript; others start fresh. A
resume that times out is dismissed and logged.

## Network {#network}

Set **Network** in the agent editor, then restart the agent. `private`, the default,
reaches the internet but not services on the host's `127.0.0.1`, except the daemon.
Choose `host` for those, or `none` to cut the agent off, from the SlopWorld API too.
Details and DNS: [Network and DNS](../sandbox/sandbox-presets.md#network).

## Workers {#workers}

Workers take **Access** switches and profile from their template, not their parent.
See [Parent-worker access](agent-collaboration.md#parent-worker-access) and
[Worker settings](../customization/settings.md#workers).
