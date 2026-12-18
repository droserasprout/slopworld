# Settings

Open Settings with the gear icon in the top bar or the **Settings** command in the
palette. Settings opens over the current pane; the gear closes it and returns to that pane.

## Applying changes

| Change | When it applies |
| --- | --- |
| Most interface and audio controls | Live; preferences are saved automatically. |
| Forms with a Save button | After Save validates and applies them. |
| Agent command, network, DNS, limits, sandbox, and project mounts | Next agent start; restart a running agent. |
| Listener address and other startup settings | After daemon restart. |

Each form saves separately; **Discard** abandons its edits. While the daemon is running, use Settings, the configuration editor, or the API
for machine settings and workspace records. To edit their files externally, stop
the daemon first; those files load at startup. Library items and preset files
reload while the daemon runs.

## On exit

Closing the client leaves sessions and the shared radio running on the daemon
host. Stop them before quitting if you want them stopped.

## Display

Press **F11** or use **Settings > Display > Fullscreen** to switch fullscreen.
In the desktop app, this switches between borderless fullscreen and an undecorated
window. In a browser, it uses browser fullscreen; press Escape to leave it, or hold
Escape when the setting's hint says Escape stays with SlopWorld.

**Inhibit screensaver**, on by default and only in the desktop app, keeps the screen
from blanking while the window is open.

## Appearance

**Appearance > Interface** has a **Dark theme** and a **Light theme**. **Color mode**
picks which one is used; **System**, the default, follows the device's light or dark
preference. The default themes are SlopWorld Basalt and Adwaita Light. Each list offers
the themes made for it. An imported UI theme with `appearance = "dark"` or `"light"`
fills that slot; one without fills the slot in use and is offered in both lists. The
terminal matches the UI theme unless **Appearance > Terminal** names its own.

The **UI font** and **Terminal font** lists have two groups: **This device**, the
fonts on the machine showing SlopWorld, and **Host**, the fonts on the daemon's machine,
which the daemon sends over. A desktop app on the daemon's own machine has one list.
Browsers list this device's fonts only with permission: Chromium asks when you choose
**Show this device's fonts**; in any browser, **Font name** takes a family typed in.
**Auto** uses the first preferred font installed on this device, else the host's copy,
else the system default: Inter, Noto Sans, then DejaVu Sans for the UI, and JetBrains
Mono (the Nerd Font build first), DejaVu Sans Mono, then Noto Sans Mono for terminals.

**Appearance > Code** shows or hides line numbers in code panes. Files, diffs and
search results are highlighted in the client; the daemon host needs no pager,
editor or highlighter.

## Date and time

Set date and time formatting under **General > Locale**. The **Auto** time zone uses
the client's zone, even with a remote daemon; a named zone overrides it.
[Calendar timers](../workspace/library.md#timers) use their saved time zone; this
preference supplies the initial zone for new timers and displays occurrence
timestamps without changing existing schedules.

## Files and Git

Files, Git and open readers follow changes on disk as they happen. Turn off **General >
Files and Git > Watch for changes** to check every few seconds instead, on this device.

## Storage

Open **Settings > Storage** to inspect private agent state and shared caches,
reset private state, restore trash, or delete unused state. See
[Storage and caches](../maintenance/storage.md) and
[Backup and recovery](../maintenance/backup-and-recovery.md) for the procedures.

## Workers

Open **Settings > Agents > Workers** to edit and save **Initial worker instructions**.
Changes apply to new workers.

**Most running workers** caps how many workers work at once; 0 means no limit. A worker
stops counting when its task ends (it may stay open for follow-ups) or while it waits on a
worker it spawned. Spawns over the cap wait in a queue and start when a slot frees. See
[slopctl](../reference/slopctl.md#workers-and-templates).

Configure delegation, allowed templates, and current agent permissions in **Edit agent > Permissions**.
See [Agent collaboration](../agents/agent-collaboration.md#parent-worker-access).

## Notifications

Open **Settings > Agents > Notifications** to choose which agent and task events
notify and where. See [Notifications](../agents/notifications.md).

## Configuration file

Use the palette's **Configuration: Edit config.toml** action for machine settings,
including fields without a Settings page. The editor hides the daemon token and
validates changes before saving, and the file keeps your text, comments
included. Settings pages and `slopctl config set` change only the keys they set.
Projects, agents, and host shells have their own editors and are preserved when
machine settings are replaced.

See [Paths and files](../reference/paths.md#daemon-configuration) for file locations.
