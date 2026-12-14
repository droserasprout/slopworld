<p align="center">
  <img src="docs/src/images/slopworld.png" alt="SlopWorld logo" width="64" height="64">
</p>

<h1 align="center">SlopWorld</h1>


SlopWorld is an IDE and terminal multiplexer for coding agents.

- Run [agent CLIs](https://slopworld.space/docs/agents/configuring-agents.html), [shells](https://slopworld.space/docs/terminals/host-shells.html), and tools in [persistent terminal sessions](https://slopworld.space/docs/terminals/terminal.html).
- Manage [projects](https://slopworld.space/docs/workspace/configuring-projects.html), [mounts](https://slopworld.space/docs/workspace/project-mounts.html), and [Git worktrees](https://slopworld.space/docs/workspace/project-worktrees.html) for parallel work.
- Configure [sandboxing](https://slopworld.space/docs/sandbox/sandboxing.html) and [network access](https://slopworld.space/docs/agents/configuring-agents.html#network) per agent.
- [Browse files](https://slopworld.space/docs/workspace/files-and-search.html#browse-and-open-files), [search code](https://slopworld.space/docs/workspace/files-and-search.html#search-workspace-text), [review diffs](https://slopworld.space/docs/workspace/review-changes.html#change-review), and [commit changes](https://slopworld.space/docs/workspace/review-changes.html#staging-and-commits).
- [Hand off tasks](https://slopworld.space/docs/agents/agent-collaboration.html#worker-delegation) between agents and [track completion](https://slopworld.space/docs/agents/agent-collaboration.html#task-mailboxes).
- Customize [fonts, colors](https://slopworld.space/docs/customization/settings.html), and the [UI layout](https://slopworld.space/docs/workspace/interface.html).
- Enjoy the [original soundtrack or tune to internet radio](https://slopworld.space/docs/customization/jukebox.html).

## What's inside


- **Alacritty** for [terminal emulation](https://slopworld.space/docs/terminals/terminal-interface.html).
- **tmux** for [multiplexing and persistent sessions](https://slopworld.space/docs/terminals/terminal.html).
- **Bubblewrap** for [sandboxing and controlling filesystem access](https://slopworld.space/docs/sandbox/sandboxing.html).
- **pasta** for [networking in private sandboxes](https://slopworld.space/docs/agents/configuring-agents.html#network).
- **git** for [version control](https://slopworld.space/docs/workspace/review-changes.html) and [worktrees](https://slopworld.space/docs/workspace/project-worktrees.html).
- **CodeMirror** for [viewing, diffing and editing files](https://slopworld.space/docs/workspace/files-and-search.html#browse-and-open-files).
- **ripgrep** for [searching workspace text](https://slopworld.space/docs/workspace/files-and-search.html#search-workspace-text).

The Rust daemon [`slopd`](https://slopworld.space/docs/development/architecture.html) manages terminal sessions and agent sandboxes.
The [client](https://slopworld.space/docs/workspace/interface.html) connects to it from a browser to display terminals and agent status.
From a shell, use [`slopctl`](https://slopworld.space/docs/reference/slopctl.html) to inspect sessions, assign tasks, and follow worker progress through the [daemon’s API](https://slopworld.space/docs/reference/api.html).

## Get started


See the [Linux installation guide](https://slopworld.space/docs/installation/linux.html) for local and remote daemons. To run the daemon in Docker, see [experimental sidecar mode](https://slopworld.space/docs/installation/sidecar.html).

### From binaries

Get Arch, Debian/Ubuntu, and Fedora packages from [GitHub Releases](https://github.com/droserasprout/slopworld/releases), or let the interactive installer from the Linux installation guide pick and install them.
Install `slopd` and `slopctl` for the daemon, and `slopworld` for the desktop app.
Releases before 0.3.0 are the earlier RimWorld mod, not this application.

### From source


Install the [`just`](https://github.com/casey/just#installation) command runner
and the other [build prerequisites](https://slopworld.space/docs/development/build.html#prerequisites).

```sh
git clone https://github.com/droserasprout/slopworld.git
cd slopworld
just install
```

## License


SlopWorld is licensed under [MIT](LICENSE). Third-party components and their
licenses are listed in Settings → About.
