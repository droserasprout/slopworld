# Daemon agent templates

A template is a portable set of launch settings. `agent_templates/` owns definitions and
storage, and `application::AgentTemplates` owns the catalog and its changes. Launches
receive a read-only handle to the accepted catalog. See the [client
editors](ui-agent-templates.md) and [Configuring
agents](../docs/src/agents/configuring-agents.md).

- Creating an agent copies the settings once and keeps no link to the template. Identity,
  credentials, runtime state and project context are excluded; the destination supplies the
  mounts.
- Command and sandbox [presets](daemon-presets.md) are copied by name only. Every launch
  resolves them against the live catalog, so a preset edit reaches each agent at its next
  start.
- Access switches and the app profile are portable. A worker's switches come from its
  template, never from the agent that spawned it.
- Initial Library Prompt names are portable too, but creating a worker clears them. Their
  content is resolved after auto-resume and is never stored.
- Without a committed index the catalog is empty. Loading never scans the files directly, so
  an interrupted first save stays invisible.
