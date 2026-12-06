# Imported recipe files share one flat namespace; root recipes combine components.
set shell := ["bash", "-euc"]
set quiet

import 'just/config.just'
import 'just/settings-release.just'

[default]
[private]
help:
    @printf '%-18s %s\n' \
        'build'        'Build the daemon and its CLI' \
        'install'      'Install the daemon and its CLI' \
        'clean'        'Remove build and coverage output' \
        'format'       'Format sources' \
        'lint'         'Check source formatting and lint rules' \
        'test'         'Run regular tests' \
        'ci'           'Run tooling, Rust and client unit CI checks' \
        'docs-serve'   'Serve the book locally' \
        'client-dev'   'Serve the web client against a daemon' \
        'deps-restore' 'Restore locked dependencies' \
        'generate-all' 'Regenerate outputs from reviewed inputs'
    @printf '\n%s\n' 'All recipes: just --list   |   Groups: just --groups   |   One group: just --list --group client'

# Build the daemon and its CLI
[group('Build and run')]
build: daemon-build

# Install the daemon and its CLI
[group('Build and run')]
install: daemon-install

# Install Bash, Zsh and Fish completions for all clients into user data directories
[group('Build and run')]
install-completions:
    uv run --locked python -m tools.cli_completions install slopctl

# Remove ordinary build and coverage output
[group('Build and run')]
clean: clean-coverage
    cargo clean

# Remove installed files; preserve config and saves
[group('Build and run')]
uninstall: daemon-uninstall cli-uninstall

# Format Python, Rust and TypeScript sources
[group('Check and fix')]
format: bench-format tools-format daemon-format client-format desktop-format

# Check sources without rewriting them
[group('Check and fix')]
lint: bench-lint tools-lint daemon-lint client-lint

# Run regular tests
[group('Check and fix')]
test: daemon-test test-tools client-test

# Run all Python, pager and benchmark-helper tests
[group('Check and fix')]
test-tools: tools-test tools-test-pager

import 'just/daemon.just'
import 'just/client.just'
import 'just/desktop.just'
import 'just/tools.just'
import 'just/generate.just'
import 'just/coverage.just'
import 'just/ci.just'

import 'just/deps.just'
import 'just/dependency-graphs.just'
import 'just/release.just'
import 'just/package.just'
import 'just/image.just'
import 'just/docs.just'
import 'just/bench.just'
import 'just/docker.just'

# Restore reviewed Python tool locks
[group('Maintain')]
deps-restore: tools-restore

# Update every dependency graph, then regenerate notices
[group('Maintain')]
deps-update: deps-update-tools deps-update-rust deps-update-desktop deps-update-client generate-client-attributions
