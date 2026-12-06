# Runtime paths

The [paths reference](../docs/src/reference/paths.md) owns locations, overrides,
permissions, and the private tmux socket name.

`shared/application_paths.rs` resolves independent application config/data/cache
roots for the daemon and CLI. Home-relative overrides expand in the
resolver before any consumer receives them. Sidecar mode derives host config and
daemon data paths below those roots, which `docker/compose.yaml` mounts at fixed
container targets. Read-only
`paths` commands expose the resolver to recipes without requiring a daemon or Docker.
`paths.rs` supplies daemon test overrides and canonical comparison of paths with
missing suffixes; sandbox guards reuse that comparison so existing symlink aliases
fail closed.

Settings, catalogs, and endpoint discovery follow the config root. Clients default to
`local` unless an endpoint override is supplied. Private session state and jukebox
likes follow the data root. Explicit endpoint overrides take precedence.

Behavior owners are [session state](daemon-session-state.md) for recovered activity
and [sandbox isolation](sandbox-isolation.md) for private identity, launch plans, and
cleanup.
