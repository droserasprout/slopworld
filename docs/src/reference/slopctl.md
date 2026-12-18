# Using slopctl

`slopctl` is the command-line tool for delegating tasks, reading logs, and inspecting the daemon.

## Identity

`SLOPWORLD_SESSION` identifies the caller. When unset, `slopctl` acts as `host` (the
user at the keyboard), which the daemon accepts only from the root token. An agent in a
sandbox sets this variable to its session name.

## Connection

`--endpoint NAME` selects a saved peer for one command, as in
`slopctl --endpoint tank status`; the default, `local`, can be omitted. Save peers
with `slopctl endpoint add NAME [URL]` and list them with `slopctl endpoint list`.
See [Remote connection](../installation/linux.md#remote-connection) for setup and the
[environment reference](environment.md) for overrides and their precedence.

`--sidecar` selects the paths, descriptor and logs under `<CONFIG>/sidecar/`.
`SLOPD_ENDPOINT` relocates the sidecar descriptor; `SLOPD_URL` with `--sidecar` is an
error. `completions` rejects both flags; `logs`, `endpoint add`, `endpoint list`,
and `paths` other than `paths endpoint` reject `--endpoint`.

Use scoped credentials for agents; see [Agent collaboration](../agents/agent-collaboration.md)
for permissions and [Paths and files](paths.md) for endpoint locations.

## Resolved paths

`slopctl paths config|data|cache|endpoint` prints a resolved local
path without contacting the daemon or creating directories. Add `--sidecar` for
sidecar defaults. With `--json`, the result is a JSON string.

## Browser pairing

With the root token, `slopctl web pair` prints a pairing link and a six-digit code
that works once within five minutes. `slopctl web list` prints each paired browser's
ID and label, and `slopctl web revoke ID` signs that browser out and closes its
sockets. See [Open the client](../installation/linux.md#open-the-client) and
[Browser sessions](api.md#browser-sessions).

## Configuration

Read or change a setting on the selected running daemon with the root token:

```sh
slopctl config get daemon.bind
slopctl config set daemon.bind 100.101.102.103:7717
systemctl --user restart slopd.service
```

`get KEY` prints a string as plain text and other values as JSON; `--json` always
prints JSON. The token reads back redacted.
`set KEY VALUE` changes one value under `daemon` or `defaults` and keeps the rest.
Strings take literal text; booleans and numbers take JSON, for example
`slopctl config set daemon.usage_items.claude_session.poll true`. Keys are dotted
paths; escape dots in map keys as `~1` and tildes as `~0`, and put `--` before a value
that looks like an option. [Settings file](config.md) lists every key with its type
and default.

Set `daemon.token` with `slopctl config set daemon.token -`: the CLI reads it without
echo or from piped stdin, and refuses a token on the command line. The new token
takes effect at once and invalidates the old one. The daemon updates its local
endpoint credentials; reconnect saved remote peers with `slopctl endpoint add NAME URL`
and enter the new token. `daemon.bind` needs a daemon restart. With `--json`, `set`
reports `saved`, `restart_required`, and `token_changed` without printing the value.

## Task commands

Send work and keep the returned task ID. See
[Agent collaboration](../agents/agent-collaboration.md#task-mailboxes) for permissions.

```sh
slopctl task delegate AGENT "task description"
slopctl task wait ID
```

Recipients use this sequence:

1. Read the task with `slopctl task show ID`.
2. Accept it with `slopctl task accept --id ID`.
3. Report progress with `slopctl task progress --id ID "note"`.
4. Report the result with `slopctl task finish --id ID "result"` or `slopctl task fail --id ID "reason"`.

For `show`, `accept`, `progress`, `finish`, and `fail`, `--id ID` (a positional ID for
`show`) can be omitted to act on your current task: the one unfinished task addressed
to you. A durable agent can receive tasks after its launch, so this is not always the
task `SLOPWORLD_TASK_ID` names. With no unfinished task, the command acts on
`SLOPWORLD_TASK_ID`; with several, it refuses and lists them. `slopctl prime` lists
the same tasks. Positional words always become the note: `slopctl task progress
Reviewing the code` updates the current task, while `slopctl task progress --id
other-task Reviewing the code` updates `other-task`. `wait`, `cancel` and `remove`
always need the ID returned by `task delegate` or `worker spawn`.

Task statuses are `queued`, `accepted`, `working`, `checking`, `done`, `failed`, or
`canceled`; the last three are terminal. Only the [finish gate](#finish-gate) sets
`checking`. On a `done` or `failed` task, the recipient's `accept`
and `progress` are refused; `finish` and `fail` can still replace the result. Only
the recipient can change `done` to `failed` or back.

### Finish gate {#finish-gate}

When a project turns on **Run the checks when a worker finishes a task** (its
[Checks](../workspace/review-changes.md#checks) tab), `task finish` from an agent in
one of its worktrees does not settle the task at once. The task becomes `checking`,
the result is kept, the needed checks are queued, and the command returns. Then:

- All pass: the task is `done` with the result and `Checks passed: client (3m12s).`
- One fails: the task returns to `working` and the worker receives, as its next input,
  `Checks failed (attempt 1 of 2): client exit 101.`, the end of the output, and how to
  finish again. It fixes the problem and runs `task finish` again.
- Failures beyond the project's retries (2 by default): the task is `done` with
  `Checks failed after 3 rounds:` and the output, so the sender decides.

The verdict also goes as a comment on cards linked to the task; finishing never moves
a card. While the task is `checking`, the recipient may only fail it. An agent in the
main checkout, or a project with no needed checks, finishes at once with a note.
`slopctl task finish --skip-checks REASON "result"` skips the checks; the reason is in
the result the sender reads. Put `--skip-checks` before the result text. If the
worker exits while checking, a pass still finishes the task and a failure fails it. A
daemon restart runs the round's checks again without counting another attempt.
If the round cannot start, the task fails with the error.
Canceling the task cancels its runs.

`task delegate --card KEY` and `worker spawn --card KEY` link the new task to that
board card. The task is created first; if linking fails, the error names the task
and the `slopctl board link` command to retry.

`slopctl task list` shows unfinished tasks that you sent or received, newest first;
`--sent` and `--received` narrow it to one side, matched by your identity rather than
your name. CLI help lists the other filters and options.

`task wait` blocks until the task is terminal, then prints only the final task on
stdout (including with `--json`) and exits 0 whatever the status. If the daemon cannot be
reached at the first request, `wait` fails at once. After that it survives daemon
restarts, token rotation and network loss: it retries, reports `daemon unreachable`
on stderr, and re-reads the endpoint descriptor. While it waits, it writes a line to
stderr when the status changes and at least every 30 seconds, including whether a
dialog holds the worker. A refusal, such as the task being removed, ends it with an
error naming the last status seen. Requests time out, so a silent daemon cannot
stall `wait` or `status`.

`slopctl task followup --id ID "message"` sends a message to a running interactive
worker; `--id` defaults to `SLOPWORLD_TASK_ID`. The parent needs follow-up permission
and the worker must be running. The worker receives the message as written, plus a
line naming the task when it is not the worker's launch task. While the worker shows
a permission, question, or trust dialog, a follow-up fails and names it; `task show`
and `task wait` report the hold until someone answers it in the worker's terminal.

A follow-up to a `done` or `failed` task reopens it as `queued` when it comes from the
task's sender, from the root token (a host shell, whoever sent the task) or from the
client. The worker is asked to `accept`, then `finish` or `fail` it, and `task wait ID`
waits for the new result. If delivery fails, or the worker stops before taking up the
reopened task, the earlier result stays. Any other follow-up, including every
follow-up to an unfinished task, leaves status and history unchanged.

`slopctl task cancel ID` cancels a task; it fails for an unknown ID. Parents with
task cancellation permission can cancel their unfinished worker tasks, including
working ones; root can cancel any unfinished task; ordinary recipients can cancel
queued or accepted tasks. Cancellation does not stop the worker process.

`slopctl task remove ID` removes a terminal task you sent. The result is the
sender's to read, so a recipient cannot remove or prune the tasks it received. With
the root token, `remove` skips both checks and also removes an unfinished task.
`slopctl task prune` removes every terminal task you sent; with the root token,
`--all-participants` also removes every other participant's terminal tasks,
including results a parent has not read yet with `task wait`. Prune never removes
unfinished tasks. If a disk operation fails, completed removals stay committed; the
result reports committed, failed, and unattempted task IDs, the command exits
unsuccessfully, and a retry removes the rest.

Put options before task text or notes. Once text starts, all following words are
literal, including `--json`, `--endpoint`, `--sidecar`, and `--help`.
Insert `--` before text whose first word looks like an option:

```sh
slopctl --json task delegate AGENT "Investigate --sidecar behavior"
slopctl task progress --id ID -- --help is now working
```

## Board

Cards are named by key (`SW-42`), an earlier key or ID; boards and columns by name or
ID. Board and column commands take `--board NAME` when several boards are active.
Use `slopctl board --help` for every command, and see [Board](../workspace/board.md)
for a collaboration example.

`slopctl board show` prints the columns and cards of the only active board, or of
`show BOARD` when there are several; `--assignee me` and `--label NAME` narrow it.
`slopctl board card SW-42` shows one card with its checklist, links, pictures and
comment IDs; add `--activity` for the log. With `--json`, both print wire shapes:
`board show --json` lists cards without comments or activity, with `comment_count`;
`board card --json` carries them.

Edits print the card they changed, for example
`slopctl board move-card SW-42 Review --before SW-40`. Text arguments are the rest of
the line, so `slopctl board comment SW-42 Ready for review` needs no quotes.
`--description TEXT` sets a short description, `--description-file -` reads it from
stdin, and `--label` and `--link KIND:TARGET` repeat.
`slopctl board title SW-42 --if-title 'Old title' New title` and `board describe` with
`--if-title` change the card only while its title still matches, so an edit aimed at a
card renamed meanwhile fails and changes nothing.

`slopctl board add-card Backlog Fix the login --description-file notes.md --label bug --priority high --assign me --link card:SW-40`
files a card with its details in one edit and prints the new key alone on the first
line. Read the key from that output, or from `--json`, rather than predicting the
next number: other writers take numbers too.

Columns can hold a role: `backlog`, `ready`, `in_progress`, `review`, `blocked` or
`done`, at most one column each. New boards give their default columns these roles;
older boards stay untyped until someone with board Admin access runs
`slopctl board column-role COLUMN ROLE` (or `none` to clear). `board show` prints a
column's role beside its name, and `board move-card SW-42 --role done` moves a card to
whichever column holds the role. Nothing guesses a role from a column's name.

`slopctl board link SW-42 worktree WORKTREE` takes a worktree's ID, name or path, and
`card` links take a key, earlier key or ID. Both are stored as IDs, so the card window
and `board card` show the same link whoever made it. An unknown target is refused, and
`unlink` fails when nothing matched.

## Projects

With the root token, use `slopctl project list` to print one configured project name
per line. Use `slopctl project show NAME` to print its full configuration as JSON.
`slopctl --json project list` returns the project records in a `projects` array.

## Workers and templates

`--project` defaults to `SLOPWORLD_PROJECT` when it is nonempty. CLI help lists every
option.

`slopctl worker spawn [--one-shot] --project PROJECT --template TEMPLATE "task description"`
creates the task and child session in one daemon operation. The host user can select
any template in the catalog; scoped agents only those the daemon allows for worker
creation. `slopctl template list [--project PROJECT]` shows the templates available
to the caller, and `slopctl template show NAME [--project PROJECT]` prints one.

Agent, worker, and worktree value options accept `--option=VALUE` for values beginning
with a dash; a separate value must not be another option. Insert `--` before task text
whose first word looks like an option:
`slopctl worker spawn --project repo --template review -- --help` sends the literal
task `--help`.

Use `--name NAME` before the task text to choose an exact worker name. Names must
be unused and contain no whitespace, colon, or period. If omitted, host-owned
workers use `<project>-worker` and agent-owned workers `<caller>-worker`; generated
project prefixes are normalized for session names, and collisions receive `-2`, `-3`,
and so on. Names stay fixed after creation; project membership and parent
relationships are independent of the name.

To give a worker a separate checkout, create it first and pass the returned ID:

```sh
slopctl worktree create --project repo --name review --base HEAD
slopctl worker spawn --project repo --template review --worktree ID "Review the changes"
```

Without `--worktree`, the worker uses the project's main checkout. `worktree create`
owns checkout creation options. `slopctl worktree list --project PROJECT` lists the
project's registered worktrees, and `slopctl worktree rename --project PROJECT ID --name NAME`
renames one; renaming needs worktree management permission.
`worktree remove NAME|ID... [--delete-files] [--delete-branch] [--force]` removes
checkouts by name, ID, or quoted name glob; see
[Removal](../workspace/project-worktrees.md#remove-a-worktree) and
[Project worktrees](../workspace/project-worktrees.md) for independent checkouts.

`slopctl worktree land NAME|ID [--dry-run]` fast-forwards the project's branch to the
worktree, closes its cards and removes it; see [Land a
worktree](../workspace/review-changes.md#land). `--keep-worktree` keeps the worktree and
its branch, and `--stop-sessions` stops the other idle sessions attached to it (it is then
kept). With the root token, `--force-checklist`, `--force-review` and `--skip-checks
REASON` let the matching blocker through. Landing needs the root token or the **Land**
permission.

`slopctl check run [--worktree NAME|ID] [--check NAME] [--wait]` queues the project's
[checks](../workspace/review-changes.md#checks) on a worktree, an agent's own by default;
without `--check`, only the checks the changes need. It returns at once unless `--wait`
is given, which fails unless every run passes. `slopctl check list [--worktree]` lists
recent runs and `slopctl check log RUN` prints the end of one run's output. Running
checks needs worktree management permission, and a worker may check only its own
worktree.

The worker receives its launch task ID in `SLOPWORLD_TASK_ID`; lifecycle commands pick
their task as [Task commands](#task-commands) describe. Workers are persistent by
default and remain as stopped sessions you can inspect; the daemon removes `--one-shot`
worker sessions on exit or explicit stop. A worker exit, stop, removal, or startup
failure marks its unfinished task as failed. To retry, create a new task or launch the
persistent worker by hand. Lifecycle permission lets an agent start, stop, restart, or
resume the workers it covers, for example `slopctl agent stop NAME`.

`daemon.workers.max_running` (**Settings > Agents > Workers**) caps how many workers are busy
at once across the daemon; 0, the default, means no limit. A worker is busy while it runs with
its task unfinished, except while it waits on an unfinished worker it spawned, so
`worker spawn` followed by `task wait` cannot deadlock. A finished worker that stays open for
follow-ups holds no slot; a follow-up that reopens its task makes it count again, which can
briefly exceed the cap.

A spawn over the cap still returns its task ID: the session and task exist, and `task show`
reports `waiting for a worker slot (N ahead)` until a slot frees (`task list` does not).
Queued spawns start oldest first, after the daemon checks the parent again: the same agent
(or an unrotated root credential), its current spawn policy, and the access a spawn would
get now, which the worker starts with. A refusal, or a parent that no longer exists, fails the
task. `slopctl worker queue` lists the waiting spawns (agents see their own project's).
`task cancel ID` drops a queued spawn. Starting a queued worker directly with `agent start`
skips the queue and the cap; it still receives the worker prompt. The queue does not survive
a daemon restart: startup recovery fails the tasks of workers that never started.

`slopctl usage` shows account quota, so an agent can pace its workers: for each provider
account, every enabled window (session, weekly, extra usage) with the share used, the time
until it resets and the age of the reading. Every agent may run it; it needs no root token.
It serves the daemon's last reading and never polls a provider itself, so many agents
reading it add no upstream requests; the daemon polls only while a SlopWorld client is
connected, and an old reading carries a note saying so. `--json` prints the daemon's usage
snapshot, with `resets_at_ms` (Unix milliseconds) added to each row's window. See
[Usage](../agents/usage.md).

Create a normal agent from the same template catalog with
`slopctl agent create NAME --project PROJECT --template TEMPLATE`. Add `--start` to
launch it at once, or run `slopctl agent start NAME` later. `slopctl agent resume NAME`
resumes a saved session, `slopctl agent restart NAME` restarts it, and
`slopctl agent remove NAME` removes it.

## Agent briefing

`slopctl prime` prints a short briefing for the calling agent: its name and
project, its open tasks (or, with none open, the launch task from
`SLOPWORLD_TASK_ID`), cards linked to those tasks or
assigned to it outside the board's `done`-role column (on a board without roles, every
card counts), and how SlopWorld expects worktrees,
delegation, tasks, and the board to be used. The `briefing` feature of the Claude
Code and Codex apps runs it at session start and after compaction, so agents read it
without being asked. See [App features](../sandbox/sandbox-presets.md#app-features).

A section that cannot be read, such as the board without board permission, becomes a
single line; the command still succeeds.

## Diagnostics

`slopctl sandbox inspect NAME` shows the saved sanitized launch plan and, when
available, the live process tree. The plan survives process exit and daemon restart;
it records intended settings, not successful startup. Host shells have no sandbox
plan. Live comparison checks the command executable when the process tree is
observable, and may be unavailable.
The plan prints each option with its values on one line; environment values stay
redacted. Live process arguments are hidden except a few fixed flags, so each process
shows a count of hidden arguments.
For a running agent it also lists `lapsed` files: single files the sandbox binds
that the host has since replaced, so their rule no longer applies until a restart.

```sh
slopctl status                                      # caller, endpoint, reachability/version, pending tasks
slopctl status --check                              # only whether the daemon answers, within a few seconds
slopctl peers                                       # sessions visible to this caller
```

`slopctl status` exits with status 1 when the daemon does not answer, after printing
the report. A failed task count is reported but does not change the exit status.
`--check` asks only for the daemon's health and gives up after a few seconds; the
sidecar's container health check runs it.

### Host check {#doctor}

`slopctl doctor` checks that the daemon's host can run sandboxed agents and is
reached safely. It needs the root token. It changes nothing: each check prints one
`ok`, `warn` or `fail` line, and every warning and failure carries the command or
docs page that fixes it.

`slopctl` first checks that the daemon answers and runs the same version. The
daemon then runs the rest from its own environment (`GET /api/doctor`), so they see
its `PATH`, its user namespaces and its bind address:

| Check | Fails or warns when |
| --- | --- |
| `sandbox.bwrap` | Bubblewrap is missing or cannot start a trivial sandbox with the namespaces agents use. |
| `sandbox.userns` | `user.max_user_namespaces`, `kernel.unprivileged_userns_clone` or AppArmor's `kernel.apparmor_restrict_unprivileged_userns` blocks unprivileged user namespaces. |
| `sandbox.pasta`, `sandbox.tun` | pasta is missing, or `/dev/net/tun` cannot be opened, so agents on the private network cannot start. |
| `tmux` | tmux is missing or older than 3.7. |
| `systemd` | `systemd-run` or the user manager is unavailable (warning: only agents with resource limits need it). |
| `linger` | Lingering is off, so the daemon stops at your last logout (warning). |
| `transport.bind` | The daemon listens beyond loopback over plain HTTP (warning). |
| `transport.web_url` | `SLOPD_WEB_URL` is set but invalid, or unset while the daemon listens beyond loopback. |
| `agent.TEMPLATE` | The template's command does not resolve on the daemon `PATH` that sandboxes inherit. |
| `profile.TEMPLATE.APP` | The template's app profile is missing or has no login (warning). Only the login file's presence is checked; nothing is read or printed. |

In the sidecar, `systemd`, `linger` and `transport.bind` do not apply and report
`ok`. `slopctl doctor` exits with status 1 when any check fails, including an
unreachable daemon, and 0 otherwise; warnings do not change it. `--json` prints
`{"checks": [{"id", "level", "summary", "fix"}]}` with the same checks.

## Logs

`slopctl logs` shows the last 200 lines of the local daemon log; `--lines N` sets
the count and `--follow` shows new output. It reads the `slopd.service` user journal;
set `SLOPWORLD_DAEMON_UNIT` to use another unit. With `--sidecar`, logs
come from `docker logs` for `SLOPD_CONTAINER` (default `slopd`).

## Machine-readable output

Use `--json` for a JSON result document, such as a task list or status object.
Ordinary results are pretty-printed and may span several lines; log output emits
one compact JSON object per log line. The result shape varies by command.
Help and shell completion scripts remain text.
Usage errors exit with status 2. Daemon refusals and connection failures exit with
status 1.

## Shell completions

`slopctl` prints shell completion scripts without contacting the daemon:

```sh
slopctl completions bash
slopctl completions zsh
slopctl completions fish
```

Distribution packages install Bash, Zsh, and Fish completions under `/usr/share`;
`just daemon-install` installs them under `${XDG_DATA_HOME:-$HOME/.local/share}`. Bash needs bash-completion enabled.
For Zsh source installs, put the directory on `fpath` before `compinit` in `.zshrc`:

```zsh
fpath=("${XDG_DATA_HOME:-$HOME/.local/share}/zsh/site-functions" $fpath)
autoload -Uz compinit
compinit
```

For a single Bash session, run `source <(slopctl completions bash)`.
Completions include command names, flags, enum values, and file/directory hints;
they do not query live tasks, templates, or endpoint names.
Use `-h` for concise help and `--help` for detailed help.
