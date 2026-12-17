# Build boundaries

Run `just` for common commands and `just --list` for all public recipes. Use
`just --groups` to discover groups, `just --list --group client` to browse one,
and `just --show RECIPE` to inspect a recipe.
Private browser experiments and research belong in ignored `priv/`; public recipes
and CI must not depend on them.
[Build from source](../docs/src/development/build.md) owns setup and validation;
[releases](../docs/src/development/releases.md) owns publication procedures.

Component justfiles own tool commands; the root owns aggregates and `just/ci.just`
owns CI groups. Imports share one namespace and repository-root working directory.
Use native dependencies for ordering. Python owns substantive generation, staging,
and reporting; run `tools/` as a package through `uv run --locked python -m`.
Routine checks and builds use native quiet options; keep warnings, failures, and
compact test summaries visible.
The root Cargo workspace owns the lockfile, release profile and Rust lint selections.
Each member inherits `workspace.lints`. Clippy thresholds and test allowances live
in the root `clippy.toml`. Cargo writes binaries under the checkout's `target/`.
`docker/` owns the daemon container image and compose file.

Shell completion scripts in `packaging/completions/` are generated from the
`slopctl` command tree by `just generate-completions`. `tools/cli_completions.py` owns
shell install paths; source installs and release staging consume those scripts.
CLI integration tests check that packaged scripts match the current trees.
Python tooling tests exercise Zsh tab completion when Zsh is installed; tooling CI
includes it.

Daemon tests never see the developer's real config, data or cache roots. Outside
`test_support::isolated()` they resolve under `/proc/slopd-test-without-isolated/`:
reads see a fresh install and the first write fails. An error naming that path means
the test must call `isolated()`; do not loosen the guard.

Ordinary builds consume committed generated files. Regeneration is explicit and
writes only changed bytes. `generate-all` consumes reviewed locks and regenerates
licenses last; dependency updates are separate. `tools/version/` owns shared product versions;
Debug builds stamp `<package>-dev` and read no Git state, so commits do not rebuild
slopd; release builds and `SLOPWORLD_BUILD_VERSION` stamp the real version. Release
builds watch HEAD and refs, never the index, and never a missing path (Cargo reruns those
on every build).
Every committed generated file has a `--check` twin that CI and release gates run:
`generate-check-protocol`, `generate-check-api-docs`, `generate-check-client-attributions`
and `client-generate-check` (buf, so it runs in the Node client job).
Hand-written reference pages get a coverage check instead: `generate-check-api-docs` also
fails when api.md's WebSocket or public-route tables drift from source, and
`docs-check-config` (in `ci-tools`) when config.md misses a `config/daemon.rs` key.
`just deps-audit` checks both Rust locks (cargo-deny, policy and reasoned ignores in
`deny.toml`) and shipped npm packages; the advisories workflow runs it daily and on lock changes.

Release gates recheck checkout identity and cleanliness after validation. Publication
uses the exact verified package artifact without rebuilding or overwriting releases.
Tags must identify the built commit; detached releases must belong to fetched main.
Preview bundles cannot publish. CI uses committed artwork; local releases regenerate.
New release runs cancel older runs for the same Git ref; different tags run independently.
Sidecar publication also checks its tag against the workflow commit.

Cargo reads `slopd/.cargo/config.toml` (bundled AWS-LC pin, lld) only when its working
directory is under `slopd/`; every daemon build, including release containers and the
image, runs cargo there.
Keep Cargo targets separate per checkout; shared fingerprints can reuse another
checkout's artifacts. Coverage retains instrumented dependencies while cleaning
workspace artifacts. Configure compiler flags before CI cache setup, and let
`cargo-llvm-cov` select matching LLVM tools unless explicitly overridden.
Filtered Rust coverage excludes Git's exec wrapper in `git/exec.rs`: it runs in a
child that execs before its counters are written. Child-process enforcement tests still run, and
the raw report retains the file.
Rust coverage is reported (job summary and artifacts), not gated.

See [benchmarks](../bench/README.md) for suite scope. Saved reports live
under `bench/results/`.

