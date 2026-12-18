# Library items and errands

The Library stores prompts, shell scripts, file actions, Timers and
[agent templates](../agents/configuring-agents.md#templates). Add items with
**+ > Library**; right-click one to run it.

<a id="library-management"></a>

## Prompt errands

A prompt errand opens a temporary agent terminal with its prompt, using the
template under **Run using**. **Run location** is a **Saved project**, **Ask when
running**, or an empty **Temporary project**. **Run using > Reusable text only**
drops the **Run** action, for prompts used by terminals, Timers and agent startup.

Any prompt can be pasted, without Enter, from **Prompts** in an agent terminal's
context menu.

## Shell errands

A shell errand, such as `git status --short`, runs in a temporary terminal in the
project's directory.

<a id="errand-execution"></a>

## Where errands run

The project supplies the working directory and mounts. **Host** runs outside the
sandbox; a template gives its execution settings and sandbox access. Shell errands
keep their shell; prompt errands use the template's command unless overridden.

<a id="session-lifetime"></a>

Each run copies the template once and gets a fresh private identity. Errands do
not autostart or auto-resume.

## File actions

<a id="example"></a>

A file action runs a command, such as `wc -l {{ absolute_path }}`, on a path from
the Files, Git or Search context menu, on the daemon host outside the sandbox.
`{{ absolute_path }}` and `{{ relative_path }}` each become one quoted argument.
A placeholder is refused inside `sh -c '…'`, `bash -c "…"` or other quoted text
with spaces, inside `$(…)` or backquotes, or after `ssh`, `eval` or `watch`. Pass
it to an inner shell as an argument:

```sh
kitty -e sh -c 'nvim "$1"' sh {{ absolute_path }}
```

**After choosing the file action**: **Nothing** (silent), **Show result** (output
at the end), **Open terminal** (interactive), or **Ask every time** (default;
offers the last two, unsaved).

## Timers

A Timer (**+ > Library > Timer**) runs while enabled, with no client open. It
sends a prompt to an existing agent, spawns a one-shot host-owned worker per
occurrence with the prompt as its task, or runs a shell script with the script's
settings and location (a script set to **Ask** needs a saved location).

Timers use live Library items, so edits apply to the next occurrence; a missing
prompt, template, script, project or target withholds the action. Renaming an
agent keeps its Timers; recreating it does not. **Run now** works while disabled
and keeps the next deadline.

Delays and intervals (`s`, `min`, `h`, `d`, combined like `1h 30min`, 1 second
to 366 days) use monotonic time. The first interval fires after a full duration.
Enabling, changing the trigger, schedule or time zone, or restarting the daemon
restarts the count. A startup Timer enabled past its deadline runs on the next
check. A one-shot Timer stays enabled as **Elapsed**; disable and enable to rearm.

Calendar schedules take days as `*`, `Mon..Fri` or `Mon,Wed,Fri` and a 24-hour
time such as `09:00`. The time zone defaults to your Settings zone (Auto resolves
to the computer's named zone) and is saved with the Timer. A nonexistent local
time is skipped; a repeated one fires at its earlier instant. **Preview schedule**
shows upcoming triggers without saving.

The scheduler checks about once a second. A calendar time still runs if a late
check is within five minutes; longer gaps and downtime are not replayed. A late
interval makes one attempt and keeps its cadence.

Prompt actions skip busy, stopped, shell and unready targets, and targets showing
a permission, question or trust dialog, so Enter never answers one. One pass
submits at most one prompt per agent. Submitted means queued, not accepted.
Uncertain actions are not retried.
