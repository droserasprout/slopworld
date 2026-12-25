# Agent auto-resume

`session.auto_resume` is opt-in. It applies when slopd starts a fresh process for a saved
agent that is not a worker. Adopting a surviving tmux pane does not replay it. [Configuring
agents](../docs/src/agents/configuring-agents.md) documents the setting and the picker.

## When it applies

`session/lifecycle/resume.rs` decides. The command must be Codex, Claude or Pi, and the
agent's private provider state must hold a nonempty `.jsonl` transcript. Anything else
starts fresh. Discovery bounds its depth and entry count and never follows a symlink,
because the agent controls its own home directory.

A manual Resume uses the same sequence under lifecycle admission. It overrides the saved
preference in the launch plan only, and it is refused before launch when there is no history
to resume.

## The sequence

`session/delivery.rs` drives it:

1. After startup settles, it types `/resume`, waits an input gap and sends Enter, which
   opens the picker.
2. Once a newer, nonblank frame has settled and the earlier input has drained, a second
   Enter confirms the latest conversation. Its admission rechecks the frame and the run.
3. The resume is complete when another frame arrives with a ready composer. A drained input
   queue alone is not evidence that a conversation resumed.

Keyboard input is held until the sequence ends. The resume and the initial Library Prompt
share one startup deadline, which bounds that hold. On timeout the daemon dismisses the
picker of that run, releases the input and logs a warning.

Auto-resume is startup control, so it takes no part in title capture. The client's keyboard
gate belongs to `web/src/views/terminal/`.
