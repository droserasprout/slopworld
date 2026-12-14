# Linux sidecar architecture boundary

Clients talk to a Linux container running the daemon, tmux, and agent sandboxes.
The worker depends on Linux Bubblewrap/pasta. Images support amd64/arm64.

`docker/` owns the container: `Dockerfile` (build context: the repository root),
`compose.yaml` (security flags, mounts, limits, port), `seccomp.json`, and the
image's `entrypoint.sh` and `doctor.sh`. Users run
Docker Compose. `.dockerignore` at the root lists the build inputs.

The image builds the web client in a node stage and embeds it into the release
`slopd` (`SLOPWORLD_DIST`), so the container serves the client on its port.
`.github/workflows/image.yml` publishes `ghcr.io/<owner>/slopworld` with the release
version and `latest` tags; `compose.yaml` pulls it unless the user builds.

The entrypoint starts as root only to apply `PUID`/`PGID` to the `slop` account
(re-owning only image-created home directories that are not mount points, one by
one, never through a symlink) and refuse a mounted container engine socket. That
guard matches engine socket names in `/proc/self/mountinfo`, so it is best effort: a
renamed socket or a reachable TCP engine endpoint is not caught. SSH agent sockets
stay allowed. The state binds use `create_host_path: false`, so Docker never creates them as root. It then drops
every capability with `setpriv` and re-executes itself as `slop`. Unprivileged, it
seeds `config.toml` (`bind = 0.0.0.0:$SLOPD_PORT`, random token) when missing,
rejects a config for another port or a loopback bind, and runs `slopd-doctor` before `slopd`: a
host without nested Bubblewrap/pasta fails at start, not at the first agent.
Shells and health checks must explicitly select `slop`, since Docker's container
user is root. The image `ENV` therefore never points `HOME`, `PATH` or the XDG
directories into slop's writable home: root would then run agent-writable files.
The unprivileged entrypoint exports them for the daemon (XDG only when unset), and
`docker/healthcheck.sh` uses `setpriv --reset-env`, passing only the `SLOPD_*` and
XDG variables that locate the endpoint. It runs `slopctl status --check`, which
requests only `/api/health` with timeouts under the `HEALTHCHECK --timeout` and exits
non-zero unless the daemon answers; keep the two in step.

The daemon binds `0.0.0.0` inside the container; the published `127.0.0.1:7718`
limits only the host side. Other containers on the network reach the unauthenticated
surface (the bundle, `/pair` and `/pair/exchange`, where wrong guesses can withdraw
outstanding codes).

Mount safety is documentation, not code: compose.yaml comments and the
[sidecar guide](../docs/src/installation/sidecar.md) say to mount workspaces at
their host paths and never `/`, the whole home, the state directories or a Docker
socket. The default state mounts are the host paths `shared/application_paths.rs`
resolves for sidecar mode, so `slopctl --sidecar` finds the token. Container
replacement ends tmux processes while persistent private state remains.

`compose.yaml` sets `init: true`: slopd is not PID 1 and never reaps processes it did
not spawn. The init reaps orphans (the inline tmux server's exits, host-shell
background jobs, detached `git gc`) and delivers SIGTERM before slopd installs its
handlers. Running the image without that init leaks zombies against `pids_limit`.

`SLOPD_RUNTIME=sidecar` disables desktop opening, daemon audio playback, and
per-session limits (the container is the budget). Clipboard operations belong to
the client. Browser clients still play the OST and radio locally through the relay.
`slopctl --sidecar logs` reads `docker logs` of `SLOPD_CONTAINER` (default `slopd`).
