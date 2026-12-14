# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog], and this project adheres to [Semantic Versioning].

## [Unreleased]

### Added

- Web: The Files, Git, Search results, Library and Tasks lists work from the keyboard. Arrows move between rows and fold folders, Enter does what a click does, Shift+Enter keeps a preview open, Shift+F10 or the Menu key opens the row's menu, and Tab reaches the row's buttons (stage, discard, view, edit). F2–F6 now move focus into the view they show.
- Workers: `daemon.workers.max_running` (**Settings > Agents > Workers**) caps busy workers: running with their task open and not waiting on a worker they spawned. A spawn over the cap returns its task at once and starts, oldest first, when a slot frees; `slopctl worker queue` lists the waiting spawns, and `slopctl task show` says how many are ahead.
- Tasks: `slopctl task list --sent` and `--received` show one side of your mailbox. The daemon's `GET /api/tasks?direction=sent|received` matches by identity, so a renamed agent still sees its tasks.
- Board: `slopctl board title` and `board describe` take `--if-title TITLE` and change nothing when the card's title no longer matches.

### Changed

- Agents: Templates store the **Access** switches and the app profile. Saving a template used to drop both silently; agents created from a template now start with them, and **Save as template** keeps the agent's. Workers spawned from a template get its switches and profile too (they used to get only the Settings defaults).
- Sandbox: Sandboxed Claude agents mark their project folder trusted in their app profile (`~/.claude.json`). Temporary projects share one entry for `/tmp/slopworld`.
- Agents: A running agent can no longer be renamed; stop it first. The rename used to revoke the agent's credential, so `slopctl` inside it failed until a restart.
- Workers: Templates that run a shell (`bash`, `zsh` and the like) can no longer spawn workers, and are left out of the spawnable template list.
- Web: Opening a file by name answers later pauses in typing from the same listing for five seconds, so a file created within that window is found once it passes.
- Tasks: Only a task's sender can remove or prune it, so a recipient can no longer delete a result before the sender reads it. `slopctl task remove` needs an explicit ID instead of defaulting to the caller's launch task. The root token can still remove any task.
- CLI: `slopctl task prune --include-active` is now `--all-participants`. It never removed unfinished tasks; it removes every participant's finished tasks.

### Fixed

- Worktrees: Removing a worktree no longer stalls every client while its files are deleted. A forced removal of a built checkout used to hold every request for the whole delete. Two removals that delete branches at the same unmerged commit no longer both delete them: the second keeps its branch.
- Agents: Claude workers, errands and agents with an initial prompt no longer exit at start in a folder their profile had not trusted. The startup prompt used to answer the folder-trust question with "No, exit".
- Agents: A startup prompt that had not been submitted when `slopd` stopped is delivered after the restart. A worker spawned just before a restart used to sit idle, and its task stayed queued.
- Projects: A **Hide** path row no longer makes every worktree launch fail with a bare "No such file or directory". A relative hidden path follows the selected worktree; an absolute one inside the original checkout is refused with a hint to make it relative. A project mount whose source cannot be opened now names its row in the error.
- Web: The client no longer drops its connection every minute behind a reverse proxy with an idle timeout, and it recovers by itself when the connection dies silently after a network change or sleep. The daemon now sends a heartbeat on a quiet connection and closes one whose client has gone silent, so system notifications reach the window that is still there.
- Web: Agent, template, project, worktree and Spawn worker editors save after a reconnect, and their previews refresh by themselves. They used to fail with "Connection changed" until closed, losing the draft.
- Terminal: After a daemon restart, a terminal keeps the application's hidden cursor, cursor shape, scroll region, autowrap and insert mode. It used to show a blinking block cursor and scroll the whole screen until the application set them again.
- Terminal: Deleting half of a wide character (CJK or emoji) blanks both halves. A delete at the start of a row could freeze the session's terminal in debug builds.
- Web: Dragging a split divider resizes its terminals once, on release. Every column crossed used to resize and redraw them, and a pane closing during the drag could leave terminals unfitted.
- Jukebox: Radio on this device reconnects after a dropped or stalled stream instead of stopping.
- Git: A checkout too large to watch (more than 10,000 folders, or no inotify watches left) is walked again at most every ten minutes, doubling, instead of on every client request, tab switch and reconnect. Each walk briefly took watches from the user's shared pool, which editors and build watchers also use. Every connection now shares one watch per checkout, and a linked worktree no longer re-reads its status when the main worktree's index is written.
- Jukebox: The server player closes its audio output about 15 seconds after it stops, so the sound card can sleep and other apps can use an exclusive device.
- Jukebox: When an OST playlist on the server player runs out of playable tracks, the jukebox shows an error and Play starts it again. It used to show the old track as playing, with no sound, and Play did nothing.
- Web: Shift+Tab from a dialog's first field wraps to its last button. It used to leave the dialog for the app behind it, where keys reached background controls.
- Web: A touch long-press on a sidebar row or the top bar's context opens its menu on iPhone and iPad too. Without hover, the selected session and the current pane show their ⋯ button, and checkout headings and the selected file show their row buttons.
- Tasks: `slopctl task show`, `accept`, `progress`, `finish` and `fail` without `--id`, and `slopctl prime`, use the caller's open task. A durable worker given a second task used to see only its first, finished one, and `task finish` replaced that task's result while the new task stayed queued. With several open tasks the commands list them and ask for `--id`.
- Workers: A worker spawned from a shell template no longer runs the worker prompt's `slopctl` commands as shell code, which marked its task done and then failed within seconds.

