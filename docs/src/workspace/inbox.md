# Inbox

The Inbox collects everything that waits for you: questions from agents and
[flows](flows.md), and alerts about agents, tasks and flows. Open it with **Queue** in the top bar
or **F2**. It is laid out for a phone too, so you can answer a review away from your desk.

Questions come first, by project, with alerts below. An item stays until you answer or
dismiss it, or until its cause is gone. Looking at it does not remove it.

## Decisions

A decision is a question with a few choices, or with a field for a written answer. It links
to what it is about, such as a worktree, a card or a run.

Select a choice to answer. If a choice is marked **comment**, write the comment first. To
answer an open question, write in the field and choose **Send answer**.

Some decisions list items, for example branches to delete. Tick the ones you want, add a
note where you need to, then select a choice. All rows are sent with your answer. A row
marked **text required** needs a note while it is ticked. **All** ticks or clears a long
list.

The first answer counts. It is saved with its author and time on the run's timeline and on
linked cards. If a run asks again at the same step, the new question shows your **earlier
answers**.

A new decision also sends a notification, which stays until the decision is answered.

### Deadlines

A decision can have a deadline and a default choice. If you do not answer in time, the
default becomes the answer and is marked as such. Items keep the ticks they started with.

Decisions disappear if their run is cancelled or their agent is removed.

## Alerts

Alerts tell you that an agent needs input, that one exited unexpectedly, or that a task you
sent failed. They go away when the cause does, or when you **Dismiss** them. **Dismiss all**
clears every alert.

A flow's notices and failed runs are listed here too, with links to the run and what it is
about. A failed run shows the first line of its error. They stay until you dismiss them; past
100 of each, the oldest go. A failed run that another live run started raises no alert,
because that run gets the result. See [Notifications](../agents/notifications.md) for what
raises them.

## Answer from the command line

This needs the root token, so agents cannot answer for you, even with SlopWorld control.

```sh
slopctl decision list
slopctl decision show d-7
slopctl decision answer d-7 changes --comment "Split the migration into its own commit."
slopctl decision answer d-8 go --uncheck old-ui --item-text spike-x="keep the notes"
```

`--check KEY` and `--uncheck KEY` change an item's tick, and `--item-text KEY=TEXT` adds a
note. Items you do not mention stay as they are.

## Agents asking

An agent can ask you something and wait for the answer:

```sh
id=$(slopctl decision ask "Which resolver should the proxy use?" \
  --choice host --choice "public=Fixed public resolver" --about card:SW-44)
slopctl decision wait "$id"
```

- Without `--choice`, you answer in writing.
- `--deadline 24h --default host` answers `host` after a day without an answer.
- `--item KEY=LABEL[::DESCRIPTION]` adds a row that you can clear or write on. It starts
  ticked.

An agent can read its own decisions and `withdraw` them. To ask another agent something,
send it a task with a [structured
result](../agents/agent-collaboration.md#structured-results) instead. All options are in the
[slopctl reference](../reference/slopctl.md#decisions).
