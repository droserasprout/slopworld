# Troubleshooting

Start with `slopctl doctor` on the machine you use `slopctl` from. It checks the
daemon's sandbox tools, tmux, systemd, lingering, transport and each template's
command and profile login, and prints the fix for each problem; see
[Host check](../reference/slopctl.md#doctor).

## The daemon is running but the client shows no connection

Run `slopctl status` and `slopctl logs` against the host or container that runs
the daemon. For a daemon managed by systemd, run these on its machine:

```sh
ss -tlnp | rg 7717
journalctl --user -u slopd -n 30 --no-pager
```

An active service does not mean the listener is ready. If no listener appears,
check `[daemon].bind` in the configuration and the logs for startup failures. A
missing or stale endpoint descriptor is recreated when the daemon restarts.
See [Sidecar mode](../installation/sidecar.md) for container lifecycle.

## The daemon stops when I log out

The daemon and its agents run under your systemd user manager, which stops seconds
after your last login session ends. Enable lingering with
`sudo loginctl enable-linger "$USER"` so it keeps running and starts at boot; see
[Start the daemon](../installation/linux.md#start-the-daemon).

## The browser cannot pair

Pairing codes last five minutes and work once; run `slopctl web pair` again for a
new one. A browser that is revoked or left unused for 15 to 30 days needs a new code
too; the client asks for it over the workspace and keeps open panes and drafts.
Safari can clear the pairing key after a week without a visit; the prompt says so.
Pairing over a LAN address with plain HTTP is refused; use an SSH tunnel or HTTPS
proxy as in [Browser access](../installation/linux.md#browser-access).

## An agent cannot reach the network

After a host network change such as a VPN toggle, private-mode connections may
hang. SlopWorld does not repair this itself: restart the agent from the sidebar to
recreate its private network. Its state is kept.

`network = "none"` blocks the network by design. See
[Network and DNS](../sandbox/sandbox-presets.md#network) for other modes.

## The agent command is not found

A start checks the launch's `PATH` for an agent or worker command such as
`claude` or `codex`. The error names the command and the directories searched.
The sandbox starts with the daemon's environment and applies preset overrides.
Relative entries are based on the project's working directory.

- Packaged installs search `~/.local/bin` and `~/bin` first, then the systemd user
  manager's `PATH`. For a CLI in another directory, add that directory as in
  [Start the daemon](../installation/linux.md#start-the-daemon).
- Source installs search the install's `BIN` first, then the same manager `PATH`.
- In [sidecar mode](../installation/sidecar.md), install the CLI inside the container.

`systemctl --user show-environment` shows the user manager's `PATH`. Restart the
daemon after changing it.

## An agent starts but exits immediately

Inspect the failed launch with `slopctl logs` and `slopctl sandbox inspect NAME`.
A command present on the host is missing inside the sandbox when no preset mounts
its directory, for example after its preset was removed. A missing preset host path
is skipped, not a launch error. See [Sandbox presets](../sandbox/sandbox-presets.md).

## tmux says "no sessions" but agents are running

Bare `tmux` uses the default server. Pass `-L slopworld` as in
[Attaching to tmux](../terminals/terminal.md); sidecar tmux runs inside its container.

## Settings changes have no effect

See [Applying changes](../customization/settings.md#applying-changes) for what needs a save or a restart.

## CPU usage

To cap a busy agent, open its editor and set **Resource limits > CPU (% of one
core)**: 100 is one whole core, 200 two. Restart the agent to apply it. In sidecar
mode, `SLOPD_CPUS` caps the whole container instead; see
[Sidecar mode](../installation/sidecar.md). The daemon runs at a higher CPU weight
than agents, so it stays responsive while they build.

## Configuration validation errors {#configuration-errors-after-updating}

The error in the daemon logs names the fields to correct. Machine settings belong in
`config.toml`; workspace records live where [Paths and files](../reference/paths.md)
says. Usage polling rows are `[daemon.usage_items.*]`; see
[Usage polling](../agents/usage.md#usage-polling).
