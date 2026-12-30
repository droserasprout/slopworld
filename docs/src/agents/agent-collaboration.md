# Agent collaboration

Agents work together through tasks. A task is an assignment with a status and a report at
the end. You or an agent can send one to an existing agent, or start a worker for it: a new
agent that exists for that one task.

## Worker delegation

To start a worker yourself, right-click a project and choose **Spawn worker**, as in the
[Quickstart](../getting-started/quickstart.md#spawn-a-worker-from-the-template). You need a
[template](configuring-agents.md#templates) to make it from.

An agent can start workers too, unless **Spawn workers** under **Edit agent > Permissions**
is **Deny**. Tell it what to delegate. It uses the same commands as you do:

```sh
slopctl template list --project repo
slopctl worker spawn --project repo --template review "Review the README and report unclear setup steps. Do not edit files."
```

It may use any template, except shell ones such as `bash`, which cannot be workers.

The command prints a task ID. `slopctl task wait ID` waits for the result, and **Task:
Open** in the command palette shows it to you.

Workers that change files should get their own
[worktree](../workspace/project-worktrees.md#create-and-use-a-worktree).

With the Claude Code or Codex `briefing` feature on, the worker starts with your task and
the project's instructions, and its last message becomes the result. That also holds if you
steer it in the terminal. If it asks a question, answer with a follow-up and wait on the
same task ID for the new answer. A one-shot worker does not ask: it makes a choice and tells
you what it assumed.

Once the task has ended, chatting with the worker does not change the answer. If you
interrupt a turn, or it ends with an API error, the task stays open. `slopctl task wait`
then ends with [exit status 3](../reference/slopctl.md#waiting). If background work wakes
Claude later, that turn can still give the result, so you can wait again.

Claude can pause while it waits for background work. If it then stays idle for ten minutes,
its last message becomes the answer. Codex does not wake up when a command ends. A Codex
worker that ends its turn while its commands still run is therefore asked once to wait for
them if the result needs their output.

Other workers and agents receiving delegated tasks use `slopctl task accept` and
[report explicitly](../reference/slopctl.md#task-commands). You can
[edit their briefing](../customization/settings.md#instructions).

[Workers and templates](../reference/slopctl.md#workers-and-templates) covers cleanup,
one-shot workers and retries.

### Follow-ups

`slopctl task followup --id ID "Check the tests"` sends a message to the agent that has the
task, as soon as it is ready for one. A follow-up can
[reopen](../reference/slopctl.md#task-commands) a task that is `done` or `failed`. It does
not work for canceled tasks, stopped workers or shell workers.

### Parent-worker access

**Edit agent > Permissions** decides what an agent may do to others. Changes apply as soon
as you save, also to running agents.

| Permission | Choices | Default |
| --- | --- | --- |
| [Board access](../workspace/board.md#work-with-an-agent) | Off, Read, Write, Admin | Write |
| Visible boards | Project, All | Project |
| Send follow-ups, cancel tasks | Deny, Own workers, Project, All | Project |
| Type in terminals; start, stop, restart; delete agents | Deny, Own workers, Project, All | Project |
| Spawn workers | Deny, Project, All | Project |
| Manage worktrees: create, rename, remove, run checks | Deny, Project, All | Project |
| Land worktrees, which moves the main branch; needs Manage worktrees | Deny, Project, All | Project |
| [Manage flows](../workspace/flows.md#permissions): write, change, start, cancel | Deny, Project, All | Project |

**Own workers** are those the agent started itself, not their workers in turn. **Project**
is the agent's own project, and **All** every project. Neither includes host shells.

An agent that types in another agent's terminal can do whatever that agent can, whatever its
own sandbox. Choose **Deny** or **Own workers** where agents of a project should not control
each other, and **All** only for an agent you trust with every project.

Every agent can read its own terminal, tasks and its workers' diagnostics, and list the
project's worktrees. No agent can delete itself or add an outside checkout as a worktree.

A worker gets the stricter of its parent's and its template's permissions, and never the one
to land. So it can start workers of its own only if its template allows that too. Set
**Spawn workers** to **Deny** in a template whose workers should not. Editing the worker
later does not change the parent.

In another project a worker gets only what its parent may do there: a parent's **Project**
permissions end at its own project, so of these the worker keeps only control of its own
workers.

## Task mailboxes

To hand a task to an agent that already runs:

```sh
slopctl task delegate AGENT "description"
```

The task waits in the agent's mailbox and does not interrupt it. Send a follow-up if you
want it noticed now. The sender needs the **Send follow-ups** permission for that agent.

Only the recipient can update a task. Canceling a task does not stop the agent's process. A
task keeps all its updates until it is removed, and `slopctl task show ID` prints them. More
rules are under [Task commands](../reference/slopctl.md#task-commands), and the API can
handle tasks [in batches](../reference/api.md#task-batch-operations).

To plan work that is not a task yet, use the [Board](../workspace/board.md).

## Structured results

A task can ask for its result in named fields, so that a script or another agent can use it
without reading prose:

```sh
slopctl worker spawn --project repo --template review --result verdict='approve|changes' --result notes=text \
  "Review the worktree for SW-43."
```

The worker then finishes with
`slopctl task finish --field verdict=changes --field notes="..." "Reviewed"`.

A field is `text`, `int`, `bool` or a list of choices. The daemon refuses to finish the task
if a field is missing, unknown or of the wrong kind. [Flows](../workspace/flows.md) use the
same fields.

## Ask the user

An agent that needs your decision asks with `slopctl decision ask` and waits for the answer.
The question appears in your [Inbox](../workspace/inbox.md#agents-asking).

## Credentials and connectivity

Every agent gets a token of its own when it starts, in `SLOPD_TOKEN`, with the daemon's
address in `SLOPD_URL`. The token says who the agent is, and the agent's current permissions
say what it may do. Host shells and administration use the root token instead, which can do
everything. An agent with [SlopWorld control](../sandbox/security.md#slopworld-control) can
do nearly everything with its own token.

An agent's token survives a daemon restart. It is revoked when the agent stops, exits or is
removed. Stop an agent before you rename it. Tokens are stored in `<DATA>/credentials.toml`.

An agent with `none` as its [network](configuring-agents.md#network) cannot reach the
daemon. For what a token protects, see the [Security model](../sandbox/security.md).
