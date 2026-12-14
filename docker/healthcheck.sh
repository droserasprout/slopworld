#!/bin/sh
# Drop to slop, keeping only the variables that locate the daemon.
set -eu

# Health only, with short timeouts: exits non-zero unless the daemon answers.
set -- /usr/local/bin/slopctl status --check
for name in SLOPD_ENDPOINT SLOPD_CONFIG_ROOT SLOPD_DATA SLOPD_CACHE SLOPD_URL SLOPD_RUNTIME \
    XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME XDG_RUNTIME_DIR; do
    if value=$(/usr/bin/printenv "$name"); then
        set -- "$name=$value" "$@"
    fi
done
exec /usr/bin/setpriv --reuid=slop --regid=slop --clear-groups --bounding-set=-all \
    --reset-env /usr/bin/env "$@"
