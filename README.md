<p align="center">
  <img src="docs/src/images/slopworld.png" alt="SlopWorld logo" width="64" height="64">
</p>

<h1 align="center">SlopWorld</h1>

SlopWorld is an IDE and terminal multiplexer for coding agents. Run as many as you like on
your own Linux box, and keep an eye on them from a browser or your phone.

Bring any agent CLI. It gets a real terminal and keeps working after you close the tab.
[Try the demo](https://slopworld.space/).

- [Git worktrees](https://slopworld.space/docs/workspace/project-worktrees) to keep agents out of each other's way.
- [Sandbox](https://slopworld.space/docs/sandbox/sandboxing) and network settings for each agent.
- [Files and code search](https://slopworld.space/docs/workspace/files-and-search), and [diffs](https://slopworld.space/docs/workspace/review-changes) you can stage and commit.
- A [board](https://slopworld.space/docs/workspace/board) you share with the agents.
- [Workers](https://slopworld.space/docs/agents/agent-collaboration) that your agents spawn for a single task.
- [Flows](https://slopworld.space/docs/workspace/flows) that script the routine and leave the decisions to you.
- An [inbox](https://slopworld.space/docs/workspace/inbox) for everything that waits for you.
- [Themes, fonts](https://slopworld.space/docs/customization/settings) and shortcuts to fiddle with.
- A [jukebox](https://slopworld.space/docs/customization/jukebox) with an original soundtrack and internet radio.

## Install

You need Linux with systemd, on x86_64 or ARM64. There are packages for Arch, Debian 13,
Ubuntu 26.10 and Fedora 43. The installer picks the right ones:

```sh
curl -fsSL https://slopworld.space/install.py | python3 -
```

Select `slopd`, press Enter, and open the link it prints at the end. The
[Quickstart](https://slopworld.space/docs/getting-started/quickstart) takes you from
there to a first agent. The
[Linux guide](https://slopworld.space/docs/installation/linux) covers scripted
installs, and [Remote connection](https://slopworld.space/docs/installation/remote) a
daemon on another machine.

Releases before 0.3.0 are a RimWorld mod with the same name and author, not this
application.

To run the daemon in Docker instead, see the experimental [sidecar mode](https://slopworld.space/docs/installation/sidecar).

### From source

Install [`just`](https://github.com/casey/just#installation) and the other
[build prerequisites](https://slopworld.space/docs/development/build#prerequisites),
then:

```sh
git clone https://github.com/droserasprout/slopworld.git
cd slopworld
just install
```

## How it works

A Rust daemon, [`slopd`](https://slopworld.space/docs/development/architecture), runs on the machine where the agents work. It starts them in tmux,
builds their sandboxes and serves the client. [`slopctl`](https://slopworld.space/docs/reference/slopctl) controls it from a shell. Agents
use it too, to take tasks, update the board and ask you questions.

It is built on Alacritty's terminal emulator, tmux, Bubblewrap, pasta, Git, CodeMirror and
ripgrep.

## License

SlopWorld is licensed under [MIT](LICENSE). Third-party components and their
licenses are listed in Settings → About.
