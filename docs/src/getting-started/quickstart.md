# Quickstart

In this walkthrough an agent writes a file, you review it, and then a second agent checks
the first one's work.

You need a running [daemon](../installation/linux.md) with your browser
[paired](../installation/linux.md#open-the-client), a Git repository to try things in, and
an agent CLI installed on the daemon's machine. SlopWorld comes with presets for `claude`,
`codex`, `opencode` and `pi`. Any other CLI works with a [preset of your
own](../workspace/command-presets.md#custom-presets).

<a id="add-your-project"></a>
<a id="start-a-new-git-repository"></a>

## Add a project

A project is the directory your agents work in. Open **New > Project…** above the agent
list, give it a name, set its directory to your repository and save.

The path is on the daemon's machine, which matters if you connect to a remote one. Agents
will be able to write there.

## Create an agent

1. Open **New > Agent > Custom…**.
2. Name the agent and select your project. Leave **Worktree** at **Main checkout**.
3. Under **Command**, pick the preset for your CLI.
4. Claude Code and Codex also ask for a profile the first time. Choose **Import from this
   computer** to copy your existing settings, or **Start empty**.
5. Save. The agent starts and its terminal opens.

The CLI now asks you to log in, even if you are logged in on this machine: a profile is
SlopWorld's own copy of the CLI's configuration, and logins are never copied into it. Agents
that share a profile share the login, so you do this once.

If the agent does not start, see
[Troubleshooting](../resources/troubleshooting.md#the-agent-command-is-not-found).

<!-- Screenshot: agent editor with project, Main checkout and CLI selected. -->

## Give it a task

This is the CLI you know, in a normal terminal. Type a small request:

> Inspect this project and create a short hello-world.md describing its contents.
> Do not change any other files.

The agent list shows **Idle** when the terminal goes quiet. The agent may be done, or it may
be waiting for you, so look at what it says.

**F12** hides and shows the terminal, and **?** lists the other shortcuts.

<!-- Screenshot: agent terminal with the request and completed response. -->

## Review the result

1. Press **F2** to open **Code**, choose **Git** and unfold your project. `hello-world.md` is
   listed among its changes.
2. Click it to see the diff. To see it rendered, switch to **Files** and click it there.
3. If you like it, go back to **Git**, right-click it and choose **Stage**.

You can commit from the same place; see [Git](../workspace/review-changes.md).

<!-- Screenshot: Code with the hello-world.md diff open. -->
<!-- Screenshot: rendered hello-world.md preview. -->

## Get a second opinion

A worker is an agent started for one task. It is created from a template, so first save your
agent as one: right-click it, choose **Edit**, then **Save as template**, and name it
`helloworlder`.

<!-- Screenshot: Save agent as template dialog named helloworlder. -->

<a id="spawn-a-worker-from-the-template"></a>

1. Right-click the project in the agent list and choose **Spawn worker**.
2. Leave **Caller** at **You (host)**, choose `helloworlder`, and select the main checkout
   under **Worktree**.
3. Under **Task**, enter:

   > Read hello-world.md and compare it with the project. Report anything
   > inaccurate or missing, and suggest one improvement. Do not edit files.

4. Leave **Keep worker after exit** on and select **Spawn**.

When the worker finishes, open the command palette (**Ctrl+backquote**), run **Task: Open**
and pick the task to read its report. The worker's right-click menu has **Stop** and
**Remove** for when you are done with it.

<!-- Screenshot: Spawn worker with You (host), helloworlder, main checkout and the assignment. -->

Agents can start workers too, once you [allow
it](../agents/agent-collaboration.md#worker-delegation).

## Where to go next

- [Interface](../workspace/interface.md): what is on the screen and how to get around.
- [Worktrees](../workspace/project-worktrees.md): several agents in one repository.
- [Sandboxing](../sandbox/sandboxing.md): what agents can see and change.
- [Board](../workspace/board.md) and [Flows](../workspace/flows.md): planning work and
  automating it.