## [0.3.0] - 2026-12-06

SlopWorld is now a standalone web application. The RimWorld mod is gone; 0.2.1 is its last release.

### Added

- Web: Added a new browser client, embedded in `slopd` and served by the daemon. It replaces both the mod and the experimental `slopweb`.
- Web: Added browser pairing with a six-digit code. Pairings survive daemon restarts.
- Web: Added touch and narrow-screen support: touch scrolling, long-press selection, and a floating sidebar.
- Web: Added serving the client below a path prefix with `SLOPD_WEB_URL`.
- Boards: Added card priority, labels, checklists, and pictures.
- Boards: Added card archiving. Archive a card from its menu or window, or a whole list at once; **Archived** lists, searches and restores them. `slopctl board archive` and `restore` do the same, and `slopctl board show --archived` digs through the archive with `--search`, `--since` and `--limit`.
- Jukebox: Added Spotify playback on this device through librespot.
- Desktop: Added a Linux desktop app, packaged as `slopworld` for Arch, Debian, and Fedora.
- Packaging: Added Debian and Fedora packages for arm64.
- Sidecar: Added a container image, `ghcr.io/droserasprout/slopworld`, with a compose file in `docker/`.

### Changed

- Packaging: Releases now ship three packages: `slopd` (daemon and web client), `slopctl` (CLI), and `slopworld` (desktop app).
- CLI: `slopctl board` names boards, columns, and cards by name or key.
- Tasks: A follow-up reopens a finished task for its sender.
- Terminal: Faster live output, history scrolling, and input delivery.
- Sandbox: Agent tokens and preset secrets no longer appear in process arguments.
- Appearance: Choose a dark and a light UI theme; Color mode picks one, and System follows the device. The terminal matches the active UI theme by default.
- Files: View, Diff, Edit and search results open in CodeMirror code panes in the client. Saving keeps line endings and hard links. Files up to 8 MiB open whole; larger ones open read-only as their first 8 MiB. Remote clients get file contents, diffs, listings and search results gzipped.
- Sandbox: Agents now see the whole host, writable as far as your user allows. Default `hide-*` presets hide credentials, keys, browser profiles, agent configuration, host sockets and other projects; `global` keeps startup files and `~/.config` read-only. Presets gain a `hide` list, and projects can hide paths in the new Access tab. Agents also inherit the daemon's environment instead of a short allowlist; the default presets hide credential variables (`*_TOKEN`, `*_API_KEY`, `AWS_*`, ...) and the variables naming hidden sockets, and presets gain a `hide_env` list. Preset `env` now re-exposes hidden variables.
- Agents: Agents and templates name their command and sandbox presets instead of keeping copies; every start uses the presets as they are then. Older agent and template files still load.

