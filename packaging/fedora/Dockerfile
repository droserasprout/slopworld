# Compile against Fedora 43 libraries.
FROM registry.fedoraproject.org/fedora:43
# rustup rather than Fedora's rustc: release builds use the compiler pinned in the
# mounted checkout's rust-toolchain.toml, as every other package and the image do.
RUN dnf install -y rustup gcc alsa-lib-devel dbus-devel lld pkgconf-pkg-config \
        protobuf-compiler git python3 python3-pytest rpm-build redhat-rpm-config cpio \
    && dnf clean all
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH
RUN rustup-init -y --no-modify-path --profile minimal --default-toolchain none
WORKDIR /source
