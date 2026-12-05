# Shared CI dependency groups; imported into the root namespace.

# Run all CI checks
[group('Check and fix')]
ci: ci-tools ci-rust

# Check daemon and IPC benchmark Rust, collecting daemon coverage
[group('CI')]
ci-rust: bench-lint daemon-lint daemon-coverage

# Check generated files and Python, pager, container entrypoint and benchmark tooling
[group('CI')]
ci-tools: generate-check-protocol tools-lint test-tools
