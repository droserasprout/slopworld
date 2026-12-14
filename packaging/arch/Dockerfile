# Arch package construction uses makepkg and nested Bubblewrap when run as root.
FROM docker.io/library/archlinux:base-devel
# rustup rather than Arch's rust: release builds use the compiler pinned in the
# mounted checkout's rust-toolchain.toml, as every other package and the image do.
RUN pacman -Syu --noconfirm --needed rustup alsa-lib dbus lld protobuf git python python-pytest bubblewrap \
    && pacman -Scc --noconfirm
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo
WORKDIR /source
