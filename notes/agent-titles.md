# Agent titles

The session list shows a non-blank label, then the terminal title
(`session/views.rs` `shown_title`). A frame publishes a title move only when that
listed title changes, so an animated terminal title behind a label travels in screen
events alone. An unlabeled spinner's move never re-sends the list: it goes out as a
`SessionTitles` delta (name, run, title) batching every session that moved, at most
once a second (`session/title_pushes.rs`); deferred moves go out with the next
maintenance tick (`retick`), and any list push carries them instead. A socket's outbox
keeps one waiting delta, merging newer titles into it, and drops deltas a newer list
supersedes (`api/ws/outbound.rs`). That rule needs lists and deltas on the bus in the
order they read the rows, so both publishers hold `TitlePushes::publishing` from read
to emit. The client keeps listed titles in `hub.listedTitles`, seeded by each catalog
and updated by deltas for the listed run only, so `hub.sessions` changes only with the
catalog. An HTTP catalog read is not ordered with deltas: a delta for the same run that
landed while the read was in flight outranks the read's title. Shown panes take the title from their frames
(`hub.terminalTitles`).

The terminal mirror and tmux capture remove control strings before publishing a
title. The mirror consumes APC payloads across read boundaries, including inside
OSC and private tmux titles. Like tmux, it ends an APC/PM/SOS string at any ESC, so an
unterminated payload cannot swallow the output that follows it.
