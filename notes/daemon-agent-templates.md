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
preset edit reaches every agent at its next start. Unknown names reject the launch;
`presets::RETIRED_SANDBOX` lists removed built-ins that resolve to nothing instead,
and a pre-features `app/variant` command name resolves to its app (`Table::app`).
Identity, credentials, runtime state, and project context are excluded; the destination
supplies mounts. Older template files embedding definitions still load: the command
table keeps its name, `sandbox_presets` is ignored. Older agent files' `command_snapshot`
and `sandbox_snapshots` are dropped on the next write. See [presets](daemon-presets.md).

Daemon-assigned versions reject stale edit/delete requests. Create/duplicate require
an absent destination; deletion leaves instances intact. The committed index selects
one generation directory. Without an index the catalog is empty, including after an
interrupted first save; loading never scans direct files. A save keeps the committed
and previous generations, for readers of the old index, and removes older ones.

See [API](../docs/src/reference/api.md#agent-templates), [worker visibility](daemon-workers.md),
[client editors](ui-agent-templates.md), and
[Configuring agents](../docs/src/agents/configuring-agents.md).

Initial Library Prompt names are portable settings; worker creation clears them.
Content is resolved at process startup after auto-resume, rather than snapshotted.
