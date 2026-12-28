# Build from source

For packages see [Linux installation](../installation/linux.md); for a container,
[Sidecar mode](../installation/sidecar.md).

## Prerequisites

- Rust through rustup, as pinned in `rust-toolchain.toml`.
- A C compiler, libc headers and `make` (Debian/Ubuntu: `build-essential`).
- `lld`, used by the daemon on x86_64 Linux.
- pkg-config, ALSA and D-Bus headers. Debian/Ubuntu: `pkg-config libasound2-dev libdbus-1-dev`;
  Fedora: `pkgconf-pkg-config alsa-lib-devel dbus-devel`; Arch: `pkgconf alsa-lib dbus`.
- Node.js and npm.
- `protoc` 36.1; if your distribution lacks it, put the `bin` of the
  [v36.1 release](https://github.com/protocolbuffers/protobuf/releases/tag/v36.1) on `PATH`.
- just 1.58+ (`cargo install just --locked` works).
- Python 3.12+ and uv.
- tmux 3.7+ (CI and the sidecar use Debian Forky's).
- Fontconfig (`libfontconfig.so.1`) and at least one font, for terminal font fallback.
- For the book and releases, the pinned [mdBook setup](contributing.md#documentation).

## Build and install

Install the [runtime dependencies](../installation/linux.md#requirements) first.
Then build and install the daemon, with the browser client inside, the CLI and the
systemd user service:

```sh
git clone https://github.com/droserasprout/slopworld.git
cd slopworld
just tools-check-requirements
just client-install
just BUILD=release install
```

The service is now running: [open the client](../installation/linux.md#open-the-client). Before
you switch to packages, run `just uninstall`, because files installed from source take
precedence over them.

| Command | Builds |
| --- | --- |
| `just build` or `just daemon-build` | Daemon and CLI |
| `just client-build` | Client bundle in `web/dist` |
| `just client-bundle DIR` | Client bundle in an emptied `DIR`, for `SLOPWORLD_DIST` |
| `just client-tauri` | Desktop app binary and Tauri's deb and rpm bundles |
| `just client-package` | Desktop app packages in `dist/client` (run on Debian 13) |
| `just docker-image` | Sidecar image `slopworld:local` (`CONTAINER`, default `podman`) |

The block above installs a Release build. Without `BUILD=release`, recipes build Debug,
and a Debug `slopd` serves `web/dist` from disk: run `just client-build` first, or the
page is a 404. Release `slopd` embeds `SLOPWORLD_DIST` (failing without its
`index.html`), else `web/dist` with a staleness warning. `just BUILD=release install`
embeds a fresh bundle from `target/release/web` unless `SLOPWORLD_DIST` is set. Run
`just client-install` once before any client build.

`just clean` removes build and coverage output.

## Checks

| Command | Purpose |
| --- | --- |
| `just format` | Format Rust, Python and TypeScript, desktop shell included. |
| `just lint` | Clippy, Ruff, strict mypy, and client checks (Biome, ESLint, Knip). |
| `just test` | Unit tests, benchmark helpers included. Needs `tmux`. |
| `just ci` | CI unit checks, with Rust coverage and generated-file validation. |

Aggregate `lint` and `test` skip the desktop shell. Per component, `just RECIPE`:

| Scope | Format | Lint | Test |
| --- | --- | --- | --- |
| Daemon | `daemon-format` | `daemon-lint` | `daemon-test` |
| Client | `client-format` | `client-lint` | `client-test` |
| Desktop shell | `desktop-format` | `desktop-lint` | `desktop-test` |
| Python tools and container entrypoint | `tools-format` | `tools-lint` | `tools-test` |

Trailing arguments go to the test runner; run a filtered test alone:
`just tools-test tools/recipes -k failure`. Recipes without arguments combine:
`just format lint`. For the book, see [Contributing](contributing.md#documentation).

### Coverage

`just ci` and the coverage recipes need `cargo install cargo-llvm-cov --locked`. It
uses the pinned toolchain's `llvm-tools-preview`; with a system Rust, set `LLVM_COV`
and `LLVM_PROFDATA`. `just coverage` writes reports to `coverage/`; `tools-coverage`
and `daemon-coverage` cover one component; `just coverage-summary` summarizes them.
Daemon coverage clears workspace artifacts and profile data, not compiled dependencies.

<a id="dependency-maintenance"></a>
<a id="benchmarks"></a>
<a id="more-workflows"></a>
<a id="rolling-github-release"></a>
<a id="requirements"></a>
<a id="build-packages"></a>
<a id="package-contents-and-versions"></a>
<a id="publish"></a>
<a id="debian-packages"></a>

## Related guides

- [Packaging and releases](releases.md): [Arch](releases.md#arch-packages),
  [Debian/Ubuntu](releases.md#debian-packages) and [Fedora](releases.md#fedora-packages) packages.
