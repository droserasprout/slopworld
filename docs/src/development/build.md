# Build from source

Build and install SlopWorld from a source checkout, then run checks for your changes.
For prebuilt packages, see [Linux installation](../installation/linux.md).
To build and run the daemon in a container, follow the
[Sidecar mode](../installation/sidecar.md) guide.

## Prerequisites

Install these tools before building:

| Tool | Requirement |
| --- | --- |
| Rust | Use rustup with the version and components pinned in `rust-toolchain.toml`. |
| Native compiler toolchain | Install a C compiler (GCC or Clang), libc development headers, and build tools such as `make`. On Debian/Ubuntu, install `build-essential`. |
| LLVM linker (`lld`) | Required by the daemon crate's Cargo configuration on x86_64 Linux. |
| pkg-config, ALSA and D-Bus development files | Required for the Linux daemon's audio backend and real-time thread promotion. Debian/Ubuntu: `pkg-config`, `libasound2-dev` and `libdbus-1-dev`; Fedora: `pkgconf-pkg-config`, `alsa-lib-devel` and `dbus-devel`; Arch: `pkgconf`, `alsa-lib` and `dbus`. |
| Node.js and npm | Build and test the client in `web/`. |
| Protobuf compiler (`protoc`) | Required for Rust builds. Use **36.1**; check with `protoc --version`. |
| just | Version **1.58 or newer**. Install through your package manager or with `cargo install just --locked`. |
| Python and uv | Python **3.12 or newer** and uv. Recipes synchronize the locked tooling dependencies automatically. |
| tmux | **3.7 or newer** for runtime sessions and terminal tests. CI and the sidecar use Debian Forky’s packaged version. |
| Fontconfig | Linux terminal font fallback uses `libfontconfig.so.1`. |

If your distribution does not supply protoc 36.1, download the matching binary
archive from the [Protobuf v36.1 release](https://github.com/protocolbuffers/protobuf/releases/tag/v36.1)
and put its `bin` directory on `PATH`.

Documentation builds and release validation also require the pinned
[mdBook setup](contributing.md#documentation).

## Build and install

### Install

Install the [runtime dependencies](../installation/linux.md#requirements) as well
as the compiler tools above; the source installer does not install host packages.
Clone the repository and check for missing runtime tools before installing:

```sh
git clone https://github.com/droserasprout/slopworld.git
cd slopworld
just tools-check-requirements
just install
```

`just install` builds and installs the daemon, CLI, and systemd user service.

### Build

To compile without installing, choose a target:

| Command | Builds |
| --- | --- |
| `just build` | Daemon and CLI |
| `just daemon-build` | Daemon and CLI |
| `just client-build` | Client bundle in `web/dist` |
| `just client-bundle DIR` | Client bundle in an emptied `DIR`, for `SLOPWORLD_DIST` |
| `just client-tauri` | Desktop app binary and Tauri's own deb and rpm bundles |
| `just client-package` | Desktop app packages in `dist/client` (run on Debian 13) |
| `just docker-image` | Sidecar container image `slopworld:local` from `docker/Dockerfile` (uses `CONTAINER`, default `podman`) |

Builds use Debug mode by default. Use `just BUILD=release build` for Release.
A Release `slopd` embeds the web client: the bundle in `SLOPWORLD_DIST` if set (the build
fails when it lacks `index.html`), else `web/dist` if built (with a warning, since it may
be stale). Debug builds serve `web/dist` from disk. `just BUILD=release install` first
builds a fresh bundle into `target/release/web` and embeds that, unless `SLOPWORLD_DIST`
is set; run `just client-install` once beforehand.
Run `just clean` to remove build and coverage output.

Run `just` for common commands, `just --list` for all recipes, or `just --show daemon-build` to inspect one.
Settings accept environment values or overrides such as
`just BUILD=release build`. Put assignments before recipe names.

## Checks

### Format, lint, and test

Run the relevant tests before finishing a change. These recipes cover the daemon,
sidecar, client, and Python tools:

| Command | Purpose |
| --- | --- |
| `just format` | Apply Rust and Python formatting. |
| `just lint` | Check formatting, Rust Clippy warnings, Python Ruff rules, and strict mypy types. |
| `just test` | Run tests, including pager integration and benchmark helpers. Requires `tmux` and `less`. |
| `just ci` | Run the CI checks, including coverage and generated-protocol validation. Also requires the [coverage tools](#coverage). |

For documentation changes, run `just docs-build`. See
[Contributing](contributing.md#documentation) for book validation and preview commands.

### Check one component

| Scope | Format | Lint | Test |
| --- | --- | --- | --- |
| Daemon | `daemon-format` | `daemon-lint` | `daemon-test` |
| Client | `client-format` | `client-lint` | `client-test` |
| Desktop shell | `desktop-format` | `desktop-lint` | `desktop-test` |
| Python tools and container entrypoint | `tools-format` | `tools-lint` | `tools-test` |

Prefix each recipe with `just`. Python formatting uses 120 columns, single quotes, and sorted imports.
Biome formats the client at 120 columns with two-space indents and sorted imports; `web/biome.json`
lists the generated files it skips and the lint rules turned off. `client-lint` also runs ESLint for
the type-aware checks Biome lacks: unhandled promises and switches that miss a case. Knip then rejects
unused files, exports and dependencies; `web/knip.json` names the entries it cannot discover.

`just test-tools` also checks pager integration.
Use `just tools-test-pager` for pager checks alone.

Pass test filters to a component recipe. For example:

```sh
just tools-test tools/recipes -k failure
```

Run filtered tests separately: trailing arguments belong to that test runner.
Recipes without trailing arguments can be combined, as in `just format lint`
or `just daemon-lint client-lint`.

### Coverage

For Rust coverage, install `cargo-llvm-cov`:

```sh
cargo install cargo-llvm-cov --locked
rustup component add llvm-tools-preview
```

`cargo-llvm-cov` selects matching LLVM tools from the active rustup toolchain.
With a system Rust installation, set `LLVM_COV` and `LLVM_PROFDATA` to matching tools.

Run `just coverage` to write Python and Rust reports under `coverage/`.
Use `tools-coverage` or `daemon-coverage` for one component,
and `just coverage-summary` to summarize saved reports.
Daemon coverage clears workspace artifacts and profile data while retaining compiled dependencies.

<a id="dependency-maintenance"></a>
<a id="benchmarks"></a>
<a id="more-workflows"></a>

## Related guides

- [Developer build notes](https://github.com/droserasprout/slopworld/blob/main/notes/build-commands.md) describe build ownership, dependency locks, and test boundaries.
- [Contributing](contributing.md) covers repository and documentation workflows.
- [Troubleshooting](../resources/troubleshooting.md) covers logs and diagnosis.
- [Packaging and releases](releases.md) covers archives and publication.

<a id="rolling-github-release"></a>
<a id="requirements"></a>
<a id="build-packages"></a>
<a id="package-contents-and-versions"></a>
<a id="publish"></a>
<a id="debian-packages"></a>

For distribution packages, follow the
[Arch](releases.md#arch-packages), [Debian/Ubuntu](releases.md#debian-packages),
or [Fedora](releases.md#fedora-packages) instructions.
