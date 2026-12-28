# Session state ownership

A session is Down, Working or Idle. `session/session_state.rs` classifies activity, decays
it to Idle and persists it. `views.rs` projects and publishes it to clients.
[Capture](daemon-terminal-capture.md) and [lifecycle](daemon-session-lifecycle.md) have
separate owners.

- Activity and rendering use different content hashes. Meaningful output, application mouse
  and drag modes, the alternate screen and title changes are activity. Cursor position,
  shape and blink alone are not.
- The wording on the screen never makes a session Working. It only delays the decay of an
  agent whose working line is still shown, because Claude can stop repainting in the middle
  of a turn. The delay is bounded, so a hung agent still becomes Idle.
- The time of the last activity and the time of the last state change are separate, since
  activity can continue without a change. Persisted ages use epoch time and the runtime
  decay uses a monotonic clock.
- A classification must not commit against a replaced run or a newer frame.
- On adoption, activity in tmux metadata takes precedence over the file.
- `ephemeral` on the wire is not the runtime role: `views.rs` sets it for every host role,
  including saved shells that can be restarted.
