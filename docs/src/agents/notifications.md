# Notifications

SlopWorld tells you when an agent needs you, finishes or fails.

## Events

| Event | When | Stays in the Inbox |
| --- | --- | --- |
| Agent finished a turn | An agent you started went idle after working for at least 30 seconds. You can change the time. | No |
| Agent needs input | An agent rang the terminal bell, usually to ask something. | Yes |
| Agent exited unexpectedly | An agent's process ended and nobody stopped it. | Yes |
| Task you sent finished | The task is done. | No |
| Task you sent failed | The task failed, or its worker was lost. | Yes |
| Decision | An agent or flow [asked you something](../workspace/inbox.md#decisions). | Until it is answered, withdrawn or expired |
| Notice from a flow | A [flow](../workspace/flows.md) told you something, or your approval of one was refused. | Until you dismiss it |
| Flow run failed | A [flow](../workspace/flows.md)'s run failed. A failed dry run says so. Not if you cancelled it, or if a run that is still live started it. | Until you dismiss it |

You are not notified about workers that agents start or tasks between agents, unless such a
worker needs input. Host shells do not notify either.

You also get no progress notices about the session you are looking at. Crashes and failed
tasks are always shown. After a minute without input, SlopWorld assumes that you are away.

Alerts that stay in the [Inbox](../workspace/inbox.md#alerts) also mark the agent in the
list. Looking at the agent does not clear them. They go away when you dismiss them or when
the cause is gone: the agent works again, starts again, or its failed task is reopened or
removed.

## Where notifications appear

While you use SlopWorld, notices appear at the top right. When its window is in the
background or you are away, you get a system notification from the client you used last. A
new notification replaces the previous one from the same agent.

A notice leaves by itself after a few seconds, a long error later than a short message. It
stays while the pointer or the keyboard is on it, after a tap, and while the window is
hidden. **Alt+Shift+O** moves the keyboard to the newest one: Enter runs its button, Escape
dismisses it.

## Settings

**Settings > Agents > Notifications** turns each event on or off for all your devices and
sets the minimum working time.

**This device** has two more switches: **Show alerts inside the workspace** and **System
notifications**. Browsers ask for permission for the latter. If you blocked it, allow it
again in the browser's site settings.
