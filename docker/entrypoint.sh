#!/bin/sh
# Root prepares the account, then re-executes itself
# unprivileged as `slop` to seed config, check the sandbox runtime and start.
set -eu

home=/home/slop
config=/home/slop/.config/slopworld
data=/home/slop/.local/share/slopworld

fail() {
    echo "slopd-entrypoint: $*" >&2
    exit 1
}

# True when the path and every parent below the home are real directories, so a
# symlink left by an earlier run of this container is never followed as root.
image_directory() {
    path=$1
    while [ "$path" != "$home" ]; do
        if [ ! -d "$path" ] || [ -L "$path" ]; then
            return 1
        fi
        path=${path%/*}
    done
}

if [ "$(/usr/bin/id -u)" -eq 0 ]; then
    PUID=${PUID:-1000}
    PGID=${PGID:-1000}
    case "$PUID" in
        ''|*[!0-9]*|0*) fail "PUID must be a non-root decimal UID" ;;
    esac
    case "$PGID" in
        ''|*[!0-9]*|0*) fail "PGID must be a non-root decimal GID" ;;
    esac
    # A container engine socket would hand every agent control of the host.
    # Matching the mount source and target names is best effort: a socket whose
    # source and target are both renamed is not recognized.
    if /usr/bin/grep -Eq ' [^ ]*/(docker|podman|containerd|crio)\.sock ' /proc/self/mountinfo; then
        fail "refusing to run with a Docker socket mounted"
    fi

    # Root initialization must not resolve tools through the application PATH.
    /usr/sbin/groupmod -o -g "$PGID" slop
    # usermod normally chowns the home recursively, including mounted credentials.
    # Select a nonexistent home while changing IDs, then restore the account path.
    /usr/sbin/usermod -o -u "$PUID" -g "$PGID" -d /nonexistent slop
    /usr/sbin/usermod -d /home/slop slop
    /usr/bin/chown "$PUID:$PGID" /home/slop
    # The image creates these directories for the build UID. Credential files are
    # mounted inside them, so a renumbered account must own them to write its
    # sessions and settings beside the mount. Mount points keep host ownership.
    for dir in .cache .claude .codex .config .config/gh .config/opencode .config/slopworld \
        .local .local/bin .local/share .local/share/opencode .local/share/slopworld \
        .local/state .local/state/opencode .pi .pi/agent .ssh; do
        if image_directory "$home/$dir" && ! /usr/bin/mountpoint -q "$home/$dir"; then
            /usr/bin/chown "$PUID:$PGID" "$home/$dir"
        fi
    done
    exec /usr/bin/setpriv --reuid=slop --regid=slop --clear-groups \
        --bounding-set=-all --inh-caps=-all --ambient-caps=-all -- "$0" "$@"
fi

# The image environment stays safe for root (Docker's default exec user), so
# slop's home, tools and XDG directories are selected only for this account.
# XDG directories an operator set (compose `environment:`) are kept.
export HOME=/home/slop USER=slop LOGNAME=slop PATH="/home/slop/.local/bin:$PATH"
: "${XDG_CACHE_HOME:=/home/slop/.cache}" "${XDG_CONFIG_HOME:=/home/slop/.config}"
: "${XDG_DATA_HOME:=/home/slop/.local/share}" "${XDG_STATE_HOME:=/home/slop/.local/state}"
export XDG_CACHE_HOME XDG_CONFIG_HOME XDG_DATA_HOME XDG_STATE_HOME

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
if [ ${#port} -gt 5 ] || [ "$port" -gt 65535 ]; then
    fail "SLOPD_PORT must be a port number"
fi
if [ ! -f "$config/config.toml" ]; then
    token=$(od -An -tx1 -N32 /dev/urandom | tr -d ' \n')
    umask 077
    # noclobber: a config created concurrently is kept and checked below.
    if (set -C; printf '[daemon]\nbind = "0.0.0.0:%s"\ntoken = "%s"\n' "$port" "$token" >"$config/config.toml") 2>/dev/null; then
        echo "slopd-entrypoint: created $config/config.toml with a random token"
    fi
fi
# TOML accepts basic and literal strings. A loopback bind is unreachable
# through the published port.
bind='^[[:space:]]*bind[[:space:]]*=[[:space:]]*'
if grep -Eq "$bind" "$config/config.toml"; then
    if ! grep -Eq "$bind([\"][^\"]*|'[^']*):$port[\"']" "$config/config.toml"; then
        fail "$config/config.toml binds another port than SLOPD_PORT=$port"
    fi
    if grep -Eq "$bind[\"'](127\.|localhost:|\[::1\])" "$config/config.toml"; then
        fail "$config/config.toml binds a loopback address, unreachable through the published port"
    fi
fi

if [ "${1:-}" = "slopd" ]; then
    /usr/local/bin/slopd-doctor \
        || fail "the sandbox runtime check failed; see the sidecar guide for host requirements"
fi

exec "$@"
