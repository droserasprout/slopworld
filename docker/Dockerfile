# syntax=docker/dockerfile:1
# Debian forky supports linux/amd64 and linux/arm64 natively.
# slopd's sandbox skeleton uses the container's usr-merge layout at runtime.
# Build context: the repository root (`docker build -f docker/Dockerfile .`).

ARG SLOPWORLD_BUILD_VERSION

# The browser client, embedded into the release slopd below.
FROM node:24-trixie-slim AS web
WORKDIR /build/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY shared/loading-tips.txt /build/shared/
COPY assets/fileicons /build/assets/fileicons
COPY web/index.html web/tsconfig.json web/vite.config.ts web/hoverStyles.ts ./
COPY web/src-tauri/tauri.conf.json ./src-tauri/tauri.conf.json
COPY web/src ./src
COPY web/tests ./tests
ARG SLOPWORLD_BUILD_VERSION
RUN npm run --silent build

# rustup in the base image installs the compiler pinned by rust-toolchain.toml, which
# every release build uses; the image's own default stable is never used.
FROM rust:1-trixie AS build
WORKDIR /build/slopd
RUN apt-get update && apt-get install -y --no-install-recommends \
        libasound2-dev libdbus-1-dev \
        lld \
        pkg-config \
        protobuf-compiler \
        python3 \
    && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock rust-toolchain.toml /build/
RUN rustup toolchain install && rustc --version
COPY slopd/Cargo.toml ./
# Cargo reads config from the working directory: the bundled AWS-LC pin and lld.
COPY slopd/.cargo ./.cargo
RUN mkdir src \
    && printf 'fn main() {}\n' > src/main.rs \
    && cargo build --release --locked --bin slopd \
    && rm -rf src
COPY shared/slopworld.proto /build/shared/slopworld.proto
COPY slopd/build.rs ./build.rs
COPY slopd/build ./build
COPY slopd/src ./src
COPY slopd/presets ./presets
COPY web/src/pairing /build/web/src/pairing
COPY --from=web /build/web/dist /build/web-dist
ARG SLOPWORLD_BUILD_VERSION
RUN touch src/main.rs src/bin/slopctl.rs \
    && SLOPWORLD_DIST=/build/web-dist cargo build --release --locked --bin slopd --bin slopctl

# Third-party notices for the crates and npm packages in slopd and slopctl
# (tools/licenses/notices.py); crate sources are in this stage's Cargo registry.
COPY tools/__init__.py /build/tools/
COPY tools/licenses /build/tools/licenses
COPY assets/icons/LICENSE-Codicons /build/assets/icons/
COPY assets/fileicons/LICENSE /build/assets/fileicons/
COPY assets/fonts/nerd-symbols/LICENSE /build/assets/fonts/nerd-symbols/
COPY assets/fonts/noto-emoji/OFL.txt /build/assets/fonts/noto-emoji/
COPY --from=web /build/web/package-lock.json /build/web/
COPY --from=web /build/web/node_modules /build/web/node_modules
RUN cd /build && python3 -m tools.licenses.notices slopd /build/THIRD_PARTY_LICENSES

FROM debian:forky-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends \
        bubblewrap \
        ca-certificates \
        git \
        less \
        libasound2t64 libdbus-1-3 libfontconfig1 \
        openssh-client \
        passt \
        procps \
        python3 \
        ripgrep \
        systemd-standalone-sysusers \
        systemd-standalone-tmpfiles \
        tmux \
        util-linux \
    && rm -rf /var/lib/apt/lists/* /var/cache/debconf/*-old /var/lib/dpkg/*-old \
    && find /usr/lib/python3* -type d -name __pycache__ -prune -exec rm -rf '{}' +

RUN useradd --create-home --uid 1000 --shell /bin/bash slop \
    && install -d -o slop -g slop -m 0755 \
        /home/slop/.cache \
        /home/slop/.claude \
        /home/slop/.codex \
        /home/slop/.config/gh \
        /home/slop/.config/opencode \
        /home/slop/.config/slopworld \
        /home/slop/.local/bin \
        /home/slop/.local/share/opencode \
        /home/slop/.local/share/slopworld \
        /home/slop/.local/state/opencode \
        /home/slop/.pi/agent \
        /home/slop/.ssh \
    && chown -R slop:slop /home/slop \
    && chmod 0755 /home/slop

# Script modes are set here: the final stage has no shell, and COPY --chmod
# needs BuildKit.
COPY docker/entrypoint.sh /usr/local/bin/slopd-entrypoint
COPY docker/doctor.sh /usr/local/bin/slopd-doctor
COPY docker/healthcheck.sh /usr/local/bin/slopd-healthcheck
RUN chmod 0755 /usr/local/bin/slopd-entrypoint /usr/local/bin/slopd-doctor /usr/local/bin/slopd-healthcheck

# Copy the completed runtime filesystem once so package upgrades do not retain
# overwritten base files. Keep Debian's package database for user-supplied images.
FROM scratch
COPY --from=runtime / /
COPY --from=build /build/target/release/slopd /usr/local/bin/slopd
COPY --from=build /build/target/release/slopctl /usr/local/bin/slopctl
COPY LICENSE /usr/share/licenses/slopworld/LICENSE
COPY --from=build /build/THIRD_PARTY_LICENSES /usr/share/licenses/slopworld/THIRD_PARTY_LICENSES

# Root-safe; the entrypoint sets HOME, PATH and XDG for slop.
ENV SHELL=/bin/bash \
    PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin \
    SLOPD_RUNTIME=sidecar \
    SLOPD_LOG=slopd=info

USER root
WORKDIR /home/slop
EXPOSE 7718
ENTRYPOINT ["/usr/local/bin/slopd-entrypoint"]
CMD ["slopd"]
HEALTHCHECK --interval=5s --timeout=3s --start-period=20s --retries=6 CMD ["/usr/local/bin/slopd-healthcheck"]
