# Regenerate all outputs from reviewed inputs
[group('generate')]
generate-all: generate-completions generate-protocol generate-api-docs generate-icons generate-appicon generate-favicon generate-daemon-licenses generate-client-attributions generate-sidecar-licenses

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

# Generate daemon licenses
[group('generate')]
generate-daemon-licenses:
    uv run --locked python -m tools.licenses.rust_licenses

# Generate third-party attributions for the desktop and web About page
[group('generate')]
generate-client-attributions:
    uv run --locked python -m tools.licenses.client_attributions

# Generate sidecar licenses
[group('generate')]
generate-sidecar-licenses:
    uv run --locked python -m tools.licenses.sidecar_licenses

# Check generated protocol outputs without changing the checkout
[group('generate')]
generate-check-protocol:
    uv run --locked python -m tools.protocol.api_contract --check

# Generate Bash, Zsh and Fish completions from the CLI command trees
[group('generate')]
generate-completions: daemon-build sidecar-build
    uv run --locked python -m tools.cli_completions generate slopctl slopcar
