# Sidecar mode

> [!WARNING]
> Sidecar mode is barely tested and limited. Prefer a
> [remote connection](linux.md#remote-connection).

A sidecar runs `slopd`, tmux and agent sandboxes in a Docker container on a loopback
port. It lacks desktop file opening, daemon audio and per-session resource limits; **This device** still plays audio in the browser
([Jukebox](../customization/jukebox.md)).

## Requirements

Docker with Compose v2, usable without sudo, on amd64 or arm64. The kernel must allow
nested user namespaces (Bubblewrap) and `/dev/net/tun` (pasta); the container refuses
to start without them. The host needs no SlopWorld package.

## Start the sidecar

In a copy of [`docker/`](https://github.com/droserasprout/slopworld/tree/main/docker)
or a checkout, create the state directories (Compose refuses to start without them,
so Docker never creates them as root):

```sh
mkdir -p ~/.config/slopworld/sidecar ~/.local/share/slopworld/sidecar/daemon
cd docker
cp .env.example .env
```

Set `PUID` and `PGID` in `.env` to `id -u` and `id -g`. In `compose.yaml`:

- Mount each project agents may use at its host path.
- To import your Codex or Claude Code settings, skills and MCP servers, mount
  `$HOME/.codex`, `$HOME/.claude` and `$HOME/.claude.json` read-only at the same names
  under `/home/slop/`, then choose **Import from this computer** when you create an
  agent's [profile](../sandbox/sandbox-presets.md#agent-configuration). Logins are never
  imported: log in once in an agent's terminal.

Never mount `/`, your home, the sidecar's config or data directories, or a container
engine socket: agents would own the host. The container refuses Docker, Podman,
containerd and CRI-O sockets by name.

<a id="agent-clis"></a>

The published image contains no agent CLIs, and mounting their configuration does not add
them. To run agents, build an image `FROM ghcr.io/droserasprout/slopworld` that installs
yours, point `image:` in `compose.yaml` at it, and set `SLOPD_PULL_POLICY=never` in
`.env`. A CLI installed in a running container is lost when the container is recreated.

Then start it:

```sh
docker compose up -d
```

The first start writes `config.toml` with a random token. `SLOPD_PULL_POLICY` decides
where the image comes from: by default Compose pulls `ghcr.io/droserasprout/slopworld` at
`SLOPD_VERSION` (default `latest`), `never` uses your local image, and `build` builds your
checkout.

## Connect from the host

Open `http://127.0.0.1:7718` and pair once with `slopctl --sidecar web pair`, or
without host `slopctl`, `docker compose exec -u slop slopd slopctl web pair`.
`slopctl --sidecar` reads `<CONFIG>/sidecar/endpoints/local.toml`; after moving the
mounts, set `SLOPD_ENDPOINT` to the new file.

## Lifecycle

```sh
docker compose logs -f        # or: slopctl --sidecar logs
docker compose exec -u slop slopd bash
```

`docker compose restart`, `down` and recreation end all agents, shells and tmux, not
files ([Session lifecycle](../agents/session-lifecycle.md)). Rerun `docker compose up -d`
after changing mounts, limits or the image.

`.env` also sets:

- `SLOPD_PORT`, default 7718: the published port and, at first config creation,
  the bind port. Changing it later needs a fresh config
  directory.
- `SLOPD_MEMORY`, `SLOPD_CPUS`, `SLOPD_PIDS_LIMIT`: the budget all agents share.
  `init: true` reaps leftover processes against the PID limit; a bare `docker run`
  needs `--init`.

## Update

`docker compose up -d` pulls `SLOPD_VERSION` (`pull_policy: always`) and, if the image
moved, recreates the container. Update host `slopctl` and the desktop app to match.
For an extended image:

```sh
docker build --pull -t my-slopworld .   # in your Dockerfile's directory, with your tag
docker compose up -d
```

With `SLOPD_PULL_POLICY=build`: `git pull`, then
`docker compose build --pull && docker compose up -d`.

## Security

- The container starts as root only to apply `PUID`/`PGID`, then drops every
  capability. `seccomp.json`, unconfined `/proc` and `/sys`, and `/dev/net/tun` in
  `compose.yaml` let sandboxes nest.
- Shell in as `slop`; root shells use root's home and `PATH`, safe from agents but
  without slop's configuration.
- The daemon listens on all container addresses, so its Compose network, kept
  private, can reach the pairing page; other routes need a token.

Host layout and mount targets: [Paths and files](../reference/paths.md#sidecar-host-storage).
