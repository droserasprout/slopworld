# Agent credentials and permissions

`slopd/src/credentials.rs` owns bearer identity and shared revocation state.
`session/caps.rs` authorizes each action against the caller's current `AgentPermissions`,
whose scopes `config/permissions.rs` defines. [Agent
collaboration](../docs/src/agents/agent-collaboration.md) documents the permissions.

## Who may act on what

- The root credential has administrative authority. An agent credential grants access to the
  agent itself, and its permissions decide the rest. No other flag or manual grant can
  authorize another target.
- The SlopWorld control switch (`config/switches.rs` `CONTROL`) gives an agent's own
  credential administrative authority. `Config::controls` decides it from the current switch,
  never for a worker, and `SessionRuntime::administers` asks it at each admission. The agent
  stays its own principal, so its changes keep its name. Read permissions through
  `acting_permissions`, not from the saved session, or the switch is missed.
- `Cap::may_create` means the user. Use it only for what stays the user's, for the `host`
  identity and for the WebSocket's client-only events; use `administers` for the rest.
  `user_routes` and `user_io_routes` in `api/router.rs` refuse agents by group.
  `flows/access.rs` refuses them approval, and `Configuration::keeping_root_token` a token
  change.
- "Own workers" compares stable parent identity. "Project" adds the agents of the caller's
  accepted project, never the terminal headers. "All" adds every other agent. Host terminals
  are excluded.
- Deletion excludes the caller itself.
- A worktree or flow action resolves the project it names within the caller's scope and
  rechecks both before it commits. Landing takes the narrower of `worktrees` and `land`.
  Registering an external checkout is administrative.
- A spawn takes the `spawn` scope. The checkout it creates needs `worktrees` to reach that
  project too.

`AgentPermissions::default` is what a new agent gets. A record or request that states some
permissions takes the missing ones from `AgentPermissions::unstated`, so an omission, or a
client that does not know a field, never grants. The client's editor mirrors both in
`views/agents/agentPermissions.ts` and always states every permission.
`AgentPermissions::upgrade_record` reads saved agents, templates and tmux snapshots with
older permission fields, and the next write drops those.

A policy change applies at the next admission or protected stream publication, without
restarting the agent. An effect that was already admitted keeps its operation guards and
completes.

## Rechecking the root credential

Token rotation must stop work that the old token started but that was not yet admitted. It
counts as a new generation even if a later rotation restores the same token.

- Root HTTP mutations drain their upload before they take the session boundary, then recheck
  the credential generation, and an agent's switch, inside it. An agent's administrative
  request carries the generation it was admitted under, so a rotation ends it too. Accepted owned work keeps the boundary to completion.
- Removing flow runs takes no boundary, so its handler rechecks the credential after the
  upload.
- Root snapshots keep their independent read path.
- A WebSocket keeps its credential generation for life. Command admission rechecks it under
  the session or terminal guard, and publication rechecks it after waiting for the writer.
  Revocation interrupts snapshots and commands that still wait for admission.

## Storage

Credentials live in `credentials.toml`, which is private and never mounted into a sandbox.
They never enter saved agent records or tmux snapshots. Launch, adoption, stop, exit and
identity invalidation own a credential's lifetime.

`ConfigAuthority` changes a copy under a separate persist gate, writes it on a blocking
thread and swaps it in, so a slow disk cannot stall authentication. A new token works only
once it is persisted. Revocation flags are shared with the copy, so a revocation applies at
once, including to credentials that were already resolved.

The CLI refuses HTTP redirects, so a bearer header cannot reach another endpoint.
