# Imported recipe files share one flat namespace; root recipes combine components.
set shell := ["bash", "-euc"]
set quiet

import 'just/settings-game.just'
import 'just/config.just'
import 'just/settings-release.just'

[default]
[private]
help:
    @printf '%-18s %s\n' \
        'build'        'Build the daemon, launcher and mod' \
        'install'      'Install the daemon, launcher and mod' \
        'run'          'Launch the game' \
        'devloop'      'Reinstall and relaunch after each game exit' \
        'logs'         'Show new game log entries' \
        'clean'        'Remove build and coverage output' \
        'format'       'Format sources' \
        'lint'         'Check source formatting and lint rules' \
        'test'         'Run regular game-free tests' \
        'ci'           'Run all game-free CI checks' \
        'docs-serve'   'Serve the book locally' \
        'web-run'      'Build and run the browser host' \
        'web-test'     'Run the browser product tests' \
        'deps-restore' 'Restore locked dependencies' \
        'generate-all' 'Regenerate outputs from reviewed inputs'
    @printf '\n%s\n' 'All recipes: just --list   |   Groups: just --groups   |   One group: just --list --group web'

# Build the daemon, launcher and mod
[group('Build and run')]
build: daemon-build mod-build

# Install the daemon, launcher and mod
[group('Build and run')]
install: daemon-install install-mod

# Install Bash, Zsh and Fish completions for all clients into user data directories
[group('Build and run')]
install-completions:
    uv run --locked python -m tools.cli_completions install slopctl slopworld slopcar slopweb

# Remove ordinary build and coverage output
[group('Build and run')]
clean: mod-clean web-clean clean-coverage
    cargo clean

# Remove installed files; preserve config and saves
[group('Build and run')]
uninstall: daemon-uninstall cli-uninstall uninstall-mod

# Format Python, Rust and C# sources
[group('Check and fix')]
format: bench-format sidecar-format tools-format daemon-format mod-format web-format

# Check sources without rewriting them
[group('Check and fix')]
lint: bench-lint sidecar-lint tools-lint daemon-lint mod-lint web-lint client-lint

# Run regular game-free tests
[group('Check and fix')]
test: daemon-test sidecar-test mod-test web-host-build web-host-test test-tools web-test-runtime client-test

# Run all game-free Python, pager and benchmark-helper tests
[group('Check and fix')]
test-tools: tools-test tools-test-pager

import 'just/daemon.just'
import 'just/mod.just'
import 'just/client.just'
import 'just/tools.just'
import 'just/generate.just'
import 'just/coverage.just'
import 'just/ci.just'

# Build the launcher and launch the game
[group('Build and run')]
run: daemon-build
    SLOPWORLD_GAME="$RIMWORLD" "$RUNNER" ${PROFILE:+--profile "$PROFILE"}

# Reinstall and relaunch after each game exit
[group('Build and run')]
devloop:
    uv run --locked python -m tools.host.devloop

# Show new game log entries; accepts slopctl options
[group('Specialist commands')]
[positional-arguments]
logs *args: daemon-build
    #!/usr/bin/env bash
    set -euo pipefail
    if [ -n "$LOG" ]; then export SLOPWORLD_GAME_LOG="$LOG"; fi
    exec "$SLOPCTL" "$@" logs game --follow

import 'just/deps.just'
import 'just/dependency-graphs.just'
import 'just/release.just'
import 'just/package.just'
import 'just/image.just'
import 'just/docs.just'
import 'just/bench.just'
import 'just/trace.just'
import 'just/sidecar.just'
import 'just/game.just'
import 'just/web.just'

# Install the mod and its launcher
[group('Build and run')]
install-mod managed=MANAGED mods=MODS: daemon-build (mod-build managed)
    uv run --locked python -m tools.host.install_mod --runner "$RUNNER" --mods {{ quote(mods) }}
    install -Dm755 "$RUNNER" "$BIN/slopworld"
    if [ -e "${XDG_DATA_HOME:-$HOME/.local/share}/applications/slopworld.desktop" ] || ! cmp -s packaging/slopworld.desktop /usr/share/applications/slopworld.desktop; then install -Dm644 packaging/slopworld.desktop "${XDG_DATA_HOME:-$HOME/.local/share}/applications/slopworld.desktop"; fi
    if [ -e "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/128x128/apps/slopworld.png" ] || ! cmp -s mod/Textures/SlopWorld/SlopWorld_icon.png /usr/share/icons/hicolor/128x128/apps/slopworld.png; then install -Dm644 mod/Textures/SlopWorld/SlopWorld_icon.png "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/128x128/apps/slopworld.png"; fi
    uv run --locked python -m tools.cli_completions install slopworld

# Remove the installed mod and launcher
[group('Build and run')]
uninstall-mod mods=MODS: daemon-build
    "$RUNNER" mod uninstall --mods {{ quote(mods) }}
    uv run --locked python -m tools.cli_completions uninstall slopworld
    rm -f "$BIN/slopworld" "${XDG_DATA_HOME:-$HOME/.local/share}/applications/slopworld.desktop" "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/128x128/apps/slopworld.png"

# Restore reviewed Python, runtime and .NET tool locks
[group('Maintain')]
deps-restore: tools-restore mod-restore mod-restore-tools web-restore

# Update every dependency graph, then regenerate and stage notices
[group('Maintain')]
deps-update: deps-update-tools deps-update-rust deps-update-mod deps-update-web generate-daemon-licenses generate-sidecar-licenses generate-web-licenses generate-licenses

# Launch against an already running sidecar
[group('Specialist commands')]
sidecar-run: daemon-build
    "$RUNNER" --sidecar --game "$RIMWORLD" ${PROFILE:+--profile "$PROFILE"}

# Measure desktop terminal input; pass terminal benchmark CLI options
[group('Specialist commands')]
[positional-arguments]
bench-terminal *args: daemon-build
    uv run --locked python bench/terminal-input/terminal-input-bench.py "$@"
