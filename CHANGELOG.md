# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog], and this project adheres to [Semantic Versioning].

## [Unreleased]

Update the desktop app together with the daemon. An agent saved from an older app loses its **Spawn workers**, **Manage worktrees** and **Land worktrees** permissions.

### Added

- Agent permissions have an **All** level that reaches every project.
- With the **SlopWorld control** switch on, `slopctl` in an agent can do what you can, except answer Inbox questions, approve flows, pair browsers and change the root token. The switch applies at once.
- Code has a **Files / Git** switch: checkouts list either their files or their changes and commits.
- Library entries have readable previews: prompts as formatted Markdown or source, commands in colour, and labelled settings.
- `Alt+Shift+O` moves the keyboard to the newest notice, so its button works without a mouse.

### Changed

- New agents and templates may act on every agent, worktree and flow of their project. Existing ones keep their permissions.
- The Permissions tab of the agent editor is one list with every level of a permission, one click each.
- **Spawn workers** is a permission like the others. It replaces the list of allowed templates and the switch for nested workers: a worker can start its own if its template's permission allows it. An agent that could use only some templates can now use any.
- An agent sees the board of its own project or all boards. An agent that had other boards selected now sees its project's.
- **SlopWorld control** no longer puts the daemon's root token and tmux socket in the sandbox. A custom sandbox preset with `tmux` or `daemon_config` still can. Agents already running with the switch on keep that access until they restart.
- Saving a new agent starts it and opens its terminal.
- Projects and checkouts in Code start folded.
- Failure notices stay longer, up to 20 seconds for long errors.
- On Arch the installer runs `sudo pacman -Syu` first, and pacman asks before it upgrades. On Debian and Ubuntu it refreshes the package lists.
- The `slopd` packages depend on fontconfig, and on Arch also on a font.

### Removed

- The built-in sandbox preset `slopworld-control`. Agents that list it, or use a custom preset that requires it, do not start until you remove the name. The **SlopWorld control** switch does not need it.

### Fixed

- Installer: running it again finishes a setup that failed. It starts the daemon and prints a pairing link.
- Installer: a daemon that exits right after it starts is reported with its last error, not as a success.
- Installer: removing `slopd` stops the daemon and no longer leaves a broken service link. Agents keep running.
- Browsers could not load fonts from a daemon on a server without fontconfig.
- Saving a sandbox preset in Settings dropped its profile paths.
- Settings forms did not show **Unsaved changes** and **Saved**, and counted a switch turned on and off again as a change.
- Usage settings did not list optional usage windows found by polling.
- **Spawn worker** says when the chosen caller may not spawn workers, and keeps the template when you change the caller.
- Dialogs and the command palette lost the keyboard after a failed save, a click outside or closing a dialog on top.
- An open card shows its own errors and keeps a title that could not be saved.
- `F1` and **Filter Projects** did not reach a hidden agent list. On narrow screens, new shells and agents opened behind the list.
- **Split right** and **Split down** opened a second copy of a screen such as Board.
- Dates on cards, archived cards and flow runs ignored the time zone and format in Settings.
- Digits could appear in the emoji font while fonts loaded.

## [0.3.0] - 2026-12-25

First release of SlopWorld as a standalone web application. The RimWorld mod is gone; 0.2.1 is its last release, and nothing carries over from it. Its history is in the [0.2.1 changelog](https://github.com/droserasprout/slopworld/blob/v0.2.1/CHANGELOG.md).

<!-- Links -->
[keep a changelog]: https://keepachangelog.com/en/1.0.0/
[semantic versioning]: https://semver.org/spec/v2.0.0.html

<!-- Versions -->
[0.3.0]: https://github.com/droserasprout/slopworld/releases/tag/v0.3.0
