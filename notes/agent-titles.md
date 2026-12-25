# Agent titles

The session list shows an agent's label when it has one, and its terminal title otherwise
(`shown_title` in `session/views.rs`). Shown panes take their title from their own frames
(`hub.terminalTitles`).

## Pushing title changes

Agents animate their terminal titles, so a title move must not resend the session list.
Behind a label the listed title does not change, and the move travels in screen events
alone. Without one, it goes out as a `SessionTitles` delta (name, run and title).
`session/title_pushes.rs` batches every session that moved into one delta, at most once a
second. A list push carries any move still waiting.

Each socket's outbox (`api/ws/outbound.rs`) keeps one waiting delta, merges newer titles
into it, and drops a delta that a newer list supersedes. That is correct only if lists and
deltas reach the bus in the order they read the rows, so both publishers hold
`TitlePushes::publishing` from the read to the emit.

The client keeps listed titles in `hub.listedTitles`. Each catalog seeds them, and a delta
updates them only for the listed run, so `hub.sessions` changes only with the catalog. An
HTTP catalog read is not ordered with deltas: a delta for the same run that arrived while
the read was in flight outranks the title in the read.

## Control strings

The terminal mirror and tmux capture remove control strings before publishing a title. The
mirror consumes APC payloads across read boundaries, including inside OSC and tmux's private
titles. Like tmux, it ends an APC, PM or SOS string at any ESC, so an unterminated payload
cannot swallow the output after it.
