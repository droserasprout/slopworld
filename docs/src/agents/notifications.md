# Notifications

SlopWorld shows a notice in the workspace, a system notification, or both when an
agent or a task you sent needs your attention.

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
across daemon restarts. Focusing the session's pane while you are using the window
clears it; a pane that is only visible does not. After a minute without keyboard, mouse
or touch input the window counts as unattended, and the mark stays until you use it
again. Stopping an agent clears its input request, and starting it again clears its
exit notice.

## Where notifications appear

Workspace notices appear in the top-right corner; **Open** goes to the session.

System notifications come from one client: the one you focused most recently among
those that can show them. A browser without permission, or a phone browser without
system notifications, never takes them from one that can. That client shows them only
while its window is in the background or unattended, unless workspace notices are off
for that event or device. Each session keeps one system notification; a newer one
replaces it.

Progress on the session you are attending to does not alert. A crash or failed task
still does, but is not left pending.

## Settings

In **Settings > Agents > Notifications**, the event settings are global and saved by
the daemon: for each event, turn workspace notices and system notifications on or off,
and set the minimum turn length.

Under **This device**, **Show alerts inside the workspace** switches workspace notices
on this device, and **System notifications** asks the browser for permission. A browser
that blocked notifications must be changed in its site settings; the desktop app is
always allowed.
