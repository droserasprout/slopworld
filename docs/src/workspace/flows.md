# Flows

A flow is a small program that runs your process: rebase a worktree, run the checks, send
a review, ask you, land. Flows handle the mechanics; agents handle the judgment. A flow
reacts to workspace events or starts when you start it, waits for agents and for you,
and survives daemon restarts.

**F4** opens Flows. It lists the runs that need you first, then the running and the recent
ones, each named after its subject, beside each project's flows with their mode,
approval and live runs. Select a flow to open its page:

- **Overview**: its steps as a diagram, and its runs.
- **Source** and **Tests**: the flow's two files in the editor.

Right-click a flow, or hold it on a touch screen, to open its page or source, start or try it,
change its mode, [clear its runs](#removing-runs) or [delete it](#deleting-a-flow).

The diagram shows one function at a time, the main one first; a main function that only calls
another opens on that one. Functions from files the flow loads are drawn too; those that only
prepare text or values are left out. A step marked **›** opens the function it calls; any other
opens its source, in the loaded file where the step is there. On a phone the diagram is a list of
steps.

## Modes

| Mode | What the flow does |
| --- | --- |
| **Off** | Nothing. Live runs carry on. |
| **Dry run** | Handles real events and starts, reads for real, and records what it would change without changing it. |
| **On** | Runs. |

A flow with errors or failing tests cannot be turned on or dry-run. A flow an agent wrote or changed
stays Off until you [approve](#approval) it.

## Write a flow

A flow is a [Starlark](https://github.com/bazelbuild/starlark) file, `NAME.star`, in a
project. Starlark reads like Python but has no clock, randomness, file access, `while` or
recursion. Each `for` is bounded.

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

- `name` and `description` show in Flows.
- `on` takes one trigger or a list: `start()` for explicit starts, `schedule(at=` or
  `every=)`, or an event such as `card.moved(to="review")`.
- `inputs` maps names to typed parameters, which the start dialog and
  `slopctl flow start` ask for.
- `key` names the input that identifies a run's subject. See [Keys](#keys).
- `limits` narrows what runs may do. See [Limits and safety](#limits-and-safety).
- `main` is the function a run calls with its inputs, and with `event` when it takes one.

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

Filters are optional. Columns match by role (`backlog`, `ready`, `in_progress`, `review`,
`blocked`, `done`) or by name. A role wins over a column that is only named like it. A flow
does not trigger on its own changes unless it sets `self_trigger=True`.

### Inputs

`param.worktree()`, `param.agent()`, `param.card()`, `param.string()`, `param.int()`,
`param.boolean()` and `param.choice(["a", "b"])` take `description=`. All but
`param.worktree()` and `param.card()` take `default=`.
`param.agent(default="attached")` picks an agent attached to the worktree.

### API by module

Every call that touches the workspace is recorded in the run's journal.

Arguments shown as `name=` are keyword-only, so `card.create(title="Fix it")`, not
`card.create("Fix it")`.

| Module | Calls |
| --- | --- |
| `card` | `get(key)`, `create(title=, column=, description=, labels=, assignee=, link=)`, `update(cards, column=, assignee=, labels=, comment=)`, `comment(cards, text)`, `check_add(card, text)`, `link(cards, target)`, `wait_column(card, column, timeout=)` |
| `task` | `send(to=, text=, link=, result=, wait=, timeout=)`, `followup(task, text, wait=, timeout=)`, `get(id)`, `cancel(task)`, `wait_finished(task, timeout=)`; a task has `.wait(timeout=)` |
| `worker` | `spawn(template=, task=, worktree=, one_shot=, result=, wait=, timeout=, name=)`; a worker has `.agent`, `.task`, `.wait()` and `.result(timeout=)` |
| `agent` | `get(name)`, `prompt(agent, text)`, `stop(agent)`, `attached(worktree)` |
| `worktree` | `get(id)`, `create(name=, base=, cards=)`; a worktree has `.name`, `.cards`, `.branch`, `.head`, `.rebase(onto=)`, `.land(expected_head=)` and `.remove()` |
| `checks` | `run(worktree, timeout=)`, with `.passed` and `.summary` |
| `ask` | `host(text=, about=, title=, choices=, items=, comment=, deadline=, default=)`; see [Inbox](inbox.md) |
| `notify` | `host(text, about=)` |
| `host` | `run(command, args, env=, cwd=, timeout=)`, for allowlisted commands only |
| `flows` | `start(name, **inputs)`, a child run with `.wait()` and `.result()` |
| core | `prompt(name, **vars)` renders a Library prompt; `wait_any`, `wait_all`, `wait_event`, `sleep`, `fail`, `print`, `choice`, `item`, `limits` |

`wt.land(expected_head=rebase.head)` refuses to land if the worktree's tip moved since that
commit, for example during a review. Without `expected_head` it lands the current tip,
subject to the usual checks.

A worker's `name=` gets a number when it is taken (`hunter`, `hunter-2`), so a flow can run
again while an earlier worker remains. Without a name, workers are called after the flow
and the template: `feature-implementer`.

`wait=True` on `task.send` and `worker.spawn` blocks until the task is done on a head that
passed the project's [finish gate](../reference/slopctl.md#finish-gate). Failures go back
to the agent within the gate's retries first. A task that ends any other way (failed,
cancelled, or its checks still failing after the retries) returns with `ok` false.

A Claude or Codex worker can end a turn with a question or give up. Its last message
still counts as a result, so `wait=True` can return `ok` in either case. Declare
`result={"verdict": ["approve", "changes"]}` and check the verdict when a decision matters.

A `Task` has `id`, `status`, `sender`, `recipient`, `note`, `fields`, `ok` and `error`.
`error` is empty when `ok` is true. Otherwise it is one line saying why: `failed: NOTE`,
`cancelled`, `checks failed after N attempts`, `gate skipped: REASON`,
`not finished: STATUS`, or `task gone` when the task was removed before the call read it. A
task the finish gate failed says the gate's reason (`failed: Checks did not run: ...`) rather
than the worker's note. A recorded gate verdict is final, even if the project's checks change
afterwards.

`result={"verdict": ["approve", "changes"], "notes": "text"}` declares a task's
**structured result**: each field is `"text"`, `"int"`, `"bool"` or a list of choices. The
recipient finishes with `slopctl task finish --field verdict=approve --field notes=...`,
and the daemon refuses a finish that does not match. `worker.result()` returns the fields.

Expected failures are values, not errors: a rebase conflict is `rebase.ok == False`, failed
checks are `c.passed == False`, a refused land is `land.ok == False`, a task that did not
pass is `t.ok == False` with `t.error`. A timeout fails the run.

Durations are strings: `"30m"`, `"8h"`, `"7d"`.

#### Asking with items

`ask.host(items=[...])` adds rows to the question. Each row has a checkbox and, unless it
takes none, a line of text. Build rows with `item(key, label, description, checked,
input)`: `description` defaults to empty, `checked` (ticked at first) to `True`, and
`input` to `"optional"`. `input` is `"none"` (no text field), `"optional"` or
`"required"`; a required row needs text only while it is ticked. An ask has at most 200
rows with unique keys; labels are at most 200 characters and descriptions 2000.

The choices still answer the question; the rows come back with whichever choice the user
picks. `Answer.items` lists every row in the order asked, each an `ItemAnswer` with `key`,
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

A deadline's default answer and a dry run leave every row as asked, with no text.

### Types and checks

Annotations are optional, and the API is fully typed. The daemon checks every save in
stages, and the editor and `slopctl flow check` show the same diagnostics:

1. **Syntax**.
2. **Lint**: unused names, unreachable code, missing returns.
3. **Types** against the API, so a misspelled attribute fails before any side effect.
4. **Workspace**: unknown agent templates, agents, columns and Library prompts; a wait
   without a timeout; an `ask.host` without choices; an explicit start without `key`;
   `host.run` without `limits(host_commands=)`.
5. **Tests**.

Diagnostics never block saving. Errors block turning a flow on.

### Tests

Tests live beside the flow in `NAME_test.star`, on its page's **Tests** tab. Each `test_*`
function runs the flow against a script of call results, in order, and touches nothing.
Tests run on save and with **Run tests**.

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
- `expect(CALL, ...)` gives the next call's result fields; `expect_error(CALL, TEXT)`
  makes it raise; `answer(CHOICE, comment=, items=)` answers an `ask.host`. `items` maps
  row keys to `True` (ticked), `False` (cleared), `"text"` (ticked with that text) or
  `[ticked, "text"]`; rows it does not name keep their defaults. A key the ask has no row
  for, a ticked required row without text, or text on a row that takes none diverges, as
  the Inbox would refuse it.
- `run_flow(inputs=, script=, event=)` returns `status` (`done`, `failed`, `waiting` when
  the script ran out, or `diverged` when a call differs from the script), `value`,
  `error`, `calls`, `args` and `log`.
- `assert_eq(a, b, msg=)` and `assert_true(x, msg=)` check them.

### Dry run

**Try** runs the saved flow once with the inputs you give, optionally replaying a recorded
event as its trigger (the event supplies no inputs: fill them in as for Start), with no side
effects: reads are real, writes answer placeholders, and waits on placeholders end at once.
The transcript lists every call it would make. `slopctl flow dry-run NAME` does the same.

## Start a flow

**Start** on a flow's page opens a dialog built from its inputs. The agent input lists the
worktree's attached agents first. A worktree input can also create a worktree: name it and
its base revision, or leave both empty. Without a name it is called after the flow:
`bughunt`, then `bughunt-2`. From a shell:

```sh
slopctl flow start deliver --worktree sandbox-docs
```

An agent that starts a flow is its default `agent` input. Flows with event or schedule
triggers start on their own while On or in Dry run.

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
- the diagram with the way the run took, and the source of the version it started on;
- its inputs and its log (`print` output).

The **⋯** menu acts on the run. **Cancel run** withdraws a live run's decisions and cancels
open tasks it sent and checks it started. Agents, worktrees and tasks it created stay.
**Send fixes to** picks the agent that gets its fix tasks from now on. An ended run has [**Remove run**](#removing-runs)
instead. Right-click a run in a list, or hold it on a touch screen, for the same actions and
to open the run or, in Flows, its flow.

### Removing runs

Ended runs stay until you remove them:

- **Remove run**, in the menu of an ended run, removes that one.
- **Clear**, beside **Recent**, removes every done and cancelled run of the list, those behind
  **Show older** included: all flows' in Flows, one flow's on its page. **Clear done and
  cancelled runs** in a flow's menu does the same for that flow. Failed runs stay until you
  remove each from its own menu.

A list holds the newest 500 runs, live and failed ones included. If clearing reveals older
done or cancelled runs, choose **Clear** again.

A removed run's timeline, log and inputs are deleted for good. The tasks, worktrees, agents
and runs it created stay, and so do its answered decisions. Links to it then say that there is
no such run. Removing runs does not reset the [limits](#limits-and-safety) that count starts
and workers.

A run that is still cleaning up, or that was started by a run that is still live, is kept; a
notice says why. Agents cannot remove runs.

### Waits

A wait checks state, not a single event: waiting for a task that already finished ends at
once. While a run waits it holds no memory; it is rows on disk until the task, check,
decision, card move or event arrives. Every wait has a timeout. `wait_any` and `wait_all`
wait on several tasks, workers or runs at once.

### Uncertain calls

Each call runs at most once. If the daemon stops in the middle of a call, the run cannot
know whether it happened and becomes **uncertain**. It then needs you: answer on its page or
in the Inbox with **Retry the call** (run it again), **Skip it** (record it as not done and
go on) or **Cancel the run**. Reads and board edits retry on their
own.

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

The daemon also stops a chain of runs started by each other's changes at depth 5, caps a
run at 1000 calls, and bounds the work of each evaluation. Flow code runs in a separate
process with memory and time limits.

`host.run` runs a program outside the sandbox, by exact name, without a shell. Values
reach it only as arguments and environment variables. Variables that make a shell, an
interpreter or Git run other code (`PATH`, `HOME`, `BASH*`, `PYTHON*`, `GIT_*` and the like)
are refused. Card text is written by anyone with
board access: treat it as untrusted when a flow puts it in a prompt or a command.

## Permissions

A flow belongs to its project, whoever wrote it. A run acts as `flow:NAME#RUN` with full
permissions in that project, narrowed by the flow's `limits()`: `board=` lowers its board
access, and `host.run` may execute only the programs `host_commands=` lists, none by default.
A run reads its own tasks and the project's. Board activity, task senders and worker parents
show the run's name, and the agent tree shows a run's workers under it.

**Edit agent > Permissions > Manage flows** says whose flows the agent may write, change, start and
cancel: **Deny** none, **Project** (default) every flow of its project, **All** those of every
project. A flow can do more than the agent that
wrote it, so read what you approve, its `limits()` first.

### Approval

A flow you write needs no approval, unless it loads a file an agent changed that you have not
approved. When an agent changes a flow or a file it loads, or your own save adds such a load,
the flow turns Off until you read it and select **Approve** beside its source, or run
`slopctl flow approve NAME --hash HASH` with the `review` hash `flow show` prints. Approval
covers the version you saw and every file it loads, and approves those too: if any of them changed since you read it,
nothing is approved. Until then only you may dry-run the flow. While the flow or a file it
loads cannot be parsed, what it loads is unknown: approval is refused and names the file to fix.
An approval in the Inbox that is refused shows a notice with the reason.

A flow that is On stops starting runs, and shows as awaiting approval, while a file it loads
awaits yours, even if you approved the flow before. Earlier versions approved the flow alone,
so after an upgrade such a flow needs one more approval; it stays On and starts runs again as
soon as you approve it.

An agent turns on, or to Dry run, only a flow you approved. For any other the Inbox asks you,
naming the version's review hash. **Approve** approves that version and applies the mode the agent asked for;
**Reject** leaves the flow as it was. A change to the flow or a file it loads withdraws the
question.

## Deleting a flow

**Delete flow** in a flow's menu in Flows deletes the flow and its tests; this cannot be undone.
Cancel its live runs first. Flows that load its file stop working. Its past runs stay in the
list until you [remove them](#removing-runs), and a page with an unsaved draft of it stays open.

## Templates

Templates are built-in flows to copy into a project. The copy is yours to edit; later
template changes do not reach it. **New from template** in Flows, or:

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

Land removes a worktree SlopWorld created, so it is refused while an agent still uses it:
detach or remove the agent before you choose **Land**, or Deliver stops with the refusal.

## slopctl flow

`slopctl flow` lists, checks, saves, tests, dry-runs, turns on, starts and steers flows
and runs. See [slopctl](../reference/slopctl.md#flows).
