# Build the daemon container image (docker/Dockerfile) from this checkout
[group('docker')]
docker-image tag='slopworld:local':
    uv run --locked python -m tools.release.container build --file docker/Dockerfile --tag {{ quote(tag) }} ${VERSION:+--build-arg "SLOPWORLD_BUILD_VERSION=$VERSION"} .