### Removed

- Game: Removed the RimWorld mod, the game launcher, and all game-only features.
- Packaging: Removed the `slopweb` and `slopcar` packages; uninstall them before installing 0.3.0. The `slopworld` package is now the desktop app.
- Agents: Removed built-in prompts and the 8 Ball.
- Agents: Removed OpenRouter prompt summaries: automatic Codex and Pi session titles, task summaries, and Settings > Agents > Summaries. Old summary settings in `config.toml` are ignored.
- UI: Removed the top bar clock.
- Appearance: Removed the plain SlopWorld color scheme. A saved single UI theme is ignored; choose the dark and light themes again.
- Files: Removed host pagers, editors and highlighters (bat, less, moor, delta, highlight, pygmentize, micro and the editor setting). Packages no longer recommend them; old `commands` settings in `config.toml` are ignored.
- Sandbox: Removed the presets that only granted access every agent now has: `rust`, `go`, `node`, `python`, `ruby`, `dotnet`, their `*-cache` presets, `rust-sccache`, `ccache`, and `bash-`, `zsh-`, `nu-` and `pwsh-userdata`, and `git`, `hg`, `android-dev` and `ollama`, which only passed variables agents now inherit. Agents and templates that name them start without them. The preset `cache` field is gone; older files' `cache` paths apply as `rw`.

## [0.2.1] - 2026-12-02

### Added

- Agents: Added app preset features: SlopWorld's tuning of the built-in `claude` and `codex` presets is split into toggles under Settings > Apps.
- Claude: The `privacy` and `no-attribution` features turn off telemetry and commit/PR attribution.

### Changed

- Sandbox: `claude` and `codex` now share configuration and logins with the host. Conversations stay private to each agent.
- Web: Jukebox starts paused and downloads no music until you press Play.
- Web: Faster startup and lower RAM usage.

### Fixed

- Claude: Fixed smooth scrolling, native text selection, copying, and image paste.
- Game: Fixed keyboard shortcuts failing to open sessions on RimWorld builds older than 1.7.5021.
- Web: Fixed notices drawing without a background and never disappearing.

## [0.2.0] - 2026-11-28

### Added

- Web: Added `slopweb`, the web version of SlopWorld (experimental).
- Boards: Added kanban-style boards (F10 or chessboard icon in statusbar).

### Fixed

- Game: Fixed compatibility with the latest RimWorld build (1.7.5021).
- Jukebox: Fixed the daemon ignoring zero volume from the game.
- Terminal: Fixed host terminal headers missing the title and process name shown in the sidebar.
- UI: Fixed selected text failing to copy to PRIMARY on mouse release.

## [0.1.3] - 2026-11-23

### Added

- CLI: Added `slopctl agent` commands to start, resume, restart, and remove agents.
- CLI: Added `slopctl project list` and `slopctl project show` to list projects and inspect their configuration.
- Git: Added foldable staged/unstaged sections and hover buttons to stage/unstage/discard changes.
- UI: Added Command palette actions to toggle the planner, cycle through sessions and open files, split and close terminal panes, and control the jukebox.

### Fixed

- Terminal: Fixed held keys leaking into the terminal when RimWorld regained focus.
- UI: Fixed Space not toggling project filters and other checkboxes in Command palette.
- UI: Fixed loading text leaving an empty corner when the window was resized mid-animation.

## [0.1.2] - 2026-11-21

### Added

- CLI: Added `slopctl agent stop` to stop agents and one-shot workers.
- Connections: Support remote daemons hosted under URL path prefixes.

### Fixed

- Sandbox: Fixed session launch failures when optional bind paths pass through dangling symlinks.
- UI: Fixed project lists staying stale after catalog refreshes.
- Terminal: Fixed text selection at the bottom of panes and partially visible history rows.

## [0.1.1] - 2026-11-18

### Breaking changes

- RimWorld build **1.7.5013** is required (Nov 18 from Steam).
- A **Wayland** session is required. X11 support has been removed.

