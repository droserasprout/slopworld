# Quickstart

Set up a project, have an agent write a file, then ask a worker to review it.

First, set up the [daemon](../installation/linux.md), or the
[sidecar](../installation/sidecar.md), and
[pair a browser](../installation/linux.md#open-the-client).

## Prepare your tools

Install the agent CLIs you want on the machine running the daemon, in a directory
on the [daemon's `PATH`](../installation/linux.md#start-the-daemon); in sidecar mode,
inside the container. Built-in presets cover `codex`, `claude`, `pi`, and `opencode`.
Shell choices come from executable entries in `/etc/shells` and use the listed path.
For another CLI, add a
[custom command preset](../workspace/command-presets.md#custom-presets).

## Prepare the workspace

The sidebar holds your agents, files, and Git changes. See the
[interface tour](../workspace/interface.md) for the other controls, and
[Troubleshooting](../resources/troubleshooting.md) if the workspace cannot connect.

1. Choose a shell under **Settings > Commands > Defaults**.
2. Set fonts, colors, UI scale, and cursor under **Appearance**.

<a id="add-your-project"></a>
<a id="start-a-new-git-repository"></a>

## Open a host shell

Select **[+] > Host shell > ~** in the sidebar.

The shell runs in tmux on the daemon host (in sidecar mode, the container),
outside the agent sandbox, and keeps running when you close the client; see
[On exit](../customization/settings.md#on-exit) and
[Host shells](../terminals/host-shells.md).

Press **F12** to toggle the terminal. Press **?** on the main screen for keyboard shortcuts.

## Add a project

1. Open **[+] > Project** in the sidebar.
2. Give the project a name and set its directory to the absolute path of your repository on the daemon host (in sidecar mode, inside the container).
3. Save the project.

Agents can write to the project directory. For more paths or read-only access, see
[Configuring projects](../workspace/configuring-projects.md).

## Create an agent

1. Open **[+] > Agent > Custom**.
2. Give the agent a name and select the project you just added.
3. Leave **Worktree** at **Main checkout**. Under **Command**, select the preset
   for your installed CLI. Leave **Command line override** and **Arguments** blank
   for this walkthrough.
4. Under **Sandbox**, enable the presets your project needs.
5. Open **Preview** to inspect the settings and project mounts, then save.
6. Select the agent in the sidebar's Agents tree. If it is stopped, press **S** or choose
   **Start** from its context menu. Press **T** or choose **Terminal** to open
   its terminal. While the terminal is open, clicking another agent switches to it.

Complete any setup prompts shown by the CLI. If startup fails, see
[Troubleshooting](../resources/troubleshooting.md). The other settings are in
[Configuring agents](../agents/configuring-agents.md).

<!-- Manual screenshot: agent editor with project, Main checkout, and CLI selected.
     Caption: Choose the project and the CLI this agent will run. -->

## Give it a task

Enter a small request in the agent's terminal, for example:

> Inspect this project and create a short hello-world.md describing its contents.
> Do not change any other files.

Answer the CLI's approval prompts as in any terminal. **Working** and **Idle**
reflect terminal activity; an idle terminal does not mean the task is finished.

<!-- Manual screenshot: agent terminal showing the request and completed response.
     Caption: Give your agent a small, concrete first task. -->

## Review the result

1. When the agent reports completion, open **Git** in the sidebar. Click `hello-world.md` to open its diff.
2. Open **Files**, expand the same project and checkout. Click `hello-world.md` to open the rendered Markdown preview.
3. Return to **Git**, right-click the file, and choose **Stage**.
4. Right-click the checkout heading and choose **Terminal (host)**, then run `git diff --cached` to check what will enter the commit.

See [Git](../workspace/review-changes.md) for the full review workflow and
[Files and search](../workspace/files-and-search.md) for browsing and editing.

<!-- Manual screenshot: Git view with the hello-world.md diff open.
     Caption: Read the additions before staging the agent's work. -->

<!-- Manual screenshot: rendered hello-world.md preview showing headings and a list.
     Caption: Check the finished document in the Markdown reader. -->

## Save your agent as a template

1. In the Agents tree, right-click your working agent and choose **Edit**. If you change any settings, save them and reopen the editor first.
2. Select **Save as template**, name it `helloworlder`, and select **Save**.
3. Open **Library** to find your new template. Click it to inspect or edit it.

See [Templates](../agents/configuring-agents.md#templates) for what a template keeps.

<!-- Manual screenshot: Save agent as template dialog with the name helloworlder.
     Caption: Turn a working agent configuration into a reusable template. -->

## Spawn a worker from the template

1. In **Agents**, right-click the **project heading** and choose **Spawn worker**, or use the **[+]** menu or command palette.
2. Leave **Caller** set to **You (host)** and choose the new template.
3. Under **Worktree**, select the existing main checkout for this read-only task.
4. Enter this assignment under **Task**:

   > Read hello-world.md and compare it with the project. Report anything
   > inaccurate or missing, and suggest one improvement. Do not edit files.

5. Leave **Keep worker after exit** enabled so you can inspect it afterward,
   then select **Spawn**. Its terminal opens automatically.

Spawning as **You (host)** can use any template. For an agent to spawn workers
itself, enable delegation and choose its templates in **Edit agent > Permissions**;
see [Agent collaboration](../agents/agent-collaboration.md).

<!-- Manual screenshot: Spawn worker with You (host), helloworlder, main checkout,
     and the review assignment filled in.
     Caption: Give a worker a focused assignment using your saved template. -->

## Read the task report

Choose **Task: Open** in the command palette and select the assignment to read its
progress and final report. Wait for the task to finish, not for the terminal to go
**Idle**. **Settings > Agents > Workers** sets the instructions every worker starts with.

Stop and remove the retained worker when you are done with it.

## Continue

- [Interface](../workspace/interface.md) introduces file browsing, search, and the workspace controls.
- [Sandboxing](../sandbox/sandboxing.md) explains the agent's access to your system.
- [Project worktrees](../workspace/project-worktrees.md) adds separate checkouts for parallel work.
- [Library items and errands](../workspace/library.md) saves reusable prompts and commands.
