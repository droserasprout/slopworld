# API overview

Clients talk to the daemon in binary Protobuf: over HTTP for requests, and over a WebSocket
for live updates and input. This page explains the contract. The endpoints are listed in
[API routes](api-routes.md), and the fields in
[`shared/slopworld.proto`](https://github.com/droserasprout/slopworld/blob/main/shared/slopworld.proto).

## Connect to the daemon

Send the token from the [endpoint file](paths.md#daemon-configuration) in the `x-slop-token`
header, on HTTP requests and on the WebSocket upgrade.

The protocol version is 2. Upgrade the daemon, client and CLI together: HTTP does not
negotiate a version, and the WebSocket requires `slopworld.protobuf.v2` or its compressed
variant.

### Authorization {#authorization}

The daemon's token is the root token and may do everything. An agent's token identifies the
agent, and the agent's saved
[permissions](../agents/agent-collaboration.md#parent-worker-access) decide what it may do.
A change of permissions applies at once, also to running workers and open connections.
Operations that were already admitted finish under the old permissions.

An agent with [SlopWorld control](../sandbox/security.md#slopworld-control) counts as root
where this page says root, with these exceptions:

- Answering decisions, approving flows, managing browser sessions and changing the root
  token need the root token itself.
- On the WebSocket, such an agent is not root.

Creating agents, changing permissions or the configuration, registering external checkouts
and opening host terminals need root. When an agent is removed, renamed or replaced, its
token is revoked and its WebSockets are closed.

### Public routes {#public-routes}

These routes need no token. All others, including `/api/health`, need a token or a browser
session.

| Method | Path | Serves |
| --- | --- | --- |
| `GET` | `/` | Web client bundle (no host data) |
| `GET` | `/index.html` | Same bundle |
| `GET` | `/assets/*path` | Bundle assets |
| `GET` | `/pair` | Static pairing page |
| `GET` | `/pair/style.css` | Pairing page style |
| `GET` | `/pair/pair.js` | Pairing page script |
| `POST` | `/pair/exchange` | Pairing code to browser session |

`POST /pair/exchange` takes form field `code` and answers:

- 403 unless `Origin` is the `SLOPD_WEB_URL` origin or an `http` loopback origin equal to `Host`;
- 401 for a wrong code;
- 409 when all 128 browser sessions are taken (revoke one);
- otherwise sets the session cookie and returns the proof in the body.

A code has six digits and lives five minutes. Only `slopctl web pair`, with the root token,
creates one, and at most 64 can be outstanding. Five wrong codes in a row withdraw all of
them; a correct or a new code resets the count. There is no rate limit by time.

These routes answer on every address the daemon listens on. Read [Remote
connection](../installation/remote.md) before you bind it to a LAN or overlay address.

### Browser sessions {#browser-sessions}

A paired browser sends two things instead of `x-slop-token`:

- the cookie `slopworld_browser_<port>`, which is `HttpOnly` and `SameSite=Strict`. The port
  is the one in `Host`, and on a default port the name is `slopworld_browser`. If
  `SLOPD_WEB_URL` is set, its path is the cookie's `Path`.
- the proof, in the header `x-slop-browser-proof` or as the WebSocket subprotocol
  `x-slop-browser-proof.<proof>`. The pairing page keeps it in `localStorage`.

Requests also need `Sec-Fetch-Site: same-origin`, or `Content-Type: application/x-protobuf`
from browsers without Fetch Metadata. Writes and upgrades need a trusted `Origin`. The
cookie alone opens only `/media/*` and `/api/fonts/*`.

A session has root authority and lasts 30 days. A write or an upgrade after day 15 renews
it. Sessions survive daemon restarts. They end when the root token changes or with
`slopctl web revoke ID`.

A request with a cookie that is not admitted is answered with 401, and `Error.error` says
why:

- `browser-proof-missing`: the session is live, but the proof is missing or wrong.
- `browser-session-ended`: there is no cookie, or the session expired, was revoked or was
  rotated out.

## HTTP

Routes under `/api/` take and return Protobuf with `Content-Type: application/x-protobuf`,
and errors as `Error`. A route without a request message takes no body. Query parameters are
text.

### Radio relay

`GET /media/radio?station=ID&stream=KEY&listener=UUID` streams a station's audio with its
media type. The ID and key come from the jukebox catalog. Use a new listener UUID for every
attempt, because one that is still active is answered with 409. Closing the response closes
the connection to the station.

`GET /media/radio/title?listener=UUID` returns JSON with the ICY `title`, a string or null,
and 404 for an unknown listener. Both routes need root.

## WebSocket

Connect to `/ws` with the subprotocol `slopworld.protobuf.v2`. Binary messages carry a
server `Event` or a `ClientMessage`, each with a payload oneof. Text frames are ignored, and
binary messages that cannot be decoded are dropped without a reply.

To get compressed server messages, offer `Sec-WebSocket-Protocol:
slopworld.protobuf.v2.deflate,slopworld.protobuf.v2`, without spaces. If the daemon chooses
the first, its messages are segments of one raw-deflate stream for the whole connection.
Append `00 00 FF FF` to each and inflate them all with the same decompressor. Close the
connection on any decoding error. Client messages are never compressed.

### Server events

| Event | Contents |
| --- | --- |
| `capabilities` | On connect: integration flags and terminal limits (`scrollback_lines`, dimension bounds). `frame_acks`: frames paced by `ack` ([Pacing and liveness](#pacing-and-liveness)). `find_files`: `GET /api/files/find` exists. |
| `sessions` | Session state, title, bell |
| `screen` | Terminal content; scroll replies add `off`, `request_id` and total scrollback rows in `history` |
| `usage` | Quotas, catalog metadata, resolved rows; optional `window` ([Usage polling](../agents/usage.md#usage-polling)) |
| `projects`, `library`, `jukebox` | Project and library catalogs, jukebox state |
| `audio` | Audio state; also in the initial snapshot |
| `clipboard` | OSC 52 copy: `name`, `run_id`, `text`. Root clients subscribed to that terminal only. |
| `notification` | `kind`, `session`, `title`, `body`, `persistent`, channels `in_app` and `os`. Root only. `os` goes only to the connection that last sent `focus` with `focused` true, or to all if none has. |
| `attention` | All pending persistent notifications, oldest first. Root only; on connect and each change. |
| `client_preferences_changed` | Preferences reached `revision`; reread `/api/client/preferences/:device`. Root only. |
| `files_changed` | For this socket's `watch`: `armed` (now watched), `changed` (reread), `lost` (unwatched), and the same for checkouts. No file data; at most every two seconds. |
| `heartbeat` | Empty; after 20 s with nothing else sent |
| `command_failed` | Refused or undelivered `paste`/`paste_prompt`: `session`, `action` (`paste`, `image`, `prompt`), `message`. Sending socket only. |
| `session_titles` | Sessions whose title alone changed since the last push: `name`, `run_id`, `title`. A later `sessions` carries all titles; entries for a different run are ignored. |
| `flows`, `runs`, `inbox` | Flows of `projects`, `runs`, or the Inbox changed; reread over HTTP. Root only. |

Catalogs arrive on connect and on change.

### Client messages

| Message | Action |
| --- | --- |
| `redraw` | Repaint all live panes (root); optional `cols`, `rows` |
| `sub`, `unsub` | Subscribe to or leave session screens |
| `keys`, `mouse` | Input |
| `resize`, `scroll` | Negotiate size, request scrollback |
| `paste` | Literal text or image bytes ([Clipboard](#clipboard)) |
| `paste_prompt` | Expand a saved Prompt for the target session; paste without submitting |
| `audio` | Volume, source, stop, shared player ([Audio state](#audio-state)) |
| `focus` | Window gained or lost focus (root) |
| `dismiss` | Clear notifications by `ids`, plus all of `session` if given (root). Clearing a needs-input notification or a session also clears its bell. |
| `ack` | Messages handled since the socket opened; only if `frame_acks` is advertised ([Pacing and liveness](#pacing-and-liveness)) |
| `terminal_colors` | Default `foreground`/`background` as `0xRRGGBB`, answered to programs that query colors (root) |
| `watch` | Absolute host `directories`, `files`, Git `checkouts` shown, replacing the last request. Answered by `files_changed`; paths never armed are the client's to poll. |

### Pacing and liveness

A socket that sends nothing for 50 seconds is closed. The daemon sends a `heartbeat` after
20 seconds without other messages, so a client that sends an `ack` for each message it has
handled stays connected. Any other message counts too.

Pacing starts with the first `ack` and lasts for the connection. While 64 KiB or more is
unacknowledged, live frames wait, and only the latest frame of each terminal is kept. If the
window stays full for 15 seconds without an `ack`, the socket is closed. A client that never
sends `ack` is never paced. In `ack`, `messages` counts every message received, `heartbeat`
included.

Pacing starts at the first `ack` and lasts for the connection: live frames wait while
64 KiB or more is unacknowledged, and waiting frames per terminal coalesce to the
latest. A window full for 15 s without `ack` closes the socket. Clients that never
`ack` are never paced. `messages` counts every received message, `heartbeat` included.

### Audio state

The state has `playing`, `source`, `volume`, `error`, `title` and an optional `session`.
`selection` keeps the chosen station, stream or ncspot while playback is stopped or paused.
`active` is true while the daemon owns playback, also while a decoder starts, an output
recovers or Spotify logs in. Station titles come from ICY. Stream URLs are never sent.

`volume` defaults to zero, so a write that only sets the volume, or selects a source, mutes
the sound if it leaves `volume` out. On a selection, set `keep_volume` to keep the current
gain. Stop and the transport controls always keep it. A rejected command is answered only on
its own socket, with `error` set. Browsers need the `audio_playback` capability to control
the server's player.

### Clipboard

The client puts OSC 52 copies from the terminals it subscribed to into its own clipboard;
[Input and panes](../terminals/terminal-interface.md) says when. There are no routes for the
clipboard of the daemon's host.

`paste.text` is pasted literally, file URIs included. `paste.image_data` wins over the text.
It takes a PNG, JPEG, GIF or WebP image of at most 20 MiB and 8192 px per side. It needs
root, the current `run_id`, and a Codex or Claude agent with its private image mount. The
daemon stores the image and pastes the path at which the agent sees it. A failure is
answered with `command_failed`.

`paste` and `keys` can carry a `run_id`, so that input for a run that has been replaced is
dropped.

## Sessions and tasks

### Workers

`POST /api/workers` creates a worker and its task, and returns both IDs. Its fields are
`name`, `project`, `template`, `body`, `durable`, `worktree`, `new_worktree`, `base` and
`worktree_name`. Root may use any template. An agent needs its own project and a template it
is allowed to use.

If `name` is empty, the worker is called `<project>-worker` when the host creates it and
`<caller>-worker` when an agent does, with a number if that is taken. A name that is invalid
or in use fails before a task exists.

A worker gets the template's settings and fresh private state. The caller is its parent and
bounds its permissions; see [Parent-worker
access](../agents/agent-collaboration.md#parent-worker-access). Workers of the host cannot
start workers.

### Sandbox inspection

`GET /api/sessions/:name/sandbox` returns the saved launch plan, without secrets, and the
live process tree if it can be read. An agent can read its own and those it has diagnostic
access to. The plan stays after the process has ended and does not prove that the start
succeeded. Host terminals have none.

### Ephemeral errands

`POST /api/run` starts an errand. It takes exactly one of these contexts:

| Field | Context |
| --- | --- |
| `host: true` | Outside bwrap; tmux's environment plus terminal settings and `SLOPWORLD_*` |
| `agent_template` | A named template |
| `like` | A named session's presets, network, DNS and limits |

Conflicting contexts and missing sandbox settings are rejected. The project supplies the
mounts.

Without a command, `host: true` starts the daemon's `$SHELL`, or its configured shell if
that is not set. Sandboxed shells use `defaults.shell`. A host shell without a command in a
project that is not temporary becomes a saved host tab. Other host commands and file actions
are temporary. See [Library items and errands](../workspace/library.md).

### Task lists

`GET /api/tasks` returns the caller's mailbox, and `GET /api/tasks/:id` one whole task. The
list takes these parameters:

- `?all=true` returns all tasks. It needs root.
- `?direction=sent` or `?direction=received` returns one side of the mailbox. It does not
  work with `all`.
- `?summary=true` cuts bodies to one line of 161 characters and leaves out the note and
  history.
- `?since=REVISION` answers `unchanged`, without tasks, until something changes. Full lists
  carry the `revision` to send. Revisions start again when the daemon restarts.

Tasks belong to agents by identity. The `from` and `to` labels are set when the task is
created and do not follow a rename, so do not filter on them.

### Task batch operations

Cancel and remove check the whole selection before they change anything. A disk failure can
still leave the work partly done, so the reply sorts the IDs into committed, unchanged or
absent, failed and not attempted. It is safe to try again: a canceled task stays canceled
and a removed one absent.

Only the sender can remove or prune a task, and only once it has ended. Root can remove any.
The daemon may finish the work after the client has disconnected.

### Project boards

`GET /api/boards` returns a `BoardCatalog`: the boards in display order, each with what the
caller may do. `own_board` is the ID of the board of the calling agent's project, even if
that board is not in the reply.

An agent's board access decides what it can use: Off nothing, Read queries, and Write edits
to cards, columns and links. Admin can also change prefixes and delete cards, columns,
discussion entries and archives.

These parameters narrow a read:

- `?task=TASK_ID` returns the linked cards with their columns and boards.
- `?archived=true` adds archived cards to each column's `archived_cards`, newest first, with
  `archived_ms`. Replies to edits never contain them.
- `?summary=true` leaves out comments and activity. `comment_count` stays.
- `?card=REF` takes IDs, keys or earlier keys, separated by commas and in any case. It
  returns those cards in full, and summaries of the cards they link to. Add `archived=true`
  for archived ones.

#### Reading only what changed

Replies carry a `revision`, which survives restarts. The exception is replies to an agent's
edits. Send it as `?since=REVISION`, and the daemon answers `unchanged` if nothing is new.
An agent's revision also covers which boards it can see.

With `?delta=true` as well, and a `since` from the same kind of read, the daemon answers
with a `delta`:

- It has all boards and columns, but only the cards that changed.
- `card_ids` and `archived_card_ids` give the order. Moving a card within its column changes
  only the order.
- Merge the cards into those you hold. If the order names a card you do not know, read again
  without `since`.

A `since` from another store, scope or a later revision gets a full answer, and so do reads
with `task` or `card`.

#### Editing

`POST /api/boards` takes one `BoardEdit`. It returns all visible boards and columns, but
only the card that was edited or created. After an edit to a column, a prefix or a board, it
returns all cards of that board.

Name a card by its ID or key, and columns and anchors by ID. A card moves only within its
board. If its destination no longer exists, the edit fails. Only `add-card` takes card
details, and `created` in the reply is the ID of the new card.

| Action | Fields besides `action` and `board` |
| --- | --- |
| `enable-board` | Project ID in `board`, name in `text`, optional `prefix`. Creates or updates. Host access. |
| `disable-board` | Project ID in `board`. Hides the board, keeps contents. Host access. |
| `set-prefix` | Prefix in `text`. Rekeys all cards in one transaction, keeping numbers, IDs and task links; each card accepts its previous key until the next change. |
| `edit-comment` | `card`, numeric `entry_id`, `text`. Admin. Keeps author and time. |
| `remove-comment`, `remove-activity` | `card`, decimal entry ID in `text`. Admin. |
| `add-column` | Name in `text`, optional column ID in `before` |
| `rename-column`, `remove-column` | `column`; rename takes `text`. Removal needs no unarchived cards; archived ones move to the first remaining column, and the last column cannot go while it holds any. |
| `move-column` | `column`, optional `before` |
| `add-card` | `column`, title in `text`, optional `before`, `description`, `labels`, `priority`, `assignee`, `links` (one transaction) |
| `move-card` | `card`, destination `column`, optional `before` |
| `title`, `describe`, `assign`, `comment` | `card`, value in `text`. Empty assignee clears it; comments use the authenticated author. `title` and `describe` take optional `if_title` and change nothing unless the current title matches exactly. |
| `link`, `unlink` | `card`, resource `kind`, target in `text` |
| `priority` | `card`, `low`, `medium`, `high`, `urgent` or empty in `text` |
| `label`, `unlabel` | `card`, label in `text`; case-insensitive, at most 40 characters |
| `add-check` | `card`, item in `text` |
| `check`, `uncheck`, `remove-check` | `card`, item ID in `entry_id` |
| `edit-check` | `card`, item ID in `entry_id`, `text` |
| `attach` | `card`, bytes in `data`, `image/png`, `image/jpeg`, `image/gif` or `image/webp` in `kind`, optional file name in `text`; at most 10 MiB |
| `detach` | `card`, attachment ID in `text` |
| `archive-card` | `card`. Refuses all edits but `restore-card` and `remove-card` until restored. |
| `archive-column` | `column`; archives all its cards |
| `set-column-role` | `column`, `backlog`, `ready`, `in_progress`, `review`, `blocked`, `done` or empty in `text`. Admin. A role held by another column is refused. |
| `restore-card` | Archived `card`, optional `column`; appended there or to its original column |
| `remove-card` | `card` |
| `delete-archive` | `confirm: true` |

`GET /api/boards/attachments/:id` returns a `BoardAttachmentData` with the MIME type and the
bytes. It needs Read access and answers 404 for boards the caller cannot see. Cards list
only the attachments' metadata. For archives and removed projects, see
[Board](../workspace/board.md#move-and-archive).

## Workspace and files

In the root routes for files (browse, read, image, stat, search, Git status, mutations, file
actions and open-with), a leading `~` or `~/` stands for the home of the daemon's user. `$`
and everything else is literal.

### Browse, read, search, and Git

| Operation | Contract |
| --- | --- |
| Browse | At most 500 entries, each marked as file, hidden and gitignored. `filter` is a case-sensitive substring that applies before the limit. Narrow it when the reply says `truncated`. |
| Read / Image | UTF-8 text up to a limit / image bytes. |
| Search | Needs a project path and a query. Returns at most 1,000 matching lines per checkout. Takes flags for regex, case, word, hidden and gitignored files, and `include` and `exclude` as paths or globs. A literal path covers everything under it, and exclusions win. |
| Git | The status, or `repo: false`. Counting lines stops after two seconds, and `counts=false` skips it. In both cases `counts_complete` is false. |

### File mutations {#files-mutations}

Root can create, rename and recursively delete files. A name is one path component: it
cannot be empty, `.` or `..`, or contain a slash, backslash or NUL. Nothing is overwritten.

### File actions

`POST /api/file-action`, and `POST /api/run` with `path`, run on the host, without an
agent's private state. With a project, the path must be inside it, and the command runs
there. `host: true` without a project accepts any absolute path on the host.

`worktree` picks a registered checkout that is ready: empty for Main, a name for another.
With a worktree's ID, paths in other checkouts are rejected, even those nested under Main.
Symlinks that lead outside are rejected too.

## Configuration and templates

### Read configuration

`GET /api/config` returns `values`, which you can edit, and `metadata`, which you cannot.
The metadata has the factory defaults, the usage catalog, the policy for temporary
directories, the terminal limits, and `auto_commands`: the programs found on `PATH` for
reader commands left at `auto`. Each client enforces its own limits on memory.

### Configuration patching

Patching needs root. A `ConfigPatch` holds `values` and `paths`. Each path names one leaf
value under `daemon` or `defaults`, and only those values are merged and checked. This way
false, zero and empty lists can be set. In map keys, write `~` as `~0` and `.` as `~1`.
Unknown, overlapping and other paths are rejected.

`daemon.bind` applies after a restart. `daemon.token` takes effect at once, for
authentication and in the endpoint file. Reads never return the token.

### Project and session fields

A project has a `dir`, a temporary flag and shared `mounts`. Responses add `expanded_dir`,
resolved with the daemon's home and environment. A mount has a literal `from` and `to` and a
`mode`, the same as in TOML. A session has its network, DNS, limits and startup settings as
fields of its own. DNS is the mode `resolved`, or `servers` with IPv4 servers.

### Agent templates

Template routes need root, except `GET /api/templates/spawnable`. That one lists the
templates that can be workers in the caller's project; root can name a project or leave it
out. `GET /api/templates` returns your own definitions, and `?project` adds that project's
context to them without filtering.

| Operation | Request |
| --- | --- |
| Create template | `POST /api/templates`: `name`, `description`, and `source` (capture an agent's choices and dependencies) or `duplicate`; or a full definition without `version` |
| Create agent | `POST /api/templates/:name/create`: new `name`, registered `project`, optional `overrides` and `start`. Portable settings, fresh private state; the project supplies mounts. |
| Replace or rename | `PUT /api/templates/:name`: full definition and expected `version`; a rename uses the old name in the path, and Library items that run the template follow it. |
| Delete | `DELETE /api/templates/:name?version=N` (version required) |

Templates do not contain project settings. The daemon sets versions, and they only increase.
An edit of an old version is answered with 409; do not retry it as it is. A missing template
is 404, and a name that is taken fails. For the defaults, see [Configuring
agents](../agents/configuring-agents.md#templates).

### Preview settings and projects

`POST /api/settings/preview` shows what settings would do, without saving or starting
anything. It needs root. Send a full `session` draft, the name of an `existing` agent, a
`project` draft, a `template`, or several of these. For a template without a project, set
`recipe: true` and leave out `session`.

The reply has `title`, `subtitle`, `notes`, `fields` (`label` and `values`) with the
effective values and where they come from, and the `definitions` of the command and sandbox.
Paths are still checked at launch.

`POST /api/projects/preview` with `name` and `temp: true` returns the temporary directory
that saving the project would pick, and creates nothing. `GET /api/whereis` finds programs
on the daemon's `PATH` and needs root.

## Private state

Resetting an agent moves its private state to the trash, where it stays for at least 14
days. `/api/state` needs root. It lists active state, including that of running temporary
workers and errands, orphans and trash. Only orphans and trash can be deleted.

`GET /api/state` measures sizes. `?sizes=false` returns only names, owners, paths and
modification times, which is faster. It also does not purge expired trash. `bytes: 0` then
means that the size was not measured.

`DELETE /api/state/trash` empties the trash. Restoring fails if the agent has private state
already. A deleted agent can be created again while its saved name, project and mounts are
valid.