### Fixed

- Jukebox: Fixed a music playback error when loading a save.
- Settings: Fixed credits wrapping on the About tab.
- Settings: Fixed extensive redraw work when scrolling sandbox previews.
- UI: Fixed dialog controls ignoring clicks outside scrolling text areas.

### Changed

- Jukebox: Use buffered Pulse output by default on Linux.

## [0.1.0] - 2026-11-11

### Breaking changes

- **RimWorld 1.7 (Waylith) is required**. Get it from Steam, "unstable" branch.
- **slopworld package has been split** to `slopworld`, `slopd`, `slopctl`, `slopcar`.
- **macOS suport has been removed**.

### Added

- Jukebox: Added playback controls to the context menu.
- Packaging: Added sidecar launcher packages.
- Settings: Added radio output and audio backend selection.
- Settings: Show total trash size on the Storage tab.

### Fixed

- Git: Bound memory use when checking worktrees before removal.
- Jukebox: Avoid unnecessary resampling during radio playback.
- Settings: Fixed scrollbar flashing and delays when opening settings.
- Settings: Persist audio volume changes across restarts.
- UI: Keep the loading screen visible through startup transitions.
- UI: Fixed Command palette Git actions targeting the wrong checkout.
- UI: Fixed stale task status changes and cancellation permissions in Command palette.

### Changed

- Jukebox: Request real-time audio scheduling on Linux.
- Jukebox: Play the bundled soundtrack locally in-game.
- Jukebox: Resample the bundled soundtrack to 48 kHz.
- Settings: Disable post-processing by default.
- Packaging: Split `slopworld` package into `slopworld`, `slopd`, and `slopctl`.

### Removed

- Platform: Removed experimental macOS support.
- Game: Removed RimWorld 1.6 support.

## [0.0.14] - 2026-11-06

### Added

- Agents: Added Permissons tab to agents' Edit window to manage API/CLI access.

### Fixed

- Files: Prevent delayed file reveals from changing selection after navigating elsewhere.
- Settings: Prevent stale configuration reads from overwriting newer changes.
- Settings: Fixed saves remaining pending after switching daemon connections.
- Tasks: Enforce cancellation permissions for task status updates.
- Terminal: Fixed emoji widths shifting following text and cursor positions.
- Terminal: Fixed missing symbols and glyphs overlapping adjacent cells.
- UI: Reduce stuttering during rapid scrolling.
- Workers: Abort startup recovery when terminal discovery fails.
- Workers: Match recovered workers by identity and task ownership instead of name.
- Workers: Retry failed task updates after session cleanup.

### Changed

- Agents: Replace session grants with per-agent Permissions that apply without restarting.
- Sandbox: Share Android and Gradle state with host development tools.
- Terminal: Use system font fallback preferences on Linux.

### Removed

- API: Removed manual session grants. Agents using old tokens need a fresh launch after upgrading.

## [0.0.13] - 2026-11-02

### Added

- CLI: Added `slopctl task cancel` to cancel tasks without stopping workers.
- CLI: Added `slopctl task followup` to send additional instructions to running workers.
- Library: Added Timers to send prompts, spawn workers, or run shell scripts on calendar/delay/interval schedules.
- Planner: Added a todo.txt backlog for planning and worker dispatch.
- Settings: Added time zone selection under Locale.
- Workers: Added custom names in the spawn dialog and `slopctl worker spawn --name`.
- Workers: Added per-agent delegation policies and permissions.

### Fixed

- Agents: Skip auto-resume when conversation history is empty.
- Agents: Provide self-scoped daemon credentials for each launch.
- Agents: Wait for the Codex composer before submitting startup prompts.
- CLI: Use `SLOPWORLD_PROJECT` when `--project` is omitted.
- Git: Stop polling directories confirmed to be outside a repository.
- Sandbox: Fixed Android preset NDK paths and environment.
- Sandbox: Fixed OpenCode preset paths.
- Terminal: Fixed regression in pasting local image file URIs into Codex.
- Terminal: Fixed semicolon recovery for non-US keyboard layouts.
- Workers: Keep workers without a visible parent in their project group.
- Workers: Prevent Codex folder trust prompts from blocking startup.

