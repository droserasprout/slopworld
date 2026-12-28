# Build boundaries

`just` lists the common commands, and `just --list` all public recipes.
`just --list --group client` browses one group and `just --show RECIPE` prints a recipe.
[Build from source](../docs/src/development/build.md) owns setup and validation, and
[releases](../docs/src/development/releases.md) owns publication. The scope of the
[benchmarks](../bench/README.md) is in their own README.

## Who owns what

- Component justfiles own tool commands, the root owns aggregates, and `just/ci.just` owns
  the CI groups. Imports share one namespace and run from the repository root. Order recipes
  with native dependencies.
- Python owns substantial generation, staging and reporting. Run `tools/` as a package with
  `uv run --locked python -m`. `bench/runner.py` owns the subprocesses of benchmarks.
- The root Cargo workspace owns the lockfile, the release profile and the lint selections,
  which each member inherits. Clippy thresholds and test allowances are in the root
  `clippy.toml`.
- `docker/` owns the container image and compose file ([sidecar](ops-sidecar.md)).
- Private browser experiments and research belong in the ignored `priv/`. Public recipes and
  CI must not depend on them.

## Cargo

- Cargo reads `slopd/.cargo/config.toml` (the bundled AWS-LC pin and lld) only when its
  working directory is under `slopd/`. Every daemon build runs there, including the release
  containers and the image.
- Keep a separate target directory per checkout. Shared fingerprints can reuse another
  checkout's artifacts.
- Debug builds read no Git state, so a commit does not rebuild slopd. Release builds watch
  HEAD and the refs, never the index and never a missing path, which Cargo would rerun on
  every build.
- `rust-toolchain.toml` pins the compiler of every release. All packaging images and the
  sidecar image build with rustup, and `rust-version` rejects older compilers.

## Tests and coverage

Daemon tests never see the developer's real config, data or cache. Outside
`test_support::isolated()` these roots resolve under `/proc/slopd-test-without-isolated/`,
where reads see a fresh install and the first write fails. An error that names this path
means that the test must call `isolated()`. Do not loosen the guard.

Rust coverage is reported and does not gate. It keeps instrumented dependencies and cleans
the workspace's own artifacts. Set compiler flags before CI sets up its cache, and let
`cargo-llvm-cov` choose the matching LLVM tools. The filtered report leaves out
`git/exec.rs`, because that wrapper execs in a child before its counters are written. The
raw report keeps it.

## Generated files

Ordinary builds use the committed generated files. Regeneration is explicit and writes only
changed bytes. `generate-all` works from reviewed locks and regenerates licenses last;
updating dependencies is separate. [UI artwork](ui-icons.md) covers the icons.
`tools/version/` owns the shared versions.

Every committed generated file has a check that CI and the release gates run. Reference
pages written by hand get a coverage check instead: `generate-check-api-docs` compares the
WebSocket and public-route tables of api.md with the source, and `docs-check-config` finds
keys of `config/daemon.rs` that config.md misses.

## Packages

`tools/release/staging.py` owns what each product contains. `slopd` depends on `slopctl`.
Their files are disjoint and their versions move together. Each carries the `LICENSE` and
the generated `THIRD_PARTY_LICENSES` ([attribution](core-attribution.md)).

- **Web client.** Release `slopd` embeds it. Packaging builds it with `client-bundle` into
  an emptied `dist/web` and passes that path as `SLOPWORLD_DIST`. Never package from
  `web/dist`: live deployments rebuild it in place and it collects old assets.
  `daemon-install` does the same into `target/release/web`. Only direct Cargo builds fall
  back to `web/dist`, with a warning.
- **Desktop app.** `tools/release/client.py` builds the `slopworld` package once on Debian
  13. That gives the deb and the rpm, and the Arch package wraps the deb's payload.
- **Distributions.** Build Debian packages on their target distribution. Package only
  tracked runtime assets.
- **Runtime libraries.** Dependency scanners see only linked libraries. `slopd` opens
  libfontconfig at run time and needs at least one font, so every package and the container
  image name it by hand.
- **Service.** Packages leave the user service to the user. The packaged unit runs
  `/usr/bin/slopd` with `~/.local/bin` and `~/bin` first in `PATH`, where agent installers
  put their CLIs. The unit of a source install puts its own `BIN` first instead.
- **Containers** publish their output only after the checks pass. The temporary mount needs
  mode 0755 for the mapped build UID of Arch. Disable SELinux relabeling of the repository
  and worktree metadata.

## Releases

Release gates check the identity and cleanliness of the checkout again after validation.
Publication uses exactly the verified package, without rebuilding it or overwriting a
release. A tag must name the built commit, a detached release must belong to the fetched
main, and a preview bundle cannot be published. Local releases package amd64 only and
regenerate the artwork, which CI takes as committed.

## Installer

`tools/host/release_installer.py` is shipped as `install.py` in release bundles, with
checksums and attestations. `docs-build` also copies it to the website, which is deployed on
every push to `main` and from each release. It must stay a single file that uses only the
standard library.

Native package managers install the packages and resolve dependencies. The asset names must
match `publish.package_names`.

- Any argument selects noninteractive mode, where sudo never prompts. An explicit action
  leaves unmentioned products unchanged.
- On Arch `pacman -Syu` runs before `pacman -U`, never `-Sy` alone, which is a partial
  upgrade. It always asks, also in noninteractive mode. It runs after the downloads, because
  it may replace the Python that runs the installer.
- Downloads and installation finish before removals. The two transactions are not atomic
  together.
- The user service is set up as the invoking user, never as root. Every step has a flag to
  skip it and must be safe to repeat. A unit that the user may have turned off is never
  started without asking.
- Removing `slopd` stops the service before the packages go. Without its unit file systemd
  forgets `KillMode=process` on a reload, and a later stop could kill agents.
