desktop_dir := 'web/src-tauri'

# Format the desktop shell's Rust sources
[group('desktop')]
desktop-format:
    cd {{desktop_dir}} && cargo fmt

# Check the desktop shell's formatting and Clippy (needs webkit2gtk-4.1 and web/dist)
[group('desktop')]
desktop-lint:
    cd {{desktop_dir}} && cargo fmt --check
    cd {{desktop_dir}} && cargo clippy --quiet --locked --all-targets -- -D warnings

# Run the desktop shell's Rust tests
[positional-arguments]
[group('desktop')]
desktop-test *args:
    cd {{desktop_dir}} && cargo test --quiet --locked "$@"