### Changed

- Game: Expanded map zoom limits and added a backdrop.
- Library: Merged Breadcrumbs into Prompts.
- Settings: Lowered default game volume.

## [0.0.12] - 2026-10-27

### Added

- CLI: Added colors and shell completions for `slopctl`, `slopworld`, and `slopcar`.

### Fixed

- General: Fixed HTTPS support in launcher and mod.
- UI: Added Shells to the Agents sidebar and Command palette filters.

### Changed

- CLI: Replaced profile flags with `slopworld profile init` and `slopworld profile reset`.
- CLI: Task updates now require `--id ID` or the injected task ID.
- CLI: Create worker checkouts with `worktree create` before selecting them with `worker spawn --worktree`.

### Removed

- CLI: Removed game argument forwarding from `slopworld`.

## [0.0.11] - 2026-10-24

### Security

- API: Revoke pending WebSocket commands and updates when the root token changes.
- Files: Prevent crafted filenames from executing commands through file actions.
- Git: Prevent worktree removal from modifying sibling checkouts through repository filters.

### Added

- Settings: Added `moor` pager support (best performance, but not packaged in Debian/Fedora).
- Terminal: Added "Save as" menu to create prompt, breadcrumb, shell script, or file action from selected text.

### Fixed

- Agents: Hide unsupported Edit and Shell actions for workers and temporary agents.
- Agents: Prevent creating or restoring agents with names already used by shells or other sessions.
- Game: Prevent player shortcuts from consuming number keys in dialogs.
- Git: Added missing actions to file context menus.
- Library: Refresh worktrees after renaming or removing them.
- Settings: Preserve unfinished preset text when switching between entries.
- Storage: Prevent trash cleanup from deleting private state during reset or restore.
- Tasks: Keep task details updated when the Tasks sidebar is hidden.
- Terminal: Prevent flicker when scrolling horizontally in pagers.
- Terminal: Preserve Alt in Ctrl+Alt keyboard shortcuts.
- UI: Fixed Agents sidebar becoming empty after switching tabs.
- UI: Fixed missing emojis in Markdown previews.
- UI: Fixed syntax highlighting in diffs breaking after long lines.
- Workers: Use the selected agent's checkout when no base revision is specified.

## [0.0.10] - 2026-10-23

### Security

- Sandbox: Prevent crafted terminal input from executing tmux commands outside the sandbox.
- Sandbox: Prevent crafted `.git` files from granting write access to another repository's metadata.

### Added

- CLI: Added `slopctl config get` and `slopctl config set` to read and change daemon settings.
- CLI: Added `slopworld connect` and `slopworld endpoints` to manage saved daemon connections.
- CLI: Added automatic game profile selection for each connection.
- Settings: Added configurable on-exit actions to the General tab.
- UI: Added missing View and Add actions to Command palette.

### Fixed

- Apps: Recognize Debian’s `batcat` executable.
- Game: Mute ambient sounds while the colony is paused.
- Game: Player pawn avoids construction job.
- Jukebox: Fall back to local OST playback when daemon playback fails.
- Jukebox: Drop the jukebox in a pod during initial cutscene.
- Jukebox: Remove random pauses between local OST tracks.
- Settings: Refresh active fonts and font menus after rescanning installed fonts.
- Terminal: Fixed image paste failing when the daemon starts before the graphical session.
- Terminal: Fixed image paste into Codex on remote daemon.
- Terminal: On Shift+Enter send Enter in shells and multiline input in agents.
- Terminal: Prevent stalled clipboard helpers from blocking later copy-paste actions.
- Terminal: Preserve control characters in keyboard input and clipboard paste on tmux 3.8.
- Terminal: Use the game desktop's clipboard when connected to remote daemon.
- UI: Fixed separator lines disappearing during pixel snapping.
- UI: Show the daemon hostname in the game window title.
- UI: Show an empty state in the Agents sidebar.

### Changed

