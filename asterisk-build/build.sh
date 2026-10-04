#!/usr/bin/env bash
# Compila Asterisk in un container e produce il tarball firmato in
# asterisk-build/dist/. Richiede Docker, rete e la chiave privata di firma:
#   YGGDRASIL_SIGNING_KEY=/percorso/chiave.priv asterisk-build/build.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)

if [ -z "${YGGDRASIL_SIGNING_KEY:-}" ]; then
    echo "YGGDRASIL_SIGNING_KEY non impostata: indicare il percorso della chiave privata di firma" >&2
    exit 1
fi
if [ ! -f "$YGGDRASIL_SIGNING_KEY" ]; then
    echo "YGGDRASIL_SIGNING_KEY punta a un file inesistente: $YGGDRASIL_SIGNING_KEY" >&2
    exit 1
fi

# shellcheck source=versions.env
. "$here/versions.env"

dist="$here/dist"
mkdir -p "$dist"
artifact="asterisk-${ASTERISK_VERSION}-linux-x86_64"

docker run --rm \
    -v "$here/container-build.sh:/container-build.sh:ro" \
    -v "$dist:/out" \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e ASTERISK_SOURCE_URL="$ASTERISK_SOURCE_URL" \
    -e ASTERISK_SOURCE_SHA256="$ASTERISK_SOURCE_SHA256" \
    -e ARTIFACT_NAME="$artifact" \
    -e HOST_UID="$(id -u)" \
    -e HOST_GID="$(id -g)" \
    "$DEBIAN_IMAGE" \
    bash /container-build.sh

cargo run --quiet --manifest-path "$repo/Cargo.toml" -p yggdrasil-tools --bin yggdrasil-sign -- \
    sign "$YGGDRASIL_SIGNING_KEY" "$dist/$artifact.tar.gz"

echo "tarball firmato: $dist/$artifact.tar.gz"
echo "prerequisiti di runtime: $dist/$artifact.runtime-deps.txt"
