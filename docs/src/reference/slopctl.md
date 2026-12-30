# Using slopctl

`slopctl` controls the daemon from a shell. You and your agents use the same commands. This
page explains the ones whose behavior is not obvious. `-h` prints short help for a command,
and `--help` every option.

## Identity

`SLOPWORLD_SESSION` says who is calling. In an agent it holds the agent's name. When it is
not set, `slopctl` acts as `host`, which is you, and needs the root token.

## Connection

`--endpoint NAME` runs one command against a saved daemon, as in
`slopctl --endpoint tank status`. The default is `local`. `slopctl endpoint add NAME [URL]`
saves a daemon and `slopctl endpoint list` lists them. See [Remote
connection](../installation/remote.md) and [Environment variables](environment.md).

`--sidecar` uses the paths, endpoint file and logs of the
[sidecar](../installation/sidecar.md), under `<CONFIG>/sidecar/`. `SLOPD_ENDPOINT` can point
it at another endpoint file, and `SLOPD_URL` is an error with it.

Some commands do not take these options. `completions` rejects both. `logs`, `endpoint add`,
`endpoint list` and `paths` reject `--endpoint`, except `paths endpoint`.

## Resolved paths

`slopctl paths config|data|cache|endpoint` prints where the daemon keeps something. It does
not contact the daemon or create directories. With `--sidecar` it prints the sidecar's
paths, and with `--json` a JSON string. See [Paths and files](paths.md).

## Browser pairing

These need the root token:

- `slopctl web pair` prints a link and a six-digit code. They work once, within five
  minutes.
- `slopctl web list` prints the ID and label of each paired browser.
- `slopctl web revoke ID` signs a browser out and closes its connections.