- Packaging: Require bat, less, micro, xclip, and tmux 3.7+.
- Settings: Adjust default audio volumes and backdrop dimming.
- Storage: Store connection files in `endpoints/`.
- Terminal: Keep clipboard access on the game desktop, including remote connections.
- UI: Prefer installed Nerd Font variants when terminal font is set to Auto.
- UI: Updated default fonts and sizes.

### Removed

- API: Removed `/clipboard` methods and image imports from file URIs.
- Clipboard: Removed unused `wl-clipboard` integration.

## [0.0.9] - 2026-10-21

### Fixed

- Agents: Preserve temporary agents’ settings and private-state identity across daemon restarts.
- Keyboard: Restore the last active session or open file when switching between groups.
- Library: Fixed project renames breaking saved library items.
- Projects: Prevent deleting projects referenced by saved library items.
- Sandbox: Copy user Codex skills into new private directories.
- Sandbox: Fixed skipped files being copied into private directories.
- Sandbox: Fixed command comparison in live inspection.
- Sandbox: Fixed user-installed .NET SDKs being hidden by private CLI state.
- Sandbox: Mount custom Kubernetes configuration files listed in KUBECONFIG.
- Sandbox: Preserve X11 and other preset sockets when using persistent /tmp.
- Sandbox: Preserve captured cache paths and warning levels across edits and daemon restarts.
- Sandbox: Reject overlapping private directories.
- UI: Fixed unchecking All in agent status, Library, and task filters.

### Changed

- Agents: Require stopping running agents before deleting them.
- Settings: Made post-processing intensity configurable.
- UI: Use grained texture for accented surfaces.

## [0.0.8] - 2026-10-20

### Added

- Settings: Added "CRT overlay" toggle on Display tab to apply post-processsing effects.

### Fixed

- Commands: Command parsing now recognizes shell comments. 
- Commands: Reject commands with unfinished quotes or trailing escapes.
- Files: Fixed file actions misinterpreting placeholder text in filenames.
- Files: Fixed ignored entries hiding visible files in directories with more than 500 entries.
- Files: Fixed handling filenames with trailing spaces and environment variable references.
- Files: Hide git shortstat from foldable groups.
- Files/Git/Search: Reject non-UTF-8 filenames to prevent opening or modifying the wrong file.
- Git: Fixed diffs showing renamed files as additions when the original path is outside the selected directory.
- Git: Fixed handling special characters in filenames.
- Git: Fixed unstaging renamed files leaving the original path's deletion staged.
- Jukebox: Fixed playback failing when the preferred audio device is unavailable.
- Jukebox: Report when station changes are saved but invalid definitions prevent the live catalog from reloading.
- Library: Fixed command placeholders becoming part of the entered command.
- Library: Prevent duplicate saves and edits while saving.
- Search: Fixed blank result previews for lines containing non-UTF-8 text.
- Search: Fixed personal ripgrep settings affecting matching files.
- Search: Preserve leading and trailing spaces, including whitespace-only queries.
- Settings: Fixed unsaved sandbox and app preset edits affecting the shared catalog.
- Settings: Preserve trailing spaces in sandbox environment variable values.
- Tasks: Keep available recipients up to date while the delegation dialog is open.
- Terminal: Fixed opening a terminal path link on correct line number when the file is already open.
- Terminal: Fixed terminal path links failing in directories with more than 500 entries.
- UI: Allow retrying failed temporary project path previews.
- UI: Fixed unchecking All projects and All worktrees in the project filter.
- UI: Fixed saving temporary projects opened from the Worktrees tab.
- UI: Preserve directory picker navigation after a failed directory read.
- UI: Tuned loading screen animation.
- Usage: Fixed polling countdown intervals.
- Workers: Prevent older base revision previews from overwriting newer results.

### Changed

- Settings: Select and highlight Storage rows on click, add "Explore" button.

## [0.0.7] - 2026-10-19

### Added

- UI: Added an Open files toggle to the sidebar (button before Project filter or F9 shortcut).

### Fixed

