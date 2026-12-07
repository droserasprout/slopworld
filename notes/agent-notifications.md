# Agent notifications

The daemon owns notification policy; clients own presentation. Users read the
[Notifications guide](../docs/src/agents/notifications.md).

`application/notifications.rs` applies the global `daemon.notifications` channels, keeps
the pending (persistent) list and publishes `notification` and `attention` events under
one lock, so attention snapshots arrive in commit order. Sources report through
`session/notices.rs`: frame commits and activity decay (turn end, bell), pane exit
(durable agents only), and task updates (tasks sent by the host only). Drafts are read
under the live lock and raised after it is released.

The OS channel is projected per socket in `api/ws/outbound.rs`: only the connection
that most recently reported focus keeps `os`. Losing focus keeps ownership, since an
unfocused window is when system notifications matter; disconnecting releases it.

Traps:

- A root `sub` counts as seeing a session, like the bell latch. Visible panes
  resubscribe on reconnect, so reconnecting clears their pending entries. A pane that
  was already subscribed clears through the client's `dismiss` when it gains focus.
- The focused session's failures still alert in the client: a dead pane does not say why.
- Turn end follows activity decay, so it fires about ten seconds after the last output.
  Worked time is `last_change - state_since`, read before `set_state` replaces it.
- Notifications are root-only. Scoped sockets drop the events in `scope_live_event` and
  their `focus` and `dismiss` are ignored.
- `fail_worker_async` returns the task only for the call that failed it, so repeated
  exit evidence notifies once.
