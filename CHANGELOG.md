# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog], and this project adheres to [Semantic Versioning].

## [0.3.2] - 2026-12-31

### Changed

- Claude and Codex workers get the task as their first message, and their last message is the result.
- `worker spawn --card` puts the card in the prompt and links the worktree.
- `task wait` ends with exit status 3 when a worker sits idle without a result or a dialog holds it, and no longer repeats your task text.
- A Claude worker that stops on a provider error shows the error on its task.
- Flows: `on_timeout="return"` lets a flow go on when a task wait times out.
- A Codex worker that ends its turn while its commands still run is asked once to wait for them.
- Task lists show the first line of a result.
- Function keys follow the top bar: **F2** Queue, **F3** Board, **F4** Flows, **F5** Code, **F6** Library. **F7** opens Tasks and **F8** searches files.
- What a flow tells you stays in the Inbox until you dismiss it, with links to its run.
- A failed flow run raises an Inbox alert.
- Flow checks and tests report an `ask.host` that has both choices and its own `comment=`.
- Agent names can no longer contain `#` or `\`, which tmux rewrites, and have at most 100 characters.
- `{{ relative_path }}` in file actions starts with `./`, so a file name never reads as an option.
- The agent briefing says where the agent works and how to finish, with a new **Finishing** rule in Settings. It is about half as long and no longer lists flows.
- `slopctl` prints less: long board columns, old comments, `task wait` and `worker spawn` are shortened. `board show --json` needs `--full` for descriptions.
- `slopctl board` commands use the board of the agent's own project when several are visible.
- `slopctl flow` shows project names instead of IDs.
- `slopctl worktree list` shows uncommitted files, distance from main and cards.

### Removed

- `slopctl task delegate`. Use `worker spawn` for new work and `task followup` for a worker you already have.

### Fixed

- A finished turn no longer counts the time the host was suspended.
- Shell errands and explicit commands no longer get the template's arguments.
- An agent that turns on a flow waiting for approval now asks you.
- Usage shows each account's own plan.
- The desktop app finds a daemon whose endpoint file was moved with `SLOPD_ENDPOINT`.
- Claude agents keep their scratch files and background output across restarts.
- Changing the source of a project's cache mount no longer fails to save.
- When the daemon drops a connection, the client and the log say why.
- Saving in the file editor could overwrite a change an agent made at the same moment.
- Claude workers in a worktree could hang at the folder trust question.
- Renaming an agent template broke the Library items that use it.
- **Paired devices** marks the browser you are using.
- Spotify on **This device** stayed silent for the first track you started.
- Temporary projects refuse directories in `/tmp` that belong to another user, and errands start in an empty one.
- Questions of a renamed agent show its new name.
- The agent list keeps every stopped agent under **Stopped**, also one open in a pane.
- Changing one setting no longer applies other edits made in `config.toml` while the daemon runs.
- Starting a waiting worker by hand no longer gives it permissions its parent has lost.
- Saving the whole `config.toml` keeps a new token written there while the daemon runs.
- Radio stations with an HLS address say that HLS is not supported.
- Agents could not start in a checkout with `$` in its path.
- `slopctl` escapes control characters in cards, tasks and logs.
- With a full scrollback, a scrolled-up terminal could drift and copy the wrong rows.
- Busy panes delayed typing on slow connections.
- The root token must be ASCII text without spaces around it, which clients can send. The daemon does not start with any other.

## [0.3.1] - 2026-12-26

Update the desktop app together with the daemon: saving an agent from an older app resets some of its permissions.

### Added

- **SlopWorld control** lets an agent's `slopctl` do almost everything you can, without the root token. Inbox answers, flow approvals and browser pairing stay yours.
- Agent permissions have an **All** level that reaches every project.
- Code has a **Files / Git** switch, and its projects start folded.
- Library entries have readable previews.
- The file editor warns when the file changed on disk.

### Changed

- Saving a new agent starts it.
- New agents and templates may act on everything in their project. Existing ones keep their permissions.
- **Spawn workers** is a permission like the others and covers every template.
- Agents see their own project's board or all boards. Hand-picked boards are dropped.
- On Arch the installer runs `pacman -Syu` first, after asking.

### Removed

- The `slopworld-control` sandbox preset. Agents and presets that name it do not start until you remove it.

### Fixed

- The installer recovers from a failed setup, copes with old package lists, and stops the daemon when removing it.
- Fonts failed to load on servers without fontconfig.
- Saving a sandbox preset dropped its profile paths.
- Renaming an agent closed its terminal in other windows.
- Files opened at a line jumped back to it on every reload.
- Dialogs lost keyboard focus and hid some errors.
- The daemon could freeze for seconds when a flow's queued worker started.
- Renaming a project broke the workers waiting in it.

## [0.3.0] - 2026-12-25

First release of SlopWorld as a standalone web application. The RimWorld mod is gone; 0.2.1 is its last release, and nothing carries over from it. Its history is in the [0.2.1 changelog](https://github.com/droserasprout/slopworld/blob/v0.2.1/CHANGELOG.md).

<!-- Links -->
[keep a changelog]: https://keepachangelog.com/en/1.0.0/
[semantic versioning]: https://semver.org/spec/v2.0.0.html

<!-- Versions -->
[0.3.2]: https://github.com/droserasprout/slopworld/releases/tag/v0.3.2
[0.3.1]: https://github.com/droserasprout/slopworld/releases/tag/v0.3.1
[0.3.0]: https://github.com/droserasprout/slopworld/releases/tag/v0.3.0
