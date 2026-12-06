#!/bin/sh
# Docker runs the health check as root with the container environment. Drop to
# `slop` with a clean environment, keeping only the variables that tell slopctl
# where the daemon, its config and its endpoint live, so an operator who moved
# them is not reported unhealthy.
set -eu

set -- /usr/local/bin/slopctl status
for name in SLOPD_ENDPOINT SLOPD_CONFIG_ROOT SLOPD_DATA SLOPD_CACHE SLOPD_URL SLOPD_RUNTIME \
    XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME XDG_RUNTIME_DIR; do
    if value=$(/usr/bin/printenv "$name"); then
        set -- "$name=$value" "$@"
    fi
done
exec /usr/bin/setpriv --reuid=slop --regid=slop --clear-groups --bounding-set=-all \
    --reset-env /usr/bin/env "$@"
