# Session state ownership

A session is Down, Working or Idle. `session/session_state.rs` classifies activity, decays
it to Idle and persists it. `views.rs` projects and publishes it to clients.
`session/maintenance.rs` supplies the deadlines, which application maintenance combines with
its own polling. [Capture](daemon-terminal-capture.md) and
[lifecycle](daemon-session-lifecycle.md) have separate owners.

## What counts as activity

Activity and rendering use different content hashes. Meaningful output, application mouse
and drag modes, the alternate screen and title changes are activity. Cursor position, shape
and blink alone are not.

The wording on the screen never makes a session Working. It has one effect: an agent whose
working line is still shown (`dialogs::working_line`) decays to Idle after ten minutes
instead of ten seconds, because Claude can stop repainting in the middle of a turn. The
limit exists so that a hung agent still becomes Idle.

The time of the last activity and the time of the last state change are separate, since
activity can continue without a change. Persisted ages use epoch time and the runtime decay
uses a monotonic clock. A classification must not commit against a replaced run or a newer
frame.

On adoption, activity in tmux metadata takes precedence over the file.

## Roles

`session/role.rs` owns what a session is at runtime and what it retains. Only durable agents
persist activity history. The wire has a different meaning: `views.rs` marks every host role
`ephemeral: true`, including saved shells that can be restarted.

Titles are in [agent titles](agent-titles.md), wire projection in [wire](protocol-wire.md),
and the consequences for tasks in [workers](daemon-workers.md).
