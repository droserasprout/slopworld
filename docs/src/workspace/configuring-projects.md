# Projects

A project is a directory that agents work in, usually a Git repository.

## Project setup

1. Choose **New > Project…** above the agent list.
2. Enter a name and pick a **Directory**. The path is on the daemon's machine, or inside the
   container in sidecar mode.
3. Save, then [add an agent](../agents/configuring-agents.md).

<a id="mounts"></a>

Agents can read and write the project directory. The project's other tabs change what they
get:

- **Access** hides paths, shares more of them and sets up build caches. See [Project
  access](project-mounts.md).
- **Worktrees** manages extra Git checkouts, so agents can work in parallel. See
  [Worktrees](project-worktrees.md).
- **Checks** lists commands that must pass before work lands. See [Project
  checks](review-changes.md#checks).
- **Boards** turns on the project's [board](board.md).
- **Instructions** holds up to 2,000 characters that every agent in the project reads when
  it starts, after the [general rules](../customization/settings.md#instructions).

## Scratch projects

For throwaway work, choose **Temporary - scratch space under /tmp**. The project lives in
`/tmp/slopworld` until your system cleans `/tmp`. You cannot turn it into a regular project
later, or the other way around.
