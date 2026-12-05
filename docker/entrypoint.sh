#!/bin/sh
# Root prepares the account, then re-executes itself
# unprivileged as `slop` to seed config, check the sandbox runtime and start.
set -eu

config=/home/slop/.config/slopworld
data=/home/slop/.local/share/slopworld

fail() {
    echo "slopd-entrypoint: $*" >&2
    exit 1
}

if [ "$(/usr/bin/id -u)" -eq 0 ]; then
    PUID=${PUID:-1000}
    PGID=${PGID:-1000}
    case "$PUID" in
        ''|*[!0-9]*|0*) fail "PUID must be a non-root decimal UID" ;;
    esac
    case "$PGID" in
        ''|*[!0-9]*) fail "PGID must be a decimal GID" ;;
    esac
    # A Docker socket would hand every agent control of the host.
    if /usr/bin/grep -q 'docker\.sock' /proc/self/mountinfo; then
        fail "refusing to run with a Docker socket mounted"
    fi

    # Root initialization must not resolve tools through the application PATH.
    /usr/sbin/groupmod -o -g "$PGID" slop
    # usermod normally chowns the home recursively, including mounted credentials.
    # Select a nonexistent home while changing IDs, then restore the account path.
    /usr/sbin/usermod -o -u "$PUID" -g "$PGID" -d /nonexistent slop
    /usr/sbin/usermod -d /home/slop slop
    /usr/bin/chown "$PUID:$PGID" /home/slop
    exec /usr/bin/setpriv --reuid=slop --regid=slop --clear-groups \
        --bounding-set=-all --inh-caps=-all --ambient-caps=-all -- "$0" "$@"
fi

if [ "${1:-}" = "slopd-doctor" ]; then
    exec "$@"
fi

for path in "$config" "$data"; do
    if [ ! -d "$path" ] || [ ! -w "$path" ]; then
        fail "required persistent directory is not writable: $path"
    fi
done

# The published port and the daemon's bind port must agree: the daemon writes
# this port into endpoints/local.toml for host clients.
port=${SLOPD_PORT:-7718}
case "$port" in
    ''|*[!0-9]*|0*) fail "SLOPD_PORT must be a port number" ;;
esac
if [ ! -f "$config/config.toml" ]; then
    token=$(od -An -tx1 -N32 /dev/urandom | tr -d ' \n')
    umask 077
    # noclobber: a config created concurrently is kept and checked below.
    if (set -C; printf '[daemon]\nbind = "0.0.0.0:%s"\ntoken = "%s"\n' "$port" "$token" >"$config/config.toml") 2>/dev/null; then
        echo "slopd-entrypoint: created $config/config.toml with a random token"
    fi
fi
if grep -Eq '^[[:space:]]*bind[[:space:]]*=' "$config/config.toml" \
    && ! grep -Eq "^[[:space:]]*bind[[:space:]]*=[[:space:]]*\"[^\"]*:$port\"" "$config/config.toml"; then
    fail "$config/config.toml binds another port than SLOPD_PORT=$port"
fi

if [ "${1:-}" = "slopd" ]; then
    /usr/local/bin/slopd-doctor \
        || fail "the sandbox runtime check failed; see the sidecar guide for host requirements"
fi

exec "$@"
