# Agent titles

[Session policy](../slopd/src/session/title.rs) owns summary eligibility and transitions;
[capture](../slopd/src/session/capture/title.rs) coordinates requests and commits.
The [provider/cache](../slopd/src/title/) is shared with task summaries but does not
own either feature's policy.

Prompt capture skips approval answers, cancelled or uncertain edits, and history
recall. Host commands never enter this path. Missing a title is preferable to sending
unrelated input. Late results cannot replace a newer conversation or manual label.
Named `S-Enter` inserts a newline; literal input is captured without key decoding.
The `once` policy consumes its attempt even on failure. Recovery may restore the
current conversation's cached title; a new conversation or run clears it. The cache
stores digests and summaries, not prompt text.

The session list shows a non-blank label, then the summary, then the terminal title
(`session/views.rs` `shown_title`). Frames re-announce sessions for a title move only
when that listed title changes, so an animated terminal title behind a label or summary
travels in screen events alone. An unlabeled spinner title would still push the whole
list every frame, so a title-only change pushes at most once a second
(`session/title_pushes.rs`); a deferred one goes out with the next maintenance tick
(`retick`) or any other list push. Shown panes take the title from their frames.

The terminal mirror and tmux capture remove control strings before publishing a
title. The mirror consumes APC payloads across read boundaries, including inside
OSC and private tmux titles. Like tmux, it ends an APC/PM/SOS string at any ESC, so an
unterminated payload cannot swallow the output that follows it.

The daemon reads the provider key. This does not isolate the key from agents: the Pi
preset can also forward `OPENROUTER_API_KEY`. Settings and key handling belong to
[Summaries](../docs/src/agents/usage-and-summaries.md#prompt-summaries).
