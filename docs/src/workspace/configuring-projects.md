# Configuring projects

A project is the folder its agents work in, plus the extra paths they share.

## Project setup

1. Choose **New > Project…** above the agent list, or **Add… › Project** in the command palette.
2. On **General**, enter a name and pick a **Directory** on the daemon's machine
   (inside the container in sidecar mode).
3. **Save**, then [add an agent](../agents/configuring-agents.md).

<a id="mounts"></a>

Agents read and write the project directory. The **Access** tab hides or shares paths
and sets build caches ([Project access](project-mounts.md)); **Worktrees** manages Git
checkouts of a saved project ([Project worktrees](project-worktrees.md)).
**Instructions** adds up to 2,000 characters to the
[briefing](../reference/slopctl.md#agent-briefing) of every agent in the project, after
the global [rules](../customization/settings.md#instructions).

## Scratch projects

**Temporary - scratch space under /tmp** puts the project under `/tmp/slopworld`,
kept as long as the machine's `/tmp` cleanup allows. It cannot be switched to or
from regular storage later.
