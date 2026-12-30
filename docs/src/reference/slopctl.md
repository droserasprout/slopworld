# Using slopctl

`slopctl` delegates tasks, reads logs and inspects the daemon. `-h` gives concise
help, `--help` every option.

## Identity

`SLOPWORLD_SESSION` names the caller; a sandboxed agent sets it to its session name.
Unset, `slopctl` acts as `host` (the user at the keyboard), which needs the root token.

## Connection

`--endpoint NAME` picks a saved peer for one command (`slopctl --endpoint tank status`;
default `local`). `slopctl endpoint add NAME [URL]` saves one, `endpoint list` lists
them; see
[Remote connection](../installation/remote.md) and
[Environment variables](environment.md).

`--sidecar` uses the paths, descriptor and logs under `<CONFIG>/sidecar/`;
`SLOPD_ENDPOINT` relocates its descriptor and `SLOPD_URL` is an error with it.
`completions` rejects both flags; `logs`, `endpoint add`, `endpoint list` and `paths`
(except `paths endpoint`) reject `--endpoint`.

Give agents scoped credentials; see [Agent collaboration](../agents/agent-collaboration.md)
and [Paths and files](paths.md).

## Resolved paths

`slopctl paths config|data|cache|endpoint` prints a local path without contacting the
daemon or creating directories. `--sidecar` gives sidecar defaults; `--json` prints a
JSON string.

## Browser pairing

