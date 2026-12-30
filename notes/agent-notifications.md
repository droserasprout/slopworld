# Agent notifications

The daemon decides which notifications exist; clients decide how to present them. Users read
the [Notifications guide](../docs/src/agents/notifications.md).

`application/notifications.rs` applies the global channels, keeps the pending list and
decides which connection shows system notifications. Sources report through
`session/notices.rs`: they draft a notice under the live lock and raise it after releasing
the lock. Turns of workers that another agent spawned raise none. Notifications are
root-only.

## Alerts and what resolves them

The pending entries for needs input, task failed, agent exited, flow notices and failed flow
runs are the Inbox's alerts (`application/inbox.rs`, `GET /api/inbox`). An alert stays until
its cause clears or the user dismisses it. Except for what flows report, unresolved entries
are never evicted.

**Flow notices** (`notify.host`, a refused flow approval) have no cause that could clear, so
they stay until the user dismisses them, and none replaces another. A flow can run
unattended for weeks, so their number is capped and the oldest leave first.

**Failed flow runs** follow the same rules under a cap of their own. The engine reports a
failure only from the call that ended the run (`runs::end_run`), never at recovery, so a
restart does not repeat it. A daemon that dies between that commit and the saved alert loses
it. A run whose parent is live is not reported, because the parent reads the result.

**Needs input** resolves when a client's keys, paste or prompt reach the session, when the
agent prints new output after going idle, or when the session stops. A change of title is
not an answer, although it makes the agent Working again. Neither is a render at new
dimensions, since a resize changes the row count and not the output.

Several prompts can overlap with their answers, so each gets a monotonic per-session ID
(`LivePrompts` in `session/capture/mod.rs`). Every step that raises or answers a prompt must
compare these IDs under the live write lock.

**Agent exited** resolves with the first frame of the next run, or when the session is
forgotten. Renaming a stopped agent moves its pending entries to the new name.

**Task failed** is one alert per task. The maintenance tick removes exactly the entries it
read and found resolved, so an alert raised during the read survives.

## Decisions

A decision raises one persistent `decision` notice. It leaves only when the decision leaves
the Inbox; `dismiss` spares it.

Decision changes run as owned operations under one change lock (`Inbox::owned`). The commit,
its notice, its card activity and its push finish together even if the request is dropped.
Each committed change also appends a [flow event](flows-journal.md) after the commit.

The maintenance tick repairs what a crash can leave behind: it reconciles
`notifications.json` with `flows.sqlite3` and replays answers onto their cards. It also
withdraws the open questions of an agent whose identity is gone. Stopped and renamed agents
keep theirs. A decision stores the name its asker had at the time. `Inbox::name_askers`
replaces it with the current name in every view, so a rename counts as an Inbox change.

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
- **The focused session's failures still alert,** because a dead pane does not say why.
- **Turn end is a guess from activity decay** ([session state](daemon-session-state.md)).
- **Worked time is monotonic** (`Live::worked`), because wall time would count a suspended
  host as work.
- **WebKitGTK forgets a notification permission** when its web process ends. The desktop
  shell marks its own origin as allowed at startup (`window.rs`).
