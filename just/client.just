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

# Serve the client with a token-injecting daemon proxy (SLOPWORLD_* env selects the endpoint)
[group('client')]
client-dev:
    cd {{client_dir}} && npm exec vite

# Format the client and apply Biome's safe lint fixes
[group('client')]
client-format:
    cd {{client_dir}} && npm run --silent format

# Typecheck the client and check its formatting, Biome lint and ESLint type-aware rules
[group('client')]
client-lint:
    cd {{client_dir}} && npm run --silent check

# Run the client's unit tests
[group('client')]
client-test:
    cd {{client_dir}} && npm test --silent

# Run the client's browser end-to-end tests against a temporary daemon
[group('client')]
client-e2e *args:
    cd {{client_dir}} && npm run --silent e2e -- {{args}}

# Install the pinned headless Chromium in Playwright's browser cache
[group('client')]
client-e2e-browser *args:
    cd {{client_dir}} && npm exec --no -- playwright install chromium --only-shell {{args}}

# Build the static client bundle into web/dist
[group('client')]
client-build:
    cd {{client_dir}} && npm run --silent build

# Build the client into an emptied directory for slopd to embed (release packaging)
[group('client')]
client-bundle dir:
    cd {{client_dir}} && env ${VERSION:+SLOPWORLD_BUILD_VERSION="$VERSION"} npm run --silent build -- --outDir {{ quote(absolute_path(dir)) }} --emptyOutDir

# Build the Linux desktop shell (pass --debug --no-bundle for a smoke check)
[group('client')]
client-tauri *args:
    cd {{client_dir}} && npm exec tauri -- build {{args}}

# Package the client on Debian 13 (all, deb, rpm, or arch)
[group('client')]
client-package *args:
    uv run --locked python -m tools.release.client {{args}}
