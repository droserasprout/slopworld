# Inbox

**Queue** in the top bar, or **F8**, opens the Inbox: questions waiting for you, and alerts about agents and tasks. It
groups decisions by project, newest first, with alerts below. An item leaves the Inbox
when it is answered, resolved or dismissed, never because you saw it.

The Inbox is laid out for a phone: one column and wide buttons. Answering a review from
your phone is one of its main uses.

## Decisions

A decision is a question to you, asked by a [flow](flows.md) run or by an agent. It has a
title, a Markdown body, links to what it is about (a worktree, cards, a task, the run) and
either choices or an answer field.

- Select a choice to answer. A choice marked **comment** needs one: write it in the field
  above first.
- An open question has only the field and **Send answer**.
- The first answer wins and is kept with its author and time, on the run's timeline and as
  activity on linked cards.
- A run that asks again at the same step, like Deliver after **Deploy**, shows its
  **earlier answers** in one item instead of a stack.

A new decision raises a notification that stays until the decision is answered. Selecting
it opens the decision. A run that waits for you shows **needs you**, and its page links to
the decision with **Open the decision**.

### Deadlines

A decision may carry a deadline and a default choice. When the deadline passes, the
default is the answer, recorded as such. A cancelled run or a removed agent withdraws its
open decisions.

## Alerts

Pending [notifications](../agents/notifications.md) are alerts: an agent that needs input,
an agent that exited unexpectedly, a task you sent that failed. An alert resolves itself
when its cause clears, or you **Dismiss** it. **Dismiss all** clears every alert.

## Answer from the command line

Only you answer, with the root token:

```sh
slopctl decision list
slopctl decision show d-7
slopctl decision answer d-7 changes --comment "Split the migration into its own commit."
```

## Agents asking

An agent with a question for you asks in the Inbox and waits, instead of commenting on a
card and moving it to Blocked:

```sh
id=$(slopctl decision ask "Which resolver should the proxy use?" \
  --choice host --choice "public=Fixed public resolver" --about card:SW-44)
slopctl decision wait "$id"
```

`--deadline 24h --default host` answers with `host` if you have not answered in a day.
Without `--choice` the question is open and takes a written answer. An agent reads its own
decisions and can `withdraw` them. Questions meant for agents are tasks with
[structured results](../agents/agent-collaboration.md#structured-results), not decisions.
See [slopctl](../reference/slopctl.md#decisions).
