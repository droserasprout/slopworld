# The desktop app shares the native packages' Debian 13 host-library baseline.
FROM docker.io/library/node:24-trixie-slim AS node

FROM docker.io/library/rust:1-trixie
ARG APT_SANDBOX_USER=_apt
RUN apt-get -o APT::Sandbox::User=${APT_SANDBOX_USER} update && apt-get -o APT::Sandbox::User=${APT_SANDBOX_USER} install -y --no-install-recommends \
        dpkg-dev git libarchive-tools libwebkit2gtk-4.1-dev pkg-config python3 python3-pytest zstd \
    && rm -rf /var/lib/apt/lists/*
# The Tauri CLI is a Node program from the checkout's locked web/node_modules.
COPY --from=node /usr/local/bin/node /usr/local/bin/node
COPY --from=node /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm
WORKDIR /source
