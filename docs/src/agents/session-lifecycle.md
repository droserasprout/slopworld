# Session lifecycle

Agents and shells run in tmux on the daemon's machine, not in the client. You can close the
browser, lose the connection or restart the daemon, and they keep running.

## Lifecycle actions

| What happens | The process | Settings and files |
| --- | --- | --- |
| You close the client | Keeps running. | Kept. |
| The daemon restarts | Keeps running, and the daemon picks it up again. | Kept. |
| The host reboots | Ends. The agent starts again if it is set to. | Kept. |
| **Stop** | Ends. | Kept. |
| **Restart** | Starts again with the saved settings. | Kept. |
| **Resume** | Starts a stopped Codex, Claude or Pi agent in its last conversation. | Kept. |
| **Reset private state** | Ends. | The agent's private state goes to the trash. |
| **Remove** | You have to stop it first. | Private state goes to the trash. Project files stay. |

Right-click an agent for **Start**, **Stop**, **Resume** and **Remove**. **Agent: Restart**
and **Agent: Reset private state** are in the command palette. From a shell, use
`slopctl agent restart NAME`.

To start an agent whenever the daemon starts, tick **Start with the daemon** in its editor.
To continue its conversation then, turn on
[auto-resume](configuring-agents.md#preview-and-restart). **Resume** works without it, but
not for workers and host shells.

## Private state and recovery

Private state is what the CLI saves for one agent, such as its conversations. It is kept
outside the project, so resetting it does not undo the agent's changes to your code.

Private state stays in the trash for at least 14 days, and you can [restore
it](../maintenance/backup-and-recovery.md#agent-private-state-recovery).

## Other session types

- [Host shells](../terminals/host-shells.md) in a project keep their row after **Stop**.
  **Remove** or `exit` deletes it.
- [Workers](../reference/slopctl.md#workers-and-templates) stay in the list after they stop,
  unless they are one-shot. Those are removed 10 seconds after their task ends. If a worker
  stops before its task is finished, the task fails. Its worktree stays.
- [Library errands](../workspace/library.md) are temporary. They do not start with the
  daemon, and their private state is deleted.
- In a [sidecar](../installation/sidecar.md#lifecycle), everything ends when the container
  restarts.
