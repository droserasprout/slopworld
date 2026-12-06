# Build the daemon and CLI
[group('daemon')]
daemon-build:
    cd slopd && env ${VERSION:+SLOPWORLD_BUILD_VERSION="$VERSION"} cargo build --quiet --locked $CARGOFLAGS

# Format Rust sources
[group('daemon')]
daemon-format:
    cd slopd && cargo fmt

# Check Rust formatting
[group('daemon')]
daemon-check-format:
    cd slopd && cargo fmt --check

# Check formatting and Clippy
[group('daemon')]
daemon-lint: daemon-check-format
    cd slopd && cargo clippy --quiet --locked --all-targets -- -D warnings

# Run Rust tests
[positional-arguments]
[group('daemon')]
daemon-test *args:
    cd slopd && cargo test --quiet "$@"

# Native llvm-cov scope excludes adjacent test modules and generated files.
# Git seccomp setup runs after fork and before exec, which discards its coverage counters.
# git/exec_tests.rs checks enforcement in the child; retain setup in the raw report only.
rust_coverage_exclude := '/tests/|/benches/|/benchmark/|/(tests|test_support|test_http|http_fixture|benchmark|[^/]*_tests)\.rs$|/shared/(http_wire|protocol)\.rs$|/git/exec\.rs$|/target/|/rustc[^/]*/library/'

# Collect Rust coverage reports (raw and filtered); coverage is reported, not gated
[group('daemon')]
daemon-coverage:
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p "$COVERAGE_DIR"
    output="$(cd "$COVERAGE_DIR" && pwd)"
    cd slopd
    # Retain instrumented dependencies; llvm-cov selects matching rustup LLVM tools.
    cargo llvm-cov clean --workspace
    cargo llvm-cov -p slopd --locked --no-report
    cargo llvm-cov report -p slopd --cobertura --output-path "$output/rust.cobertura.xml"
    cargo llvm-cov report -p slopd --ignore-filename-regex {{ quote(rust_coverage_exclude) }} --cobertura --output-path "$output/rust.filtered.cobertura.xml"
    cargo llvm-cov report -p slopd --ignore-filename-regex {{ quote(rust_coverage_exclude) }} | tee "$output/rust.files.txt"

# Install the daemon, its CLI dependency, and user service
[group('daemon')]
daemon-install: _daemon-install-build _cli-install
    uv run --locked python -m tools.host.install_daemon

# Release installs embed a fresh client bundle, never web/dist, which a live build may own.
install_web_bundle := TARGET + '/web'

[private]
[group('daemon')]
_daemon-install-build:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ "$BUILD" = release ] && [ -z "${SLOPWORLD_DIST:-}" ]; then
        "$JUST_CMD" client-bundle {{ quote(install_web_bundle) }}
        export SLOPWORLD_DIST={{ quote(absolute_path(install_web_bundle)) }}
    fi
    cd slopd && env ${VERSION:+SLOPWORLD_BUILD_VERSION="$VERSION"} cargo build --quiet --locked $CARGOFLAGS

# Install the standalone command-line client
[group('daemon')]
cli-install: daemon-build _cli-install

[private]
[group('daemon')]
_cli-install:
    install -Dm755 "$SLOPCTL" "$BIN/slopctl"
    uv run --locked python -m tools.cli_completions install slopctl

# Remove the daemon and user service; retain the independently installed CLI
[group('daemon')]
daemon-uninstall:
    -systemctl --user disable --now slopd.service
    rm -f "$UNITS/slopd.service" "$BIN/slopd"
    systemctl --user daemon-reload

# Remove the standalone command-line client
[group('daemon')]
cli-uninstall:
    uv run --locked python -m tools.cli_completions uninstall slopctl
    rm -f "$BIN/slopctl"

# Remove component build output
[group('daemon')]
daemon-clean:
    cargo clean -p slopd
