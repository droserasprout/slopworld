#!/usr/bin/env bash
# Pinned Linux protoc for generated binding checks and Rust builds.
set -euo pipefail

version=36.1
case "$(uname -m)" in
    x86_64)
        platform=x86_64
        checksum=c4bc672d9d49214dc8cafdceadf4df92182d6ca8e3ec65a56b2d7de5602669b4
        ;;
    aarch64)
        platform=aarch_64
        checksum=237a68856edf1bd28b6204bddd0596c1cf46d298bc29c620012540b2e44c73e7
        ;;
    *)
        echo "No pinned protoc for $(uname -m)" >&2
        exit 1
        ;;
esac
archives="$RUNNER_TEMP/slopworld-protoc"
destination="$RUNNER_TEMP/slopworld-build-bin/protoc"
archive="$archives/protoc-$version-$platform.zip"
mkdir -p "$archives" "$destination"

if [[ ! -f "$archive" ]]; then
    curl --retry 3 -fsSL \
        "https://github.com/protocolbuffers/protobuf/releases/download/v$version/protoc-$version-linux-$platform.zip" \
        -o "$archive.part"
    mv "$archive.part" "$archive"
fi
printf '%s  %s\n' "$checksum" "$archive" | sha256sum --check
unzip -oq "$archive" -d "$destination"
echo "$destination/bin" >> "$GITHUB_PATH"
