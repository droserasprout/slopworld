# Environment variables

Set variables before starting the process that reads them. For a systemd-managed
daemon, set them in the service environment and restart it.

Defaults below apply without `--sidecar` unless noted. `<CONFIG>`, `<DATA>`, and `<CACHE>`
are the application roots described in [Paths and files](paths.md). Command-line
options take precedence where available. Build recipe settings belong to
[Build from source](../development/build.md).

| Variable | Read by | Default | Effect |
| --- | --- | --- | --- |
| `OPENROUTER_API_KEY` | Daemon | None | Key for prompt summaries and OpenRouter balance polling when no key file is configured. |
| `SLOPCAR_CONTAINER` | `slopcar`, `slopctl --sidecar logs` | `slopcar` | Sidecar container name. |
| `SLOPCAR_CPUS` | `slopcar` | `4` | Container CPU limit. |
| `SLOPCAR_IMAGE` | `slopcar` | `ghcr.io/droserasprout/slopcar:<launcher version>` | Container image to build or run; start/doctor pull it only when absent. |
| `SLOPCAR_MEMORY` | `slopcar` | `8g` | Container memory limit. |
| `SLOPCAR_PIDS_LIMIT` | `slopcar` | `4096` | Container process limit. |
| `SLOPCAR_PORT` | `slopcar` | `7718` | Loopback host port and initial daemon bind port. |
| `SLOPD_CACHE` | Daemon, CLI | XDG cache directory | Application cache root.[^paths] |
| `SLOPD_CONFIG_ROOT` | Daemon, CLI | XDG config directory | Configuration root for settings, catalogs, and endpoint discovery.[^paths] |
| `SLOPD_CREDITS_URL` | Daemon | `https://openrouter.ai/api/v1/credits` | OpenRouter balance endpoint. |
| `SLOPD_DATA` | Daemon, CLI | XDG data directory | Data root for workspace state, and jukebox likes.[^paths] |
| `SLOPD_ENDPOINT` | Daemon, `slopctl` | `<CONFIG>/endpoints/local.toml` | Explicit descriptor path; clients default to `endpoints/local.toml`.[^connection] |
| `SLOPD_LOG` | Daemon | `slopd=info` | Tracing filter; use `slopd=debug` for more detail. |
| `SLOPD_OPENAI_USAGE_URL` | Daemon | `https://chatgpt.com/backend-api/wham/usage` | OpenAI usage endpoint. |
| `SLOPD_TITLE_URL` | Daemon | `https://openrouter.ai/api/v1/chat/completions` | Prompt summary endpoint. |
| `SLOPD_TMUX_SOCKET` | Daemon | `slopworld` | Private tmux socket name. |
| `SLOPD_TOKEN` | `slopctl` | Descriptor token | Root or scoped token paired with `SLOPD_URL`.[^connection] |
| `SLOPD_URL` | `slopctl` | Descriptor URL | Daemon URL override; requires `SLOPD_TOKEN`.[^connection] |
| `SLOPD_USAGE_URL` | Daemon | `https://api.anthropic.com/api/oauth/usage` | Anthropic usage endpoint. |
| `SLOPWORLD_DAEMON_UNIT` | `slopctl logs` | `slopd.service` | Systemd user unit to read. |
| `SLOPWORLD_DEBUG` | Daemon | Disabled | Enables performance and terminal-latency instrumentation with `1` or `true` (case-insensitive). |
| `SLOPWORLD_PROJECT` | Session commands | Set by daemon | Project name supplied to agent and host-shell processes; the default for `slopctl --project` options. |
| `SLOPWORLD_SESSION` | `slopctl` | `host` | Caller identity; supplied by the daemon to agent and host-shell processes. |
| `SLOPWORLD_TASK_ID` | `slopctl` | Set for workers | Task ID used when a task command omits it. |

[^paths]: Use absolute paths and the same roots for processes sharing an installation.
    Host `slopcar` also reads these roots and derives its paths beneath them;
    container paths stay fixed.
    See [Sidecar mode](../installation/sidecar.md).

[^connection]: The daemon publishes the local descriptor; `slopctl endpoint add` stores
    named endpoints without changing the default `local` endpoint. `--endpoint NAME` overrides environment
    connection settings for one client invocation. Otherwise, `SLOPD_URL` and
    `SLOPD_TOKEN` override the CLI connection together; they do not configure the
    daemon listener. Workers receive a scoped URL/token pair automatically.
    See [Agent collaboration](../agents/agent-collaboration.md).

`XDG_CONFIG_HOME`, `XDG_DATA_HOME`, and `XDG_CACHE_HOME` supply directory defaults.
The daemon's `PATH` determines which tools it can find. Desktop and audio
integrations use the host session environment, including `DISPLAY`,
`WAYLAND_DISPLAY`, `XDG_RUNTIME_DIR`, `DBUS_SESSION_BUS_ADDRESS`, and `PULSE_SERVER`.

Sandboxed agents start with a cleared environment. The daemon supplies terminal
settings and the configured agent `SHELL`. See [Sandbox environment](../sandbox/sandbox-presets.md#environment)
for forwarding variables with preset `env` and setting values with `setenv`.
