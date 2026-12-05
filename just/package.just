# Build the native Arch packages
[group('package')]
package-arch: (_package-build 'arch')

# Build the native Debian packages
[group('package')]
package-debian: (_package-build 'debian')

# Build the native Fedora packages
[group('package')]
package-fedora: (_package-build 'fedora')

[private]
[group('package')]
_package-build what:
    uv run --locked python -m tools.release.native {{ quote(what) }}

# Test real archives in a prepared distribution image
[arg('what', pattern='^(arch|debian|fedora)$')]
[group('package')]
package-test what:
    "$CONTAINER" run ${CONTAINER_RUN_ARGS} $(if [ {{ quote(what) }} = arch ]; then echo --privileged; fi) --rm --security-opt label=disable --volume "$PWD:$PWD:ro" --workdir "$PWD" "slopworld-{{ what }}-release" python3 -m pytest "tools/release/test_{{ what }}.py" -q -p no:cacheprovider

# Build an independent slopcar package on the selected distribution
[group('package')]
package-sidecar distribution:
    uv run --locked python -m tools.release.native {{ quote(distribution) }} --product slopcar

# Build one independently installable product on the selected distribution
[group('package')]
package-product distribution product:
    uv run --locked python -m tools.release.native {{ quote(distribution) }} --product {{ quote(product) }}
