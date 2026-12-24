# Session lifecycle

## Lifecycle actions

| Action | Process | Configuration and files |
| --- | --- | --- |
| Close the client | Keeps running; see [On exit](../customization/settings.md#on-exit). | Kept. |
| Restart the daemon | tmux sessions survive and are adopted. | Kept. |
| Stop | Ends. | Agent stays Down with its private state. |
| Resume | Starts a stopped Codex, Claude or Pi agent in its last conversation. | Needs saved history; auto-resume setting unchanged. |
| Restart | Fresh process with saved settings. | Kept. |
| Reboot the host | Ends. | Agents start again per autostart. |
| Reset private state | Stops the agent. | Private state goes to trash. |
| Remove | Must be stopped first. | Private state goes to trash; project files stay. |

**Start**, **Stop**, **Resume** and **Remove** are in an agent row's context menu.
**Agent: Restart** and **Agent: Reset private state** are in the command palette; the
agent editor also has **Reset private state**. From a shell, run
`slopctl agent restart NAME`. Resume is also **R** and in the command palette; workers and
host shells have no Resume. With **Start with the daemon** ticked in its editor, an agent
starts when the daemon does; one you stop stays stopped until then. See also
[auto-resume](configuring-agents.md#preview-and-restart) and
[Applying changes](../customization/settings.md#applying-changes).

## Private state and recovery

Private state lives outside the project checkout; resetting it does not undo project
edits. Agent trash is kept at least 14 days; restore with
[Backup and recovery](../maintenance/backup-and-recovery.md).

## Other session types

- [Host shells](../terminals/host-shells.md) stay after Stop; Remove or `exit` deletes them.
- [Library errands](../workspace/library.md) are temporary: no autostart or
  auto-resume, and their private state is removed.
- [Workers](../reference/slopctl.md#workers-and-templates) stay stopped unless
  `--one-shot`; a one-shot worker is stopped and removed 10 seconds after its task ends.
  A worker's exit or stop fails its unfinished task. Worktrees outlive them.
- Containers: [Sidecar lifecycle](../installation/sidecar.md#lifecycle).