With the root token, `slopctl web pair` prints a link and a six-digit code, valid once
within five minutes; `web list` prints each paired browser's ID and label; `web revoke
ID` signs one out and closes its sockets. See
[Open the client](../installation/linux.md#open-the-client) and
[Browser sessions](api.md#browser-sessions).

## Configuration

With the root token or as an agent with SlopWorld control, on the selected daemon:

```sh
slopctl config get daemon.bind
slopctl config set daemon.bind 100.101.102.103:7717
systemctl --user restart slopd.service
```

`get` prints strings as text and the rest as JSON (`--json`: always JSON); the token
reads back redacted. `set` changes one dotted key under `daemon` or `defaults`:
strings literally, booleans and numbers as JSON
(`slopctl config set daemon.usage_items.claude_session.poll true`). Escape a dot in a
map key as `~1`, a tilde as `~0`; put `--` before a value that looks like an option.
`set --json` reports `saved`, `restart_required` and `token_changed`, never the value.
`daemon.bind` needs a restart. Keys: [Settings file](config.md).

`slopctl config set daemon.token -` reads the token without echo or from stdin, never
from the command line. The old token stops working at once; the local endpoint is updated, and
saved remote peers need `slopctl endpoint add NAME URL` with the new token.

## Task commands

Send work and keep the task ID; permissions are in
[Agent collaboration](../agents/agent-collaboration.md#task-mailboxes).

```sh
slopctl task delegate AGENT "task description"
slopctl task followup --id ID "Please start this task"   # wakes an idle agent
slopctl task wait ID
```

`task delegate` and `worker spawn` print the task's status line and the command to wait for
it, without your own text (`--json`: the whole task).

Delegating does not wake the agent: without a follow-up, the task stays `queued` until the
agent next checks its tasks.

The recipient runs `slopctl task accept --id ID`, which prints the task and the commands
to report on it: `task progress --id ID "note"`, then `task finish --id ID "result"` or
`task fail --id ID "reason"`. These three print only the task's header line;
`task show ID` prints the whole task.

A task can ask for a [structured result](../agents/agent-collaboration.md#structured-results):
`--result NAME=KIND` on `task delegate` or `worker spawn`, where `KIND` is `text`, `int`,
`bool` or choices like `approve|changes`. The recipient finishes with
`task finish --field NAME=VALUE ... "result"`.

Without `--id` (`show`: the positional ID) these act on your one unfinished task,
which for a durable agent may differ from `SLOPWORLD_TASK_ID`; that is used only when
none is open. With several open, the command refuses and lists them, like
`slopctl prime`. Words are always the note: `task progress Reviewing the code`.
`wait`, `cancel` and `remove` always need the ID.

Statuses: `queued`, `accepted`, `working`, `checking` (set only by the
[finish gate](#finish-gate)), and the terminal `done`, `failed`, `canceled`. On
`done` or `failed`, `accept` and `progress` are refused, but `finish` and `fail`
replace the result; only the recipient can switch between the two.

### Finish gate {#finish-gate}

With **Run the checks when a worker finishes a task** on (the project's
[Checks](../workspace/review-changes.md#checks) tab), `task finish` from one of its
worktrees keeps the result, sets `checking`, queues the needed checks and returns:

- All pass: `done`, with `Checks passed: client (3m12s).`
- One fails: back to `working`; the worker's next input is
  `Checks failed (attempt 1 of 2): client exit 101.`, the output's tail and how to
  finish again.
- Past the project's retries (2 by default, counted anew after a follow-up): `done`,
  with `Checks failed after 3 rounds:` and the output, for the sender to judge.

The verdict is commented on linked cards, which never move. While `checking`, the
recipient may only fail. The main checkout, or no needed checks, finishes at once with
a note. `task finish --skip-checks REASON "result"` (flag first) skips the checks and
records why. After a worker exit the verdict still settles the task; a daemon restart
reruns the round uncounted; a round that cannot start fails the task; canceling
cancels the runs.

### More task commands

`--card KEY` on `task delegate` or `worker spawn` links the new task to a card.
A spawn also links the selected worktree and includes the card key, title, description
and open checklist items in the worker prompt. Quote any comments that matter in the
task. The sender handles moves and comments. If linking fails, the task still exists.
The error names it and gives the `slopctl board link` command to retry.

`slopctl task list` shows unfinished tasks you sent or received, newest first;
`--sent` or `--received` pick a side by identity, not name. Help lists more filters.

`task wait` blocks until the task is terminal, prints its status line and whole result on
stdout, without your own text (`--json`: the whole task), and exits 0 whatever the status. If the first request fails it fails;
later it rides out restarts, token rotation and network loss, retrying, re-reading the
descriptor and printing `daemon unreachable` on stderr. Stderr gets a line per status
change, naming any dialog holding the worker, and otherwise one every 10 minutes. A refusal,
such as a removed task, ends it with the last status. Requests time out, so a silent
daemon cannot stall `wait` or `status`.

`slopctl task followup --id ID "message"` (`--id` defaults to `SLOPWORLD_TASK_ID`)
needs follow-up permission and a running interactive worker. It arrives as written,
plus a line naming the task if not the launch task. A permission, question or trust
dialog makes it fail, naming the dialog; `task show` and `task wait` report the hold
until it is answered.

From the sender, the root token (any host shell), SlopWorld control or the client, a follow-up to a
`done`, `failed` or `checking` task reopens it as `queued`. A worker with a turn hook
receives your text as written and its next answer replaces the result. Other recipients
get a reminder to accept and finish again. Use `task wait ID` for the new answer.
If delivery fails or the worker stops first, the old result stays. Reopening a `checking` task cancels its
checks: they run again if delivery fails, and the task fails if the worker stops first.
Other follow-ups change no status or history.

`slopctl task cancel ID` (unknown IDs fail) is open to parents with cancel
permission for their workers' unfinished tasks, root for any unfinished task, and
recipients for `queued` or `accepted` ones. The worker keeps running.

`slopctl task remove ID` removes a terminal task you sent; recipients cannot remove or
prune what they received. Root skips both checks and can remove unfinished tasks.
`slopctl task prune` removes all terminal tasks you sent; root's
`--all-participants` removes everyone's, unread results included. Prune keeps
unfinished tasks. If a disk operation fails, done removals stay, the command lists
committed, failed and unattempted IDs and exits nonzero, and a retry does the rest.

Options go before the text; after it, even `--json`, `--endpoint`, `--sidecar` and
`--help` are literal. Put `--` before text that starts like an option:

```sh
slopctl --json task delegate AGENT "Investigate --sidecar behavior"
slopctl task progress --id ID -- --help is now working
```

## Board

Cards are named by key (`SW-42`), earlier key or ID; boards and columns by name or ID.
Commands act on the board of the agent's own project, or on the only active board; name
another with `--board NAME` or `board show NAME`. See `slopctl board --help` and
[Board](../workspace/board.md).

- `board show [BOARD]` prints columns and cards. A column stops after 30 cards and counts
  the rest; `--column NAME` prints one column whole and `--all` every one.
- `--assignee me`, `--label NAME` and `--search TEXT` filter and print every match. A match
  in the description or a comment is quoted under its card.
- `board card SW-42` shows checklist, links, pictures and comment IDs; `--activity`
  adds the log. Comments before the newest three are cut to a line; `--comments N` or
  `--comments all` prints more whole.
- In `--json`, `show` lists every card, archived and found ones too, without description,
  checklist, comments, pictures or activity; `--full` adds the description and checklist,
  and `card` includes all.
- Edits print the changed card: `slopctl board move-card SW-42 Review --before SW-40`.
  Text takes the rest of the line, unquoted: `slopctl board comment SW-42 Ready for review`.
- `--description TEXT`, or `--description-file -` from stdin, sets a short
  description; `--label` and `--link KIND:TARGET` repeat.
- `board title SW-42 --if-title 'Old title' New title` and `board describe --if-title`
  apply only while the title still matches, so a card renamed meanwhile is left alone.

`slopctl board add-card Backlog Fix the login --description-file notes.md --label bug --priority high --assign me --link card:SW-40`
files a card in one edit and prints its key alone on the first line. Read the key
there or from `--json`; never predict it, as others take numbers too.

Column roles (`backlog`, `ready`, `in_progress`, `review`, `blocked`, `done`) sit on
one column each at most. New boards' default columns have them; on older boards a
board Admin sets them with `slopctl board column-role COLUMN ROLE` (`none` clears).
`board show` prints them, and `board move-card SW-42 --role done` targets one. Names
never imply a role.

`slopctl board link SW-42 worktree WORKTREE` takes a worktree ID, name or path, `card`
a key, earlier key or ID; both are stored as IDs. Unknown targets are refused;
`unlink` fails when nothing matches.

## Flows

A [flow](../workspace/flows.md) is a project's `NAME.star` program that reacts to
workspace events or is started with inputs. Commands take a flow name; `--project` defaults to a nonempty
`SLOPWORLD_PROJECT`, and without it a name found in one project only is enough. See
`slopctl flow --help`.

- `flow list` prints each flow's mode (`off`, `dry_run`, `on`), approval,
  validity and live runs; `flow show NAME` adds its triggers, inputs, diagnostics, the
  full source hash (`hash`) and the review hash (`review`: the source and every file it
  loads).
- `flow templates` lists the built-in templates. `flow new NAME --template deliver`
  copies one, with its tests, into a new flow NAME of `--project`; an existing flow
  NAME is never replaced.
- `flow check deliver.star` checks a local file and the `deliver_test.star` beside it
  without saving, printing `deliver.star:12:5: error: ... [stage/code]` lines and test
  results; it exits 1 on any error or failed test. `flow test NAME` runs the saved
  flow's tests the same way.
- `flow apply deliver.star` saves the file (and its tests) as flow `deliver`: a new
  flow is created, an existing one replaced only if nobody saved it since `apply` read
  it; otherwise nothing is saved and the command says so. Without a local test file the
  saved tests stay. Diagnostics never block saving; errors block turning a flow on.
- `flow enable NAME` turns it on (`--dry-run` records what it would do instead),
  `flow disable NAME` off. `flow approve NAME --hash HASH` (root token) approves the
  version you reviewed, named by the review hash `flow show` printed; if the flow or a
  file it loads changed since, nothing is approved.
- `flow start NAME --worktree W` starts a run. Every word after the name is one of the
  flow's own inputs (`--INPUT VALUE` or `--INPUT=VALUE`; a bare flag is `true`), even
  one named like a slopctl option; options such as `--project` and `--json` go before
  it. Unknown and missing required inputs are refused
  before anything starts. An agent input that defaults to the attached agent is the
  caller when an agent starts the flow. `flow dry-run NAME [--event board:SEQ]`
  runs it against a recorded event or the given inputs with no side effects; `--event`
  may come before or after the name, once.
- `flow runs [NAME]` lists runs, newest first (`--live`: only unfinished ones).
  `flow run show ID` prints the timeline of calls with results, errors and links, the
  current wait and deadline, the log and what the run created. `flow run cancel ID`
  stops a run, `retry` re-executes and `skip` records as skipped an uncertain call, and
  `flow run reassign ID AGENT` sends its fix tasks to another agent.

## Decisions

Decisions are questions to the user in the [Inbox](../workspace/inbox.md). Agents ask, read their own and
withdraw them; only you answer, with the root token. See `slopctl decision --help`.

```sh
id=$(slopctl decision ask "Land feature x?" --choice land --choice "changes=Request changes" \
  --comment optional --about worktree:feature-x --deadline 24h --default land)
