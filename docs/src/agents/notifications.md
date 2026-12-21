# Notifications

## Events

| Event | When | Stays in the Inbox |
| --- | --- | --- |
| Agent finished a turn | An agent or worker you started went idle after at least the minimum turn length (30 seconds by default). | No |
| Agent needs input | An agent rang the terminal bell, usually to ask something. | Yes |
| Agent exited unexpectedly | A saved agent's process ended without a stop request. | Yes |
| Task you sent finished | It reached Done. | No |
| Task you sent failed | Including a lost worker. | Yes |
| Decision | An agent or flow asked you something in the Inbox. | Until answered, withdrawn or expired |

Workers that agents spawn, tasks between agents and host terminals do not notify you,
except a worker that needs input.

A pending event is an alert in the [Inbox](../workspace/inbox.md) (F8) and marks the session's sidebar row,
across daemon restarts, until its cause clears or you dismiss it there. Looking at the
session does not clear it. Stopping an agent, or its going back to work, clears its input
request; starting it clears its exit notice; reopening or removing a failed task clears its
notice. The session you are attending to (its pane focused while you use the window; after
a minute without input the window counts as unattended) raises no progress alerts; a crash
or failed task still alerts.

## Where notifications appear

Workspace notices appear top right. System notifications come from the last focused
client that can show them, while its window is in the background or unattended, or
when workspace notices are off. A newer one replaces the session's previous one.

## Settings

**Settings > Agents > Notifications** holds daemon-wide switches per event and the
minimum turn length. **This device** holds **Show alerts inside the workspace** and
**System notifications**, the browser permission (unblock it in site settings; the
desktop app always has it).
