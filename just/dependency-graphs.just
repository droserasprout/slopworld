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
    cd web && npm install --no-audit --no-fund