`tools/release/staging.py` owns product payloads. Native distribution builds compile
once and emit two packages (the desktop app is a third, built separately): `slopd` owns the daemon and service and depends on
`slopctl`; `slopctl` owns the independent CLI and its completions. The container image is
separate ([sidecar](ops-sidecar.md)).
`tools/release/client.py` owns the desktop app: one Tauri build on Debian 13 yields the
deb and rpm, and the Arch package wraps the deb's payload. Releases run it in the
`packaging/desktop` image (`container.package_desktop`) against the read-only checkout,
embedding the same `dist/web` bundle as `slopd`; `tauri-build`'s generated schemas go to
a cache mount over `web/src-tauri/gen`. The package is `slopworld`, published beside
`slopd` and `slopctl` for the same distributions and architectures.
Release `slopd` embeds the web client. Packaging builds it with `client-bundle` into an
emptied `dist/web` and passes that path as `SLOPWORLD_DIST`; the build script fails when
the named bundle has no `index.html`. Never package from `web/dist`: live deployments
rebuild it in place (`SLOPWORLD_KEEP_DIST`) and it accumulates old hashed assets.
Release `daemon-install` does the same into `target/release/web`; only direct cargo
builds fall back to `web/dist`, with a warning.
Packages have disjoint file ownership and retain coordinated versions. Each
native product carries the SlopWorld `LICENSE` and the generated `THIRD_PARTY_LICENSES`
under its own documentation/license path ([attribution](core-attribution.md)).
Every release compiler is the one `rust-toolchain.toml` pins: all packaging images and the
sidecar image build with rustup, and `rust-version` rejects older compilers.
Arch runtime metadata and source payload ownership live in `packaging/arch/packages.sh`.
Source installs mirror these owners: `daemon-install` includes `cli-install`, and
`daemon-uninstall` retains the CLI.
The root `install`/`uninstall` recipes combine native components. Package
only tracked runtime assets. Build Debian packages
on the target distribution.
Container output publishes only after checks pass. Its temporary mount needs 0755
for Arch's mapped build UID. Disable SELinux relabeling of repositories/worktree metadata.
Hosted releases build packages per architecture on native runners (Debian and Fedora
on amd64 and arm64, Arch on amd64; `publish.DISTRIBUTIONS`), then one job adds the
installer, checksums, notes and manifest. Local releases package amd64 only. The
installer's asset names must match `publish.package_names`. The container image is
multi-architecture and built
by `.github/workflows/image.yml` (`just docker-image` locally).
Packages leave user-service lifecycle to the user. The packaged unit runs `/usr/bin/slopd`
with `~/.local/bin` and `~/bin` ahead of the user manager's `PATH`, where user-level agent
installers put their CLIs; `staging.packaged_unit` and `packaging/arch/packages.sh` both
rewrite only the binary word. The source-installed unit prepends its `BIN` instead.

`bench/runner.py` owns build/run subprocesses.

`tools/host/release_installer.py` is a standalone standard-library-only Python entry
point shipped as `install.py` in native release bundles, covered by checksums and
attestations. Keep it independent of checkout imports. It is also copied to the
website root by `docs-build`, and the site deploys on every push to `main` and again from each release. Argument-free piped execution
reconnects stdin to the controlling terminal for the menu and package-manager prompts.
It owns component selection
and downloads; native package managers own installation and dependency resolution.
Host detection prefers OS identity and ancestry, then an unambiguous installed
package manager. Checkbox selection describes desired installation state; cancellation
is distinct from an empty selection. Explicit CLI actions leave unmentioned products
unchanged. Any CLI arguments select noninteractive mode with non-prompting sudo;
only an argument-free invocation opens the menu. Downloads and installation finish before removals; the transactions are
not jointly atomic. After installing `slopd` it sets up the user service as the invoking user
(never as root): enable and start on a first install, `try-restart` on an update so a disabled
unit stays disabled, lingering only on request, then a pairing link. Each step has a skip flag
and must stay safe to repeat; failures exit 1 without touching the installed packages.
