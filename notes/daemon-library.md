# Daemon library

The Library holds prompts, errands and file actions. [Library items and
errands](../docs/src/workspace/library.md) is the user guide. [Agent
templates](daemon-agent-templates.md) have their own catalog.

`config/library.rs` and `config/catalog.rs` own definitions and their transactions,
`application/library.rs` owns changes, `prompt/` composes prompts and `files/actions/` runs
file actions on the daemon's host. [Configuration stores](daemon-config-stores.md) owns
revision checks and recovery.

Ordinary Library operations never include root settings or workspace records. A project
rename updates Library references in the shared transaction and still checks Library
revisions.

## Launching

`application/launch.rs` resolves launches, `application/errands.rs` owns errand policy, and
`session/errands.rs` reserves identities and publishes live state.

- Validate before allocating. Planning a file action must not allocate a session.
- Errand names are reserved against configured and live names under the session boundary.
- A temporary errand disappears on stop or exit and cleans up its private state. [Saved host
  tabs](daemon-host-terminals.md) do not.

## Composing prompts

Values inserted into a prompt are literal and are never scanned again. An errand's launch
text is delivered verbatim. Inserting a prompt by hand does not submit it.

Creation may return before `session/delivery.rs` delivers the prompt, and a timeout
withholds the input. A Codex startup banner can enable bracketed paste before Codex accepts
input, so readiness also needs the cursor on the composer row.

## Timer files

The daemon does not load `timers/*.toml` under the configuration root. It warns at startup
and leaves them on disk. A save journal may still name these files, so `storage::target`
admits the directory for undo recovery only.
