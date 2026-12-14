# Troubleshooting

Start with `slopctl doctor` on the machine you use `slopctl` from. It checks the
daemon's sandbox tools, tmux, systemd, lingering, transport and each template's
command and profile login, and prints the fix for each problem; see
[Host check](../reference/slopctl.md#doctor).

## The daemon is running but the client shows no connection

Run `slopctl status` and inspect daemon logs with `slopctl logs`.
Check the host or container that actually runs the daemon. For a daemon managed
by systemd, run these commands on its machine:

```sh
ss -tlnp | rg 7717
journalctl --user -u slopd -n 30 --no-pager
```

If no listener appears, check `[daemon].bind` in the configuration and logs for
startup failures. Service active status alone does not mean the listener is ready.
If the endpoint descriptor is missing or stale, restarting the daemon recreates it.
See [Sidecar mode](../installation/sidecar.md) for container lifecycle.

## The daemon stops when I log out

The daemon and its agents run under your systemd user manager, which stops seconds
after your last login session ends. Enable lingering with
`sudo loginctl enable-linger "$USER"` so it keeps running and starts at boot; see
[Start the daemon](../installation/linux.md#start-the-daemon).

## The browser cannot pair

Pairing codes last five minutes and work once; run `slopctl web pair` again for a
new one. A paired browser left unused for 15 to 30 days, or revoked, needs a new code too:
the client asks for it over the workspace and keeps open panes and drafts. Safari can also
clear the browser's pairing key after a week without a visit, and the prompt says so. Pairing over a LAN address with plain HTTP is refused; use an SSH tunnel or
HTTPS proxy as in [Browser access](../installation/linux.md#browser-access).

## An agent cannot reach the network

After a host network change such as a VPN toggle, private-mode connections may
hang. Restart the agent from the sidebar to recreate its private network while
preserving state. SlopWorld does not automatically restart agents to repair this.

`network = "none"` intentionally prevents connectivity. See
[Network and DNS](../sandbox/sandbox-presets.md#network) for other modes.

## The agent command is not found

A start refuses an agent or worker whose command, such as `claude` or `codex`, is
not on the daemon's `PATH`. The error names the command and the directories
searched. The daemon looks only in its own environment, not in your login shell's.

- Packaged installs search `~/.local/bin` and `~/bin` first, then the systemd user
  manager's `PATH`. For a CLI in another directory, add that directory as in
  [Start the daemon](../installation/linux.md#start-the-daemon).
- Source installs search the install's `BIN` first, then the same manager `PATH`.
- In [sidecar mode](../installation/sidecar.md), install the CLI inside the container.

`systemctl --user show-environment` shows the user manager's `PATH`. Restart the
daemon after changing it.

## An agent starts but exits immediately

Use `slopctl logs` and `slopctl sandbox inspect NAME` to inspect the failed
launch. A command present on the host can still be missing inside the sandbox when
no preset mounts its directory, including commands from removed presets. Missing preset host paths are skipped rather than
being a launch error by themselves. See [Sandbox presets](../sandbox/sandbox-presets.md).

## tmux says "no sessions" but agents are running

Use the SlopWorld server's socket, as described in
[Attaching to tmux](../terminals/terminal.md). Sidecar tmux runs inside its container.

## Settings changes have no effect

See [Applying changes](../customization/settings.md#applying-changes) for Save and restart requirements.

## CPU usage

To cap a busy agent, open its editor and set **Resource limits > CPU (% of one
core)**: 100 is one whole core, 200 two. Restart the agent to apply it. In sidecar
mode, `SLOPD_CPUS` caps the whole container instead; see
[Sidecar mode](../installation/sidecar.md). The daemon itself runs at a higher CPU
weight than agents, so it stays responsive while they build.

## Configuration validation errors {#configuration-errors-after-updating}

Inspect daemon logs and correct the fields named in the error. Machine settings
belong in `config.toml`; workspace records use the locations in
[Paths and files](../reference/paths.md). Usage polling uses `[daemon.usage_items.*]` rows;
see [Usage polling](../agents/usage.md#usage-polling).
