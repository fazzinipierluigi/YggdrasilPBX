#!/usr/bin/env bash
# Compila yggdrasil in un container Debian 12 e produce in packaging/dist/ il
# tarball firmato e lo strumento di verifica. Richiede Docker, rete e la
# chiave privata di firma:
#   YGGDRASIL_SIGNING_KEY=/percorso/chiave.priv packaging/build-release.sh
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

# shellcheck source=../asterisk-build/versions.env
. "$repo/asterisk-build/versions.env"
# shellcheck source=versions.env
. "$here/versions.env"

deps="$repo/asterisk-build/dist/asterisk-${ASTERISK_VERSION}-linux-x86_64.runtime-deps.txt"
if [ ! -f "$deps" ]; then
    echo "manca $deps: eseguire prima asterisk-build/build.sh" >&2
    exit 1
fi

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' "$repo/crates/yggdrasil-server/Cargo.toml" | head -n1)
if [ -z "$version" ]; then
    echo "versione di yggdrasil-server non trovata in Cargo.toml" >&2
    exit 1
fi

dist="$here/dist"
mkdir -p "$dist/cache"
artifact="yggdrasil-${version}-linux-x86_64"
tarball="$dist/$artifact.tar.gz"
unsigned="$tarball.unsigned"
rm -f "$unsigned" "$tarball" "$dist/yggdrasil" "$dist/yggdrasil-sign-linux-x86_64" "$dist/yggdrasil-sign-linux-x86_64.sha256"

name="yggdrasil-build-release-$$"
trap 'docker rm -f "$name" >/dev/null 2>&1 || true' EXIT INT TERM
timeout -k 10 3600 docker run --rm --init --name "$name" \
    -v "$repo:/src:ro" \
    -v "$here/container-build-release.sh:/container-build-release.sh:ro" \
    -v "$dist:/out" \
    -e RUST_TOOLCHAIN="$RUST_TOOLCHAIN" \
    -e HOST_UID="$(id -u)" \
    -e HOST_GID="$(id -g)" \
    "$DEBIAN_IMAGE" \
    bash /container-build-release.sh

stage="$dist/stage"
rm -rf "$stage"
mkdir -p "$stage"
install -m 0755 "$dist/yggdrasil" "$stage/yggdrasil"
install -m 0644 "$here/yggdrasil.service" "$stage/yggdrasil.service"
install -m 0644 "$deps" "$stage/runtime-deps.txt"
tar -C "$stage" -czf "$unsigned" .
rm -rf "$stage" "$dist/yggdrasil"

cargo run --quiet --manifest-path "$repo/Cargo.toml" -p yggdrasil-tools --bin yggdrasil-sign -- \
    sign "$YGGDRASIL_SIGNING_KEY" "$unsigned"
mv "$unsigned" "$tarball"
(cd "$dist" && sha256sum yggdrasil-sign-linux-x86_64 > yggdrasil-sign-linux-x86_64.sha256)

echo "tarball firmato: $tarball"
echo "strumento di verifica: $dist/yggdrasil-sign-linux-x86_64"
