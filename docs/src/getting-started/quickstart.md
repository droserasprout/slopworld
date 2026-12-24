# Quickstart

Have an agent write a file, then a worker review it. First set up the
[daemon](../installation/linux.md) or [sidecar](../installation/sidecar.md) and
[pair a browser](../installation/linux.md#open-the-client).

## Prepare your tools

Install agent CLIs on the [daemon's `PATH`](../installation/linux.md#start-the-daemon)
(in sidecar mode, [in your image](../installation/sidecar.md#agent-clis)). Built-in
presets cover `codex`, `claude`, `pi` and `opencode`; for another CLI add a [custom preset](../workspace/command-presets.md#custom-presets).
Shells come from executable entries in `/etc/shells`.

Pick a shell in **Settings > Commands > Defaults** and fonts, colors, UI scale and cursor
in **Appearance**. If the workspace cannot connect, see [Troubleshooting](../resources/troubleshooting.md).

## Open a host shell

Select **New > Host shell** above the agent list (**Alt+N** opens the menu). It opens in
the project named in the menu's first row, which also picks another; with no project, in
`~`. The shell runs in tmux on the daemon host, outside the sandbox, and outlives the
client ([Host shells](../terminals/host-shells.md)).
**F12** toggles the terminal; **?** lists shortcuts.

<a id="add-your-project"></a>
<a id="start-a-new-git-repository"></a>

## Add a project

Open **New > Project…**, name it, set its directory to the repository's absolute path on
the daemon host, and save. The review steps below need a Git repository. Agents can write
there; for more paths or read-only access see
[Configuring projects](../workspace/configuring-projects.md).

## Create an agent

1. Open **New > Agent > Custom…**, name it and select the project.
2. Leave **Worktree** at **Main checkout** and select your CLI's preset under **Command**.

   For `claude` and `codex`, the first agent also needs a profile: SlopWorld's own copy of
   the CLI's configuration, shared by the agents that use it. You cannot save without one.
   Choose **Import from this computer** to copy your settings, or **Start empty**. Logins
   are never copied, so log in once in the agent's terminal. See
   [Agent configuration](../sandbox/sandbox-presets.md#agent-configuration).
3. Leave the **Sandbox** tab at its defaults.
4. Check **Preview**, then save. The agent starts and its terminal opens.

Later, select the agent in the list and press **T** to reopen its terminal.

Finish the CLI's setup prompts. See [Configuring agents](../agents/configuring-agents.md).

<!-- Screenshot: agent editor with project, Main checkout and CLI selected. -->

## Give it a task

Type a small request in its terminal:

> Inspect this project and create a short hello-world.md describing its contents.
> Do not change any other files.

**Idle** means the terminal is quiet, not that the task is done.

<!-- Screenshot: agent terminal with the request and completed response. -->

## Review the result

1. Open **Code** (**F2**) and find the project's checkout. Click `hello-world.md` among its
   changes to see the diff.
2. Under **All files**, click it for the rendered preview.
3. Right-click it among the changes and choose **Stage**.
4. Right-click the checkout's heading, choose **Terminal (host)** and run `git diff --cached`.

More in [Git](../workspace/review-changes.md) and [Files and search](../workspace/files-and-search.md).

<!-- Screenshot: Code with the hello-world.md diff open. -->
<!-- Screenshot: rendered hello-world.md preview. -->

## Save your agent as a template

Right-click the agent, choose **Edit** (save any changes and reopen first), select
**Save as template**, name it `helloworlder` and save. It appears in **Library**. See
[Templates](../agents/configuring-agents.md#templates).

<!-- Screenshot: Save agent as template dialog named helloworlder. -->

## Spawn a worker from the template

1. Right-click the project in **Agents** and choose **Spawn worker**.
2. Leave **Caller** at **You (host)**, choose `helloworlder`, and select the main checkout under **Worktree**.
3. Under **Task** enter:

   > Read hello-world.md and compare it with the project. Report anything
   > inaccurate or missing, and suggest one improvement. Do not edit files.

4. Leave **Keep worker after exit** on and select **Spawn**.

You (host) can use any template. For agents to spawn workers, see
[Agent collaboration](../agents/agent-collaboration.md).

<!-- Screenshot: Spawn worker with You (host), helloworlder, main checkout and the assignment. -->

## Read the task report

Run **Task: Open** from the palette and pick the task to read its report. Remove the worker when done.

## Continue

[Interface](../workspace/interface.md), [Sandboxing](../sandbox/sandboxing.md),
[Project worktrees](../workspace/project-worktrees.md), [Library](../workspace/library.md).
