# Build the daemon container image (docker/Dockerfile) from this checkout
[group('docker')]
docker-image tag='slopd:local':
    "$CONTAINER" build $CONTAINER_BUILD_ARGS --file docker/Dockerfile --tag {{ quote(tag) }} ${VERSION:+--build-arg "SLOPWORLD_BUILD_VERSION=$VERSION"} .
