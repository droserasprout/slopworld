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

Routine checks use the tools' quiet options. Keep warnings, failures and short test
summaries visible.

## Cargo

- Cargo reads `slopd/.cargo/config.toml` (the bundled AWS-LC pin and lld) only when its
  working directory is under `slopd/`. Every daemon build runs there, including the release
  containers and the image.
- Keep a separate target directory per checkout. Shared fingerprints can reuse another
  checkout's artifacts.
- Debug builds stamp `<package>-dev` and read no Git state, so a commit does not rebuild
  slopd. Release builds and `SLOPWORLD_BUILD_VERSION` stamp the real version. Release builds
  watch HEAD and the refs, never the index and never a missing path, which Cargo would rerun
  on every build.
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

Every committed generated file has a check that CI and the release gates run:
`generate-check-protocol`, `generate-check-api-docs`, `generate-check-client-attributions`
and `client-generate-check`, which needs buf and therefore runs in the Node client job.
Reference pages written by hand get a coverage check instead: `generate-check-api-docs` also
compares the WebSocket and public-route tables of api.md with the source, and
`docs-check-config` finds keys of `config/daemon.rs` that config.md misses.

`just generate-completions` writes the scripts in `packaging/completions/` from the command
tree of `slopctl`, and CLI tests check that they match. `tools/cli_completions.py` owns
where shells expect them.

`just deps-audit` checks both Rust locks, by the policy and reasoned ignores in `deny.toml`,
and the shipped npm packages. A workflow runs it daily and when a lock changes.

## Packages

`tools/release/staging.py` owns what each product contains. Native builds compile once and
emit two packages: `slopd` has the daemon and its service and depends on `slopctl`, which
has the CLI and its completions. Their files are disjoint and their versions move together.
Each carries the `LICENSE` and the generated `THIRD_PARTY_LICENSES`
([attribution](core-attribution.md)).

- **Web client.** Release `slopd` embeds it. Packaging builds it with `client-bundle` into
  an emptied `dist/web` and passes that path as `SLOPWORLD_DIST`. Never package from
  `web/dist`: live deployments rebuild it in place and it collects old assets.
  `daemon-install` does the same into `target/release/web`. Only direct Cargo builds fall
  back to `web/dist`, with a warning.
- **Desktop app.** `tools/release/client.py` builds the `slopworld` package once with Tauri
  on Debian 13 (the `packaging/desktop` image), against the read-only checkout and with the
  same `dist/web`. That gives the deb and the rpm, and the Arch package wraps the deb's
  payload. A cache mount over `web/src-tauri/gen` takes the schemas that `tauri-build`
  writes.
- **Distributions.** Build Debian packages on their target distribution. Arch's metadata and
  payload live in `packaging/arch/packages.sh`. Package only tracked runtime assets.
- **Runtime libraries.** Dependency scanners see only linked libraries. `slopd` opens
  libfontconfig at run time and needs at least one font, so every package and the container
  image name it by hand.
- **Service.** Packages leave the user service to the user. The packaged unit runs
  `/usr/bin/slopd` with `~/.local/bin` and `~/bin` first in `PATH`, where agent installers
  put their CLIs. The unit of a source install puts its own `BIN` first instead.
  `staging.packaged_unit` and `packaging/arch/packages.sh` rewrite only the path of the
  binary.
- **Source installs** mirror this. `daemon-install` includes `cli-install`,
  `daemon-uninstall` keeps the CLI, and the root `install` and `uninstall` combine the
  native components.
- **Containers** publish their output only after the checks pass. The temporary mount needs
  mode 0755 for the mapped build UID of Arch. Disable SELinux relabeling of the repository
  and worktree metadata.

## Releases

Release gates check the identity and cleanliness of the checkout again after validation.
Publication uses exactly the verified package, without rebuilding it or overwriting a
release. A tag must name the built commit, a detached release must belong to the fetched
main, and a preview bundle cannot be published. The sidecar workflow also checks its tag
against its commit. A new run cancels older ones of the same Git ref.

Hosted releases build on native runners per architecture (`publish.DISTRIBUTIONS`), and one
job then adds the installer, checksums, notes and manifest. Local releases package amd64
only and regenerate the artwork, which CI takes as committed. `.github/workflows/image.yml`
builds the multi-architecture image, and `just docker-image` builds it locally.

## Installer

`tools/host/release_installer.py` is shipped as `install.py` in release bundles, with
checksums and attestations. `docs-build` also copies it to the website, which is deployed on
every push to `main` and from each release. It must stay a single file that uses only the
standard library.

It selects components and downloads them. Native package managers install them and resolve
dependencies. Its asset names must match `publish.package_names`. Host detection prefers the
OS identity and its ancestry, then a single installed package manager.

- Without arguments it opens a menu. When piped, it reconnects stdin to the terminal for the
  menu and the package manager's prompts. Any argument selects noninteractive mode, where
  sudo never prompts.
- Checkboxes describe the desired state. Cancelling is different from an empty selection. An
  explicit action leaves unmentioned products unchanged.
- `apt update` runs before the tmux check reads the lists. On Arch `pacman -Syu` runs before
  `pacman -U`, never `-Sy` alone, which is a partial upgrade. It always asks, also in
  noninteractive mode, and is skipped without a terminal. It runs after the downloads, because
  it may replace the Python that runs the installer. Declining it stops the installation.
- Downloads and installation finish before removals. The two transactions are not atomic
  together.
- After installing `slopd` it sets up the user service as the invoking user, never as root.
  A first install enables and starts it. An update uses `try-restart`, so a disabled unit
  stays disabled. Lingering is enabled only on request. A pairing link comes last, while no browser is paired. Every
  step has a flag to skip it and must be safe to repeat, and a failure exits 1 without
  touching the installed packages.
- The unit is `Type=simple`, so systemd accepts a start that slopd does not survive, and
  another slopd on the port may answer for it. A start succeeds only when the same main
  process is there for two answers.
- A rerun enables and starts the unit only to finish a failed setup: systemd reports a failed
  start of an enabled unit, or nothing shows that slopd ever ran (`daemon_ran_before`).
  Otherwise the user may have turned it off, so the menu asks and noninteractive mode prints
  the command.
- Removing `slopd` stops the service before the packages go. Without its unit file systemd
  forgets `KillMode=process` on a reload, and a later stop could kill agents. A failed or
  cancelled removal starts it again. The enablement link is cleared afterwards, and only when
  it dangles, so a source install's unit survives. Agents in tmux are counted, never killed.
