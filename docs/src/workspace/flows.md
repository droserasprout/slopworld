# Flows

A flow is a small program that runs a process for you: rebase a worktree, run the checks,
send a review, ask you, land. It runs when you start it or when something happens in the
workspace. It can wait for agents and for you, and it survives daemon restarts.

**F4** opens Flows. It lists runs by their subject: first those that need you, then the
running ones, then recent ones. Beside them are each project's flows with their mode,
approval and live runs. Select a flow to open its page:

- **Overview**: its steps as a diagram, and its runs.
- **Source** and **Tests**: the flow's two files in the editor.

Right-click a flow, or hold it on a touch screen, to start or try it, change its mode, open
its page or source, [clear its runs](#removing-runs) or [delete it](#deleting-a-flow).

The diagram shows one function at a time, starting with the main one. If that only calls
another function, the diagram opens on the other one. Functions from files the flow loads
are drawn too. Functions that only prepare text or values are left out.

Click a step marked **›** to open the function it calls. Any other step opens its source, in
the loaded file if the step is there. On a phone the diagram is a list of steps.

## Modes

| Mode | What the flow does |
| --- | --- |
| **Off** | Nothing. Live runs carry on. |
| **Dry run** | Reacts to real events and starts, and reads real data. It records the changes it would make without making them. |
| **On** | Runs. |

You cannot turn a flow on, or to Dry run, while it has errors or failing tests. A flow that
an agent wrote or changed stays Off until you [approve](#approval) it.

## Write a flow

A flow is a [Starlark](https://github.com/bazelbuild/starlark) file, `NAME.star`, in a
project. Starlark reads like Python but has no clock, randomness, file access, `while` or
recursion, and every `for` loop is bounded.

Create one with **New flow** in Flows, from a [template](#templates), or with
`slopctl flow apply NAME.star`. The editor checks the text as you type and on Save.

```python
def announce(event: Event):
    # A land usually removes the checkout: use what the event carries, not the worktree.
    if event.worktree:
        notify.host("%s landed %s" % (event.actor, event.worktree.head[:7]))

flow(
    name="Announce lands",
    on=worktree.landed(),
    main=announce,
)
```

`flow(...)` declares the flow once, at the top level:

- `name` and `description` are shown in Flows.
- `on` takes one [trigger](#triggers) or a list of them.
- `inputs` maps names to typed parameters. The start dialog and `slopctl flow start` ask for
  them.
- `key` names the input that identifies a run's subject. See [Keys](#keys).
- `limits` narrows what runs may do. See [Limits and safety](#limits-and-safety).
- `main` is the function a run calls. It gets the inputs, and `event` if it takes one.

### Triggers

| Trigger | Fires when |
| --- | --- |
| `start()` | You, an agent or another flow starts it. |
| `schedule(at="Mon..Fri 09:00")` | A calendar time: days as `*`, `Mon..Fri` or `Mon,Wed,Fri`, and a 24-hour time. `timezone=` names a zone. |
| `schedule(every="1h")` | An interval: `s`, `m`, `h`, `d`, combined like `1h 30m`. |
| `card.created(column=)`, `card.moved(to=, source=)`, `card.assigned(to=)`, `card.labeled(label=)`, `card.commented()` | A board change. |
| `task.sent(to=)`, `task.finished(status=)` | A task is sent or ends. |
| `worktree.created()`, `worktree.removed()`, `worktree.landed()` | A worktree changes. |
| `checks.finished(passed=)` | A check run ends. |

The filters in parentheses are optional. Columns match by role (`backlog`, `ready`,
`in_progress`, `review`, `blocked`, `done`) or by name. If a column has the name of a role
that another column holds, the role wins. A flow does not trigger on its own changes unless
it sets `self_trigger=True`.

### Inputs

Declare an input with `param.worktree()`, `param.agent()`, `param.card()`, `param.string()`,
`param.int()`, `param.boolean()` or `param.choice(["a", "b"])`. All of them take
`description=`, and all but `param.worktree()` and `param.card()` take `default=`.
`param.agent(default="attached")` picks an agent attached to the worktree.

### API by module

Every call that touches the workspace is recorded in the run's journal.

Arguments shown as `name=` must be passed by name: write `card.create(title="Fix it")`, not
`card.create("Fix it")`.

| Module | Calls |
| --- | --- |
| `card` | `get(key)`, `create(title=, column=, description=, labels=, assignee=, link=)`, `update(cards, column=, assignee=, labels=, comment=)`, `comment(cards, text)`, `check_add(card, text)`, `link(cards, target)`, `wait_column(card, column, timeout=)` |
| `task` | `send(to=, text=, link=, result=, wait=, timeout=, on_timeout=)`, `followup(task, text, wait=, timeout=, on_timeout=)`, `get(id)`, `cancel(task)`, `wait_finished(task, timeout=, on_timeout=)`; a task has `.wait(timeout=, on_timeout=)` |
| `worker` | `spawn(template=, task=, worktree=, one_shot=, result=, wait=, timeout=, on_timeout=, name=)`; a worker has `.agent`, `.task`, `.wait(timeout=, on_timeout=)` and `.result(timeout=)` |
| `agent` | `get(name)`, `prompt(agent, text)`, `stop(agent)`, `attached(worktree)` |
| `worktree` | `get(id)`, `create(name=, base=, cards=)`; a worktree has `.name`, `.cards`, `.branch`, `.head`, `.rebase(onto=)`, `.land(expected_head=)` and `.remove()` |
| `checks` | `run(worktree, timeout=)`, with `.passed` and `.summary` |
| `ask` | `host(text=, about=, title=, choices=, items=, comment=, deadline=, default=)`; see [Inbox](inbox.md) |
| `notify` | `host(text, about=)` |
| `host` | `run(command, args, env=, cwd=, timeout=)`, for allowlisted commands only |
| `flows` | `start(name, **inputs)`, a child run with `.wait()` and `.result()` |
| core | `prompt(name, **vars)` renders a Library prompt; `wait_any(of, timeout=)`, `wait_all(of, timeout=, on_timeout=)`, `wait_event`, `sleep`, `fail`, `print`, `choice`, `item`, `limits` |

`wt.land(expected_head=rebase.head)` refuses to land if the worktree's tip moved since that
commit, for example during a review. Without `expected_head` it lands the current tip,
subject to the usual checks.

If a worker's `name=` is taken, it gets a number (`hunter`, `hunter-2`), so a flow can run
again while an earlier worker remains. Without a name, a worker is called after the flow and
the template, as in `feature-implementer`.

With `wait=True`, `task.send` and `worker.spawn` block until the task has ended. A task is
done when its work passes the project's [finish gate](../reference/slopctl.md#finish-gate).
If the checks fail, the agent first gets the failures to fix, as often as the gate's retries
allow. A task that ends in any other way returns with `ok` false: it failed, it was
cancelled, or its checks still fail after the retries.

A Claude or Codex worker can end its turn with a question, or give up. Its last message
still counts as the result, so `ok` can be true in both cases. When a decision depends on
the result, declare `result={"verdict": ["approve", "changes"]}` and check the verdict.

A `Task` has `id`, `status`, `sender`, `recipient`, `note`, `fields`, `ok` and `error`. When
`ok` is true, `error` is empty. Otherwise it is one line with the reason:

- `failed: NOTE`, with the worker's note. If the finish gate failed the task, the note is
  the gate's reason, as in `failed: Checks did not run: ...`.
- `cancelled`
- `checks failed after N attempts`
- `gate skipped: REASON`
- `not finished: STATUS`
- `timeout after D`; see [Timeouts](#timeouts).
- `task gone`, when the task was removed before the call read it.

A recorded gate verdict is final, even if the project's checks change afterwards.

`result=` asks for a **structured result**. In `result={"verdict": ["approve", "changes"],
"notes": "text"}`, each field is `"text"`, `"int"`, `"bool"` or a list of choices. The
recipient finishes with `slopctl task finish --field verdict=approve --field notes=...`, and
the daemon refuses a finish that does not match. `worker.result()` returns the fields.

An expected failure is a value to check, not an error:

- A rebase conflict is `rebase.ok == False`.
- Failed checks are `c.passed == False`.
- A refused land is `land.ok == False`.
- A task that did not pass is `t.ok == False`, with the reason in `t.error`.

A timeout does fail the run, unless the call says otherwise; see [Timeouts](#timeouts).

Durations are strings: `"30m"`, `"8h"`, `"7d"`.

#### Timeouts

A timeout fails the run. With `on_timeout="return"`, a wait on tasks returns instead, and the
flow decides what to do:

```python
def main():
    w = worker.spawn(template="reviewer", task="Review the branch")
    t = w.wait(timeout="1h", on_timeout="return")
    if not t.ok:
        print(t.error)  # "timeout after 1h", or why the task did not pass
        task.cancel(t)
```

- The task comes back with `ok` false and `error` `timeout after D`, where D is the given
  timeout. It stays open: the worker goes on until it finishes or the flow cancels the task.
- `wait_all` returns every member in order. Those that finished keep their results; an
  unfinished run has the status `running`.
- `task.send`, `task.followup` and `worker.spawn` take it for their own wait, with
  `wait=True`.
- `wait_any`, `.result()`, and waits on single runs, cards, checks and events do not take it.

#### Asking with items

`ask.host(items=[...])` adds rows to the question, each with a checkbox and, usually, a text
field. Build a row with `item(key, label, description, checked, input)`:

- `description` is empty by default.
- `checked` says whether the row starts ticked. The default is `True`.
- `input` is `"none"` for no text field, `"optional"` (the default) or `"required"`. A
  required row needs text only while it is ticked.

An ask has at most 200 rows, and their keys must be unique. A label has at most 200
characters and a description 2000.

The user still answers with a choice, and the rows come back whichever one it is.
`Answer.items` lists every row in the order asked, each an `ItemAnswer` with `key`,
`checked` and `text`:

```python
def main():
    a = ask.host(
        text="These branches look merged. Remove them?",
        choices={"go": "Remove ticked", "skip": "Keep all"},
        items=[item(b, b, "merged 3 weeks ago") for b in ["old-ui", "spike-x"]],
    )
    if a.choice == "go":
        for row in a.items:
            if row.checked:
                print("remove", row.key, row.text)
```

When a deadline's default answers, and in a dry run, every row comes back as it was asked,
without text.

### Types and checks

Type annotations are optional. The daemon checks every save in stages, and the editor and
`slopctl flow check` show the same diagnostics:

1. **Syntax**.
2. **Lint**: unused names, unreachable code, missing returns.
3. **Types** against the API, so a misspelled attribute fails before any side effect.
4. **Workspace**: unknown agent templates, agents, columns and Library prompts; a wait
   without a timeout; an `ask.host` without choices, or with choices and its own
   `comment=`, which belongs on a `choice(label, comment=)`; an explicit start without
   `key`; `host.run` without `limits(host_commands=)`.
5. **Tests**.

Diagnostics never block saving. Errors block turning a flow on.

### Tests

Tests live beside the flow in `NAME_test.star`, on the **Tests** tab of its page. Each
`test_*` function runs the flow against a script, a list of call results used in order, and
touches nothing real. Tests run when you save and with **Run tests**.

```python
WT = fake.worktree(name="flows", cards=[fake.card(key="SW-1")])

def test_rebase_conflict_sends_a_fix():
    r = run_flow(
        inputs={"worktree": WT, "agent": fake.agent(name="slop-1")},
        script=[
            expect("worktree.rebase", ok=False, error="conflict in a.ts"),
            expect("task.send", ok=True),
            # ...
        ],
    )
    assert_eq(r.calls[:2], ["worktree.rebase", "task.send"])
```

- `fake.worktree`, `fake.card`, `fake.agent` and `fake.task` build typed values.
- `expect(CALL, ...)` gives the result fields of the next call. `expect_error(CALL, TEXT)`
  makes the call raise.
- A timeout is `expect_error("task.wait", "timeout after 1h")`. With `on_timeout="return"`
  the call gets the open task instead:

  ```python
  expect("task.wait", fake.task(ok=False, status="working", error="timeout after 1h"))
  ```

- `answer(CHOICE, comment=, items=)` answers an `ask.host`. `items` maps row keys to `True`
  (ticked), `False` (cleared), `"text"` (ticked with that text) or `[ticked, "text"]`. Rows
  it does not name keep their defaults.
- `run_flow(inputs=, script=, event=)` returns `status`, `value`, `error`, `calls`, `args`
  and `log`. The status is `done`, `failed`, `waiting` when the script ran out, or
  `diverged` when a call differs from the script.
- `assert_eq(a, b, msg=)` and `assert_true(x, msg=)` check them.

A run also diverges on an answer the Inbox would refuse: a key the ask has no row for, a
ticked required row without text, or text on a row that takes none.

### Dry run

**Try** runs the saved flow once without side effects. Fill in its inputs as for **Start**.
You can also pick a recorded event to replay as the trigger, but the event does not fill in
the inputs.

Reads are real. Writes return placeholders, and waiting on a placeholder ends at once. The
transcript lists every call the flow would make. `slopctl flow dry-run NAME` does the same.

## Start a flow

**Start** on a flow's page opens a dialog with its inputs. For an agent, it lists the ones
attached to the worktree first. For a worktree, it can also create one: enter a name and a
base revision, or leave both empty. Without a name the worktree is called after the flow:
`bughunt`, then `bughunt-2`. From a shell:

```sh
slopctl flow start deliver --worktree sandbox-docs
```

When an agent starts a flow, the `agent` input defaults to that agent. Flows with event or
schedule triggers start on their own while they are On or in Dry run.

## Runs

A run is one execution. Its status is **running**, **waiting**, **needs you**,
**uncertain**, **done**, **failed** or **cancelled**. A flow's page lists its runs, and the
diagram marks the step each live run is on. A run keeps the version of the flow it started
on: editing the flow does not change it. Runs still on an earlier version are listed beside
the diagram instead of marked on it. Cancel and start again to use the new version.

A failed run raises an [Inbox alert](inbox.md#alerts).

The run page shows:

- what it does now: the call it waits on and until when, or the decision it asks you for,
  which you can answer there;
- the timeline of calls, newest first, a line for each. Select one for its arguments,
  result and links to tasks, agents, worktrees, cards and decisions;
- the diagram with the path the run took, and the source of the version it started on;
- its inputs and its log (`print` output).

The **⋯** menu acts on the run:

- **Cancel run** withdraws the decisions of a live run and cancels the open tasks it sent
  and the checks it started. Agents, worktrees and tasks it created stay.
- **Send fixes to** picks the agent that gets the run's fix tasks from now on.
- [**Remove run**](#removing-runs) replaces these once the run has ended.

Right-click a run in a list, or hold it on a touch screen, for the same actions and to open
the run or, in Flows, its flow.

### Removing runs

Ended runs stay until you remove them:

- **Remove run** in the menu of an ended run removes that one.
- **Clear** beside **Recent** removes every done and cancelled run of the list, including
  those behind **Show older**. In Flows that covers all flows, on a flow's page only that
  one. **Clear done and cancelled runs** in a flow's menu does the same for that flow.

Clearing leaves failed runs. Remove each from its own menu.

A list holds the newest 500 runs, live and failed ones included. If clearing reveals older
done or cancelled runs, choose **Clear** again.

Removing a run deletes its timeline, log and inputs for good. The tasks, worktrees, agents
and runs it created stay, and so do its answered decisions. Links to the run then say that
there is no such run. Its starts and workers still count towards the
[limits](#limits-and-safety).

You cannot remove a run that is still cleaning up, or one started by a run that is still
live. A notice says why. Agents cannot remove runs.

### Waits

A wait checks the current state, so waiting for a task that has already finished ends at
once. A waiting run uses no memory: it stays on disk until the task, check, decision, card
move or event arrives. Every wait has a timeout. `wait_any` and `wait_all` wait on several
tasks, workers or runs at once.

### Uncertain calls

Each call runs at most once. If the daemon stops in the middle of a call, the run cannot
know whether the call took effect, and becomes **uncertain**. You then decide, on the run's
page or in the Inbox:

- **Retry the call** runs it again.
- **Skip it** records it as not done and goes on.
- **Cancel the run** ends the run.

Reads and board edits retry on their own.

## Keys

`key="worktree"` allows one live run per worktree. A second start for the same worktree is
refused and names the live run.

## Limits and safety

`limits(...)` narrows a flow's runs:

| Limit | Meaning |
| --- | --- |
| `host_commands=[...]` | Commands `host.run` may execute. |
| `workers_per_day`, `live_workers` | Workers the flow may spawn per day and at once. |
| `runs_per_minute`, `live_runs` | Starts per minute and live runs at once (20 by default). |
| `wall_time` | How long a run may live (7 days by default). |
| `board` | Board access: `"off"`, `"read"` or `"write"`; full by default. Any other value gives none. |

Some limits always apply. The daemon stops a chain of runs that start each other through
their changes at depth 5, caps a run at 1000 calls and bounds the work of each evaluation.
Flow code runs in a separate process with memory and time limits.

`host.run` runs a program outside the sandbox, by exact name and without a shell. Values
reach it only as arguments and environment variables. It refuses variables that make a
shell, an interpreter or Git run other code, such as `PATH`, `HOME`, `BASH*`, `PYTHON*` and
`GIT_*`.

Anyone with board access can write card text. Treat it as untrusted when a flow puts it in a
prompt or a command.

## Permissions

A flow belongs to its project, whoever wrote it. A run acts as `flow:NAME#RUN` with full
permissions in that project, unless the flow's `limits()` narrow them: `board=` lowers its
board access, and `host.run` may run only the programs that `host_commands=` lists, none by
default.

A run can read its own tasks and the project's. Its name appears in board activity, as the
sender of its tasks and as the parent of its workers, and the agent list shows those workers
under it.

**Edit agent > Permissions > Manage flows** says which flows an agent may write, change,
start and cancel: none with **Deny**, every flow of its project with **Project** (the
default), and those of every project with **All**.

A flow can do more than the agent that wrote it. Read it before you approve it, starting
with its `limits()`.

### Approval

A flow you write needs no approval, unless it loads a file with an agent's changes that you
have not approved. The flow turns Off and awaits your approval when:

- an agent changes the flow or a file it loads;
- you save it with a load of such an unapproved file.

To approve it, read the flow and select **Approve** beside its source, or run
`slopctl flow approve NAME --hash HASH` with the `review` hash that `slopctl flow show`
prints. You approve the version you saw together with every file it loads. If any of them
changed since you read it, nothing is approved. Until then only you may dry-run the flow.

If the flow or a file it loads cannot be parsed, SlopWorld does not know what else it loads.
It then refuses the approval and names the file to fix. When an approval in the Inbox is
refused, a notice says why.

A flow can also be held while it stays On, even if you approved it before: it starts no runs
while a file it loads awaits your approval. It shows as awaiting approval, and starts runs
again as soon as you approve it.

An agent can turn on, or to Dry run, only a flow you approved. For any other, the Inbox asks
you and names the version's review hash. **Approve** approves that version and applies the
mode the agent asked for. **Reject** leaves the flow as it was. The question is withdrawn if
the flow or a file it loads changes.

## Deleting a flow

**Delete flow** in a flow's menu in Flows deletes the flow and its tests. This cannot be
undone. Cancel its live runs first. Flows that load its file stop working. Its past runs
stay in the list until you [remove them](#removing-runs), and a page with an unsaved draft
of the flow stays open.

## Templates

Templates are built-in flows that you copy into a project. The copy is yours to edit, and
later changes to the template do not reach it. Use **New from template** in Flows, or:

```sh
slopctl flow templates
slopctl flow new deliver --template deliver --project slopworld
```

### Deliver

Deliver takes a worktree from finished work to landed. Before turning it on:

- create an agent template named `claude-reviewer`;
- create a Library prompt named `review-worktree` (`{{cards}}` lists the card keys);
- if you have no demo VM, set the **demo_vm** default to `False` in your copy, or start it
  with `--demo_vm false`. It is on by default and needs a `vm-live` command on the host.
  When off, Deliver offers no Deploy and never runs `vm-live`.

Then each run goes through these steps:

1. Rebase onto `main`. A conflict goes to the agent as a fix task.
2. If the branch moved, run the project's checks. Failures go to the agent.
3. Spawn a one-shot reviewer with the `review-worktree` Library prompt. Its structured
   result is `verdict` (`approve` or `changes`) and `notes`. Changes go to the agent.
4. Move the cards to Review and ask you in the [Inbox](inbox.md): **Land**, **Request
   changes** (with a comment) or **Deploy to demo VM**. A dry run takes the first choice.
5. **Deploy** runs `vm-live NAME` and asks again, showing your earlier answers and any
   deploy failure. **Land** switches the demo VM back to `main` if `vm-live status` names
   exactly this worktree, then lands. **Request changes** moves the cards back to In
   progress and sends your comment to the agent.
6. After a fix, start again at 1. Deliver stops, moving the cards to Blocked with the
   reason and raising an Inbox alert, when a fix ends without passing (`t.error`), a
   `vm-live` call fails or times out, the land is refused, or after 6 rounds.

Landing removes a worktree that SlopWorld created, so it is refused while an agent still
uses it. Detach or remove the agent before you choose **Land**, or Deliver stops with the
refusal.

## slopctl flow

`slopctl flow` lists, checks, saves, tests, dry-runs, turns on, starts and steers flows
and runs. See [slopctl](../reference/slopctl.md#flows).
