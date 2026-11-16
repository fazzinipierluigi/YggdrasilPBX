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
tarball="$dist/$artifact.tar.gz"
# Nome provvisorio scritto dal container: il nome finale compare solo dopo
# la firma riuscita. Il tarball di una build precedente viene rimosso subito:
# se questa build fallisce non deve restare con il nome finale.
unsigned="$tarball.unsigned"
rm -f "$unsigned" "$tarball"

docker run --rm \
    -v "$here/container-build.sh:/container-build.sh:ro" \
    -v "$here/asterisk-wrapper.sh:/asterisk-wrapper.sh:ro" \
    -v "$here/check-closure.sh:/check-closure.sh:ro" \
    -v "$dist:/out" \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e ASTERISK_SOURCE_URL="$ASTERISK_SOURCE_URL" \
    -e ASTERISK_SOURCE_SHA256="$ASTERISK_SOURCE_SHA256" \
    -e SOUNDS_BASE_URL="$SOUNDS_BASE_URL" \
    -e CORE_SOUNDS_VERSION="$CORE_SOUNDS_VERSION" \
    -e MOH_VERSION="$MOH_VERSION" \
    -e CORE_SOUNDS_IT_WAV_SHA256="$CORE_SOUNDS_IT_WAV_SHA256" \
    -e CORE_SOUNDS_IT_G722_SHA256="$CORE_SOUNDS_IT_G722_SHA256" \
    -e CORE_SOUNDS_EN_WAV_SHA256="$CORE_SOUNDS_EN_WAV_SHA256" \
    -e CORE_SOUNDS_EN_G722_SHA256="$CORE_SOUNDS_EN_G722_SHA256" \
    -e MOH_OPSOUND_WAV_SHA256="$MOH_OPSOUND_WAV_SHA256" \
    -e MOH_OPSOUND_G722_SHA256="$MOH_OPSOUND_G722_SHA256" \
    -e ARTIFACT_NAME="$artifact" \
    -e HOST_UID="$(id -u)" \
    -e HOST_GID="$(id -g)" \
    "$DEBIAN_IMAGE" \
    bash /container-build.sh

if [ ! -f "$unsigned" ]; then
    echo "il container non ha prodotto $unsigned" >&2
    exit 1
fi

cargo run --quiet --locked --manifest-path "$repo/Cargo.toml" -p yggdrasil-tools --bin yggdrasil-sign -- \
    sign "$YGGDRASIL_SIGNING_KEY" "$unsigned"
mv "$unsigned" "$tarball"

echo "tarball firmato: $tarball"
