#!/usr/bin/env bash
# Prova usa e getta su Asterisk reale (Fase 2, pezzo 6, Task 1): registrazione
# per regola (MixMonitor con b), tasto *1 (automixmon con X/x di Dial e
# Queue), tasto e regola sulla stessa chiamata, scoperta dei file con gli
# hangup handler, avviso, trasferimenti, registrazione di un bridge ARI e
# permessi dei file con Asterisk non root.
# Tutto gira in un container senza rete: Asterisk del tarball avviato come
# utente «yggdrasil», i telefoni (spike.py, UA SIP minimo in Python con RTP,
# DTMF RFC 4733 e REFER) e il driver ARI.
#   packaging/test/sipp/spike-recordings/run.sh [prova…]
# Le prove sono rule key keyrule announce transfer conference perms
# (predefinito: tutte, in quest'ordine). Gli esiti vanno in
# packaging/test/sipp/spike-recordings/out/ (ignorata da git). Ogni fatto
# verificato stampa PASS o FAIL; il codice d'uscita è 1 se c'è un FAIL.
# Il `docker build` scarica pacchetti Debian: serve la rete, oppure le
# immagini di base già in cache. La prova gira senza rete.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
# shellcheck source=/dev/null
. "$root/asterisk-build/versions.env"
tarball="$root/asterisk-build/dist/asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"
[ -f "$tarball" ] || { echo "tarball assente: $tarball" >&2; exit 1; }

image=yggdrasil-spike-recordings:latest
docker build -q --build-arg BASE="$DEBIAN_IMAGE" -t "$image" "$here" > /dev/null

out="$here/out"
rm -rf "$out"
mkdir -p "$out"
docker run --rm --name yggdrasil-spike-recordings --network none \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
    -v "$tarball:/dist/asterisk.tar.gz:ro" \
    -v "$here:/spike:ro" \
    -v "$out:/out" \
    "$image" bash /spike/inside.sh "$@"
