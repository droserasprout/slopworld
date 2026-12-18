# Notifications

## Events

| Event | When | Stays until seen |
| --- | --- | --- |
| Agent finished a turn | An agent or worker you started went idle after at least the minimum turn length (30 seconds by default). | No |
| Agent needs input | An agent rang the terminal bell, usually to ask something. | Yes |
| Agent exited unexpectedly | A saved agent's process ended without a stop request. | Yes |
| Task you sent finished | It reached Done. | No |
| Task you sent failed | Including a lost worker. | Yes |

Workers that agents spawn, tasks between agents and host terminals do not notify you,
except a worker that needs input.

A pending event marks the session's sidebar row, across daemon restarts, until you
focus its pane while using the window. After a minute without input the window counts
as unattended and marks stay. Stopping an agent clears its input request; starting it
clears its exit notice. The session you are attending to raises no progress alerts;
a crash or failed task still alerts but is not left pending.

## Where notifications appear

Workspace notices appear top right. System notifications come from the last focused
client that can show them, while its window is in the background or unattended, or
when workspace notices are off. A newer one replaces the session's previous one.

## Settings

**Settings > Agents > Notifications** holds daemon-wide switches per event and the
minimum turn length. **This device** holds **Show alerts inside the workspace** and
**System notifications**, the browser permission (unblock it in site settings; the
desktop app always has it).
