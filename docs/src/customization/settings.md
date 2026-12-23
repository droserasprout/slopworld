# Settings

Open Settings with the top-bar gear or the palette; the gear returns to your pane. On a phone
(**More > Settings**) pick a page from the list; **Back** returns to the list, then closes Settings.

## Applying changes

| Change | Applies |
| --- | --- |
| Most interface and audio controls | Live, saved automatically. |
| Forms with a Save button | On Save, per form; **Discard** drops edits. |
| Agent command, network, DNS, limits, sandbox, project mounts | Next agent start; restart a running agent. |
| Listener address and other startup settings | After daemon restart. |

Machine settings and workspace records load at startup: edit their files only with the daemon
stopped. Library items and preset files reload live.

## On exit

Closing the client leaves sessions and the shared radio running.

## Display

**F11** (**Settings > Display > Fullscreen**) toggles fullscreen: borderless in the desktop app,
browser fullscreen otherwise (Escape leaves unless the hint says SlopWorld keeps it).
**Inhibit screensaver** (desktop app, on by default) keeps the screen awake.

## Appearance

**Color mode** (**Appearance > Interface**) picks the **Dark theme** (default SlopWorld Moss) or
**Light theme** (Adwaita Light); **System**, the default, follows the device. An imported theme
with `appearance = "dark"` or `"light"` fills that slot; one without fills the active slot and
is listed in both. The terminal follows the UI theme unless **Appearance > Terminal** sets one.

**UI font** and **Terminal font** list **This device** and **Host** fonts. Browsers list device
fonts only with permission (Chromium: **Show this device's fonts**); **Font name** takes any
family. **Auto** takes the first of Inter, Noto Sans, DejaVu Sans (UI) or JetBrains Mono (Nerd
Font first), DejaVu Sans Mono, Noto Sans Mono (terminal) on this device, else on the host, else
the system default.

**Appearance > Code** toggles line numbers. Highlighting runs in the client, not on the host.

## Date and time

**General > Locale** sets formats. The **Auto** time zone is the client's, even with a remote
daemon. It formats displayed times; a flow's `schedule()` trigger names its own zone.

## Files and Git

Files, Git and readers follow disk changes live. Turning off **General > Files and Git > Watch
for changes** polls every few seconds instead, on this device.

## Storage

See [Storage and caches](../maintenance/storage.md) for **Settings > Storage**.

## Workers

**Settings > Agents > Workers** sets **Initial worker instructions** (new workers) and
**Most running workers** (0: no limit; see [slopctl](../reference/slopctl.md#workers-and-templates)).
Delegation is set per agent in [Edit agent > Permissions](../agents/agent-collaboration.md#parent-worker-access).

## Notifications

See [Notifications](../agents/notifications.md) for **Settings > Agents > Notifications**.
**Decision waiting in the Inbox** switches the notification for new [decisions](../workspace/inbox.md).

## Flows

Flow settings live with each flow and project, not in Settings: the mode on the flow's
page, **Agent-written flows need your approval** in **Project Edit > Checks**, and the
**Flows** and **Host commands for flows** permissions in **Edit agent > Permissions**.
See [Flows](../workspace/flows.md#permissions).

## Configuration file

The palette's **Configuration: Edit config.toml** edits all machine settings. It hides the
token, validates on save and keeps comments. Settings pages and `slopctl config set` change
only their own keys. Projects, agents and host shells live elsewhere and survive a replace. See [Paths and files](../reference/paths.md#daemon-configuration).