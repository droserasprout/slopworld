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
