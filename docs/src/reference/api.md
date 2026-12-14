# API overview

SlopWorld uses binary Protobuf over HTTP for requests and WebSocket for live
updates and terminal input. Use [API routes](api-routes.md) to find methods,
paths, access groups, and message types; use
[`shared/slopworld.proto`](https://github.com/droserasprout/slopworld/blob/main/shared/slopworld.proto)
for fields. This page covers transport and behavior beyond the schema.

## Connect to the daemon

Read the URL and token from the [endpoint file](paths.md#daemon-configuration).
Send `x-slop-token` on HTTP requests and the WebSocket upgrade request.
Use protocol version 2 and upgrade the daemon, client, and CLI together.
HTTP has no version negotiation; WebSocket requires `slopworld.protobuf.v2`
or its compressed variant.

### Authorization {#authorization}

The daemon token provides root authority. Agent tokens identify a stable agent;
its current saved permissions authorize CLI and API actions on other agents and
worktrees. Manual session grants are unavailable. Saving permissions applies to
existing workers and open connections without restart. Already admitted operations
finish under their operation guards.

Creating agents, changing permissions/configuration, external checkout registration,
and host-terminal access require root. Removing, renaming, or replacing an identity
revokes its credentials and closes affected WebSockets. See
[Agent collaboration](../agents/agent-collaboration.md) for permission scopes.

### Public routes {#public-routes}

These routes answer without a token or a paired browser. Every other route,
`/api/health` included, needs a token or a browser session.

| Method | Path | Serves |
| --- | --- | --- |
| `GET` | `/` | The web client bundle. It reveals the client's version and code, nothing about the host. |
| `GET` | `/index.html` | The same bundle. |
| `GET` | `/assets/*path` | Bundle assets. |
| `GET` | `/pair` | The static pairing page. |
| `GET` | `/pair/style.css` | Pairing page style. |
| `GET` | `/pair/pair.js` | Pairing page script. |
| `POST` | `/pair/exchange` | Trades a pairing code for a browser session; see below. |

`POST /pair/exchange` takes a form field `code`. It answers 403 unless `Origin` is
the `SLOPD_WEB_URL` origin, or an `http` loopback origin equal to `Host`. A wrong
code answers 401, and a full session table (128 browsers) answers 409; revoke a
browser first. On success the response sets the session cookie and its body is the
proof the client sends later.

Pairing codes are six digits and expire after five minutes. At most 64 are
outstanding. Five wrong codes in a row withdraw every outstanding code; a correct
code or a newly minted one resets that count. There is no time-based rate limit.
Codes come only from `slopctl web pair`, which needs the root token. These routes
are reachable on whatever address the daemon binds; see
[Remote connection](../installation/linux.md#remote-connection) before binding to
a LAN or overlay address.

### Browser sessions {#browser-sessions}

A paired browser authenticates with two values instead of `x-slop-token`:

- The `HttpOnly`, `SameSite=Strict` cookie `slopworld_browser_<port>`, named after the
  port in `Host` (`slopworld_browser` on a default port). Behind `SLOPD_WEB_URL`, its
  `Path` is that URL's path.
- The proof from `/pair/exchange`, sent as the `x-slop-browser-proof` header, or on
  the WebSocket as the subprotocol `x-slop-browser-proof.<proof>`. The pairing page
  keeps it in the origin's `localStorage`.

The daemon also requires `Sec-Fetch-Site: same-origin`, or, from browsers without
Fetch Metadata, `Content-Type: application/x-protobuf`. Writes and WebSocket
upgrades must carry a trusted `Origin`. The cookie alone opens only `/media/*` and
`/api/fonts/*`, which the client loads as audio and font elements.

A session lasts 30 days. A write or socket upgrade past half that time renews it.
Sessions survive daemon restarts and end when the root token changes or the browser
is revoked with `slopctl web revoke ID`. A browser session has root authority.

A cookie request that no session admits answers 401 with an `Error` body whose
`error` is a reason code: `browser-proof-missing` when the cookie belongs to a live
session but the proof is absent or wrong (the browser cleared its storage), else
`browser-session-ended` (no cookie, or its session expired, was revoked or ended with
a root token rotation). The client shows the reason and pairs again in place.

## HTTP

For `/api/` routes, send Protobuf bodies with `Content-Type: application/x-protobuf`. Responses,
including `Error` messages, are Protobuf. Routes without a request message take
no body. Query parameters remain text.

### Radio relay

`GET /media/radio?station=ID&stream=KEY&listener=UUID` streams the station's encoded
audio with its media content type. Use the station ID and stream key from the jukebox
catalog and a fresh listener UUID for each playback attempt. An active duplicate UUID
receives HTTP 409. Closing the response releases this listener's station socket.

`GET /media/radio/title?listener=UUID` returns JSON with the current ICY `title`
(string or null). HTTP 404 means the listener is absent. Both endpoints require root
authorization.

## WebSocket

Connect to `/ws` with subprotocol `slopworld.protobuf.v2`. Each binary message
contains an `Event` from the server or a `ClientMessage` from the client, with a
payload oneof. The daemon ignores text frames and drops a binary message it cannot
decode, without a reply.

For compressed server messages, offer
`Sec-WebSocket-Protocol: slopworld.protobuf.v2.deflate,slopworld.protobuf.v2`
(no spaces). If the daemon selects the deflate variant, each server message is the
next segment of one raw-deflate stream per connection: append `00 00 FF FF` and
inflate it with the decompressor used for earlier messages. Close the connection on
any decoding error. Client messages stay uncompressed. A client that offers only
`slopworld.protobuf.v2` receives uncompressed messages.

### Server events

| Event | Contents |
| --- | --- |
| `capabilities` | Integration flags and terminal limits, including `scrollback_lines` and dimension bounds; sent on connect. `frame_acks` means the daemon paces live frames by `ack` (see [Pacing and liveness](#pacing-and-liveness)); `find_files` means `GET /api/files/find` exists. |
| `sessions` | Session state, title, and bell. |
| `screen` | Terminal content; scroll replies include `off`, `request_id`, and total scrollback rows in `history`. |
| `usage` | Quotas, catalog metadata, and resolved rows; `window` is optional. See [Usage polling](../agents/usage.md#usage-polling). |
| `projects`, `library`, `jukebox` | Project and library catalogs, and jukebox state. |
| `audio` | Audio state, included in the initial snapshot. |
| `clipboard` | OSC 52 copy: `name`, `run_id`, and `text`. Sent only to root clients subscribed to that terminal. |
| `notification` | One agent or task notification: `kind`, `session`, `title`, `body`, `persistent`, and the channels `in_app` and `os`. Root only. `os` is set only for the connection that most recently sent `focus` with `focused` true, or for every connection when none has. |
| `attention` | Every pending persistent notification, oldest first. Root only; sent on connect and after each change. |
| `client_preferences_changed` | The stored client preferences reached `revision`; read them again from `/api/client/preferences/:device`. Root only. |
| `files_changed` | Paths of this socket's `watch` request: `armed` (watched from now on), `changed` (read again) and `lost` (watched no longer), with the same three lists for checkouts. Carries no file data; at most one every two seconds. |
| `heartbeat` | Empty; sent after 20 s with nothing else to send. |
| `command_failed` | A `paste` or `paste_prompt` the daemon refused or could not deliver: `session`, `action` (`paste`, `image` or `prompt`) and `message`. Sent only to the socket that sent the command. |

Catalogs arrive on connect and again when changed.

### Client messages

| Message | Action |
| --- | --- |
| `redraw` | Repaint all live panes (root only); optional `cols` and `rows` accommodate layout changes. |
| `sub`, `unsub` | Subscribe to or unsubscribe from session screens. |
| `keys`, `mouse` | Send keyboard or mouse input. |
| `resize`, `scroll` | Negotiate terminal size or request scrollback. |
| `paste` | Paste literal text or upload image bytes; see [Clipboard](#clipboard). |
| `paste_prompt` | Expand a saved Prompt in the target session context and paste without submitting. |
| `audio` | Set volume, select a source, stop playback, or operate the shared player. See [Audio state](#audio-state). |
| `focus` | Report that the client window gained or lost focus (root only). |
| `dismiss` | Clear pending notifications by `ids`, and every one of `session` when given (root only). Clearing a needs-input notification, or a whole session, also clears its terminal bell. |
| `ack` | Report how many daemon messages this socket has handled since it opened. Send only to a daemon that advertises `frame_acks`; see [Pacing and liveness](#pacing-and-liveness). |
| `terminal_colors` | Report the terminal palette's default `foreground` and `background` as `0xRRGGBB`; programs that query their colors get the last report (root only). |
| `watch` | Name the absolute host `directories`, `files` and Git `checkouts` this client shows, replacing the previous request. Answered by `files_changed`; paths never armed stay the client's to poll. |

### Pacing and liveness

The daemon closes a socket that has sent nothing for 50 s. It sends `heartbeat` after
20 s without other messages, so a client that answers each message it handles with
`ack` stays connected; any other message also counts.

Pacing starts with a client's first `ack` and lasts for the connection. From then on,
live frames wait while 64 KiB or more of sent messages are unacknowledged; waiting
frames for the same terminal coalesce to the latest. If the window stays full for 15 s
without an `ack`, the daemon closes the socket. A client that never sends `ack` is never
paced. `messages` counts every message received on the socket, `heartbeat` included.

### Audio state

Audio state contains `playing`, `source`, `volume`, `error`, `title`, and optional
`session`. `selection` keeps the station, stream or ncspot choice while the shared
player is stopped or paused, and `active` is true while the daemon owns playback,
including a pending decoder, output recovery or Spotify login. Station titles come from ICY metadata; stream URLs are not sent to clients.

A volume-only write or source selection defaults to zero gain when `volume` is
absent. With `shared_audio_transport` advertised, a client can set `keep_volume`
on a selection to use the current gain. The same capability enables relative
transport and correlated Spotify replies. Stop and transport commands preserve gain.
Browser server controls require both `shared_audio_transport` and `audio_playback`.

### Clipboard

The client owns its desktop clipboard and applies subscribed OSC 52 events. It applies one
at once only shortly after its own input to that terminal; otherwise it asks first.
There are no daemon-host clipboard HTTP routes.

`paste.text` is literal, including file URIs. `image_data` takes precedence over
text and accepts PNG, JPEG, GIF, or WebP bytes up to 20 MiB and 8192 pixels per
dimension. Uploads require root, a current `run_id`, and a Codex or Claude agent with its
private image mount. The daemon stages the bytes and pastes their mounted path;
this also works remotely and in sidecars. Failures appear in daemon logs.

Ordinary `paste` and `keys` may include `run_id` to discard input for a replaced run.

## Sessions and tasks

### Workers

`POST /api/workers` creates a task-owned child and returns task and worker IDs.
Fields are `name`, `project`, `template`, `body`, `durable`, `worktree`, `new_worktree`,
`base`, and `worktree_name`. Root may select any template; scoped callers must
use their own project and an allowed template.

Omit `name` or leave it empty for automatic naming: `<project>-worker` for the
host, `<caller>-worker` for agents, with numeric suffixes when needed. An explicit
name must be valid and unused; duplicate names fail without creating a task.

Workers receive the template's captured settings and fresh private state. The
caller determines task and sidebar parentage and limits the child’s permissions
and delegation policy. See [Parent-worker access](../agents/agent-collaboration.md#parent-worker-access)
for inheritance rules; host-owned workers have delegation disabled.

### Sandbox inspection

`GET /api/sessions/:name/sandbox` checks self or current diagnostic access. It returns a
sanitized saved launch plan and a best-effort live process tree. The plan survives
process exit and does not prove startup succeeded. Host terminals have no plan.

### Ephemeral errands

`POST /api/run` selects one execution context:

| Field | Context |
| --- | --- |
| `host: true` | Outside bwrap, using tmux's environment plus `TERM`, `COLORTERM`, and `SLOPWORLD_*`. |
| `agent_template` | A named template. |
| `like` | A named session's presets, network, DNS, and limits. |

Conflicting choices or missing sandbox settings are rejected. Projects supply
mounts. An empty host shell command uses the daemon's `$SHELL`, falling back to
its configured shell. Sandboxed shell errands use `defaults.shell`. Only an empty
host shell command attached to a project without `temp` creates a saved host tab.
Explicit host commands and file actions are temporary. See
[Library items and errands](../workspace/library.md) for workflows.

### Task lists

`GET /api/tasks` returns the caller's mailbox; root may pass `?all=true` for every task.
The complete list carries a `revision`. Send it back as `?since=REVISION` to get
`unchanged` and no tasks while nothing changed. Revisions do not survive a daemon restart.
`?summary=true` returns list rows: each body on one line and cut to 161 characters, with
no note or history. `GET /api/tasks/:id` returns one task whole.
`?direction=sent` or `?direction=received` narrows the mailbox to the tasks the caller
sent or received. The daemon matches participants by identity: the `from` and `to` labels
are fixed when a task is created and go stale when a participant is renamed, so clients
must not filter on them. A direction does not combine with `all`.

### Task batch operations

Cancellation and removal validate the whole selection before changing it.
Disk failures can still leave partial completion: replies distinguish committed,
unchanged or absent, failed, and unattempted IDs. Clients can refresh their task lists after partial failure.

Only a task's sender removes or prunes it, and only once it is terminal: the result is
the sender's to read. Root may remove any task.

Retries are safe: canceled tasks stay canceled and removed tasks stay absent.
Storage requests may finish after the client disconnects.

### Project boards

`GET /api/boards` returns a `BoardCatalog`. Use `?task=TASK_ID` to return only linked cards and their containing columns and boards. Archived cards are left out unless the read passes `?archived=true`. Each column then lists them in `archived_cards`, most recently archived first, with `archived_ms` set. Mutation replies never include them. `?summary=true` leaves comments and activity out of every card; `comment_count` still counts the comments. `?card=REF` (comma-separated card IDs, keys or earlier keys, keys matched case-insensitively) returns only those cards in full, plus summaries of the cards they link to; add `archived=true` to find archived ones. Reads and edits carry the store's `revision`, which persists across restarts; `?since=REVISION` answers `unchanged` with no boards while it is current. An agent's read carries a revision that also names the boards its permissions show, so it is current only for the same selection; edit replies to agents carry none. With `?delta=true`, an older `since` from the same read answers `delta`: every board and column, each column's card order in `card_ids` (and `archived_card_ids` when the read asks for archived cards), and only the cards changed since that revision. Reordering a column and adding or removing other cards change only the order. A reader keeps the cards it holds, takes the carried ones, and reads again without `since` when the order names a card it does not hold. A `since` from another store, scope or a later revision, a task read and a `card` read answer in full. Array order is display order. Reads and mutation replies contain only the caller’s selected boards. The catalog reports effective write and admin capabilities. Off denies board requests, Read permits queries, and Write permits card and column edits and link changes. Admin is required to change prefixes or delete cards, columns, discussion entries, or archives. `POST /api/boards` accepts one `BoardEdit` and returns the committed catalog with every visible board and column but only the cards the edit touched: the edited or created card, or the edited board's cards for a column, prefix or board edit. Read the boards again to show the rest. After `add-card`, `created` holds the new card's ID. Only `add-card` takes card details. Card references accept either an internal ID or the issued public key. Moves stay within one board. A move identifies its destination board, column and optional insertion anchor by ID. A stale destination fails the transaction.

| Action | Fields in addition to `action` and `board` |
| --- | --- |
| `enable-board` | Project ID in `board`, board name in `text`, optional `prefix`. Creates or updates the board. Requires host access. |
| `disable-board` | Project ID in `board`. Hides the board and retains its contents. Requires host access. |
| `set-prefix` | New prefix in `text`. Rekeys every card on the board in one transaction, preserving card numbers, internal IDs, and task links. Each card accepts its immediately preceding key until the next prefix change. |
| `edit-comment` | `card`, numeric `entry_id`, replacement `text`. Requires Admin. Preserves the author and timestamp. |
| `remove-comment`, `remove-activity` | `card`, decimal entry ID in `text`. Requires Admin. |
| `add-column` | Name in `text`, optional column ID in `before` |
| `rename-column`, `remove-column` | `column`, new name in `text` for rename. Removal requires no unarchived cards. Archived cards move to the board's first remaining column; the last column cannot be removed while it holds any. |
| `move-column` | `column`, optional column ID in `before` |
| `add-card` | `column`, title in `text`, optional card ID in `before`; optional `description`, `labels`, `priority`, `assignee` and `links`, set in the same transaction. The reply's `created` names the new card |
| `move-card` | `card`, destination `column`, optional card ID in `before` |
| `title`, `describe`, `assign`, `comment` | `card`, value in `text`. Empty assignment clears the assignee. Comments use the authenticated author. `title` and `describe` take an optional `if_title`: the edit fails, changing nothing, unless the card's current title is exactly that. |
| `link`, `unlink` | `card`, resource `kind`, target in `text` |
| `priority` | `card`, `low`, `medium`, `high` or `urgent` in `text`; empty clears it |
| `label`, `unlabel` | `card`, label in `text`. Labels match case-insensitively and hold at most 40 characters. |
| `add-check` | `card`, item text in `text` |
| `check`, `uncheck`, `remove-check` | `card`, checklist item ID in `entry_id` |
| `edit-check` | `card`, checklist item ID in `entry_id`, replacement `text` |
| `attach` | `card`, image bytes in `data`, `image/png`, `image/jpeg`, `image/gif` or `image/webp` in `kind`, optional file name in `text`. At most 10 MiB. |
| `detach` | `card`, attachment ID in `text` |
| `archive-card` | `card`. Archives it in place. Until it is restored, an archived card refuses every edit except `restore-card` and `remove-card`. |
| `archive-column` | `column`. Archives every card in it. |
| `restore-card` | An archived `card`, optional destination `column`. Appends it to that column, or to the column it was archived from. |
| `remove-card` | `card` |
| `delete-archive` | `confirm` set to true |

`GET /api/boards/attachments/:id` returns a `BoardAttachmentData` with the picture's MIME type and bytes. It needs board Read access, and an attachment on a board outside the caller's selection answers 404. Cards list attachment metadata only.

Archived boards support browsing, moving a card out, and confirmed permanent deletion. Project removal archives the board. Moving to Done only changes the card’s position.

## Workspace and files

Root file routes (browse, read, image, stat, search, Git status, file mutations, file
actions, and open-with) expand a leading `~` or `~/` to the daemon user's home. Other
characters, including `$`, are literal.

### Browse, read, search, and Git

| Operation | Contract |
| --- | --- |
| Browse | Directory entries with file, hidden, gitignore, and limit flags; maximum 500 entries. A case-sensitive `filter` substring applies before the cap. Narrow it when `truncated` is true. |
| Read / Image | Bounded UTF-8 text / image bytes. |
| Search | Project path and query required; maximum 1,000 matching lines per checkout. Supports regex, case, word, hidden, and gitignore flags, plus `include`/`exclude` paths or globs. Literal paths include descendants; exclusions win. |
| Git | Repository status, or `repo: false`. Line counts have a two-second budget; `counts=false` skips them. `counts_complete` is false when skipped or timed out. |

### File mutations {#files-mutations}

Root can create, rename, and recursively delete files. Names must be single,
nonempty path components; `.`, `..`, slash, backslash, and NUL are rejected.
Other dots are allowed. Existing targets are preserved.

### File actions

`POST /api/file-action` and `/api/run` with `path` run on the daemon host without
private agent state. A project scopes the path and working directory. `worktree`
selects a registered, ready checkout; empty selects Main. Other checkouts must be
named explicitly. An explicit worktree ID rejects paths in other checkouts,
including those nested under Main. Symlink escapes are rejected.

With `host: true` and no project, an absolute host path is accepted.

## Configuration and templates

### Read configuration

`GET /api/config` separates editable `values` from response-only `metadata`:
factory defaults, usage catalog, temporary-root policy, terminal limits, and
`auto_commands`. Auto reader commands resolve against the daemon's PATH while
editable values retain `auto`. Clients enforce their own allocation limits.

### Configuration patching

`ConfigPatch` contains `values` and leaf `paths`. Only listed paths are merged
and validated; explicit paths allow false, zero, and empty lists. Escape tilde
as `~0` and dot as `~1` in map keys. Root, unknown, and overlapping paths are rejected.

Patching requires root authority. `daemon.bind` applies on daemon restart;
`daemon.token` rotates authentication and local endpoint credentials immediately.
Token reads are redacted.

### Project and session fields

Projects contain `dir`, a temporary flag, and shared `mounts`. Responses also
include `expanded_dir`, resolved against the daemon's home and environment.
Mounts use literal `from` and `to` paths and a `mode` in both TOML and the API.

Sessions carry network, DNS, limits, and startup settings directly. DNS specifies
mode `resolved`, or mode `servers` with an IPv4 server list.

### Agent templates

Template routes require root except `GET /api/templates/spawnable`. Scoped
callers see worker-enabled templates in their project; root may select a project
or omit it for the enabled catalog without project context.
`GET /api/templates` returns user definitions; its optional project query validates
and returns project context without filtering the catalog.

| Operation | Request |
| --- | --- |
| Create template | `POST /api/templates`: `name`, `description`, and either `source` to capture an agent's choices and dependencies or `duplicate` to copy a template. Alternatively, send a complete definition without `version`. |
| Create agent | `POST /api/templates/:name/create`: new `name`, registered `project`, optional session `overrides`, and optional `start`. Copies portable settings into fresh private state; the project supplies mounts. |
| Replace or rename | `PUT /api/templates/:name`: complete definition and expected `version`. For renames, the path may name the old definition. Replacement is atomic. |
| Delete | `DELETE /api/templates/:name?version=N`: expected version required. |

Templates exclude project settings and have daemon-owned, increasing versions.
Stale edits/deletes return `409 Conflict`; missing targets return `404`.
Duplicate destinations are rejected; conflicts are never retried automatically.
See [Configuring agents](../agents/configuring-agents.md) for defaults.

### Preview settings and projects

Root-only `POST /api/settings/preview` accepts a complete `session` draft,
`existing` agent name, `project` draft, and/or `template`.
For a recipe without a destination project, use `recipe: true` and omit `session`.

It returns display `title`, `subtitle`, `notes`, and `fields` (`label`, `values`),
plus captured command and sandbox `definitions`. Launch resolvers supply effective
values and their sources. Preview neither saves nor launches: it describes the
next launch, whose paths are still checked before execution.

`POST /api/projects/preview` accepts `name` and `temp: true`. It returns the
prospective temporary directory using the same normalization as project writes,
without creating the project.

### Settings discovery

Root-only `GET /api/whereis` resolves executables against the daemon's PATH.

## Private state

Reset moves configured agents' private state to trash for at least 14 days.
Root-only inventory lists active, orphan, and trash entries; only orphan and
trash entries can be permanently deleted. State of a running temporary worker or
errand is active, listed under its name.

`GET /api/state` measures sizes. With `?sizes=false`, it returns names, ownership,
paths, and modification times without walking trees or purging expired trash;
`bytes: 0` then means unmeasured.

Reset uses the session state route; deletion and restore use `/api/state` routes.
`DELETE /api/state/trash` permanently deletes all trash. Restore requires no
replacement state tree. Deleted agents can be recreated if their saved name,
project, and mounts remain valid.
