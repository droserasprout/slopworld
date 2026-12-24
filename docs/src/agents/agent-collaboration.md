# Agent collaboration

Tasks carry assignments and reports between agents; workers are agents spawned for
one task. Saved permissions set each agent's access; host sessions use the root token.

## Worker delegation

1. Save an agent with **Save as template**, or create a
   [template](configuring-agents.md#templates) in Library.
2. For an agent that spawns workers, enable delegation and pick allowed templates in
   **Edit agent > Permissions**. Scoped agents use only those, in their own project;
   the host uses any. Shell templates (`bash`, `zsh`) cannot spawn workers.
3. Spawn, and keep the task ID:

   ```sh
   slopctl template list --project repo
   slopctl worker spawn --project repo --template review "Review the README and report unclear setup steps. Do not edit files."
   ```

4. Follow it with **Task: Open** in the command palette, or `slopctl task wait ID`.

The worker's first message tells it to run `slopctl task accept`, which prints the task
and [how to report on it](../reference/slopctl.md#task-commands). Claude Code and Codex
workers with the `briefing` app feature also get the
[agent briefing](../reference/slopctl.md#agent-briefing) at start and after compaction;
others are told to run `slopctl prime`. Its rules are in
[Settings](../customization/settings.md#instructions). For file changes see [Git](../workspace/review-changes.md) and
[worktrees](../workspace/project-worktrees.md#create-and-use-a-worktree). Cleanup,
`--one-shot` and retries: [Workers and templates](../reference/slopctl.md#workers-and-templates).

### Parent-worker access

**Edit agent > Permissions** applies on Save, also to running workers and open
connections. Templates only seed new agents.

| Permission | Scopes | Default |
| --- | --- | --- |
| Send follow-ups, Cancel tasks | Deny, Own workers, Project agents | Own workers |
| Type in terminals; start, stop, restart; delete agents | same | Deny |
| Manage worktrees (create, rename, remove) | Deny, Project worktrees | Deny |
| Land worktrees (moves the base branch; needs Manage worktrees) | Deny, Project worktrees | Deny |

- Own workers are direct children of the parent's stable identity. Project agents
  excludes host terminals.
- Always allowed: reading own workers' diagnostics, own terminal and task updates, and
  listing the project's worktrees. Never: deleting itself, or registering an external
  checkout (root only).
- Spawning, allowed templates and recursive spawning are separate switches, off by
  default. A worker gets the stricter of its parent's and template's settings; editing
  it does not change the parent.

`slopctl task followup --id ID "Check the tests"` reaches a running interactive worker
or an agent with a mailbox task, once it is ready. It can
[reopen](../reference/slopctl.md#task-commands) a `done` or `failed` task. Canceled
tasks, stopped workers and shell workers refuse it.

## Task mailboxes

Plan shared work on the [Board](../workspace/board.md). Hand a task to an existing
agent with `slopctl task delegate AGENT "description"`. Arrival does not wake it; send
a follow-up to deliver at once.

- Sending a task or follow-up needs **Send follow-ups** for the recipient. Only the
  root token sends as `host`, the user.
- Only the recipient updates a task. **Cancel tasks** covers unfinished tasks of
  recipients in scope; cancel never stops the process. Other rules:
  [Task commands](../reference/slopctl.md#task-commands).
- `slopctl task show ID` keeps every update across daemon restarts until the task is
  removed. See [Task batch operations](../reference/api.md#task-batch-operations).

## Structured results

A task can declare the fields its result must carry, so the sender reads values instead
of prose:

```sh
slopctl worker spawn --project repo --template review --result verdict='approve|changes' --result notes=text \
  "Review the worktree for SW-43."
```

The worker finishes with `slopctl task finish --field verdict=changes --field notes="..." "Reviewed"`.
A field is `text`, `int`, `bool` or one of listed choices. The daemon refuses a finish
that misses a declared field, adds an undeclared one or has a value of the wrong kind.
[Flows](../workspace/flows.md) declare the same with `result={...}` and read the fields.

## Ask the user

An agent that needs your decision asks in the [Inbox](../workspace/inbox.md) with
`slopctl decision ask` and waits with `slopctl decision wait`, instead of commenting on
the card and moving it to Blocked. The answer comes back with any comment you wrote.
Questions for another agent are tasks with structured results.

## Credentials and connectivity

Each launch gets `SLOPD_URL` and `SLOPD_TOKEN`, stored in `<DATA>/credentials.toml`.
The token names the agent; its current policy decides access. There are no session
grants or `ro`/`rw` scopes; host terminals and admin settings are root only.

A token survives daemon restarts with its process. Stop, exit, failed launch, removal
or identity replacement revokes it. Stop an agent before renaming it.
`network = "none"` cuts the agent off from the API; see
[Network](configuring-agents.md#network) and [Security](../sandbox/security.md).
