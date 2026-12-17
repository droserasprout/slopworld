# Agent collaboration

Tasks carry assignments and reports between agents. Workers are agents spawned
for an assignment. Each agent's saved permissions control its CLI and API access;
host sessions need the root token.

## Worker delegation

Start with a working agent in a project, as in [Quickstart](../getting-started/quickstart.md).
This example creates a persistent worker so you can inspect its terminal afterward.

### Prerequisites

1. Save a working agent as a template using **Save as template**, or create one
   in Library. See [Configuration and templates](configuring-agents.md#templates).
2. If an agent will spawn workers, enable delegation and choose allowed templates
   in **Edit agent > Permissions**. The host can use any catalog template;
   scoped agents can use only allowed templates in their own project. Templates
   that run a shell (`bash`, `zsh` and the like) cannot spawn workers, because a shell
   cannot follow the task flow.

### Assignment and reporting

1. In a host shell, list templates, then spawn a worker. Replace `repo` and
   `review` with your project and template names:

   ```sh
   slopctl template list --project repo
   slopctl worker spawn --project repo --template review "Review the README and report unclear setup steps. Do not edit files."
   ```

2. Keep the returned task ID. Choose **Task: Open** in the command palette to read its dialogue,
   or run `slopctl task wait ID` to wait for its final result.
3. The worker reads and accepts the task, reports progress, and finishes or fails
   it using the [task commands](../reference/slopctl.md#task-commands). Its task ID is in
   `$SLOPWORLD_TASK_ID`. Claude Code and Codex workers with the `briefing` app feature
   receive the [agent briefing](../reference/slopctl.md#agent-briefing) automatically,
   including after compaction. The initial worker prompt under **Settings > Agents > Workers**
   starts the worker and asks other apps to run `slopctl prime`; it is separate from the
   prompt used when creating an agent.
4. Read the final report. For tasks that change files, follow
   [Git](../workspace/review-changes.md). Use a
   [new worktree](../workspace/project-worktrees.md#create-and-use-a-worktree) when the worker
   should edit an independent checkout.

### Parent-worker access

Open **Edit agent > Permissions** to set current authority. Changes take effect when
Save succeeds, including for existing workers and open connections. Templates provide
initial permissions for new agents.

Sending follow-ups, canceling tasks, typing in terminals, starting, stopping or
restarting agents, and deleting agents each take Deny, Own workers, or Project agents.
Managing worktrees takes Deny or Project worktrees. Own workers means direct children
bound to the parent's stable identity; Project agents excludes host terminals.
Follow-ups and cancellation default to Own workers; the rest default to Deny.

Parents can always read their workers' diagnostics, and agents keep access to their own
terminal and task updates. Deletion cannot target the caller itself. Worktree management
covers creation, rename, and removal; registering an external checkout is root-only, and
listing stays available within the agent's project.

Worker spawning, allowed templates, and recursive spawning are separate controls below
the permissions. Delegation is disabled by default. New workers receive the stricter
permissions and delegation settings of their parent and template. Editing a worker
changes what that worker can do, not what its parent can do.

An agent with **Send follow-ups** permission for the recipient can send
`slopctl task followup --id ID "Check the tests"` to a running interactive worker or
an existing agent assigned a mailbox task. The daemon waits for the recipient to be
ready, then submits the message. When the task is not the one the recipient was launched
with, the message ends with a line naming the task ID. A follow-up can reopen a `done` or
`failed` task; see [Task commands](../reference/slopctl.md#task-commands) for who reopens
it and what the worker then sees. Follow-ups are rejected for canceled tasks, stopped
workers, and shell workers. Use a new worker when the process has exited.

### Cleanup and retries

A persistent worker remains available after its process exits. Remove it when
inspection is complete; remove any worktree separately. `--one-shot` instead
removes the worker session on exit. If a worker stops before finishing its task,
read the failure and create a new task to retry. See
[Worker lifecycle](../reference/slopctl.md#workers-and-templates).

## Task mailboxes

For shared project planning, use the [Board](../workspace/board.md).
To delegate to an existing agent, run `slopctl task delegate AGENT "description"`.
Mailbox arrival does not wake the recipient: to deliver at once to a running
interactive agent, send `slopctl task followup --id ID "Read and accept this task"`.

Agents can report to `host`, the user at the keyboard; only the root token can send
as `host`. Sending a task to another agent needs **Send follow-ups** permission for it.
Terminal permissions and task participation are separate. See
[Using slopctl](../reference/slopctl.md) for task commands, statuses, and lifecycle.

Sender and recipient share a task. Only the recipient can update an uncanceled task,
and it can cancel the task while it is queued or accepted. Agents with **Cancel tasks**
permission can cancel unfinished tasks addressed to recipients within that scope
without being a participant. The root token can cancel any unfinished task through
task details, the API, or `slopctl task cancel ID`. Cancellation does not stop the
process. The sender removes a finished, failed, or canceled task; root can also remove
unfinished tasks.

Task details and `slopctl task show ID` keep the original assignment and every
later update in order, with sender, status, and time, across daemon restarts.
Removing or pruning a task also removes its history. For batch cancellation and
removal failures, see [Task batch operations](../reference/api.md#task-batch-operations).

## Credentials and connectivity

Every newly launched agent receives `SLOPD_URL` and `SLOPD_TOKEN`. The token identifies
that agent; its current saved policy determines access to other agents. There are no
manually issued session grants or `ro`/`rw` token scopes. Host terminals and
administrative configuration remain root-only.

Credentials survive daemon restarts while the same process and stable identity
survive. Stop, exit, failed launch, removal, or identity replacement revokes
credentials; a fresh launch receives a new token. A running agent cannot be renamed,
because its process keeps the old name and token; stop it first. Credentials are stored
privately in `<DATA>/credentials.toml`.

Agents need network reachability to the daemon API, which `network = "none"` prevents.
See [Network configuration](configuring-agents.md#network) and the
[Security model](../sandbox/security.md).
