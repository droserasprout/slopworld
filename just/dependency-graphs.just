# Update the tools dependency lock
[group('deps-update')]
deps-update-tools:
    uv lock --upgrade

# Update the shared Rust workspace lock
[group('deps-update')]
deps-update-rust:
    cargo update

# Update the desktop shell's standalone Rust lock; `=` pins in its Cargo.toml stay put
[group('deps-update')]
deps-update-desktop:
    cd web/src-tauri && cargo update

# Raise the client's exact npm pins to the newest releases their peers accept.
# Tauri's npm packages move with the `=` pinned crates in web/src-tauri, by hand.
[group('deps-update')]
deps-update-client:
    cd web && npm exec --no -- ncu --upgrade --peer --reject '/^@tauri-apps\//'
    cd web && npm install --no-fund

# Check the Rust and npm locks against published security advisories (needs cargo-deny)
[group('deps-update')]
deps-audit: deps-audit-rust deps-audit-client

# Check the workspace and desktop shell Rust locks against RustSec and the license allow-list (deny.toml)
[group('deps-update')]
deps-audit-rust:
    cargo deny --manifest-path Cargo.toml check --config deny.toml advisories licenses
    cargo deny --manifest-path web/src-tauri/Cargo.toml check --config deny.toml advisories licenses

# Check the client's shipped npm packages against the npm advisory database
[group('deps-update')]
deps-audit-client:
    cd web && npm audit --omit=dev
