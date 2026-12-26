# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog], and this project adheres to [Semantic Versioning].

## [Unreleased]

Update the desktop app together with the daemon: saving an agent from an older app resets some of its permissions.

### Added

- Agent permissions have an **All** level that reaches every project.
- With **SlopWorld control** on, `slopctl` in an agent can do almost everything you can. Inbox answers, flow approvals, browser pairing and the root token stay yours.
- Code has a **Files / Git** switch.
- Library entries have readable previews.

### Changed

- New agents and templates may act on everything in their project. Existing ones keep their permissions.
- **Spawn workers** is a permission like the others and covers every template.
- An agent sees the board of its own project or all boards, not a selection.
- **SlopWorld control** no longer puts the daemon's root token and tmux socket in the sandbox.
- Saving a new agent starts it.
- On Arch the installer upgrades the system with `pacman -Syu` first, after asking.

### Removed

- The `slopworld-control` sandbox preset. Agents and custom presets that name it must drop it to start.

### Fixed

- The installer finishes a setup that failed, reports a daemon that does not start, and stops the daemon when it removes it.
- The installer no longer fails on outdated package lists.
- The `slopd` packages were missing the fontconfig dependency.
- Saving a sandbox preset in Settings dropped its profile paths.
- The daemon could freeze for several seconds when a worker queued by a flow started.
- Renaming a project made the workers waiting in it fail; now it is refused until they start.
- Dialogs lost keyboard focus, and some errors were hidden or vanished too soon.
- Smaller fixes in Settings, the agent list and narrow screens.

## [0.3.0] - 2026-12-25

First release of SlopWorld as a standalone web application. The RimWorld mod is gone; 0.2.1 is its last release, and nothing carries over from it. Its history is in the [0.2.1 changelog](https://github.com/droserasprout/slopworld/blob/v0.2.1/CHANGELOG.md).

<!-- Links -->
[keep a changelog]: https://keepachangelog.com/en/1.0.0/
[semantic versioning]: https://semver.org/spec/v2.0.0.html

<!-- Versions -->
[0.3.0]: https://github.com/droserasprout/slopworld/releases/tag/v0.3.0