- Keyboard: Fixed Alt navigation shortcuts consumed by the focused Search field.
- Keyboard: Skip file panes when cycling sessions with Alt+Z/Alt+X.
- Terminal: Fixed selection drift in scrollback when new output arrives.
- UI: Complete context menus for open file tabs.
- UI: Fixed missing Git shortstat on checkout's foldable heading in sidebar.
- UI: Fixed active markdown preview tabs not being highlighted in sidebar.
- UI: Fixed dropdown spacing, hover highlights, and closing on second click.
- UI: Fixed flicker when switching between two files in unpinned tab.
- UI: Fixed Search preview tabs pinning.
- UI: Fixed slow sidebar resizing with Settings open.
- UI: Fixed status bar button highlights and spacing.
- UI: Pressing Search now preserves the open file's terminal pane.
- UI: Tabs and navigation now respond on mouse press instead of release.
- UI: Unified dropdown selectors' styling and behavior.
- UI: Use distinct icons for markdown and image preview tabs.

### Changed

- Keyboard: Preserve active sidebar tab when pressing F12 or Alt+A/Alt+S.
- Settings: Separate VSync from the frame limiter and disable it by default.
- Settings: Default the frame limiter to Auto, matching the display refresh rate.
- UI: Improve titles in the status bar, share context menus with sidebar items.
- UI: Show Open files across all sidebar tabs.

## [0.0.6] - 2026-10-18

### Added

- Keyboard: Added Alt+A/Alt+S shortcuts to focus previous/next open file.
- Keyboard: Added Shift+Alt passthrough for navigation shortcuts to send them without Shift.
- UI: Added folding for project/checkout/file results on Search sidebar tab.
- UI: Mark main checkouts with a root icon on sidebar tabs.

### Fixed

- Sandbox: Retain numeric UID/GID in Bubblewrap to allow passwd-based home lookups.
- Search: Apply search options immediately when toggled.
- Search: Keep results independent of Files visibility settings.
- Tasks: Preserve and display the full history of progress reports and status updates.
- UI: Fixed loading screen brightness jump.
- UI: Don't add nested foldable in sidebar trees when only the main checkout is selected.
- UI: Small fixes in scrollbar widget and Sidebar layout.

### Changed

- Search: Increase the result limit from 200 to 1,000 matching lines per checkout.
- UI: Fade wide sidebar labels to bg color instead of truncating with ellipsis.
- UI: Show checkout branches and Git change summaries in shared tree headings.

## [0.0.5] - 2026-10-17

### Added

- Library: Added built-in Magic 8 ball breadcrumb for making important decisions.
- Search: Added include/exclude filters.

### Fixed

- Jukebox: Fixed stream idle timeout regression after ureq upgrade.
- Sandbox: Fixed missing bind paths in rust-cache preset.
- Terminal: Hide built-in breadcrumbs when Grandma's visiting.
- UI: Hide usage indicators in statusbar if API keys are not set.

### Changed

- Settings: Set default Usage polling interval to 120s and disable by default.

## [0.0.4] - 2026-10-15

### Fixed

- Jukebox: Recover audio playback after ALSA/PipeWire output xrun failures.
- Sessions: Fixed deadlock on saving agent with workspace switch.
- Workspace: Fixed worktree filtering and project menu navigation.

## [0.0.3] - 2026-10-14

### Added

- Sandbox: Added `slopworld-dev` preset for building and running tests with read-only game files.
- Settings: Allow editing sandbox preset warning levels and explanations.

### Fixed

- CLI: Honor custom `MODS` paths when installing or removing the mod.
- Game: Keep cleared plague fields from returning after loading a save.
- Game: Resume unfinished opening scenes under Eco after loading a save.
- Markdown: Display images inside `div` containers, stack grouped images vertically.
- Sandbox: Reject preset path aliases that expose host originals instead of private copies.
- Sessions: Complete stop/restart cleanup even if the requesting client disconnects.
- Sessions: Prevent recovery from attaching surviving host terminals or workers to a different agent.
- Sidecar: Support non-default Linux user and group IDs, including SSH account lookup.
- Terminal: Fixed mouse passthrough in running terminal applications after game restart.
- Terminal: Correctly repaint wrapped links when terminal output changes.
- Terminal: Prevent scrollback corruption when history reaches its limit.
- Terminal: Update terminal dimensions after resizing even when the application produces no output.
- UI: Correct sidebar click handling and resizing when docked on the right.
- UI: Fixed some agent action buttons remaining clickable but showing no hover highlight or tooltip.
- UI: Prevent stale project and Library settings from reappearing after edits.
- Workers: Prevent hangs when creating workers in new worktrees and clean up abandoned worktrees after cancelled launches.
- Workers: Restore workers' own launch settings after daemon restarts.

