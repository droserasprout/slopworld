# Update the tools dependency lock
[group('deps-update')]
deps-update-tools:
    uv lock --upgrade

# Update the shared Rust workspace lock
[group('deps-update')]
deps-update-rust:
    cargo update

