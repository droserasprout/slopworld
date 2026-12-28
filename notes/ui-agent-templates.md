# Agent templates

`web/src/views/agents/` owns the catalog and the editor shared by agents and templates. The
daemon owns persistence, instantiation and effective previews ([daemon
templates](daemon-agent-templates.md)). [Configuring
agents](../docs/src/agents/configuring-agents.md) documents editing.

- Capturing a template uses the agent's saved configuration, not the unsaved fields of the
  editor. A worker cannot be captured.
- The effective preview is invalidated by a change to the draft, the catalog or the
  connection. Catalog replies carry a revision that rejects stale ones; there is no push for
  templates.

The editor of a worker also shows its relationship access, through a separate root-only
endpoint. A worker's launch settings and name are read-only there.
