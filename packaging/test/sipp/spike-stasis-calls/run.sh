#!/usr/bin/env bash
# Prova usa e getta su Asterisk reale (Fase 4, pezzo 4, Task 1): chiamate
# degli interni in Stasis (ADR-0005). Il driver ARI di spike.py fa la parte
# dell'applicazione yggdrasil-calls (guardia, bridge mixing, gamba Local con
# create e dial, esito con SHARED) e registra gli eventi come run_events
# (app yggdrasil, subscribeAll) per le fixture del registro chiamate. Tutto
# gira in un container senza rete: Asterisk del tarball, i telefoni e il
# trunk (UA SIP minimo in Python) e il driver ARI.
#   packaging/test/sipp/spike-stasis-calls/run.sh [prova…]
# Prove: v1 … v10 e fx (fixture); predefinito: tutte. Gli esiti vanno in
# packaging/test/sipp/spike-stasis-calls/out/ (ignorata da git), le fixture
# in out/fixtures/. Ogni fatto verificato stampa PASS o FAIL; il codice
# d'uscita è 1 se c'è un FAIL.
# Il `docker build` (../Dockerfile.spike, comune alle prove che generano
# fixture) scarica pacchetti Debian: serve la rete, oppure la cache
# dell'immagine. La prova gira senza rete.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
# shellcheck source=/dev/null
. "$root/asterisk-build/versions.env"
tarball="$root/asterisk-build/dist/asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"
[ -f "$tarball" ] || { echo "tarball assente: $tarball" >&2; exit 1; }

image=yggdrasil-spike-stasis-calls:latest
docker build -q --build-arg BASE="$DEBIAN_IMAGE" -f "$here/../Dockerfile.spike" -t "$image" "$here" > /dev/null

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
