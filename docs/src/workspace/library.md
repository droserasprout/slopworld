# Library items and errands

Use the Library to save prompts and commands you run repeatedly. Errands open
temporary sessions; prompts can also insert text into an existing terminal; file
actions run against a selected path. Timers send prompts, create workers, or run shell scripts on a schedule.

## Prompt errands

Use **+ > Library** to create a prompt named `Explain this project`. Enter:

> Read the README and summarize how to build and test this project. Do not edit files.

Choose your agent template under **Run using**. Set **Run location** to **Saved
project**, select the project, then save. In Library, right-click the entry and
select **Run**. A temporary agent terminal opens with that prompt. Read its response
there. Set **Run location** to **Ask when running** to reuse one entry across
projects, or to **Temporary project** to run it in an empty temporary project.

Choose **Run using > Reusable text only** for prompts used by terminals, Timers, or
agent startup without an errand's **Run** action.

## Shell errands

Create a shell entry named `Working tree status` with command line `git status --short`.
Choose an existing Git project and **Run using > Host**, then save and **Run** it
from Library. The command runs in that project's directory in a temporary terminal.
Use the same pattern for a project's build or test command.

<a id="errand-execution"></a>

## Where errands run

Choose the project and execution settings before starting an errand. The project
supplies its working directory and mounts; a temporary project starts empty.

Choose **Host** only when the errand should run outside the sandbox. Choose an
agent template to give it that template's execution settings and sandbox access.

Shell errands keep their shell executable. Prompt errands use the template's
command unless you supply an override.

<a id="session-lifetime"></a>

Each run copies the current template once and gets a fresh private identity.
Later template edits or deletion do not change an existing errand. Errands do
not autostart or auto-resume.

## Prompts in terminals

Create a prompt with **Run using > Reusable text only** named `Review instructions` with text such as:

> Review the changes for correctness and missing tests. Report findings with file paths.

Save it, open an agent terminal, and choose it under **Prompts** in the terminal's
context menu. This pastes the text without pressing Enter, so you can edit it before
submitting. All prompts appear here, including prompts configured to run as errands.

## File actions

<a id="example"></a>

Create a file action named `Count lines` with command `wc -l {{ absolute_path }}`
and set **After choosing the file action** to **Show result**. Save it, then right-click a text file in **Files** and
choose the entry under **File actions** to see its line count.

Actions also appear in Git and Search context menus. They run on the daemon
host, outside the agent's sandbox. Commands can use `{{ absolute_path }}` and
`{{ relative_path }}` for the selected path. Each placeholder becomes one quoted
argument, even inside your own quotes, so a file name never runs as a command.

A second shell would parse the path as code, so commands are refused when a
placeholder sits inside `sh -c '…'`, `bash -c "…"` or other quoted text with spaces,
inside `$(…)` or backquotes, or after `ssh`, `eval` or `watch`. Pass the path to the
inner shell as an argument instead:

```sh
kitty -e sh -c 'nvim "$1"' sh {{ absolute_path }}
```

Set **After choosing the file action** by whether the command needs interaction:
**Nothing** runs it silently, **Show result** shows its output when it ends, and
**Open terminal** runs it in a terminal you can type into. **Ask every time**, the
default, offers Show result or Open terminal on each run; that choice is not saved.

## Library management

The Library also stores [agent templates](../agents/configuring-agents.md#templates).
Manage [command presets](command-presets.md) in **Settings > Commands**.

## Timers

Create **+ > Library > Timer** using a saved prompt or shell script. Send a prompt
to an existing agent when it needs that conversation's context; spawn a worker
when each occurrence should start a separate task.

Worker actions create a new one-shot, host-owned worker for each occurrence. The
selected Prompt supplies its task, with placeholders resolved for the new worker.
Shell actions use the selected item's execution settings and saved project or
temporary location. Set a saved location on scripts configured to **Ask** before
using them with a Timer.

Choose a calendar schedule for work tied to local clock time. Use a delay or
interval for work tied to daemon startup or timer activation.

Durations accept `s`, `min`, `h`, and `d`, including combinations such as `1h 30min`.
Use a duration between one second and 366 days. The first interval occurs after a
full duration. Activation delays and intervals restart when you enable the Timer,
change its trigger, schedule, or time zone, or restart the daemon; other edits keep
the schedule. A startup timer enabled after its startup deadline
runs on the next scheduler check. One-shot timers remain enabled with status **Elapsed**
after their attempt; disable and enable them to arm them again.

For a Calendar timer, enter `*` for every day, `Mon..Fri` for weekdays, or a list
such as `Mon,Wed,Fri`, and a 24-hour time such as `09:00`. The time zone defaults to
your Settings selection, resolving Auto to your computer's named zone. The timer
saves that explicit zone, including its daylight-saving rules, so a remote daemon
or later Settings changes cannot shift the schedule. A nonexistent local time during
a daylight-saving transition is skipped; a repeated time fires only at its earlier
instant. **Preview schedule** shows upcoming triggers as if activated now, displayed
in your Settings time zone. It does not save or run the Timer.

Enable the Timer to schedule it. Its Library menu offers **Enable**, **Disable**, and
**Run now**. Run now executes the action even when disabled and leaves the scheduled
deadline unchanged. Check its details for the last attempt, outcome, and next occurrence.

The daemon schedules Timers independently of clients, checking at approximately
one-second resolution. Calendar schedules use wall time; delays and intervals use
elapsed monotonic time, unaffected by system clock corrections. Prompt actions skip
busy, stopped, shell, and unready targets. A calendar time runs once if a delayed check
reaches it within five minutes; longer gaps and downtime are not replayed;
relative timers start fresh after daemon restart. A delayed interval check makes at
most one attempt and preserves its original cadence. Multiple Timers due in one
scheduler pass submit at most one prompt to the same agent.

Prompt and shell script edits affect the next occurrence without restarting the Timer;
Timers reference live Library items. Missing prompts, templates, scripts, projects, or
targets withhold the action. Renaming an agent preserves its Timers; deleting and recreating it with the same name does not. Submission means
the input was queued, not accepted by the agent. Uncertain actions are not retried.
A prompt Timer skips its occurrence while the target agent shows a permission, question,
or trust dialog, so its Enter never answers that dialog; the Timer history names it.