slopctl decision wait "$id"
```

`decision ask` prints the new ID. Each `--choice` is `KEY` or `KEY=LABEL`; without one
the question is open and the answer is a comment. `--comment optional|required` sets
every choice's comment rule, or the open question's (required by default).
`--deadline D` needs `--default KEY`, the answer when `D` passes. `--title` defaults to
the text's first line; `--about` repeats. Each `--item KEY=LABEL[::DESCRIPTION]` adds a
row the user ticks or clears and may write a line on; rows start ticked and their text is
optional.

`decision wait ID` prints the answer when one comes and exits 0, also for a deadline's
default; 1 when the question was withdrawn; 2 when `--timeout D` passes first, which
also bounds each request, so an answer arriving later counts as the timeout. Like
`task wait` it rides out daemon restarts and prints progress on stderr.

`decision list` shows open decisions (`--all`: also closed ones), `decision show ID`
the question, choices, items, links, deadline and answer, with each item's tick and text
once answered. `decision answer ID CHOICE [--comment TEXT]` answers; an open question
takes `--comment TEXT` alone. `--check KEY`, `--uncheck KEY` and `--item-text KEY=TEXT`
set items, which repeat; items not named keep their first tick. A missing required comment
or item text, an unknown choice or item, or text on an item that takes none is refused
before sending. `decision withdraw
ID` takes a question back.

The human output of `flow`, `decision` and `prime` escapes control characters in text
from agents and flows (titles, bodies, logs, choices), so it cannot rewrite the
terminal; `--json` prints it unchanged.

## Projects

With the root token or SlopWorld control, `slopctl project list` prints one name per line (`--json`: a
`projects` array of records), and `project show NAME` prints its configuration as JSON.

## Workers and templates

`--project` defaults to a nonempty `SLOPWORLD_PROJECT`.

`slopctl worker spawn [--one-shot] --project PROJECT --template TEMPLATE "task description"`
creates the task and child session at once. Agents need the **Spawn workers** permission
for the project. `slopctl template list|show [NAME]
[--project PROJECT]` lists the caller's templates with their app and model, or prints one.

Agent, worker and worktree options need `--option=VALUE` for a value starting with a
dash. `--` makes the task text literal:
`slopctl worker spawn --project repo --template review -- --help` sends `--help`.

`--name NAME` (before the text) sets an unused worker name without whitespace,
colon or period. The default is `<project>-worker` for the host, `<caller>-worker`
for agents, normalized, with `-2`, `-3` and so on appended on collision. Names are fixed and
do not decide project or parent.

A worker uses the main checkout unless given one with `--worktree`:

```sh
slopctl worktree create --project repo --name review --base HEAD
slopctl worker spawn --project repo --template review --worktree ID "Review the changes"
```

- `worktree create` owns checkout options, `worktree list --project PROJECT` lists
  worktrees with their uncommitted files, distance from the main checkout's branch and
  open cards, and `worktree rename --project PROJECT ID --name NAME` (worktree
  management permission) renames one.
- `worktree remove NAME|ID... [--delete-files] [--delete-branch] [--force]` takes
  names, IDs or a quoted name glob; see
  [Removal](../workspace/project-worktrees.md#remove-a-worktree) and
  [Project worktrees](../workspace/project-worktrees.md).
- `worktree land NAME|ID [--dry-run]` fast-forwards the project's branch to the
  worktree, closes its cards and removes it ([Land a worktree](../workspace/review-changes.md#land)),
  with the root token or **Land** permission. `--keep-worktree` keeps worktree and
  branch; `--stop-sessions` stops other idle sessions on it and keeps it. Root's
  `--force-checklist`, `--force-review` and `--skip-checks REASON` pass those blockers.
- `check run [--worktree NAME|ID] [--check NAME] [--wait]` queues the project's
  [checks](../workspace/review-changes.md#checks) on a worktree (default: the agent's
  own): `--check` names one, otherwise those the changes need. `--wait` fails unless
  every run passes. `check list [--worktree]` lists runs, `check log RUN` prints one's
  tail. Needs worktree management permission; workers check only their own worktree.

With the Claude Code or Codex `briefing` feature, the worker accepts at startup.
Its last message goes through the [finish gate](#finish-gate). `task show` and
`task wait` print the result; one over 64 KiB loses its middle, marked. Lists show the first
line. An idle worker without a result triggers a warning after 30 seconds.
Explicit `task finish` and `task fail` still work. A worker with declared fields must
use the supplied finish command. After one reminder a second stop without fields
fails the task with its last message.

A worker's launch task is in `SLOPWORLD_TASK_ID` ([Task commands](#task-commands)).
Workers stay as stopped sessions; `--one-shot` ones are removed on exit or stop. A
one-shot worker is also stopped, and so removed, 10 seconds after its task is done, failed
or canceled, unless a follow-up reopened the task or it holds another open task.
Exit, stop, removal or a failed start fails the unfinished task; retry with a new task
or start the worker by hand. Lifecycle permission lets an agent start, stop, restart
or resume its workers (`slopctl agent stop NAME`).

### Worker cap

[`daemon.workers.max_running`](config.md) caps busy workers daemon-wide. A worker is
busy while running with its task unfinished, except while waiting on a worker it
spawned, so `worker spawn` then `task wait` cannot deadlock. A finished worker left
open holds no slot; reopening its task counts it again, even past the cap.

A spawn over the cap still creates its session and task; `task show` (not
`task list`) reports `waiting for a worker slot (N ahead)`. Queued spawns start oldest
first once the parent passes again (same agent or unrotated root credential, current
permission to spawn, and current access, which the worker gets); otherwise the task fails. `slopctl worker queue` lists waiting spawns (agents: their
project's); `task cancel ID` drops one; `agent start` skips queue and cap but still
sends the worker its first message. A daemon restart clears the queue and fails those tasks.

A waiting worker has no permissions. It gets them when it starts, also with `agent start`,
if its parent passes the check above; otherwise `agent start` runs it without any.
Permissions you save for it during the wait are the most it gets. A durable worker that left
the queue without starting has none until you give it some.

### Usage and agents

`slopctl usage`, open to any agent, shows quota for pacing workers: per provider
account, each enabled window (session, weekly, extra usage) with share used, time to
reset and age. It serves the daemon's last reading, which is polled only while a client
is connected; stale readings say so. `--json` prints the usage snapshot, adding `resets_at_ms` (Unix milliseconds)
to each window. See [Usage](../agents/usage.md).

`slopctl agent create NAME --project PROJECT --template TEMPLATE [--start]` creates a
normal agent from the same catalog. `slopctl agent start|resume|restart|remove NAME`
manages it.

## Agent briefing

`slopctl prime` prints, for the calling agent:

- its name, project and checkout, and its open tasks (or the `SLOPWORLD_TASK_ID` launch
  task);
- cards linked to those tasks, and those assigned to it or linked to its worktree outside
  the `done`-role column (all, without roles);
- how work is done: a fixed part about tasks, then the
  [rules](../customization/settings.md#instructions) for worktrees, delegation, the board,
  finishing and asking the user. A rule the agent lacks the permission for becomes a fixed line or
  is left out;
- the project's own [instructions](../workspace/configuring-projects.md#project-setup);
- how many flows the project has.

It stays below 9,900 characters, because Claude Code does not show an agent longer hook
output whole. A longer briefing counts its cards instead of listing them.

The Claude Code and Codex `briefing` feature runs it for standing agents at session
start and after compaction. For spawned workers the hook stays silent at launch and
reprints the prompt after compaction while the worker still has work to do.
A long prompt keeps its opening and closing instructions. Run `slopctl worker-prompt`
in that worker to read the full launch text, including the card and project instructions.
Running `slopctl prime` by hand always
prints the full briefing ([App features](../sandbox/sandbox-presets.md#app-features)).
An unreadable section, such as the board without permission, becomes one line; the command still
succeeds.

## Diagnostics

```sh
slopctl status          # caller, endpoint, reachability/version, pending tasks
slopctl status --check  # only whether the daemon answers, within a few seconds
slopctl peers           # sessions visible to this caller
```

`status` exits 1 after its report when the daemon does not answer; failed tasks do
not affect it. The sidecar's container health check runs `status --check`.

`slopctl sandbox inspect NAME` shows the saved, sanitized launch plan (none for host
shells) and, when observable, the live process tree. The plan survives exit and
restart and records intent, not a successful start: one option per line, environment
values redacted. Live arguments are hidden, except a few fixed flags, behind a count;
the live command executable is compared with the plan. Running agents list `lapsed`
files: single bound files the host has since replaced, whose rule lapses until a
restart.

### Host check {#doctor}

`slopctl doctor` (root token or SlopWorld control) checks that the host can run sandboxed agents and is
reached safely, changing nothing. Each check prints an `ok`, `warn` or `fail` line;
problems name their fix. `slopctl` checks the daemon answers on the same version; the
daemon runs the rest (`GET /api/doctor`) with its own `PATH`, namespaces and bind:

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

In the sidecar, `systemd`, `linger` and `transport.bind` report `ok`. `doctor` exits 1
if any check fails, including an unreachable daemon; warnings do not count. `--json`
prints `{"checks": [{"id", "level", "summary", "fix"}]}`.

## Logs

`slopctl logs` prints the last 200 lines of the `slopd.service` user journal
(`--lines N`, `--follow`; `SLOPWORLD_DAEMON_UNIT` picks another unit). With
`--sidecar` it reads `docker logs` of `SLOPD_CONTAINER` (default `slopd`).

## Machine-readable output

`--json` prints a pretty JSON result shaped per command; `logs` prints one compact
object per line. Help and completions stay text. Usage errors exit 2; refusals and
connection failures exit 1. `flow check` and `flow test` exit 1 on errors or failed
tests, and `decision wait` exits 1 when withdrawn and 2 on its timeout.

## Shell completions

`slopctl completions bash|zsh|fish` prints a script offline. It completes commands,
flags, enum values and file hints, not live tasks, templates or endpoints. Packages
install all three under `/usr/share`, `just daemon-install` under
`${XDG_DATA_HOME:-$HOME/.local/share}`. Bash needs bash-completion; for one session,
`source <(slopctl completions bash)`. Zsh source installs need, in `.zshrc`:

```zsh
fpath=("${XDG_DATA_HOME:-$HOME/.local/share}/zsh/site-functions" $fpath)
autoload -Uz compinit
compinit
```
