# Linux sidecar architecture boundary

In sidecar mode, clients talk to a Linux container that runs the daemon, tmux and the
agents' sandboxes. Images support amd64 and arm64. Users run Docker Compose and read the
[sidecar guide](../docs/src/installation/sidecar.md).

`docker/` owns the container: `Dockerfile` (its context is the repository root),
`compose.yaml` (security flags, mounts, limits and port), `seccomp.json`, `entrypoint.sh`
and `doctor.sh`. The root `.dockerignore` lists the build inputs. A Node stage builds the
web client, which is embedded in the release `slopd` (`SLOPWORLD_DIST`).
`.github/workflows/image.yml` publishes the image.

## Entrypoint

The entrypoint starts as root for two things only: applying `PUID` and `PGID` to the `slop`
account, and refusing a mounted container engine socket. It changes the owner only of home
directories that the image created, one by one, never of a mount point or through a symlink.
It then drops every capability and runs itself again as `slop`.

The socket check matches engine socket names in `/proc/self/mountinfo`, so it is best
effort. It misses a renamed socket and an engine reachable over TCP. SSH agent sockets stay
allowed.

As `slop` it writes a `config.toml` when none exists. It rejects a config with another port
or a loopback bind. It then runs `slopd-doctor`, so a host that cannot nest Bubblewrap and
pasta fails at startup and not at the first agent.

**Trap: the container's default user is root.** Shells and health checks must select `slop`
explicitly. The image's `ENV` never points `HOME`, `PATH` or the XDG directories into slop's
writable home, because root would then run files that agents can write. The unprivileged
entrypoint exports them instead. `docker/healthcheck.sh` uses `setpriv --reset-env` and
passes only the variables that locate the endpoint.

The health check runs `slopctl status --check`, which requests only `/api/health` and exits
non-zero unless the daemon answers. Its timeouts must stay under the
`HEALTHCHECK --timeout`.

## Network and mounts

The daemon binds `0.0.0.0` in the container, and the published `127.0.0.1` port limits only
the host's side. Other containers on the network can reach the routes that need no login:
the bundle, `/pair` and `/pair/exchange`, where wrong guesses can withdraw outstanding
codes.

Mount safety is documentation, not code. `compose.yaml` and the guide say to mount
workspaces at their host paths, and never `/`, the whole home, the state directories or a
Docker socket. The state mounts use the host paths that sidecar mode
[resolves](ops-paths.md), so `slopctl --sidecar` finds the token. They set
`create_host_path: false`, so Docker never creates them as root.

## Processes and runtime

`compose.yaml` sets `init: true`, because slopd is not PID 1 and never reaps processes that
it did not start. The init reaps orphans and delivers SIGTERM before slopd installs its
handlers. Without it, zombies count against `pids_limit`. Replacing the container ends its
tmux sessions, and the private state persists.

`SLOPD_RUNTIME=sidecar` disables opening the desktop, audio playback by the daemon and
per-session limits, since the container is the budget. The clipboard belongs to the client,
and browsers still play the soundtrack and radio through the relay. `slopctl --sidecar logs`
reads `docker logs` of `SLOPD_CONTAINER`.
