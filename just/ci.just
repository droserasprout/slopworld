# Shared CI dependency groups; imported into the root namespace.

# Run the tooling, Rust and client unit CI checks (e2e and desktop jobs run separately)
[group('Check and fix')]
ci: ci-tools ci-rust ci-client

# Check daemon and IPC benchmark Rust, collecting daemon coverage
[group('CI')]
ci-rust: bench-lint daemon-lint daemon-coverage

# Check generated files and Python, pager, container entrypoint and benchmark tooling
[group('CI')]
ci-tools: generate-check-protocol tools-lint test-tools

# Install the client's locked dependencies, then lint and unit-test it
[group('CI')]
ci-client: client-install client-lint client-test
