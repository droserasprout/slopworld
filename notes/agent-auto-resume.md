# Agent auto-resume

`session.auto_resume` is opt-in. It applies when slopd starts a fresh process for a saved
agent that is not a worker. Adopting a surviving tmux pane does not replay it. [Configuring
agents](../docs/src/agents/configuring-agents.md) documents the setting and the picker.

`session/lifecycle/resume.rs` decides when it applies. The command must be Codex, Claude or
Pi, and the agent's private provider state must hold a nonempty transcript. Anything else
starts fresh. Discovery is bounded and never follows a symlink, because the agent controls
its own home directory. A manual Resume uses the same sequence and is refused before launch
when there is no history to resume.

`session/delivery.rs` drives the sequence: it types `/resume`, confirms the latest
conversation in the picker, and waits for a ready composer.

- A drained input queue alone is not evidence that a conversation resumed. Each step needs a
  newer frame.
- Keyboard input is held until the sequence ends. The resume and the initial Library Prompt
  share one startup deadline, which bounds that hold. On timeout the daemon dismisses the
  picker of that run and releases the input.
- Auto-resume is startup control, so it takes no part in title capture.
