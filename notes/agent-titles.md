# Agent titles

The session list shows a non-blank label, then the terminal title
(`session/views.rs` `shown_title`). Frames re-announce sessions for a title move only
when that listed title changes, so an animated terminal title behind a label
travels in screen events alone. An unlabeled spinner title would still push the whole
list every frame, so a title-only change pushes at most once a second
(`session/title_pushes.rs`); a deferred one goes out with the next maintenance tick
(`retick`) or any other list push. Shown panes take the title from their frames.

The terminal mirror and tmux capture remove control strings before publishing a
title. The mirror consumes APC payloads across read boundaries, including inside
OSC and private tmux titles. Like tmux, it ends an APC/PM/SOS string at any ESC, so an
unterminated payload cannot swallow the output that follows it.
