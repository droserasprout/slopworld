# Run daemon, http or all benchmarks; pass report CLI options
[positional-arguments]
[group('bench')]
bench-run what='all' *args:
    shift; uv run --locked python -m bench.report run --suite {{ quote(what) }} --build "$BUILD" "$@"

# Render saved measurements; pass report CLI options
[positional-arguments]
[group('bench')]
bench-report *args:
    uv run --locked python -m bench.report report "$@"

# Write the latest report
[positional-arguments]
[group('bench')]
bench-latest *args:
    uv run --locked python -m bench.report report --latest "$@"
