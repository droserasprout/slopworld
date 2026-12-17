client_dir := 'web'

# Install the TypeScript client's pinned npm dependencies
[group('client')]
client-install:
    cd {{client_dir}} && npm ci --no-audit --no-fund

# Regenerate the client's protobuf types and route table
[group('client')]
client-generate:
    cd {{client_dir}} && npm run --silent generate
    uv run --locked python -m tools.protocol.wire_contract

# Check the committed protobuf bindings against shared/slopworld.proto without changing the checkout
[group('client')]
client-generate-check:
    #!/usr/bin/env bash
    set -euo pipefail
    generated=$(mktemp -d)
    trap 'rm -rf "$generated"' EXIT
    cd {{client_dir}}
    # buf.gen.yaml writes under src/protocol/gen; -o roots that path in the scratch directory.
    npm exec --no -- buf generate ../shared --template buf.gen.yaml --path ../shared/slopworld.proto -o "$generated"
    # routes.ts is owned by the wire contract (generate-check-protocol).
    if ! diff -ru --exclude=routes.ts src/protocol/gen "$generated/src/protocol/gen"; then
        echo 'Client protobuf bindings are out of date. Run just client-generate.' >&2
        exit 1
    fi

# Serve the client with a token-injecting daemon proxy (SLOPWORLD_* env selects the endpoint)
[group('client')]
client-dev:
    cd {{client_dir}} && npm exec vite

# Format the client and apply Biome's safe lint fixes
[group('client')]
client-format:
    cd {{client_dir}} && npm run --silent format

# Typecheck the client and check formatting, lint rules and dead code
[group('client')]
client-lint:
    cd {{client_dir}} && npm run --silent check

# Run the client's unit tests
[group('client')]
client-test:
    cd {{client_dir}} && npm test --silent

# Run the client's browser end-to-end tests against a temporary daemon
[positional-arguments]
[group('client')]
client-e2e *args:
    cd {{client_dir}} && npm run --silent e2e -- "$@"

# Install the pinned headless Chromium in Playwright's browser cache
[positional-arguments]
[group('client')]
client-e2e-browser *args:
    cd {{client_dir}} && npm exec --no -- playwright install chromium --only-shell "$@"

# Build the static client bundle into web/dist
[group('client')]
client-build:
    cd {{client_dir}} && npm run --silent build

# Build the landing-page demo (the client on an in-page fake daemon) into site/app
[group('client')]
client-demo:
    cd {{client_dir}} && npx vite build --config demo.vite.config.ts

# Compare the landing concepts with the scripted client
[group('client')]
landing-preview port="8176": client-demo
    @echo "Open http://127.0.0.1:{{port}}/variants/?all"
    python3 -m http.server {{port}} --bind 127.0.0.1 --directory site

# Refresh gallery screenshots against a running landing-preview server
[group('client')]
landing-thumbnails *concepts:
    node web/landing-previews.mjs {{concepts}}

# Build the client into an emptied directory for slopd to embed (release packaging)
[group('client')]
client-bundle dir:
    cd {{client_dir}} && env ${VERSION:+SLOPWORLD_BUILD_VERSION="$VERSION"} npm run --silent build -- --outDir {{ quote(absolute_path(dir)) }} --emptyOutDir

# Build the Linux desktop shell (pass --debug --no-bundle for a smoke check)
[positional-arguments]
[group('client')]
client-tauri *args:
    cd {{client_dir}} && npm exec tauri -- build "$@"

# Package the client on Debian 13 (all, deb, rpm, or arch)
[positional-arguments]
[group('client')]
client-package *args:
    uv run --locked python -m tools.release.client "$@"
