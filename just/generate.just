# Regenerate all outputs from reviewed inputs
[group('generate')]
generate-all: generate-completions generate-protocol generate-api-docs generate-icons generate-appicon generate-favicon generate-client-attributions

# Generate protocol
[group('generate')]
generate-protocol:
    uv run --locked python -m tools.protocol.api_contract

# Generate api docs
[group('generate')]
generate-api-docs:
    uv run --locked python -m tools.docs.api_docs

# Generate icons
[group('generate')]
generate-icons:
    uv run --locked --extra assets python -m tools.assets.web_icons

# Generate appicon
[group('generate')]
generate-appicon:
    uv run --locked --extra assets python -m tools.assets.appicon

# Generate favicon
[group('generate')]
generate-favicon:
    uv run --locked --extra assets python -m tools.assets.favicon

# Redraw the book's pixel art from the landing page's scene and pins (needs client-install)
[group('generate')]
generate-docs-art:
    cd web && node ../tools/assets/docs_art.mjs

# Redraw the pictures shown when a link to the site is shared (needs client-install)
[group('generate')]
generate-previews:
    cd web && node ../tools/assets/previews.mjs

# Generate third-party attributions for the desktop and web About page
[group('generate')]
generate-client-attributions:
    uv run --locked python -m tools.licenses.client_attributions

# Check generated protocol outputs without changing the checkout
[group('generate')]
generate-check-protocol:
    uv run --locked python -m tools.protocol.api_contract --check

# Check the Settings About third-party inventory without changing the checkout
[group('generate')]
generate-check-client-attributions:
    uv run --locked python -m tools.licenses.client_attributions --check

# Check the generated API routes page without changing the checkout
[group('generate')]
generate-check-api-docs:
    uv run --locked python -m tools.docs.api_docs --check

# Generate Bash, Zsh and Fish completions from the CLI command trees
[group('generate')]
generate-completions: daemon-build
    uv run --locked python -m tools.cli_completions generate slopctl
