# Settings

Open Settings with the gear in the top bar, or from the command palette. **Alt+F** searches
the settings. This page explains the ones that need explaining.

## Applying changes

| Change | Applies |
| --- | --- |
| Most interface and audio settings | At once. |
| Forms with a **Save** button | When you save. |
| An agent's command, network, limits, sandbox and mounts | When the agent restarts. |
| The daemon's address and other startup settings | When the daemon restarts. |

## Appearance

**Color mode** under **Appearance > Interface** follows your device by default. **Dark
theme** and **Light theme** set the theme for each mode. An imported theme goes into the
slot named by its `appearance`, `"dark"` or `"light"`. Without one it goes into the slot in
use and is listed under both.

The terminal uses the same theme unless you choose another under **Appearance > Terminal**.

**UI font** and **Terminal font** offer the fonts of your device and of the daemon's host.
Browsers list your device's fonts only with permission; in Chromium, choose **Show this
device's fonts**. You can always type a name into **Font name**. **Auto** uses the first of
these it finds, on your device and then on the host:

- for the interface: Inter, Noto Sans, DejaVu Sans;
- for the terminal: JetBrains Mono (its Nerd Font first), DejaVu Sans Mono, Noto Sans Mono.

If there is none, it uses the system's default font.

**Appearance > Code** turns on line numbers.

## Display

**F11** toggles fullscreen. In a browser, Escape leaves it too, unless a hint says
otherwise. In the desktop app, **Inhibit screensaver** keeps the screen on; it is on by
default.

## Date and time

**General > Locale** sets formats and the time zone. **Auto** is the time zone of the device
you use, not the daemon's. Scheduled [flows](../workspace/flows.md) set their own.

## Files and Git

File lists and Git changes update as files change. If that does not work on your file
system, turn off **General > Files and Git > Watch for changes**. This device then checks
every few seconds.

## Instructions

**Settings > Agents > Instructions** holds the rules every agent reads when it starts, as
part of its [briefing](../reference/slopctl.md#agent-briefing): **Worktrees**,
**Delegation**, **Board**, **Finishing** and **Asking the user**. Edit them to change how
your agents work, or clear a checkbox to leave a rule out.

- Each text can have 1,200 characters, **Finishing** 500. If you leave it blank or choose
  **Reset**, agents get the built-in text, which can change with updates.
- `{{ in_progress }}`, `{{ review }}` and `{{ blocked }}` stand for the names of the board
  lists with those [roles](../workspace/board.md#lists-and-roles).
- An agent that lacks the permission for a rule gets a fixed line instead, or nothing. The
  built-in texts also leave out what the agent cannot do, such as running checks in a
  project that has none; your own text prints as written.
- Running agents see a change after they compact their conversation, or when they run
  `slopctl prime`.

For rules that apply to one project, use the **Instructions** tab of the
[project](../workspace/configuring-projects.md#project-setup).

## Workers

**Settings > Agents > Workers > Most running workers** limits how many workers run at once;
0 means no limit. See [slopctl](../reference/slopctl.md#workers-and-templates). Whether an
agent may start workers is one of its
[permissions](../agents/agent-collaboration.md#parent-worker-access).

## Settings described elsewhere

- **Settings > Agents > Notifications**: [Notifications](../agents/notifications.md).
- **Settings > Storage**: [Storage and caches](../maintenance/storage.md).
- **Settings > Audio**: [Jukebox](jukebox.md).
- **Settings > Sandbox**: [Sandbox presets](../sandbox/sandbox-presets.md).
- Flows have their mode on their own page and a permission in the agent editor; see
  [Flows](../workspace/flows.md#permissions).

<a id="on-exit"></a>

## Configuration file

**Configuration: Edit config.toml** in the command palette opens the daemon's settings as
text. It hides the token, checks the file when you save and keeps your comments. The keys
are listed in [Settings file](../reference/config.md).

The daemon reads this file only when it starts. If you edit it outside SlopWorld, stop the
daemon first. Library items and presets are files too, and the daemon picks up changes to
those at once. Projects, agents and shells are stored
[separately](../reference/paths.md#daemon-configuration).
