# Session lifecycle

`session/lifecycle/` owns start, stop, adoption and reconciliation. `session/sessions.rs`
supplies live facts, and `application/session_edits.rs` coordinates configured edits and the
recovery of private state. Automatic and manual resume are in
[auto-resume](agent-auto-resume.md).

## Creating, renaming and removing

- Creating an agent and restoring an archived one reserve the name first, across saved
  agents, saved host shells, live temporary sessions and surviving tmux panes. Only then do
  records change or archived state move.
- Validate the complete candidate before changing a tmux identity. Hold the guards through
  commit, rollback, publication and cleanup, even after the caller has gone.
- A rename keeps durable identity. If persistence fails, the tmux name is restored. If that
  also fails, both errors are reported and the session needs manual recovery.
- Deleting an agent is refused while its pane runs. A retained dead pane does not block it.
- `session/role.rs` owns retention. Snapshot the role and its inputs before I/O.

## Autostart

Only the daemon's startup pass autostarts agents and saved shells. Reconciliation after an
edit never starts a missing pane, because nothing records whether the user stopped it. A
path that must start something, such as adding an autostart agent, starts it explicitly.

## Adoption

Adoption reads tmux metadata, not saved agent records. It resolves one typed identity and
uses it for creation, repair and conflict checks.

- Worker metadata wins over a stale host identity.
- Agent panes record their state ID, so a host shell or another agent is never mistaken for
  a configured agent of the same name. A pane without the marker is adopted by name.
- A failed query of worker options is not absent metadata. It keeps the pane for a retry and
  stops the checked reconciliation, before startup decides which worker tasks were lost.
- Worker metadata that was read but is incomplete is rejected by [worker
  recovery](daemon-workers.md#recovery). Other malformed metadata leaves the pane untouched
  for inspection.
- Temporary sessions that are not workers publish identity, project and worktree metadata
  before launch.
- Retire an incompatible process first. If that fails, the identities stay separate.

## Delivering input

Waiting for readiness happens outside session admission. Admission then rechecks the run and
readiness, and queues the complete sequence under the operation guard.

Identity, terminal input and persistence have separate boundaries, so unrelated lifecycle
work does not block root input. See [stores](daemon-config-stores.md),
[capture](daemon-terminal-capture.md) and [redeploy](daemon-redeploy.md).
