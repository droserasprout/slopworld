# Shared CI dependency groups; imported into the root namespace.

# Run the tooling, Rust and client unit CI checks (e2e and desktop jobs run separately)
[group('Check and fix')]
ci: ci-tools ci-rust ci-client

# Check daemon Rust, collecting daemon coverage
[group('CI')]
ci-rust: daemon-lint daemon-coverage

# Check generated files and Python, container entrypoint and benchmark tooling
[group('CI')]
ci-tools: generate-check-protocol generate-check-api-docs docs-check-config tools-lint test-tools

# Install the client's locked dependencies, check its generated bindings and About
# inventory, then lint and unit-test it
[group('CI')]
ci-client: client-install client-generate-check generate-check-client-attributions client-lint client-test
