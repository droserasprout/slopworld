# Agent notifications

The daemon decides which notifications exist; clients decide how to present them. Users read
the [Notifications guide](../docs/src/agents/notifications.md).

`application/notifications.rs` applies the global `daemon.notifications` channels and keeps
the pending list. It publishes `notification` and `attention` events under one lock, so
attention snapshots arrive in commit order. Sources report through `session/notices.rs`:

- frame commits and activity decay, for the bell and the end of a turn (except the turns of
  workers that another agent spawned);
- pane exit, for durable agents only;
- task updates, for tasks the host sent.

A source drafts its notice under the live lock and raises it after releasing the lock.

Notifications are root-only. `scope_live_event` drops the events for scoped sockets, and
their `focus` and `dismiss` commands are ignored.

## Which client shows a system notification

`api/ws/outbound.rs` keeps the `os` channel only for the connection that most recently
reported focus with `can_notify`. A client without the ability, such as a phone browser,
never takes ownership, and one that loses it hands ownership to the previous capable client.
Losing focus keeps ownership, because an unfocused window is when a system notification
matters. Disconnecting releases it.

## Alerts and what resolves them

The pending entries for needs input, task failed and agent exited are the Inbox's alerts
(`application/inbox.rs`, `GET /api/inbox`). An alert stays until its cause clears or the
user dismisses it. Unresolved entries are never evicted.

**Needs input** resolves when a client's keys, paste or prompt reach the session, when the
agent prints new output after going idle, or when the session stops. A change of title is
not an answer, although it makes the agent Working again. Neither is a render at new
dimensions, since a resize changes the row count and not the output.

Several prompts can overlap with their answers, so each gets a monotonic per-session ID
(`LivePrompts`) at the frame commit that latches its bell, before its screen goes out. Every
prompt step compares IDs under the live write lock:

- Publication reads its settings first. It raises the alert only if its ID is the newest and
  unanswered, and registers the entry in the same critical section.
- User input carries the ID that was pending when it was typed. Once tmux has taken the
  input for the same run, it answers that ID and earlier ones. The bell latch clears only
  when no newer prompt waits.
- Resumed work answers every ID rung at its commit.
- An entry restored after a restart, or moved by a rename, gets an ID at the row's first
  prompt step.

**Agent exited** resolves with the first frame of the next run, or when the session is
forgotten. Renaming a stopped agent moves its pending entries to the new name.

**Task failed** is one alert per task. The maintenance tick snapshots the pending alerts,
reads their tasks, and removes exactly the snapshotted entries whose task is no longer
`failed` or is gone. An alert raised during the read therefore survives.

## Decisions

A decision raises one persistent `decision` notice, which carries the decision's ID. It
leaves only when the decision leaves the Inbox; `dismiss` spares it.

Decision changes run as owned operations under one change lock (`Inbox::owned`). The commit,
its notice, its card activity and its push finish together even if the request is dropped,
and a close cannot overtake the notice of its ask. Each committed change also appends a
[flow event](flows-journal.md) after the commit.

Two kinds of repair run on the maintenance tick, and each retries until it succeeds:

- The first tick reconciles `notifications.json` with `flows.sqlite3`: it drops notices of
  closed decisions, raises missing ones and replays answers onto their cards. A failed card
  write arms the replay again. The tick claims that flag before it replays, so a failure
  during the replay is not lost. Card activity is keyed by decision and card, so a replay
  writes no second row. References keep the card's stable ID, since the board remembers only
  one former key.
- An agent's open questions are withdrawn once its identity is gone from both the config and
  the live map. Stopped and renamed agents keep theirs. The check runs on the first tick,
  and after a session is forgotten, the config changes or an agent's ask commits: the ask
  may have waited past its asker's departure.

A deadline is enforced inside every write transaction, so a late answer loses to the default
even before the tick expires the decision.

## Traps

- **Seeing never dismisses.** Attending to a pane only decides whether a toast or system
  notification shows. Focus alone does not prove presence, because the desktop app can be
  fullscreen with the screensaver inhibited. The client therefore also requires recent user
  input, and rechecks on the first input after idle.
- **A root `sub` clears only the bell latch.** Visible panes resubscribe on reconnect and on
  tab re-show without the user looking at them, so pending entries stay.
- **The bell latch gates needs-input.** Only a newly latched bell raises an alert, so
  `dismiss` also clears the bell of every session whose needs-input entry it removed, and of
  the session it names.
- **Notification IDs belong to one daemon.** The client empties its pending list when the
  endpoint changes, and the Inbox dismisses only IDs that are still listed. An old ID would
  name an unrelated alert on the new daemon.
- **Saving never blocks a caller.** A writer thread saves the newest snapshot of the list
  and the ID counter to `notifications.json`; shutdown waits for it briefly. An unreadable
  file starts empty.
- **The focused session's failures still alert,** because a dead pane does not say why.
- **Turn end is a guess from activity decay** ([session state](daemon-session-state.md)).
  Worked time is `last_change - state_since`, read before `set_state` replaces it.
- **WebKitGTK forgets a notification permission** when its web process ends. The desktop
  shell marks its own origin as allowed at startup (`window.rs`), or the page would read
  `"default"` after every restart.
- **Exit evidence can repeat.** `fail_worker_async` returns the task only to the call that
  failed it, so a failure notifies once.
