# Troubleshooting

Start with [`slopctl doctor`](../reference/slopctl.md#doctor): it checks the host
and prints a fix for each problem.

## Client cannot connect

Run `slopctl status` and `slopctl logs` where the daemon runs. Under systemd:

```sh
ss -tlnp | rg 7717
journalctl --user -u slopd -n 30 --no-pager
```

An active service may not be listening yet. With no listener, check `[daemon].bind`
and the logs. A restart recreates a missing or stale endpoint file.

## Daemon stops at logout

Run `sudo loginctl enable-linger "$USER"` so your systemd user manager outlives your
last session and starts at boot ([Start the daemon](../installation/linux.md#start-the-daemon)).

## Browser cannot pair

Codes last five minutes and work once; run `slopctl web pair` again. Revoked
browsers, or ones unused for 15 to 30 days, ask for a new code in place. Safari may
drop the key after a week away. Plain HTTP to a LAN address is refused: use an SSH
tunnel or HTTPS proxy ([Browser access](../installation/linux.md#browser-access)).

## Agent has no network

After a host network change (VPN toggle), restart the agent to recreate its
private network; state is kept. `network = "none"` blocks it by design
([Network and DNS](../sandbox/sandbox-presets.md#network)).

## The agent command is not found

The error names the command and the `PATH` searched: the daemon's plus preset
overrides, relative to the project directory.

- Packaged installs: `~/.local/bin`, `~/bin`, then the systemd user manager's `PATH`
  (`systemctl --user show-environment`). To add a directory see
  [Start the daemon](../installation/linux.md#start-the-daemon); restart the daemon after.
- Source installs: the install's `BIN`, then the manager's `PATH`.
- Sidecar: install the CLI [in your image](../installation/sidecar.md#agent-clis).

## Agent exits at start

Check `slopctl logs` and `slopctl sandbox inspect NAME`. A host command is missing
in the sandbox when no [preset](../sandbox/sandbox-presets.md) mounts its directory;
missing preset host paths are skipped, not errors.

## tmux shows no sessions

Use `tmux -L slopworld` ([Attaching to tmux](../terminals/terminal.md)); sidecar
tmux runs in the container.

## CPU usage

Set **Resource limits > CPU (% of one core)** in the agent's editor (200 is two
cores) and restart it. `SLOPD_CPUS` caps a [sidecar](../installation/sidecar.md).

## Config validation errors {#configuration-errors-after-updating}

The daemon log names the fields. See [Paths and files](../reference/paths.md) for
what goes where; usage polling rows are `[daemon.usage_items.*]` ([Usage polling](../agents/usage.md#usage-polling)).
