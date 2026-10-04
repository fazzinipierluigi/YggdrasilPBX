#!/usr/bin/env bash
# Verifica il tarball prodotto da build.sh: firma, estrazione, avvio in un
# container Debian 12 pulito con la configurazione generata dal codice reale
# del supervisor, risposta di ARI.
#   YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub asterisk-build/smoke-test.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)

if [ -z "${YGGDRASIL_VERIFY_KEY:-}" ] || [ ! -f "$YGGDRASIL_VERIFY_KEY" ]; then
    echo "YGGDRASIL_VERIFY_KEY deve indicare il file della chiave pubblica di firma" >&2
    exit 1
fi

# shellcheck source=versions.env
. "$here/versions.env"

artifact="asterisk-${ASTERISK_VERSION}-linux-x86_64"
tarball="$here/dist/$artifact.tar.gz"
deps="$here/dist/$artifact.runtime-deps.txt"
if [ ! -f "$tarball" ] || [ ! -f "$deps" ]; then
    echo "artefatti mancanti in $here/dist: eseguire prima build.sh" >&2
    exit 1
fi

run_tool() {
    cargo run --quiet --manifest-path "$repo/Cargo.toml" -p yggdrasil-tools --bin "$1" -- "${@:2}"
}

run_tool yggdrasil-sign verify "$YGGDRASIL_VERIFY_KEY" "$tarball"

work=$(mktemp -d "$here/dist/smoke.XXXXXX")
cleanup() { rm -rf "$work"; }
trap cleanup EXIT

install_dir="$work/data/versions/asterisk/$ASTERISK_VERSION"
mkdir -p "$install_dir"
# Il tarball firmato ha dati dopo il flusso gzip (la firma): gzip li segnala
# con codice 2, che qui non è un errore.
gzip -dc "$tarball" 2>/dev/null | tar -x -C "$install_dir" || true
if [ ! -x "$install_dir/asterisk" ]; then
    echo "estrazione fallita: $install_dir/asterisk assente o non eseguibile" >&2
    exit 1
fi

ari_port=8088
ari_user=smoke
ari_password=smoke-password
run_tool yggdrasil-asterisk-config \
    --data-dir "$work/data" --config-dir "$work/etc" \
    --version "$ASTERISK_VERSION" \
    --ari-port "$ari_port" --ari-username "$ari_user" --ari-password "$ari_password"

packages=$(grep -v '^#' "$deps" | tr '\n' ' ')

docker run --rm \
    -v "$here/container-smoke.sh:/container-smoke.sh:ro" \
    -v "$work:$work" \
    -e WORK="$work" \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e ARI_PORT="$ari_port" \
    -e ARI_USER="$ari_user" \
    -e ARI_PASSWORD="$ari_password" \
    -e HOST_UID="$(id -u)" \
    -e HOST_GID="$(id -g)" \
    -e RUNTIME_PACKAGES="$packages" \
    "$DEBIAN_SLIM_IMAGE" \
    bash /container-smoke.sh
