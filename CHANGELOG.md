# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog], and this project adheres to [Semantic Versioning].

## [Unreleased]

### Added

- Agent permissions have an **All** level that reaches every project.
- With the **SlopWorld control** switch on, `slopctl` in an agent can do what you can, except answer Inbox questions, approve flows, pair browsers and change the root token. The switch applies at once.

### Changed

- New agents and templates may act on every agent, worktree and flow of their project. Existing ones keep their permissions.
- The Permissions tab of the agent editor is one list with every level of a permission, one click each.
- **Spawn workers** is a permission like the others. It replaces the list of allowed templates and the switch for nested workers: a worker can start its own if its template's permission allows it.
- An agent sees the board of its own project or all boards. An agent that had other boards selected now sees its project's.
- **SlopWorld control** no longer puts the daemon's root token and tmux socket in the sandbox. A custom sandbox preset with `tmux` or `daemon_config` still can.

## [0.3.0] - 2026-12-25

First release of SlopWorld as a standalone web application. The RimWorld mod is gone; 0.2.1 is its last release, and nothing carries over from it. Its history is in the [0.2.1 changelog](https://github.com/droserasprout/slopworld/blob/v0.2.1/CHANGELOG.md).

<!-- Links -->
[keep a changelog]: https://keepachangelog.com/en/1.0.0/
[semantic versioning]: https://semver.org/spec/v2.0.0.html

<!-- Versions -->
[0.3.0]: https://github.com/droserasprout/slopworld/releases/tag/v0.3.0
