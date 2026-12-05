# Shared CI dependency groups; imported into the root namespace.

# Run all game-free CI checks
[group('Check and fix')]
ci: ci-tools ci-rust

# Check daemon, sidecar and IPC benchmark Rust, collecting daemon coverage
[group('CI')]
ci-rust: bench-lint daemon-lint daemon-coverage sidecar-lint sidecar-test

# Check generated files and Python, pager, sidecar and benchmark tooling
[group('CI')]
ci-tools: generate-check-protocol tools-lint test-tools
