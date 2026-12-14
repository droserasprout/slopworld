# Sidecar mode

> [!WARNING]
> Sidecar mode is not well tested and has many limitations. Consider a
> [remote connection](linux.md#remote-connection) instead.

A sidecar runs `slopd`, tmux, and the agent sandboxes in a Docker container. Clients
on the host connect to the sidecar over a loopback port.

Sidecar mode disables desktop file opening, daemon audio (radio and Spotify),
and per-session resource limits.
In the client, **This device** can play the soundtrack or relayed radio through
the browser. See the [Jukebox guide](../customization/jukebox.md).

## Requirements

- Docker with Compose v2, usable by your ordinary user (no sudo).
- A host kernel that allows nested user namespaces for Bubblewrap and `/dev/net/tun`
  for pasta. The container checks this every time it starts and refuses to start
  the daemon if the check fails.
- amd64 or arm64.

The host needs no SlopWorld package. Install `slopctl` if you want the CLI on the host.

## Start the sidecar

Everything lives in the repository's
[`docker/`](https://github.com/droserasprout/slopworld/tree/main/docker) directory:
`compose.yaml`, `.env.example`, `seccomp.json`, and the `Dockerfile`. Copy the
directory or use a checkout, then:

```sh
mkdir -p ~/.config/slopworld/sidecar ~/.local/share/slopworld/sidecar/daemon
cd docker
cp .env.example .env
```

Create the two state directories yourself, as shown: Compose refuses to start
without them rather than letting Docker create them owned by root.

Set `PUID` and `PGID` in `.env` to the output of `id -u` and `id -g`, so files the
daemon writes belong to you. Then edit `compose.yaml`:

- **Workspaces.** Add one volume per project that agents may access, mounted at
  the same absolute path it has on the host. The client and daemon exchange
  workspace paths, so they must match.
- **Agent logins.** Agents share their CLI configuration directory with the
  daemon's home. To share it with the host too, mount `$HOME/.codex` at
  `/home/slop/.codex` and `$HOME/.claude` at `/home/slop/.claude`; Claude also needs
  `$HOME/.claude.json` at `/home/slop/.claude.json`. To share only logins, mount
  `$HOME/.codex/auth.json` and `$HOME/.claude/.credentials.json` read-only at the
  matching paths instead. The file has commented examples.

Never mount `/`, your whole home folder, the sidecar's own config and data
directories, or a container engine socket. The container refuses to start when it
sees a Docker, Podman, containerd or CRI-O socket by name, because it would give
every agent control of the host.

Start it:

```sh
docker compose up -d
```

The first start creates `config.toml` with a random token in the config directory
and pulls `ghcr.io/droserasprout/slopworld`. `SLOPD_VERSION` in `.env` selects a release
tag; the default is `latest`. To build the image from your checkout instead, set
`SLOPD_PULL_POLICY=build` in `.env`.

Before running agents, extend the image with your Linux agent CLIs and their
dependencies: write a Dockerfile `FROM ghcr.io/droserasprout/slopworld`, install the
tools, point `image:` in `compose.yaml` at the result, and set
`SLOPD_PULL_POLICY=never` so Compose does not look for that image in a registry.
Tools installed this way survive container replacement.

## Connect from the host

Open `http://127.0.0.1:7718` in a browser for the web client. A browser pairs once
before it can connect. With `slopctl` on the host:

```sh
slopctl --sidecar status
slopctl --sidecar web pair
```

Without `slopctl` on the host, run `docker compose exec -u slop slopd slopctl web pair`.
Open the printed link, or enter the six-digit code in the client within five minutes.

`--sidecar` reads the endpoint the daemon writes to
`<CONFIG>/sidecar/endpoints/local.toml`, which is the config directory
`compose.yaml` mounts by default. If you move the mounts, set `SLOPD_ENDPOINT` to
the new `endpoints/local.toml`.

## Lifecycle

```sh
docker compose ps
docker compose logs -f        # or: slopctl --sidecar logs
docker compose restart
docker compose down
docker compose exec -u slop slopd bash
```

`restart`, `down`, and recreating the container end all running agent and
host-shell processes, including tmux. Configuration, private agent state, and
mounted project files remain on disk. See
[Session lifecycle](../agents/session-lifecycle.md) for autostart and conversation
resume. After changing mounts, limits, or the image, run `docker compose up -d`
again; Compose recreates the container.

The default port 7718 allows a local daemon on 7717 to run alongside the sidecar.
`SLOPD_PORT` in `.env` sets both the published loopback port and the daemon's bind
port when the config is first created. A different port later needs a fresh config
directory; the container refuses to start with a config for another port.

`SLOPD_MEMORY`, `SLOPD_CPUS`, and `SLOPD_PIDS_LIMIT` set the container budget that
all agents share.

`compose.yaml` sets `init: true`, so a small init process is PID 1 and the daemon
runs under it. It reaps processes left behind by host shells and Git, which
otherwise count against `SLOPD_PIDS_LIMIT` until the container stops. If you start
the image without Compose, pass `--init` to `docker run`.

## Update

```sh
docker compose pull
docker compose up -d
```

Compose recreates the container on the new image, which ends running agents as
described under [Lifecycle](#lifecycle). `compose.yaml` sets `pull_policy` to `always`, so
`docker compose up -d` alone also checks for a newer image of the tag in `SLOPD_VERSION`.
To move to a specific release, set `SLOPD_VERSION` to its tag and run
`docker compose up -d`. Update `slopctl` and the desktop app on the host to the same
release; see the [Changelog](../resources/changelog.md).

For an extended image, rebuild it on the new base, then recreate the container:

```sh
docker build --pull -t my-slopworld .   # in your Dockerfile's directory, with your tag
docker compose up -d
```

With `SLOPD_PULL_POLICY=build`, run `git pull` in your checkout and
`docker compose build --pull && docker compose up -d`.

## Security

The container starts as root only to apply `PUID`/`PGID` to its `slop` account,
then drops every capability before running the daemon. Nested sandboxes need the
seccomp profile in `seccomp.json`, unconfined `/proc` and `/sys` paths, and
`/dev/net/tun`; `compose.yaml` sets all three.

Run shells in the container as `slop` (`docker compose exec -u slop`). Root shells
use root's own home and `PATH`, so they never run files agents can change, but they
do not see slop's configuration.

Inside the container the daemon listens on all addresses, so other containers on its
Docker network can reach the pairing page; other routes still need a token. Keep the
sidecar on its own Compose network, as `compose.yaml` does. See
[Paths and files](../reference/paths.md#sidecar-host-storage) for host layout and the
fixed container mount targets.
