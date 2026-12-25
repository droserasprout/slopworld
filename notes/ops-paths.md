# Runtime paths

The [paths reference](../docs/src/reference/paths.md) lists locations, overrides,
permissions and the private tmux socket.

`shared/application_paths.rs` resolves the config, data and cache roots for the daemon and
the CLI. It expands home-relative overrides before any consumer sees them. The read-only
`paths` commands expose it to recipes, which need no daemon or Docker for it. In sidecar
mode it derives the host's config and data paths, which `docker/compose.yaml` mounts at
fixed places in the container.

`paths.rs` supplies the daemon's test overrides and compares paths canonically even when
their last parts do not exist. The sandbox guards use that comparison, so an existing
symlink alias of a protected path fails closed.

Settings, catalogs and endpoint discovery follow the config root. Private session state and
jukebox likes follow the data root. Clients use the `local` endpoint unless an explicit
override names another. [Sandbox isolation](sandbox-isolation.md#private-state) covers
private identity and cleanup.
