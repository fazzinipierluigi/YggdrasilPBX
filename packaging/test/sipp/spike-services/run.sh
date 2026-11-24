#!/usr/bin/env bash
# Prova usa e getta su Asterisk reale (Fase 2, pezzo 4, Task 1): trasferimento
# assistito verso un canale in Stasis, TIMEOUT(absolute) in Stasis,
# trasferimenti da un bridge mixing di ARI, canali vivi con il solo WebSocket
# chiuso. Tutto gira in un container senza rete: Asterisk del tarball, i
# telefoni (spike.py, UA SIP minimo in Python) e il driver ARI.
#   packaging/test/sipp/spike-services/run.sh [prova…]
# Le prove sono a0 a1 a2 a3 b1 b2 c1 c2 c3 d (predefinito: tutte). Gli esiti vanno in
# packaging/test/sipp/spike-services/out/ (ignorata da git). Ogni fatto
# verificato stampa PASS o FAIL; il codice d'uscita è 1 se c'è un FAIL.
# Il `docker build` scarica pacchetti Debian: serve la rete, oppure l'immagine
# yggdrasil-spike-services:latest già presente. La prova gira senza rete.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
# shellcheck source=/dev/null
. "$root/asterisk-build/versions.env"
tarball="$root/asterisk-build/dist/asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"
[ -f "$tarball" ] || { echo "tarball assente: $tarball" >&2; exit 1; }

image=yggdrasil-spike-services:latest
docker build -q --build-arg BASE="$DEBIAN_IMAGE" -t "$image" "$here" > /dev/null

out="$here/out"
rm -rf "$out"
mkdir -p "$out"
docker run --rm --network none \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
    -v "$tarball:/dist/asterisk.tar.gz:ro" \
    -v "$here:/spike:ro" \
    -v "$out:/out" \
    "$image" bash /spike/inside.sh "$@"
