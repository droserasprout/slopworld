# Troubleshooting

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

## The browser cannot pair

Pairing codes last five minutes and work once; run `slopctl web pair` again for a
new one. Browsers pair only through a loopback address, such as
`http://127.0.0.1:7717`, or through the HTTPS address set in `SLOPD_WEB_URL`. A
browser on another machine that opens the daemon's LAN address over plain HTTP is
refused. Use an SSH tunnel or an HTTPS proxy, as
[Browser access](../installation/linux.md#browser-access) describes.

## An agent cannot reach the network

After a host network change such as a VPN toggle, private-mode connections may
hang. Restart the agent from the sidebar to recreate its private network while
preserving state. SlopWorld does not automatically restart agents to repair this.

`network = "none"` intentionally prevents connectivity. See
[Network and DNS](../sandbox/sandbox-presets.md#network) for other modes.

## An agent starts but exits immediately

Use `slopctl logs` and `slopctl sandbox inspect NAME` to inspect the failed
launch. Check whether the selected command is installed and available, including
commands from removed presets. Missing preset host paths are skipped rather than
being a launch error by themselves. See [Sandbox presets](../sandbox/sandbox-presets.md).

## tmux says "no sessions" but agents are running

Use the SlopWorld server's socket, as described in
[Attaching to tmux](../terminals/terminal.md). Sidecar tmux runs inside its container.

## Settings changes have no effect

See [Applying changes](../customization/settings.md#applying-changes) for Save and restart requirements.

## CPU usage

See the [Security model](../sandbox/security.md) for sandbox limits.

## Configuration validation errors {#configuration-errors-after-updating}

Inspect daemon logs and correct the fields named in the error. Machine settings
belong in `config.toml`; workspace records use the locations in
[Paths and files](../reference/paths.md). Usage polling uses `[daemon.usage_items.*]` rows;
see [Usage polling](../agents/usage-and-summaries.md#usage-polling).
