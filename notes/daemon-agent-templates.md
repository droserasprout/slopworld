# Daemon agent templates

A template is a portable set of launch settings. `agent_templates/` owns definitions and
storage. `application::AgentTemplates` owns catalog loading, serialized changes, and
persistence that survives a cancelled request. Launches receive a read-only handle to the
accepted catalog, so a committed edit appears through it and a failed save stays invisible.

See the [API](../docs/src/reference/api.md#agent-templates), [client
editors](ui-agent-templates.md) and [Configuring
agents](../docs/src/agents/configuring-agents.md).

## What a template carries

Creating an agent copies the settings once and keeps no link to the template or to a source
agent. Identity, credentials, runtime state and project context are excluded; the
destination supplies the mounts.

A template names its command and sandbox [presets](daemon-presets.md) and copies no
definition. Every launch resolves the names against the live catalog
(`config/resolution.rs`), so a preset edit reaches each agent at its next start. An unknown
name rejects the launch.

Access switches (`allow`) and the app profile are portable, so they reach agents and workers
made from the template, and templates captured from an agent. A worker's switches come from
its template, never from the agent that spawned it.

Initial Library Prompt names are portable too, but creating a worker clears them. Their
content is resolved at process startup, after auto-resume, and is never stored.

## Storage

Versions assigned by the daemon reject stale edits and deletes. Create and duplicate require
that the destination does not exist. Deleting a template leaves its agents alone.

The committed index selects one generation directory. Without an index the catalog is empty,
including after an interrupted first save, and loading never scans the files directly. A
save keeps the previous generation for readers of the old index and removes older ones.
