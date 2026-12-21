# Agent notifications

The daemon owns notification policy; clients own presentation. Users read the
[Notifications guide](../docs/src/agents/notifications.md).

`application/notifications.rs` applies the global `daemon.notifications` channels, keeps
the pending (persistent) list and publishes `notification` and `attention` events under
one lock, so attention snapshots arrive in commit order. Sources report through
`session/notices.rs`: frame commits and activity decay (turn end, except for workers
another agent spawned; bell), pane exit
(durable agents only), and task updates (tasks sent by the host only). Drafts are read
under the live lock and raised after it is released.

The OS channel is projected per socket in `api/ws/outbound.rs`: only the connection
that most recently reported focus with `can_notify` keeps `os`. A client without the
ability (no permission, a phone browser) never takes ownership; reporting the loss
hands it to the previous capable one. Losing focus keeps ownership, since an unfocused
window is when system notifications matter; disconnecting releases it.

The pending entries of the alert kinds (needs input, task failed, agent exited) are the
Inbox's alerts (`application/inbox.rs`, `GET /api/inbox`). Each resolves when its cause
clears, or by explicit `dismiss`:

- Needs input: keys, a paste or a prompt from a client are delivered to the session, or
  the agent prints new output after going idle (`FrameEffects::resumed`, `Live::went_idle`);
  a title-only change is no answer, even though it makes the agent Working again, and
  neither is a render at new dimensions (a resize changes the row count, not the output).
  A bell's frame commit numbers its prompt (`LivePrompts`) before the screen goes out and
  before the entry is raised, so the user can answer a prompt that has no entry yet.
  Resumed work answers every prompt rung at its commit, and resolves the entry pending
  then; a bell published before those delayed effects keeps its own. User input carries
  the prompt and the entry pending when it was typed (`QueuedInput::prompt`, `answers`)
  and answers them only after tmux took it for the same run: a refused or discarded
  send, or a newer prompt, stays. Publication raises no entry for an answered prompt, and
  an entry raised while its prompt is answered resolves at once. An answer clears the
  bell latch when no newer prompt waits, so the next prompt rings anew. An entry restored
  from before a restart has no prompt; input typed while it is pending resolves it.
  Stopping the session also resolves it.
- Agent exited: the next run's first frame (`revived`); forgetting the session. Renaming
  a stopped agent moves its pending entries to the new name (`rename_session`).
- Task failed: one alert per task (superseded by task ID, not session). The maintenance
  tick (`Inbox::resolve_task_alerts`) snapshots the pending alerts, reads their tasks and
  removes exactly the snapshotted entries whose task is no longer `failed` or is gone, so
  an alert raised during the read survives. Only pending alerts make it read tasks.

Unresolved entries are never evicted: the pending list holds what is still open, however
long.

A new decision raises a persistent `decision` notice carrying `decision` (the ID, not
`task_id`), one per decision rather than per session and kind. It leaves only when the
decision leaves the Inbox (`resolve_decision`): `dismiss`, by session or by id, spares it. Every pending-list change bumps the Inbox revision and pushes `inbox`.
Each committed decision change appends `decision.asked`, `decision.answered` or
`decision.withdrawn` to the workspace outbox (`flow_events`) after the commit; a failed
append is logged and never fails the change.

Decision changes run as owned operations under one change lock (`Inbox::owned`): the
commit and its notice, card activity and push finish together even if the request is
dropped, and a close cannot overtake the ask's notice. The first maintenance tick
reconciles `notifications.json` against `flows.sqlite3` (drops notices of closed
decisions, raises missing ones) and replays answers onto their cards, and later ticks
retry until that succeeds; a failed card write re-arms it (the tick claims the flag
before replaying, so a failure during the replay is not overwritten). The replay reads
unfolded answers in pages. Card activity is keyed by decision and card in the board's
`decision_activity`, so replays and repeated references write one row; references keep
the card's stable ID (`Reference::card`), since the board remembers only one former key. An agent's
open questions are withdrawn once its identity is gone from both config and the live
map; stopped or renamed agents keep them. The check runs on the first tick and after a
session is forgotten, the config changes or an agent's ask commits (it may have waited
past its asker's departure); a failed check is retried on the next tick. A deadline is enforced inside every write transaction, so an answer after it
loses to the default even before the tick.

Traps:

- Seeing never dismisses. Pending notifications are the Inbox's alerts (SW-690): they leave
  when the daemon resolves their cause or the user dismisses them (`dismiss`). Attending (the
  focused pane of a focused window with user input in the last minute, decided by the client)
  only decides whether a toast or system notification shows. The desktop app runs fullscreen
  with the screensaver inhibited, so focus alone says nothing about presence; the first input
  after idle re-runs the check. A root `sub` clears only the bell latch, not pending entries:
  visible panes resubscribe on reconnect and tab re-show without the user looking at them.
- The bell latch gates needs-input: only a newly latched bell raises one. `dismiss`
  therefore clears the bell of every session whose needs-input entry it removed, and of
  the named session. Clients never dismiss on their own, so a latch the user only looked
  at clears through a root `sub` (opening the pane) or the daemon resolving the alert.
- Notification ids are one daemon's. The client empties its pending list when the endpoint
  changes, before the new daemon's `attention` snapshot arrives, and the Inbox sends a
  dismissal only for ids still listed: an old id would name an unrelated alert on the new one.
- The pending list and id counter persist in `notifications.json` in the data
  directory. A writer thread saves the newest snapshot (`notifications/store.rs`), so
  callers holding the session boundary never wait for the disk; shutdown waits for it
  briefly. An unreadable file starts empty.
- The focused session's failures still alert in the client: a dead pane does not say why.
- Turn end follows activity decay, so it fires about ten seconds after the last output.
  An agent screen whose working line (`esc to interrupt` just above a Claude or Codex
  composer, `dialogs::working_line`) is still shown decays only after ten minutes: Claude
  can stop repainting mid-turn (SW-227). Activity reports (SW-517, SW-560) replace this guess.
  Worked time is `last_change - state_since`, read before `set_state` replaces it.
- WebKitGTK keeps a notification permission only for its web process's life. The
  desktop shell initializes its own origin as allowed at startup (`window.rs`), or the
  page would read `"default"` after every restart.
- Notifications are root-only. Scoped sockets drop the events in `scope_live_event` and
  their `focus` and `dismiss` are ignored.
- `fail_worker_async` returns the task only for the call that failed it, so repeated
  exit evidence notifies once.
