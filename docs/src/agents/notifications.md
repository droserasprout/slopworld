# Notifications

SlopWorld tells you when an agent or a task you sent needs your attention. It shows a
notice in the workspace, a system notification, or both.

## Events

| Event | When | Stays until seen |
| --- | --- | --- |
| Agent finished a turn | An agent you started, or a worker you spawned, went idle after working for at least the minimum turn length (30 seconds by default). | No |
| Agent needs input | An agent rang the terminal bell, usually to ask a question or for permission. | Yes |
| Agent exited unexpectedly | A saved agent's process ended without a stop request. | Yes |
| Task you sent finished | A task you sent reached Done. | No |
| Task you sent failed | A task you sent failed, including when its worker was lost. | Yes |

Tasks that agents send to each other do not notify you, and neither do the turns of
workers that agents spawn: their parent agent hears through the task, and you hear when
the parent's own turn ends. Such a worker still notifies you when it needs input, since
its parent cannot answer a prompt for it. Host terminals do not notify.

An event that stays until seen keeps a mark on the session's row in the sidebar,
also across daemon restarts. Focusing the session's pane while the window is in the
foreground and you are using it clears it; a pane that is only visible does not. After a
minute without keyboard, mouse or touch input the window counts as unattended, and the
mark stays until you use it again. Stopping an agent clears
its input request, and starting it again clears its exit notice.

## Where notifications appear

Workspace notices appear in the top-right corner. Select **Open** to go to the
session.

System notifications come from one client: the one you focused most recently among
those that can show them. A browser that has not been allowed to, or a phone browser
that has no system notifications, never takes them from one that can. With several
windows or devices open, only that one shows them. It shows them only while its window
is in the background or unattended, unless workspace notices are off for that event or
device. SlopWorld keeps one system notification per session; a newer one replaces it.

Progress on the session you are looking at does not alert; a crash or failed task still does,
but it is not left pending. If you have not used the window for a minute, progress on
that session alerts like any other.

## Settings

Open **Settings > Agents > Notifications**. The event settings are global and saved
by the daemon: for each event, turn workspace notices and system notifications on or
off, and set the minimum turn length. Turn both off to silence an event.

Under **This device**:

- **Show alerts inside the workspace** turns off workspace notices on this device.
- **System notifications** asks this browser for permission. A browser that blocked
  notifications must be changed in its site settings. The desktop app is always allowed.
