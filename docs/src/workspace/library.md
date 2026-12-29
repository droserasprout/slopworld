# Library and errands

The Library (**F6**) keeps things you use again: prompts, shell commands, file actions and
[agent templates](../agents/configuring-agents.md#templates). Add one with **New**, and
right-click it to run it. Running a prompt or a command from the Library is called an
errand.

Click an entry to read it. A prompt is shown formatted, with its tags and line breaks kept;
**Source** shows the text exactly as it is saved. **Copy text** copies the whole text.

<a id="library-management"></a>

## Prompt errands

A prompt errand starts a temporary agent and gives it the prompt. Under **Run using**, pick
the agent template. Under **Run location**, pick a saved project, an empty temporary one, or
**Ask when running**.

If you only want to reuse the text, set **Run using** to **Reusable text only**. You can
paste any prompt into an agent's terminal from **Prompts** in its right-click menu. It is
not sent until you press Enter. [Flows](flows.md) can use prompts too.

## Shell errands

A shell errand runs a command, such as `git status --short`, in a temporary terminal in the
project's directory.

<a id="errand-execution"></a>

## Where errands run

Pick **Host** to run outside the sandbox, or a template to run with its sandbox and
settings. The project provides the directory and mounts. A shell errand keeps its own shell,
and a prompt errand uses the template's command unless you override it.

<a id="session-lifetime"></a>

Each run starts fresh, with nothing left from the last one. Errands do not start with the
daemon and do not resume.

## File actions

<a id="example"></a>

A file action adds your own command to the right-click menu of files. For example,
`wc -l {{ absolute_path }}` counts the lines of the file you click. The other placeholder is
`{{ relative_path }}`, which starts with `./`. The command runs on the daemon's host, outside the sandbox.

**After choosing the file action** decides what you see: **Nothing**, **Show result** when
the command ends, **Open terminal** for interactive programs, or **Ask every time**, which
is the default.

SlopWorld quotes the path, and a file name never reads as an option. Do not put a placeholder inside quoted shell code, `$(…)` or
backquotes, or after `ssh`, `eval` or `watch`. Such commands are refused. Pass the path to
an inner shell as an argument instead:

```sh
kitty -e sh -c 'nvim "$1"' sh {{ absolute_path }}
```

## Scheduled work

Library items run only when you run them. To run something on a schedule, write a
[flow](flows.md) with a `schedule()` trigger.