### Changed

- Sidecar: Configure user and group IDs through `PUID`/`PGID`. Container starts as root, then drops privileges.
- Sandbox: Distinguish sensitive access from host control and show warnings inherited through preset dependencies.

### Security

- CLI: Refuse HTTP redirects to prevent authentication tokens from reaching another endpoint.
- Daemon: Reject blank root tokens and generate a secure token on first startup.
- Daemon: Reject pending mutations authenticated with an old root token after token rotation.

## [0.0.2] - 2026-10-12

### Added

- Packaging: Added Fedora RPM packages.
- Settings: Added configurable date format (General tab).

### Fixed

- Files: Fixed workspace viewers showing internal tab names instead of filenames.
- Markdown: Keep preview visible while loading replacement.
- Packaging: Fixed release archive permissions under restrictive umasks.
- Tasks: Fixed double-, triple-click selection, and copying to PRIMARY in task details.
- Tasks: Respect the configured time format in task details.
- Terminal: Preserve zsh host shell tab titles between restarts.
- UI: Fixed hover highlights jumping after keyboard input in scrollable views.
- UI: Fixed a character jumping between lines in tooltips when moving the pointer.
- UI: Replaced oversized Search checkboxes with compact text toggles.

### Changed

- Code: Default bat highlighting to ansi, following the terminal palette.
- Sidecar: Don't install agent CLIs in base image.
- UI: Include newly added projects and worktrees in the sidebar filter.

### Other

- Music: Updated soundtrack exports.

## [0.0.1] - 2026-10-10

Initial release 🐈

<!-- Links -->
[keep a changelog]: https://keepachangelog.com/en/1.0.0/
[semantic versioning]: https://semver.org/spec/v2.0.0.html

<!-- Versions -->
[Unreleased]: https://github.com/droserasprout/slopworld/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/droserasprout/slopworld/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/droserasprout/slopworld/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/droserasprout/slopworld/compare/v0.1.3...v0.2.0
[0.1.3]: https://github.com/droserasprout/slopworld/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/droserasprout/slopworld/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/droserasprout/slopworld/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/droserasprout/slopworld/compare/v0.0.14...v0.1.0
[0.0.14]: https://github.com/droserasprout/slopworld/compare/v0.0.13...v0.0.14
[0.0.13]: https://github.com/droserasprout/slopworld/compare/v0.0.12...v0.0.13
[0.0.12]: https://github.com/droserasprout/slopworld/compare/v0.0.11...v0.0.12
[0.0.11]: https://github.com/droserasprout/slopworld/compare/v0.0.10...v0.0.11
[0.0.10]: https://github.com/droserasprout/slopworld/compare/v0.0.9...v0.0.10
[0.0.9]: https://github.com/droserasprout/slopworld/compare/v0.0.8...v0.0.9
[0.0.8]: https://github.com/droserasprout/slopworld/compare/v0.0.7...v0.0.8
[0.0.7]: https://github.com/droserasprout/slopworld/compare/v0.0.6...v0.0.7
[0.0.6]: https://github.com/droserasprout/slopworld/compare/v0.0.5...v0.0.6
[0.0.5]: https://github.com/droserasprout/slopworld/compare/v0.0.4...v0.0.5
[0.0.4]: https://github.com/droserasprout/slopworld/compare/v0.0.3...v0.0.4
[0.0.3]: https://github.com/droserasprout/slopworld/compare/v0.0.2...v0.0.3
[0.0.2]: https://github.com/droserasprout/slopworld/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/droserasprout/slopworld/releases/tag/v0.0.1
