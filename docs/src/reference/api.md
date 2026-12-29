# API overview

Binary Protobuf over HTTP for requests, WebSocket for live updates and input.
Routes: [API routes](api-routes.md). Fields: [`shared/slopworld.proto`](https://github.com/droserasprout/slopworld/blob/main/shared/slopworld.proto).

## Connect to the daemon

Send the token from the [endpoint file](paths.md#daemon-configuration) as
`x-slop-token` on HTTP requests and the WebSocket upgrade. Protocol version 2;
upgrade daemon, client and CLI together. HTTP has no version negotiation;
WebSocket requires `slopworld.protobuf.v2` or its compressed variant.

### Authorization {#authorization}

The daemon token is root. An agent token identifies an agent whose saved
permissions authorize its actions on other agents and worktrees. Permission changes
apply at once to running workers and open connections; admitted operations finish
under the old ones.

Creating agents, changing permissions or configuration, registering external
checkouts and host terminals need the root token or an agent with
[SlopWorld control](../sandbox/security.md#slopworld-control). Answering
decisions, approving flows, browser sessions and changing the root token need
the root token itself. Where this page says root, such an agent counts too,
except for these and on the WebSocket. Removing, renaming or replacing an identity
revokes its credentials and closes its WebSockets. Scopes:
[Agent collaboration](../agents/agent-collaboration.md).

### Public routes {#public-routes}

All other routes, `/api/health` included, need a token or a browser session.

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

Codes are six digits, live five minutes, at most 64 outstanding, and come only from
`slopctl web pair` (root token). Five wrong codes in a row withdraw all outstanding
codes; a correct or new code resets the count. No time-based rate limit. These routes
answer on every bound address: see [Remote connection](../installation/remote.md)
before binding to a LAN or overlay address.

### Browser sessions {#browser-sessions}

A paired browser sends, instead of `x-slop-token`:

- the `HttpOnly`, `SameSite=Strict` cookie `slopworld_browser_<port>` (port from
  `Host`; `slopworld_browser` on a default port; `Path` is the `SLOPD_WEB_URL` path
  when set);
- the proof, as header `x-slop-browser-proof` or WebSocket subprotocol
  `x-slop-browser-proof.<proof>`. The pairing page keeps it in `localStorage`.

Also required: `Sec-Fetch-Site: same-origin` (or `Content-Type: application/x-protobuf`
from browsers without Fetch Metadata), and a trusted `Origin` on writes and upgrades.
The cookie alone opens only `/media/*` and `/api/fonts/*`.

Sessions have root authority and last 30 days; a write or upgrade past day 15 renews.
They survive daemon restarts and end on root token change or `slopctl web revoke ID`.

An unadmitted cookie request answers 401 with `Error.error` set to
`browser-proof-missing` (live session, bad or missing proof) or
`browser-session-ended` (no cookie, or expired, revoked or rotated out).

## HTTP

`/api/` routes take and return Protobuf (`Content-Type: application/x-protobuf`),
errors as `Error`. Routes without a request message take no body. Query parameters
are text.

### Radio relay

`GET /media/radio?station=ID&stream=KEY&listener=UUID` streams station audio with its
media type. ID and key come from the jukebox catalog; use a fresh listener UUID per
attempt (an active duplicate gets 409). Closing the response releases the station
socket. `GET /media/radio/title?listener=UUID` returns JSON with the ICY `title`
(string or null), 404 for an unknown listener. Both need root.

## WebSocket

Connect to `/ws` with subprotocol `slopworld.protobuf.v2`. Binary messages carry a
server `Event` or a `ClientMessage`, each with a payload oneof. Text frames are
ignored; undecodable binary messages are dropped without reply.

For compressed server messages, offer
`Sec-WebSocket-Protocol: slopworld.protobuf.v2.deflate,slopworld.protobuf.v2`
(no spaces). If chosen, server messages are segments of one raw-deflate stream per
connection: append `00 00 FF FF` to each and inflate with the same decompressor.
Close on any decoding error. Client messages are never compressed.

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

A socket silent for 50 s is closed. The daemon sends `heartbeat` after 20 s idle, so
`ack`ing each handled message keeps it open; any message counts.

Pacing starts at the first `ack` and lasts for the connection: live frames wait while
64 KiB or more is unacknowledged, and waiting frames per terminal coalesce to the
latest. A window full for 15 s without `ack` closes the socket. Clients that never
`ack` are never paced. `messages` counts every received message, `heartbeat` included.

### Audio state

Fields: `playing`, `source`, `volume`, `error`, `title`, optional `session`.
`selection` keeps the station, stream or ncspot choice while stopped or paused.
`active` is true while the daemon owns playback, including a pending decoder, output
recovery or Spotify login. Station titles come from ICY; stream URLs are never sent.

A volume-only write or selection without `volume` means zero gain. `keep_volume` keeps the
current gain on a selection. Stop and transport keep gain. A rejected command answers only
its own socket, with `error` set. Browser server controls need `audio_playback`.

### Clipboard

The client applies subscribed OSC 52 events to its own clipboard
([when](../terminals/terminal-interface.md)); the daemon host's clipboard has no routes.

`paste.text` is literal, file URIs included. `image_data` wins over text: PNG, JPEG,
GIF or WebP, at most 20 MiB and 8192 px per side; needs root, a current `run_id`, and
a Codex or Claude agent with its private image mount. The daemon stages the bytes and
pastes their mounted path. Failures answer
`command_failed`. `paste` and `keys` may carry `run_id` to drop input for a replaced run.

## Sessions and tasks

### Workers

`POST /api/workers` creates a task-owned child; returns task and worker IDs. Fields:
`name`, `project`, `template`, `body`, `durable`, `worktree`, `new_worktree`, `base`,
`worktree_name`. Root may use any template; scoped callers need their own project and
an allowed template. Empty `name` gives `<project>-worker` (host) or `<caller>-worker`
(agents), suffixed when taken; an invalid or used explicit name fails before any task
exists.

Workers get the template's settings and fresh private state; the caller is their
parent and bounds their permissions
([Parent-worker access](../agents/agent-collaboration.md#parent-worker-access)).
Host-owned workers cannot delegate.

### Sandbox inspection

`GET /api/sessions/:name/sandbox` (self or diagnostic access) returns the sanitized
saved launch plan and a best-effort live process tree. The plan outlives the process
and does not prove startup succeeded. Host terminals have none.

### Ephemeral errands

`POST /api/run` takes exactly one context:

| Field | Context |
| --- | --- |
| `host: true` | Outside bwrap; tmux's environment plus terminal settings and `SLOPWORLD_*` |
| `agent_template` | A named template |
| `like` | A named session's presets, network, DNS and limits |

Conflicting contexts or missing sandbox settings are rejected; the project supplies
mounts. An empty host shell command runs the daemon's `$SHELL`, else its configured
shell; sandboxed shells use `defaults.shell`. Only an empty host shell command in a
non-`temp` project makes a saved host tab; other host commands and file actions are
temporary. See [Library items and errands](../workspace/library.md).

### Task lists

`GET /api/tasks` returns the caller's mailbox; root's `?all=true` returns all tasks.
Full lists carry a `revision`; `?since=REVISION` answers `unchanged` with no tasks
until something changes. Revisions reset on restart. `?summary=true` gives one-line
bodies cut to 161 characters, without note or history. `GET /api/tasks/:id` returns
one task whole. `?direction=sent|received` narrows the mailbox, not with `all`.
Participants match by identity; `from` and `to` labels are fixed at creation and go
stale on rename, so do not filter on them.

### Task batch operations

Cancel and remove validate the whole selection first, but a disk failure can leave
it partly done: replies split IDs into committed, unchanged or absent, failed and
unattempted. Only the sender removes or prunes a task, once terminal; root may remove
any. Retries are safe: canceled stays canceled, removed stays absent. Storage requests may finish after the client disconnects.

### Project boards

`GET /api/boards` returns a `BoardCatalog`: selected boards in display order with
effective write and admin capabilities. `own_board` is the board ID of the calling
agent's project, even when that board is not in the reply. Board access Off denies, Read queries, Write
edits cards, columns and links, Admin also changes prefixes and deletes cards,
columns, discussion entries and archives.

Read filters:

- `?task=TASK_ID`: linked cards with their columns and boards.
- `?archived=true`: archived cards in each column's `archived_cards`, newest first,
  with `archived_ms`. Never in mutation replies.
- `?summary=true`: no comments or activity; `comment_count` stays.
- `?card=REF`: comma-separated IDs, keys or earlier keys (case-insensitive); those
  cards in full plus summaries of cards they link. Add `archived=true` for archived ones.

Reads and edits carry the store `revision` (kept across restarts); `?since=REVISION`
answers `unchanged` while current. An agent's revision also encodes its visible
boards; edit replies to agents carry none. `?delta=true` with an older `since` from
the same read answers `delta`: all boards and columns, order in `card_ids` (and
`archived_card_ids`), and only changed cards; reorders change only the order. Merge
into held cards; reread without `since` if the order names an unknown card. Other
stores, scopes, later revisions and `task` or `card` reads answer in full.

`POST /api/boards` takes one `BoardEdit` and returns all visible boards and columns
but only touched cards (the edited or created card; all the board's cards for column,
prefix and board edits). `add-card` alone takes card details; `created` holds its ID.
Cards are named by internal ID or key. Moves stay in one board, naming destination
column and optional anchor by ID; a stale destination fails the transaction.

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

`GET /api/boards/attachments/:id` returns `BoardAttachmentData` (MIME type, bytes);
needs board Read, and answers 404 for boards outside the caller's selection. Cards
list attachment metadata only. Archives and project removal:
[Board](../workspace/board.md#move-and-archive).

## Workspace and files

Root file routes (browse, read, image, stat, search, Git status, mutations, file
actions, open-with) expand a leading `~` or `~/` to the daemon user's home; `$` and
everything else is literal.

### Browse, read, search, and Git

| Operation | Contract |
| --- | --- |
| Browse | Entries with file, hidden, gitignore and limit flags; at most 500. Case-sensitive `filter` substring applies before the cap; narrow it when `truncated`. |
| Read / Image | Bounded UTF-8 text / image bytes |
| Search | Project path and query required; at most 1,000 matching lines per checkout. Regex, case, word, hidden, gitignore flags; `include`/`exclude` paths or globs (literal paths cover descendants; exclusions win). |
| Git | Status, or `repo: false`. Line counts have a two-second budget; `counts=false` skips them; `counts_complete` is false if skipped or timed out. |

### File mutations {#files-mutations}

Root can create, rename and recursively delete. Names are one nonempty path
component; `.`, `..`, slash, backslash and NUL are rejected. Nothing is overwritten.

### File actions

`POST /api/file-action` and `/api/run` with `path` run on the host without agent
private state. A project scopes path and working directory. `worktree` picks a
registered, ready checkout (empty: Main; others by name). An explicit worktree ID
rejects paths in other checkouts, even nested under Main. Symlink escapes are
rejected. `host: true` without a project accepts an absolute host path.

## Configuration and templates

### Read configuration

`GET /api/config` splits editable `values` from response-only `metadata`: factory
defaults, usage catalog, temporary-root policy, terminal limits, and `auto_commands`
(PATH resolution of reader commands left at `auto`). Clients enforce their own
allocation limits.

### Configuration patching

Root only. `ConfigPatch` holds `values` and `paths`, each naming one leaf value under
`daemon` or `defaults`; only those are merged and validated, so false, zero and empty
lists apply. Escape `~` as `~0` and `.` as `~1` in map keys. Other, unknown and
overlapping paths are rejected.
`daemon.bind` applies on restart; `daemon.token` rotates authentication and endpoint
credentials at once. Token reads are redacted.

### Project and session fields

Projects have `dir`, a temporary flag and shared `mounts`; responses add
`expanded_dir`, resolved against the daemon's home and environment. Mounts have
literal `from` and `to` and a `mode`, in TOML and API alike. Sessions carry network,
DNS, limits and startup settings directly. DNS is mode `resolved`, or `servers` with
IPv4 servers.

### Agent templates

Template routes need root except `GET /api/templates/spawnable` (templates
that can be workers in the caller's project; root may name or omit a project).
`GET /api/templates` returns user definitions; `?project` adds validated project
context without filtering.

| Operation | Request |
| --- | --- |
| Create template | `POST /api/templates`: `name`, `description`, and `source` (capture an agent's choices and dependencies) or `duplicate`; or a full definition without `version` |
| Create agent | `POST /api/templates/:name/create`: new `name`, registered `project`, optional `overrides` and `start`. Portable settings, fresh private state; the project supplies mounts. |
| Replace or rename | `PUT /api/templates/:name`: full definition and expected `version`; a rename uses the old name in the path, and Library items that run the template follow it. |
| Delete | `DELETE /api/templates/:name?version=N` (version required) |

Templates exclude project settings; versions are daemon-owned and increase. Stale
edits answer 409 (not retried), missing targets 404, duplicate destinations fail. Defaults: [Configuring agents](../agents/configuring-agents.md).

### Preview settings and projects

Root-only `POST /api/settings/preview` takes a full `session` draft, an `existing`
agent name, a `project` draft and/or a `template` (for a recipe without destination
project: `recipe: true`, no `session`). It returns `title`, `subtitle`, `notes`,
`fields` (`label`, `values`) with effective values and sources, and captured command
and sandbox `definitions`. Nothing is saved or launched; launch still checks paths.

`POST /api/projects/preview` with `name` and `temp: true` returns the temporary
directory a project write would pick, creating nothing. Root-only `GET /api/whereis`
resolves executables on the daemon's PATH.

## Private state

Reset (session state route) trashes an agent's private state for at least 14 days.
The root-only `/api/state` inventory lists active (including running temporary
workers and errands, by name), orphan and trash entries; only orphan and trash
entries can be deleted.

`GET /api/state` measures sizes; `?sizes=false` returns names, ownership, paths and
modification times without walking trees or purging expired trash (`bytes: 0` means
unmeasured). `DELETE /api/state/trash` empties the trash. Restore fails if a state tree
already exists. Deleted agents can be recreated while their saved name, project and
mounts stay valid.
