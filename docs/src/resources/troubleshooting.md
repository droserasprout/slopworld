# Troubleshooting

Start with [`slopctl doctor`](../reference/slopctl.md#doctor) on the daemon's machine. It
checks the usual causes and prints a fix for each problem it finds.

## The agent command is not found

The daemon searches its own `PATH`, which can differ from your shell's. The error shows
where it looked.

An installed daemon looks in `~/.local/bin`, `~/bin` and the `PATH` that
`systemctl --user show-environment` prints. If your CLI is somewhere else, [add its
directory](../installation/linux.md#help-it-find-your-agent-clis) and restart the daemon.

A daemon built from source looks in the directory it was installed to, and then in the same
`PATH`. In a sidecar, the CLI has to be [in the
image](../installation/sidecar.md#agent-clis).

## Agent exits at start

Look at `slopctl logs` and `slopctl sandbox inspect NAME`. Often the agent needs a program
or file that is hidden from it. Give it access with a [sandbox
preset](../sandbox/sandbox-presets.md). A preset that names a path that does not exist is
not an error; the path is skipped.

## Client cannot connect

Run `slopctl status` on the daemon's machine. If the daemon does not answer, see whether it
listens and what it logged:

```sh
ss -tlnp | rg 7717
journalctl --user -u slopd -n 30 --no-pager
```

Right after a start, the service can be active before it listens. If nothing listens after a
few seconds, check `bind` under `[daemon]` in the [settings file](../reference/config.md).
If `slopctl` cannot find the daemon, restart it, which writes a new endpoint file.

## Browser cannot pair

- The code works once, for five minutes. Get a new one with `slopctl web pair`.
- The browser refuses plain HTTP to another machine. Use an SSH tunnel or an HTTPS proxy;
  see [Browser access](../installation/remote.md#browser-access).
- After 15 to 30 days without use, a browser has to pair again. Safari can forget the
  pairing after a week.

## Daemon stops at logout

Turn on lingering, as described in [Keep it running after you log
out](../installation/linux.md#keep-it-running-after-you-log-out).

## Agent has no network

If your own network changed, for example because you turned a VPN on or off, restart the
agent. It keeps its private state.

Otherwise check the agent's [Network](../agents/configuring-agents.md#network) setting.
`none` blocks everything, and `private` blocks services on the host's `127.0.0.1`.

## tmux shows no sessions

SlopWorld uses its own tmux server. Run `tmux -L slopworld list-sessions`; see [Attaching to
tmux](../terminals/terminal.md).

## Agents use too much CPU

Set **Resource limits > CPU (% of one core)** in the agent's editor and restart it. 200
means two cores. In a [sidecar](../installation/sidecar.md#settings), `SLOPD_CPUS` limits
all agents together.

<a id="cpu-usage"></a>

## Config validation errors {#configuration-errors-after-updating}

The daemon's log names the setting that is wrong. [Settings file](../reference/config.md)
lists the valid ones, and [Paths and files](../reference/paths.md) says which file holds
what.
