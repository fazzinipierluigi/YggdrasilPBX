#!/usr/bin/env bash
# Prova usa e getta su Asterisk reale (Fase 4, pezzo 6, Task 1): non
# disturbare del centralino (chiave AstDB, spia `Custom:`, codici, control
# context `ygg-dnd`, uscita «nessuna risposta», ring group, code, postazioni)
# e la sincronizzazione nativa dei telefoni (`as-feature-event`, V1). Il
# driver ARI di spike.py fa la parte dell'applicazione yggdrasil-calls
# (chiamate del pezzo 4) e del server (richieste a `ygg-dnd`), e registra gli
# eventi come run_events (app yggdrasil, subscribeAll) per le fixture del
# registro chiamate. Tutto gira in un container senza rete: Asterisk del
# tarball, i telefoni e il trunk (UA SIP minimo in Python), SIPp e il driver.
#   packaging/test/sipp/spike-presence-dnd/run.sh [prova…]
# Prove: v1 … v8 e fx (fixture, V9); predefinito: tutte. Gli esiti vanno in
# packaging/test/sipp/spike-presence-dnd/out/ (ignorata da git), le fixture
# in out/fixtures/. Ogni fatto verificato stampa PASS o FAIL; il codice
# d'uscita è 1 se c'è un FAIL.
# Il `docker build` (../Dockerfile.spike, comune alle prove che generano
# fixture) scarica pacchetti Debian: serve la rete, oppure la cache
# dell'immagine. La prova gira senza rete, in un container col nome legato al
# PID, tolto alla fine (--rm).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
# shellcheck source=/dev/null
. "$root/asterisk-build/versions.env"
tarball="$root/asterisk-build/dist/asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"
[ -f "$tarball" ] || { echo "tarball assente: $tarball" >&2; exit 1; }

image=yggdrasil-spike-presence-dnd:latest
docker build -q --build-arg BASE="$DEBIAN_IMAGE" -f "$here/../Dockerfile.spike" -t "$image" "$here" > /dev/null

out="$here/out"
rm -rf "$out"
mkdir -p "$out"
docker run --rm --network none --name "yggdrasil-spike-presence-dnd-$$" \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
    -v "$tarball:/dist/asterisk.tar.gz:ro" \
    -v "$here:/spike:ro" \
    -v "$out:/out" \
    "$image" bash /spike/inside.sh "$@"
