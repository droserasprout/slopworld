# Daemon agent templates

`application::AgentTemplates` owns catalog loading, mutation serialization, and
cancellation-safe persistence/publication. Launches receive a read-only accepted
catalog handle: committed edits appear through it and failed saves stay invisible.
Application coordinates capture/instantiation and guarded draft registration;
`agent_templates/` owns portable definitions and storage.
Clients use APIs; locations belong to [configuration stores](daemon-config-stores.md).

Templates copy launch settings once, with no source agent/project relationship, and
name their command and sandbox presets; no definition is copied. Every launch resolves
names against the live catalog (`config/resolution.rs`, `sandbox::presets_for`), so a
preset edit reaches every agent at its next start. Unknown names reject the launch.
Identity, credentials, runtime state, and project context are excluded; the destination
supplies mounts. See [presets](daemon-presets.md).

Daemon-assigned versions reject stale edit/delete requests. Create/duplicate require
an absent destination; deletion leaves instances intact. The committed index selects
one generation directory. Without an index the catalog is empty, including after an
interrupted first save; loading never scans direct files. A save keeps the committed
and previous generations, for readers of the old index, and removes older ones.

See [API](../docs/src/reference/api.md#agent-templates), [worker visibility](daemon-workers.md),
[client editors](ui-agent-templates.md), and
[Configuring agents](../docs/src/agents/configuring-agents.md).

Access switches (`allow`) and the app profile are portable settings and reach agents
made from a template, its workers and captures. A worker's switches come from its
template, never from the agent that spawned it.

Initial Library Prompt names are portable settings; worker creation clears them.
Content is resolved at process startup after auto-resume, rather than snapshotted.
