# Shared CI dependency groups; imported into the root namespace.

# Run all game-free CI checks
[group('Check and fix')]
ci: ci-tools ci-rust ci-mod

# Check daemon, sidecar and IPC benchmark Rust, collecting daemon coverage
[group('CI')]
ci-rust: bench-lint daemon-lint daemon-coverage sidecar-lint sidecar-test

# Check generated files and Python, pager, sidecar and benchmark tooling
[group('CI')]
ci-tools: generate-check-protocol tools-lint test-tools

# Compile against pinned references, check C# formatting and collect game-free coverage
[group('CI')]
ci-mod: mod-lint (mod-build 'rimref' 'release' 'true') mod-coverage
