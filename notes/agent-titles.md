# Agent titles

The session list shows an agent's label when it has one, and its terminal title otherwise
(`shown_title` in `session/views.rs`). Shown panes take their title from their own frames.

Agents animate their terminal titles, so a title move must not resend the session list. It
goes out as a `SessionTitles` delta, batched by `session/title_pushes.rs`.

- Each socket's outbox merges newer titles into a waiting delta, and drops a delta that a
  newer list supersedes. That is correct only if lists and deltas reach the bus in the order
  they read the rows, so both publishers hold `TitlePushes::publishing` from the read to the
  emit.
- The client keeps listed titles in `hub.listedTitles`, so `hub.sessions` changes only with
  the catalog. An HTTP catalog read is not ordered with deltas: a delta for the same run
  that arrived while the read was in flight outranks the title in the read.
- The terminal mirror and tmux capture remove control strings before publishing a title.
  Like tmux, the mirror ends an APC, PM or SOS string at any ESC, so an unterminated payload
  cannot swallow the output after it.
