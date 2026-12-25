# Sidecar mode

> [!WARNING]
> Sidecar mode is barely tested and limited. Prefer a
> [remote connection](linux.md#remote-connection).

The sidecar is the daemon in a Docker container, with tmux and the agent sandboxes inside
it. Use it when you cannot or do not want to install the packages on the host.

Compared to an installed daemon, it cannot open files in desktop applications, play audio on
the host or limit resources per agent. Audio still plays in the browser; see
[Jukebox](../customization/jukebox.md).

## Requirements

- Docker with Compose v2 that you can use without `sudo`, on amd64 or arm64.
- A kernel that allows nested user namespaces and has `/dev/net/tun`. The container refuses
  to start without them.

## Start the sidecar

1. Get the [`docker/`](https://github.com/droserasprout/slopworld/tree/main/docker)
   directory, by copying it or by cloning the repository.

2. Create the state directories. Compose does not start without them, because Docker would
   otherwise create them as root:

   ```sh
   mkdir -p ~/.config/slopworld/sidecar ~/.local/share/slopworld/sidecar/daemon
   cd docker
   cp .env.example .env
   ```

3. In `.env`, set `PUID` and `PGID` to the output of `id -u` and `id -g`.

4. In `compose.yaml`, mount each project your agents may use, at the same path as on the
   host.

5. Build an image with [your agent CLIs](#agent-clis).

6. Start it:

   ```sh
   docker compose up -d
   ```

7. Open `http://127.0.0.1:7718` and pair your browser with the code from
   `slopctl --sidecar web pair`. Without `slopctl` on the host, use
   `docker compose exec -u slop slopd slopctl web pair`.

Never mount `/`, your home, the sidecar's own config and data directories, or a container
engine's socket. Any of them gives agents control of the host. The container refuses to
start with a Docker, Podman, containerd or CRI-O socket under its usual name.

### Agent CLIs

The published image has no agent CLIs. Make your own image that starts with
`FROM ghcr.io/droserasprout/slopworld` and installs them. Then set `image:` in
`compose.yaml` to its name and `SLOPD_PULL_POLICY=never` in `.env`. A CLI you install in a
running container disappears when the container is recreated.

### Your CLI settings

To bring your Codex or Claude Code settings, skills and MCP servers along, mount
`$HOME/.codex`, `$HOME/.claude` and `$HOME/.claude.json` read-only under `/home/slop/`, with
the same names. Then choose **Import from this computer** when you create an agent's
[profile](../sandbox/sandbox-presets.md#agent-configuration). Logins are not imported, so
log in once in an agent's terminal.

## Lifecycle

```sh
docker compose logs -f        # or: slopctl --sidecar logs
docker compose exec -u slop slopd bash
```

Restarting, stopping or recreating the container ends every agent and shell in it. Files
stay. See [Session lifecycle](../agents/session-lifecycle.md). After you change mounts,
limits or the image, run `docker compose up -d` again.

## Settings

These go in `.env`:

| Variable | Meaning |
| --- | --- |
| `SLOPD_VERSION` | Image version to pull. The default is `latest`. |
| `SLOPD_PULL_POLICY` | By default Compose pulls the published image. `never` uses your local image, and `build` builds your checkout. |
| `SLOPD_PORT` | Port on the host, 7718 by default. The first start writes it to `config.toml`, so changing it later needs a fresh config directory. |
| `SLOPD_MEMORY`, `SLOPD_CPUS`, `SLOPD_PIDS_LIMIT` | Limits that all agents share. |

`slopctl --sidecar` finds the daemon through `<CONFIG>/sidecar/endpoints/local.toml`. If you
move the mounts, set `SLOPD_ENDPOINT` to the new file. Host paths and mount targets are
listed in [Paths and files](../reference/paths.md#sidecar-host-storage).

If you start the image with plain `docker run`, add `--init`. Otherwise finished processes
pile up against the process limit.

## Update

`docker compose up -d` pulls the version in `SLOPD_VERSION` and recreates the container if
the image changed. Update `slopctl` and the desktop app on the host to the same version.

If you use your own image, rebuild it first, in the Dockerfile's directory and with your
tag:

```sh
docker build --pull -t my-slopworld .
docker compose up -d
```

If you build from a checkout (`SLOPD_PULL_POLICY=build`), run `git pull` and then
`docker compose build --pull && docker compose up -d`.

## Security

- The container starts as root only to apply `PUID` and `PGID`, then drops every capability.
- To let sandboxes run inside it, `compose.yaml` loosens Docker's own confinement: a custom
  `seccomp.json`, unconfined `/proc` and `/sys`, and `/dev/net/tun`.
- Open shells in the container as `slop`. A root shell uses root's home and `PATH`, which
  agents cannot touch, and does not see `slop`'s configuration.
- The daemon listens on all of the container's addresses. Keep its Compose network private:
  anything on it can reach the pairing page. Everything else needs a token.