See [Open the client](../installation/linux.md#open-the-client) and [Browser
sessions](api.md#browser-sessions).

## Configuration

This needs the root token or an agent with SlopWorld control:

```sh
slopctl config get daemon.bind
slopctl config set daemon.bind 100.101.102.103:7717
systemctl --user restart slopd.service
```

`get` prints text as it is and other values as JSON. With `--json` everything is JSON. The
token is never shown.

`set` changes one key under `daemon` or `defaults`. Text is taken literally, and booleans
and numbers are JSON, as in `slopctl config set daemon.usage_items.claude_session.poll
true`. If the name of a key contains a dot, write it as `~1`, and a tilde as `~0`. Put `--`
before a value that looks like an option.

`set --json` reports `saved`, `restart_required` and `token_changed`, but not the value.
Only `daemon.bind` needs a restart. The keys are listed in [Settings file](config.md).

`slopctl config set daemon.token -` changes the token. It asks for the new one without
showing it, or reads it from stdin, but never takes it from the command line. The old token
stops working at once. The local endpoint file is updated. On other machines, save the new
token with `slopctl endpoint add NAME URL`.

## Task commands

Start a [worker](#workers-and-templates) for a new task, and send a follow-up to give its
worker more to do. Who may do this is described in [Agent
collaboration](../agents/agent-collaboration.md).

```sh
slopctl worker spawn --project PROJECT --template TEMPLATE "task description"
slopctl task wait ID
slopctl task followup --id ID "Check the fixes too"
```

`worker spawn` prints the task's status line and the command to wait for it, without your
own text (`--json`: the whole task).

Some recipients do not [answer with their last
message](../agents/agent-collaboration.md#worker-delegation). They run
`slopctl task accept --id ID`, which prints the task, and report on it with these commands:

- `slopctl task progress --id ID "note"`
- `slopctl task finish --id ID "result"`
- `slopctl task fail --id ID "reason"`

These three print only the task's status line. `slopctl task show ID` prints the whole task.

A task can ask for a [structured
result](../agents/agent-collaboration.md#structured-results) with `--result NAME=KIND` on
`worker spawn`. `KIND` is `text`, `int`, `bool` or choices like `approve|changes`. The
recipient finishes with `task finish --field NAME=VALUE ... "result"`.

You can leave out the ID in `accept`, `progress`, `finish`, `fail` and `show` while you have
exactly one unfinished task. With several, the command refuses and lists them, as
`slopctl prime` does. With none, it uses the task the worker was started for, from
`SLOPWORLD_TASK_ID`. `show` takes the ID as a plain word. The other four take it only with
`--id`, and read any other word as part of the note: `task progress Reviewing the code`.
`wait`, `cancel` and `remove` always need the ID.

A task is `queued`, `accepted`, `working` or `checking` until it ends as `done`, `failed` or
`canceled`. Only the [finish gate](#finish-gate) sets `checking`. Once a task is `done` or
`failed`, `accept` and `progress` are refused, but its recipient can still replace the
result with `finish` or `fail`, and so also switch between the two.

### Finish gate {#finish-gate}

A project can run its [checks](../workspace/review-changes.md#checks) before a task counts
as done. Turn on **Run the checks when a worker finishes a task** in its **Checks** tab.
When a recipient then runs `task finish` in one of the project's worktrees, the daemon keeps
the result, sets the task to `checking` and queues the checks that the changes need. The
command returns at once.

- If all pass, the task is `done`, with a note such as `Checks passed: client (3m12s).`
- If one fails, the task goes back to `working`. The worker gets a message such as
  `Checks failed (attempt 1 of 2): client exit 101.`, with the end of the output and how to
  finish again.
- If they still fail after the project's retries, the task is `done`, with
  `Checks failed after 3 rounds:` and the output. The sender decides what that means. There
  are 2 retries by default, and a follow-up starts the count again.

The verdict is added as a comment to linked cards, which stay in their list. Some cases
differ:

- While the task is `checking`, the recipient can only fail it. Canceling the task cancels
  its checks.
- In the main checkout, or if the changes need no checks, the task finishes at once with a
  note.
- `task finish --skip-checks REASON "result"` skips the checks and records why. The option
  has to come before the result.
- If the worker exits, the verdict still ends the task.
- If the daemon restarts, the checks run again without counting as an attempt.
- If the checks cannot start, the task fails.

### More task commands

`--card KEY` on `worker spawn` links the new task to a card. It also links the selected
worktree to the card, and puts the card's key, title, description and
open checklist items in the worker's prompt. Comments are not included, so quote the ones
that matter in the task. Moving the card and commenting on it stay with the sender.

If linking fails, the task still exists. The error names it and prints the
`slopctl board link` command to try again.

`slopctl task list` shows the unfinished tasks you sent or received, newest first. `--sent`
and `--received` show one side. They still find your tasks after you were renamed.

#### Waiting

`slopctl task wait ID` returns when the task has ended or stalled. It prints the task's
status line and the whole result, without your own text. With `--json` it prints the whole
task. Its exit status is:

- `0`: the task is `done`, `failed` or `canceled`.
- `1`: the wait itself failed, for example because the task was removed.
- `3`: the task is still open but stalled, and stderr says why. Either the worker sits idle
  without a result, for example after a provider error or a usage limit, or a dialog holds
  the recipient. For a dialog, ask the user to answer it and wait again. For an idle worker,
  look at it, then send a follow-up and wait again, or cancel the task and spawn a worker
  from another template.

A stall must last before it ends the wait: 30 seconds for a dialog, about 40 seconds for an
idle worker, and 5 minutes for a worker that has not taken its prompt yet. A provider error
ends the wait after about 10 seconds, even if background work may wake Claude later: then
wait again. A worker that paused for background work, or whose checks are running, has not
stalled. Only workers whose last message is their result can stall by being idle; see
[Workers and templates](#workers-and-templates).

If its first request fails, the command fails. After that it keeps trying through daemon
restarts, token changes and lost connections, and prints `daemon unreachable` on stderr
meanwhile. A refusal, for example because the task was removed, ends it with the last known
status.

On stderr it prints a line when the status changes, and otherwise one every 10 minutes. If a
dialog is holding up the worker, the line names it.

#### Follow-ups

`slopctl task followup --id ID "message"` sends a message to the agent that has the task.
Without `--id` it uses `SLOPWORLD_TASK_ID`. You need permission to send follow-ups, and the
agent must be running and interactive. The message arrives as you wrote it. If the task is
not the one the worker was started for, a line naming the task is added.

If the agent is showing a permission, question or trust dialog, the follow-up fails and
names the dialog. `task show` and `task wait` report it until someone answers.

A follow-up to a `done`, `failed` or `checking` task reopens it as `queued`, if it comes
from the sender, the client, the root token (which any host shell has) or an agent with
SlopWorld control. Any other follow-up leaves the status and history alone.

- A Claude or Codex worker with the `briefing` feature gets your text as you wrote it, and
  its next answer replaces the result. Other recipients are reminded to accept the task and
  finish it again. `slopctl task wait ID` waits for the new answer.
- If the message cannot be delivered, or the worker stops first, the old result stays.
- Reopening a `checking` task cancels its checks. If the message cannot be delivered, they
  run again. If the worker stops first, the task fails.

#### Canceling and removing

`slopctl task cancel ID` cancels an unfinished task. The root token can cancel any task, and
an agent those of its workers if it has the permission. A recipient can cancel its own task
while it is `queued` or `accepted`. The worker keeps running.

`slopctl task remove ID` removes an ended task that you sent. `slopctl task prune` removes
all of them, and keeps the unfinished ones. You cannot remove a task you received.

The root token can remove any task, even an unfinished one. With it,
`slopctl task prune --all-participants` removes the ended tasks of everyone, including
results nobody has read.

If a disk error interrupts this, tasks already removed stay removed. The command lists what
it removed, what failed and what it did not try, and exits nonzero. Run it again to do the
rest.

#### Options and text

Put options before the text. Everything after its first word is text, even `--json`,
`--endpoint`, `--sidecar` and `--help`. If the text itself starts like an option, put `--`
before it:

```sh
slopctl --json worker spawn --project PROJECT --template TEMPLATE "Investigate --sidecar behavior"
slopctl task progress --id ID -- --help is now working
```

## Board

Name a card by its key (`SW-42`), an earlier key or its ID, and a board or column by its
name or ID. The commands act on the board of the agent's own project, or on the only active
board. Choose another with `--board NAME`, or with `board show NAME`. The
[Board](../workspace/board.md) page has examples, and `slopctl board --help` lists the
commands.

- `board show [BOARD]` prints the columns and their cards. It stops after 30 cards in a
  column and counts the rest. `--column NAME` prints one column whole, and `--all` every
  one.
- `--assignee me`, `--label NAME` and `--search TEXT` filter the cards and print every
  match. A match in the description or a comment is quoted under its card.
- `board card SW-42` shows a card with its checklist, links, pictures and comment IDs.
  `--activity` adds the log. Only the newest three comments are printed whole.
  `--comments N` or `--comments all` prints more of them.
- With `--json`, `show` lists every card, but without description, checklist, comments,
  pictures and activity. `--full` adds the description and the checklist. `card --json`
  includes everything.
- Edits print the changed card, as in `slopctl board move-card SW-42 Review --before SW-40`.
  Text takes the rest of the line and needs no quotes, as in
  `slopctl board comment SW-42 Ready for review`.
- `--description TEXT` sets a short description, and `--description-file FILE` reads one
  from a file, or from stdin with `-`. You can repeat `--label` and `--link KIND:TARGET`.
- `board title SW-42 --if-title 'Old title' New title` changes the card only if it still has
  the old title. `board describe` takes `--if-title` too.

To file a card in one edit:

```sh
slopctl board add-card Backlog Fix the login --description-file notes.md --label bug \
  --priority high --assign me --link card:SW-40
```

It prints the new key alone on the first line. Read it there or from `--json`. Do not guess
the next key, because others file cards too.

A column can have one of the roles `backlog`, `ready`, `in_progress`, `review`, `blocked`
and `done`, and each role belongs to at most one column. A new board's columns have them. On
other boards, a board Admin sets one with `slopctl board column-role COLUMN ROLE`, or clears
it with `none`. The name of a column does not give it a role. `board show` prints the roles,
and `slopctl board move-card SW-42 --role done` moves a card by role.

`slopctl board link SW-42 worktree WORKTREE` takes the ID, name or path of a worktree. For
`card`, give a key, an earlier key or an ID. A link to something that does not exist is
refused, and `unlink` fails when nothing matches.

## Flows

These commands work on a project's [flows](../workspace/flows.md). They take the flow's
name. `--project` defaults to `SLOPWORLD_PROJECT`, and you can leave it out if only one
project has a flow of that name. `slopctl flow --help` lists the options.

- `flow list` prints each flow's mode (`off`, `dry_run` or `on`), approval, live runs and
  whether it is valid.
- `flow show NAME` adds its triggers, inputs and diagnostics, the `hash` of its source, and
  the `review` hash, which covers the source and every file it loads.
- `flow templates` lists the built-in templates. `flow new NAME --template deliver` copies
  one, with its tests, into a new flow. It never replaces an existing one.
- `flow check deliver.star` checks a local file, and the `deliver_test.star` beside it,
  without saving. It prints lines such as `deliver.star:12:5: error: ... [stage/code]` and
  the test results. `flow test NAME` runs the tests of a saved flow. Both exit 1 on an error
  or a failed test.
- `flow apply deliver.star` saves the file and its tests as the flow `deliver`. If someone
  else saves the flow at the same moment, yours is not saved and the command says so. If
  there is no local test file, the saved tests stay. Errors do not prevent saving, but they
  prevent turning the flow on.
- `flow enable NAME` turns a flow on, or to Dry run with `--dry-run`. `flow disable NAME`
  turns it off.
- `flow approve NAME --hash HASH` approves the version with that `review` hash. It needs the
  root token. If the flow or a file it loads has changed since, nothing is approved.

To start a flow, give its inputs after its name:

```sh
slopctl flow start deliver --worktree sandbox-docs
```

Write an input as `--INPUT VALUE` or `--INPUT=VALUE`. An input without a value is `true`.
Everything after the name is an input, even if it is called like an option of `slopctl`, so
put `--project` and `--json` before the name. If an input is unknown, or a required one is
missing, nothing starts. When an agent starts a flow, an input that defaults to the attached
agent is that agent.

`slopctl flow dry-run NAME` tries the flow with the inputs you give, without side effects.
`--event board:SEQ` or `--event workspace:SEQ` replays a recorded event as its trigger. It
may come before or after the name.

For runs:

- `flow runs [NAME]` lists runs, newest first. `--live` lists only unfinished ones.
- `flow run show ID` prints the timeline of calls with their results, errors and links, what
  the run waits for and until when, its log and what it created.
- `flow run cancel ID` stops a run.
- `flow run retry ID` runs an [uncertain call](../workspace/flows.md#uncertain-calls) again,
  and `flow run skip ID` records it as skipped.
- `flow run reassign ID AGENT` sends the run's fix tasks to another agent.

## Decisions

Decisions are questions to you in the [Inbox](../workspace/inbox.md). An agent can ask, read
its own and withdraw them. Only you can answer, with the root token.

```sh
id=$(slopctl decision ask "Land feature x?" --choice land --choice "changes=Request changes" \
  --comment optional --about worktree:feature-x --deadline 24h --default land)
slopctl decision wait "$id"
```

`decision ask` prints the ID of the question. Its options:

- `--choice KEY` or `--choice KEY=LABEL` adds a choice. Without one, the question is open
  and the answer is a comment.
- `--comment optional` or `--comment required` says whether the answer takes a comment. An
  open question requires one by default.
- `--deadline D` sets a time limit. It needs `--default KEY`, the choice that becomes the
  answer when the time is up.
- `--title` sets a title. The default is the first line of the text.
- `--about` links what the question is about. You can repeat it.
- `--item KEY=LABEL[::DESCRIPTION]` adds a row that the user can tick or clear and write a
  line on. Rows start ticked, and their text is optional.

`decision wait ID` prints the answer when it comes. Like `task wait`, it keeps trying
through daemon restarts and prints progress on stderr. It exits 0 for an answer, also a
deadline's default, 1 if the question was withdrawn, and 2 if `--timeout D` passes first.

`decision list` shows open decisions, and with `--all` the closed ones too.
`decision show ID` prints one in full, with the answer and each item's tick and text once
there is one. `decision withdraw ID` takes a question back.

`decision answer ID CHOICE` answers a question, with `--comment TEXT` if you like. For an
open question, give only `--comment TEXT`. `--check KEY`, `--uncheck KEY` and
`--item-text KEY=TEXT` change items, and you can repeat them. Items you do not name keep
their first tick. If the question does not allow the answer, for example because a required
comment is missing, the command refuses to send it.

`flow`, `decision` and `prime` print text written by agents and flows. They escape control
characters in it, so that it cannot change your terminal. `--json` prints it unchanged.

## Projects

`slopctl project list` prints one project name per line, and `slopctl project show NAME`
prints a project's settings as JSON. With `--json`, the list is an array of records under
`projects`. Both need the root token or SlopWorld control.

## Workers and templates

```sh
slopctl worker spawn --project PROJECT --template TEMPLATE "task description"
```

This creates a task and a worker for it at once. An agent needs the **Spawn workers**
permission for the project. `--project` defaults to `SLOPWORLD_PROJECT`.
`slopctl template list` shows the templates you can use, with their app and model, and
`slopctl template show NAME` prints one.

Put options before the task text. If an option's value starts with a dash, write
`--option=VALUE`. If the task text starts with one, put `--` before it: `slopctl worker
spawn --project repo --template review -- --help` sends `--help`.

`--name NAME` names the worker. The name must be unused and cannot contain spaces, colons or
periods. By default a worker you start is called `<project>-worker`, and one an agent starts
`<caller>-worker`, followed by `-2`, `-3` and so on if the name is taken.

A worker uses the main checkout unless you give it another one with `--worktree`:

```sh
slopctl worktree create --project repo --name review --base HEAD
slopctl worker spawn --project repo --template review --worktree ID "Review the changes"
```

#### Worktree commands

- `worktree create` makes a [worktree](../workspace/project-worktrees.md), and
  `worktree rename --project PROJECT ID --name NAME` renames one.
- `worktree list --project PROJECT` lists them with their uncommitted files, open cards and
  distance from the main checkout's branch.
- `worktree remove NAME|ID... [--delete-files] [--delete-branch] [--force]` removes them. It
  also takes a quoted pattern. See
  [Removal](../workspace/project-worktrees.md#remove-a-worktree).
- `worktree land NAME|ID` [lands](../workspace/review-changes.md#land) one: it fast-forwards
  the project's branch, closes the cards and removes the worktree. `--dry-run` only shows
  what would happen. `--keep-worktree` keeps the worktree and its branch. `--stop-sessions`
  stops other idle sessions in it, and also keeps it. With the root token or SlopWorld
  control, `--force-checklist`, `--force-review` and `--skip-checks REASON` pass those
  blockers.
- `check run [--worktree NAME|ID] [--check NAME] [--wait]` queues the project's
  [checks](../workspace/review-changes.md#checks) on a worktree, by default the agent's own.
  Without `--check` it runs those that the changes need. With `--wait` it fails unless every
  run passes. `check list` lists the runs, and `check log RUN` prints the end of one's
  output.

An agent needs the [permission](../agents/agent-collaboration.md#parent-worker-access) to
manage worktrees for these commands, except to list worktrees. `worktree land` also needs
the one to land. A worker can run checks only on its own worktree.

#### How a worker ends

With the Claude Code or Codex `briefing` feature, a worker accepts its task when it starts,
and its last message becomes the result, after the [finish gate](#finish-gate).
`task finish` and `task fail` still work.

- `task show` and `task wait` print the result. If it is longer than 64 KiB, the middle is
  cut out and marked. Lists show its first line.
- If the worker sits idle for 30 seconds without a result, you get a warning, and
  [`task wait`](#waiting) ends soon after. If a provider error ended Claude's turn, the
  warning names the error. Codex does not report such errors.
- A worker whose task has [result
  fields](../agents/agent-collaboration.md#structured-results) must use the `task finish`
  command it was given. If it stops without the fields, it is reminded once. The second time
  the task fails, with its last message.

A worker stays in the list after it stops. With `--one-shot` it is removed when it exits or
stops. It is also stopped 10 seconds after its task has ended, unless a follow-up reopened
the task or it has another open one.

If a worker exits, is stopped or removed, or cannot start, its unfinished task fails. Send a
new task to try again, or start the worker by hand. An agent with the permission can start,
stop, restart and resume its workers, for example with `slopctl agent stop NAME`.

### Worker cap

[`daemon.workers.max_running`](config.md) limits how many workers are busy at once, across
all projects. A worker is busy while it runs with an unfinished task. It does not count
while it waits for a worker it started itself, so `worker spawn` followed by `task wait`
cannot deadlock. A finished worker does not count either. Reopening its task makes it count
again, even past the limit.

A worker over the limit is created with its task but waits to start. `slopctl task show`
reports `waiting for a worker slot (N ahead)`. `slopctl worker queue` lists the waiting
ones, and an agent sees those of its project. `slopctl task cancel ID` takes one out of the
queue. `slopctl agent start NAME` starts it right away, and it still gets its first message.

The oldest starts first. Before that, the daemon checks its parent again: it must be the
same agent, or the root token must not have changed, and it must still have the permission
to start workers. The worker gets the access its parent has at that moment. If the check
does not pass, the task fails. A daemon restart clears the queue and fails those tasks.

A waiting worker has no permissions. It gets them when it starts, also with `agent start`, if
its parent passes the check above. If not, `agent start` still runs it, but without any.
Permissions you save for it while it waits are the most it can get. A worker that stays in
the list but left the queue without starting has none until you give it some.

### Usage and agents

`slopctl usage` shows how much quota is left, so that agents can pace their workers. For
each account it lists the enabled windows, such as session and weekly, with the share used,
the time to the reset and the age of the reading. Any agent can run it.

The daemon reads quotas only while a client is connected, so the reading can be old; the
output says so. `--json` prints the raw data and adds `resets_at_ms`, in Unix milliseconds,
to each window. See [Usage](../agents/usage.md).

`slopctl agent create NAME --project PROJECT --template TEMPLATE` creates a normal agent
from a template, and `--start` starts it. `slopctl agent start|resume|restart|remove NAME`
manages it.

## Agent briefing

The briefing tells an agent where it is and how work is done in SlopWorld. `slopctl prime`
prints it for the agent that calls it:

- its name, project and checkout, and its open tasks, or the task it was started for;
- the cards linked to those tasks, assigned to it or linked to its worktree, except cards
  that are done;
- a fixed part about tasks, then the [rules](../customization/settings.md#instructions) for
  worktrees, delegation, the board, finishing and asking the user. If the agent lacks the
  permission for a rule, it gets a fixed line instead, or nothing;
- the project's own [instructions](../workspace/configuring-projects.md#project-setup);
- how many flows the project has.

The briefing stays below 9,900 characters, because Claude Code does not show an agent longer
hook output whole. If it would be longer, it counts the cards instead of listing them. A
part that cannot be read becomes one line, and the command still succeeds.

With the Claude Code and Codex [`briefing`
feature](../sandbox/sandbox-presets.md#app-features), standing agents get the briefing when
a session starts and after each compaction.

A spawned worker gets its task and the project's instructions as its prompt instead. After a
compaction the prompt is printed again while the worker still has work to do. If it is long,
only its beginning and end are printed, and `slopctl worker-prompt` in that worker prints
all of it.

## Diagnostics

```sh
slopctl status          # caller, endpoint, reachability/version, pending tasks
slopctl status --check  # only whether the daemon answers, within a few seconds
slopctl peers           # sessions visible to this caller
```

`status` exits 1 if the daemon does not answer. Failed tasks do not change that. The
sidecar's health check runs `status --check`.

`slopctl sandbox inspect NAME` shows how an agent was last started: the saved launch plan,
one option per line, without environment values. The plan stays after the agent exits or the
daemon restarts. It says what was intended, not that the start worked. Host shells have
none.

For a running agent it also shows the live processes, if the daemon can see them, and
compares the command with the plan. It counts their arguments instead of printing them,
except for a few fixed flags. Files marked `lapsed` have been replaced on the host, so they
are [no longer protected](../sandbox/security.md#files-that-get-replaced) until the agent
restarts.

### Host check {#doctor}

`slopctl doctor` checks that this machine can run agents in sandboxes and that the daemon is
reached safely. It changes nothing. Each check prints an `ok`, `warn` or `fail` line, and
problems come with a fix. It needs the root token or SlopWorld control.

`slopctl` itself checks that the daemon answers and has the same version. The daemon runs
the other checks, with its own `PATH`, namespaces and address:

| Check | Fails or warns when |
| --- | --- |
| `sandbox.bwrap` | Bubblewrap is missing or cannot start a sandbox with the agents' namespaces. |
| `sandbox.userns` | `user.max_user_namespaces`, `kernel.unprivileged_userns_clone` or AppArmor's `kernel.apparmor_restrict_unprivileged_userns` blocks unprivileged user namespaces. |
| `sandbox.pasta`, `sandbox.tun` | pasta is missing or `/dev/net/tun` cannot be opened; private-network agents cannot start. |
| `tmux` | tmux is missing or older than 3.7. |
| `systemd` | `systemd-run` or the user manager is missing (warning; needed for resource limits). |
| `linger` | Lingering is off, so the daemon stops at your last logout (warning). |
| `transport.bind` | The daemon listens beyond loopback over plain HTTP (warning). |
| `transport.web_url` | `SLOPD_WEB_URL` is invalid, or unset while listening beyond loopback. |
| `agent.TEMPLATE` | The template's command is not on the daemon `PATH` sandboxes inherit. |
| `profile.TEMPLATE.APP` | The app profile is missing or has no login file (warning). Only the file's presence is checked. |

In the sidecar, `systemd`, `linger` and `transport.bind` are always `ok`. `doctor` exits 1
if a check fails or the daemon does not answer, but not for warnings. `--json` prints
`{"checks": [{"id", "level", "summary", "fix"}]}`.

## Logs

`slopctl logs` prints the last 200 lines of the daemon's journal. `--lines N` prints another
number, and `--follow` keeps printing. If the systemd unit is not `slopd.service`, set
`SLOPWORLD_DAEMON_UNIT`. With `--sidecar` it reads `docker logs` of the container `slopd`,
or of the one in `SLOPD_CONTAINER`.

## Machine-readable output

With `--json` a command prints its result as indented JSON, and `logs` prints one object per
line. Help and completions are always text.

A command exits 2 if you called it wrongly, and 1 if it was refused or could not connect.
`flow check` and `flow test` also exit 1 on errors and failed tests. `decision wait` exits 1
if the question was withdrawn and 2 on its timeout.

## Shell completions

`slopctl completions bash|zsh|fish` prints a completion script. It completes commands,
options and files, but not the names of tasks, templates or endpoints.

The packages install all three under `/usr/share`, and `just daemon-install` under
`${XDG_DATA_HOME:-$HOME/.local/share}`. Bash needs the `bash-completion` package. To try it
in one session, run `source <(slopctl completions bash)`. If you installed from source and
use Zsh, add this to `.zshrc`:

```zsh
fpath=("${XDG_DATA_HOME:-$HOME/.local/share}/zsh/site-functions" $fpath)
autoload -Uz compinit
compinit
```
