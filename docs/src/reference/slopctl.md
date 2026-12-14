# Using slopctl

`slopctl` is the command-line tool for delegating tasks, reading logs, and inspecting the daemon.

## Identity

`SLOPWORLD_SESSION` identifies the caller. When unset, `slopctl` acts as `host` (the
user at the keyboard), which the daemon accepts only from the root token. An agent in a
sandbox sets this variable to its session name.

## Connection

The [environment reference](environment.md)
covers connection overrides and their precedence.

Use `slopctl --endpoint NAME` to select a saved peer. Save peers with
`slopctl endpoint add NAME [URL]` and list them with `slopctl endpoint list`.
See [Remote connection](../installation/linux.md#remote-connection) for setup.

For one command, use `slopctl --endpoint tank status`. The default
`--endpoint local` can be omitted.
`--sidecar` selects the paths, descriptor and logs under `<CONFIG>/sidecar/`.
`--endpoint NAME` still picks a saved peer, and `SLOPD_ENDPOINT` relocates the
sidecar descriptor. `SLOPD_URL` with `--sidecar` is an error rather than a silent
override. `completions` rejects both flags; `logs`, `endpoint add`, `endpoint list`,
and `paths` other than `paths endpoint` reject `--endpoint`.
`slopctl peers` continues to list live daemon sessions.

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
prints JSON. Token reads remain redacted.
`set KEY VALUE` preserves other settings and accepts individual values under
`daemon` and `defaults`. Strings take literal text; booleans and numbers
take JSON, for example `slopctl config set daemon.usage_items.claude.poll true`.
Paths use dots; escape dots in map keys as `~1` and tildes as `~0`.
[Settings file](config.md) lists every key with its type and default.
Use `--` before a literal value that looks like an option.

Set `daemon.token` with `slopctl config set daemon.token -`: the CLI reads it without
echo or from piped stdin, and refuses a token on the command line.
Changing `daemon.bind` requires a daemon restart. Changing `daemon.token` takes
effect immediately and invalidates the old token; reconnect saved remote peers
with `slopctl endpoint add NAME URL` and enter the new token. The daemon updates its
local endpoint credentials automatically. With `--json`, `set` reports `saved`,
`restart_required`, and `token_changed` without printing the value.

## Task commands

Use task commands to send work, find tasks, update status, and remove tasks.
See [Agent collaboration](../agents/agent-collaboration.md#task-mailboxes) for permissions.
Keep the returned task ID:

```sh
slopctl task delegate AGENT "task description"
slopctl task wait ID
```

Recipients use this sequence:

1. Read the task with `slopctl task show ID`.
2. Accept it with `slopctl task accept --id ID`.
3. Report progress with `slopctl task progress --id ID "note"`.
4. Report the result with `slopctl task finish --id ID "result"` or `slopctl task fail --id ID "reason"`.

Task statuses are `queued`, `accepted`, `working`, `done`, `failed`, or `canceled`.
A task is terminal when its status is `done`, `failed`, or `canceled`.

`task delegate --card KEY` and `worker spawn --card KEY` link the new task to that
board card. The task is created first; if linking fails, the error names the task
and the `slopctl board link` command to retry.

Use `slopctl task list` to find work.
Use `slopctl task followup --id ID "message"` to send a follow-up to a
running interactive worker. The parent must have follow-up permission. The worker receives the message
as written, plus a line naming the task when it is not the worker's launch task.
A follow-up to a `done` or `failed` task reopens it as `queued` when it comes from the
task's sender, from the root token (a host shell, whoever sent the task) or from the
client. It then appends a notice asking the worker to `accept`, then `finish` or `fail`
it, and `task wait ID` waits for the new result. If delivery fails, or the worker stops
before taking up the reopened task, the earlier result stays. Any other follow-up,
including every follow-up to an unfinished task, leaves status and history unchanged.
Delivery requires a running agent.
While the worker shows a permission, question, or trust dialog, a follow-up fails and
names it; `task show` and `task wait` report the hold until someone answers it in the
worker's terminal.
Use `slopctl task cancel ID` to cancel a task. Parents with task cancellation permission can cancel their unfinished
worker tasks, including working tasks; root can cancel any unfinished task; ordinary
recipients can cancel queued or accepted tasks. Cancellation does not stop the worker process.
Use `slopctl task remove ID` to remove a terminal task you sent. The result is the
sender's to read, so a recipient cannot remove or prune the tasks it received. With the
root token, `remove` skips both checks and also removes an unfinished task.
Use `slopctl task prune` to remove every terminal task you sent. If a disk operation fails,
completed removals remain committed. The result reports committed, failed, and
unattempted task IDs; the command exits unsuccessfully. Retry to remove the remaining
terminal tasks.
`slopctl task prune --all-participants` requires the root token.
It also removes every other participant's terminal tasks, including results a parent
has not read yet with `task wait`. Prune never removes unfinished tasks.
CLI help lists the current filters and options.

For `show`, `accept`, `progress`, `finish`, and `fail`, select the task with `--id ID`
(a positional ID for `show`), or omit it to act on your current task: the one unfinished
task addressed to you. A durable agent can receive tasks after its launch, so this is
not always the task `SLOPWORLD_TASK_ID` names. With no unfinished task, the command acts
on `SLOPWORLD_TASK_ID`; with several, it refuses and lists them, and you must pass
`--id ID`. `slopctl prime` lists the same tasks. Positional words always become the note.
For example, `slopctl task progress Reviewing the code`
updates the current task, while `slopctl task progress --id other-task Reviewing the code`
updates `other-task`. `followup` defaults to `SLOPWORLD_TASK_ID`.
A follow-up about a task other than the recipient's `SLOPWORLD_TASK_ID` ends with a
line naming the task ID. `wait`, `cancel` and `remove` always need the ID returned by
`task delegate` or `worker spawn`; `cancel` fails for an unknown ID.
On a `done` or `failed` task, the recipient's `accept` and `progress` are refused;
`finish` and `fail` can still replace the result. Only the recipient can change `done`
to `failed` or back; the sender and supervising sessions cannot.

Put options before task text or notes. Once text starts, all following words are
literal, including `--json`, `--endpoint`, `--sidecar`, and `--help`.
Insert `--` before text whose first word looks like an option:

```sh
slopctl --json task delegate AGENT "Investigate --sidecar behavior"
slopctl task progress --id ID -- --help is now working
```

`slopctl task list` shows unfinished tasks that you sent or received, newest first;
`--sent` and `--received` narrow it to one side, matched by your identity rather than your name.
`wait` blocks until `done`, `failed`, or `canceled`, then prints the final task.
Stdout (including `--json`) contains only the final task result. `wait` exits 0
for every terminal status; read the status from the result.
If the daemon cannot be reached at the first request, `wait` fails at once. After
that it survives daemon restarts, token rotation and network loss: it retries,
reports `daemon unreachable` on stderr, and re-reads the endpoint descriptor.
While it waits, `wait` writes a line to stderr when the status changes and at least
every 30 seconds, including whether a dialog holds the worker. A
refusal, such as the task being removed, ends it with an error naming the last
status seen. Requests time out, so a silent daemon cannot stall `wait` or `status`.

## Board

Cards are named by key (`SW-42`), an earlier key or ID; boards and columns by name or ID. `slopctl board show` prints the columns and cards of the only active board, or of `show BOARD` when there are several; `--assignee me` and `--label NAME` narrow it. `slopctl board card SW-42` shows one card with its checklist, links, pictures and comment IDs; add `--activity` for the log. Edits print the card they changed, for example `slopctl board move-card SW-42 Review --before SW-40`. Text arguments are the rest of the line, so `slopctl board comment SW-42 Ready for review` needs no quotes. `slopctl board add-card Backlog Fix the login --description-file notes.md --label bug --priority high --assign me --link card:SW-40` files a card with its details in one edit and prints the new key alone on the first line. Read the key from that output, or from `--json`, rather than predicting the next number: other writers take numbers too. `slopctl board link SW-42 worktree WORKTREE` takes a worktree's ID, name or path, and `card` links take a key, earlier key or ID; both are stored as IDs, so the card window and `board card` show the same link whoever made it. An unknown target is refused, and `unlink` fails when nothing matched. `--description TEXT` sets a short description, `--description-file -` reads it from stdin, and `--label` and `--link KIND:TARGET` repeat. Board and column commands take `--board NAME` when several boards are active. `slopctl board title SW-42 --if-title 'Old title' New title` and `board describe` with `--if-title` change the card only while its title still matches, so an edit aimed at a card that was renamed meanwhile fails and changes nothing. `--json` prints the wire shapes instead. `board show --json` lists cards without comments or activity, with `comment_count`; `board card --json` carries them. Use `slopctl board --help` for every command. See [Board](../workspace/board.md) for a collaboration example.

## Projects

With the root token, use `slopctl project list` to print one configured project name
per line. Use `slopctl project show NAME` to print its full configuration as JSON.
`slopctl --json project list` returns the project records in a `projects` array.

## Workers and templates

The following are abbreviated examples; CLI help lists all options.

All `--project` options default to `SLOPWORLD_PROJECT` when it is nonempty.
An explicit `--project` overrides that default.

`slopctl worker spawn [--one-shot] --project PROJECT --template TEMPLATE "task description"` creates the
task and child session in one daemon operation.
The worker uses the selected template.

The host user can select any template in the catalog.
Scoped agents can select only templates that the daemon allows for worker creation.

`slopctl template list [--project PROJECT]` shows the templates available to the caller.
`slopctl template show NAME [--project PROJECT]` prints one template that the caller can use.

Agent, worker, and worktree value options accept `--option=VALUE` for values beginning
with a dash. A separate value must not be another option.

Insert `--` before task text that has an option as its first item.
Use `--name NAME` before the task text to choose an exact worker name. Names must
be unused and contain no whitespace, colon, or period. If omitted, host-owned
workers use `<project>-worker`; agent-owned workers use
`<caller>-worker`. Generated project prefixes are normalized for session names,
and collisions receive `-2`, `-3`, and so on. Names stay fixed after creation;
project membership and parent relationships are independent of the name.

For example, `slopctl worker spawn --project repo --template review -- --help` sends the literal task
`--help`.

To give a worker a separate checkout, create it first and pass the returned ID:

```sh
slopctl worktree create --project repo --name review --base HEAD
slopctl worker spawn --project repo --template review --worktree ID "Review the changes"
```

`slopctl worktree list --project PROJECT` lists the project's registered worktrees, and
`slopctl worktree rename --project PROJECT ID --name NAME` renames one; renaming needs
worktree management permission.
`worktree create` owns checkout creation options. `worker spawn --worktree ID`
selects an existing checkout; omitting it uses the project's main checkout.
`worktree remove NAME|ID... [--delete-files] [--delete-branch] [--force]` removes
checkouts by name, ID, or quoted name glob; see
[Removal](../workspace/project-worktrees.md#remove-a-worktree).

The worker receives its launch task ID in `SLOPWORLD_TASK_ID`. A lifecycle command
that omits `ID` acts on the caller's one open task, and on `SLOPWORLD_TASK_ID` only when
none is open (see [Task commands](#task-commands)). Workers are persistent by default.
Lifecycle permission lets an agent start, stop, restart, or resume the workers it covers,
for example `slopctl agent stop NAME`.
The daemon removes `--one-shot` worker sessions on exit or explicit stop.
Persistent workers remain as stopped sessions that you can inspect.

A worker exit, stop, removal, or startup failure marks its unfinished task as failed.
To retry, create a new task or manually launch the persistent worker.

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

Create a normal agent with `slopctl agent create NAME --project PROJECT --template TEMPLATE`.
This command uses the same template catalog.
Add `--start` to launch the agent immediately, or run `slopctl agent start NAME` later.
Use `slopctl agent resume NAME` to resume a saved session, `slopctl agent restart NAME`
to restart it, and `slopctl agent remove NAME` to remove the session.

See [Project worktrees](../workspace/project-worktrees.md) for independent checkouts, worker worktrees, and
manual removal.

## Agent briefing

`slopctl prime` prints a short briefing for the calling agent: its name and
project, its open tasks (or, with none open, the launch task from
`SLOPWORLD_TASK_ID`), cards linked to those tasks or
assigned to it outside a Done column, and how SlopWorld expects worktrees,
delegation, tasks, and the board to be used. The `briefing` feature of the Claude
Code and Codex apps runs it at session start and after compaction, so agents read it
without being asked. See [App features](../sandbox/sandbox-presets.md).

A section that cannot be read, such as the board without board permission, becomes a
single line; the command still succeeds.

## Diagnostics

Use `slopctl sandbox inspect NAME` to view the saved sanitized launch plan and,
when available, the live process tree. The saved plan remains available after
process exit or daemon restart; it records intended settings, not successful startup.
Host shells have no sandbox plan. Live comparison is best-effort and may be unavailable.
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

`slopctl logs` shows the last 200 lines of the local daemon log.
Use `--lines N` to set the line count.
Use `--follow` to show new output.

It reads the `slopd.service` user journal.
Set `SLOPWORLD_DAEMON_UNIT` to use another unit. With `--sidecar`, logs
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

SlopWorld distribution packages install Bash, Zsh, and Fish completions for `slopctl`
under `/usr/share`. Source installation with `just daemon-install`
installs the scripts under
`${XDG_DATA_HOME:-$HOME/.local/share}`. Bash needs bash-completion enabled.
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
