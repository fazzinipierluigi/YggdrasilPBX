#!/usr/bin/env bash
# Prova usa e getta su Asterisk reale (Fase 2, pezzo 5, Task 1): MWI con
# pollmailboxes dopo una cancellazione fatta sui file, externpassnotify al
# cambio del PIN dal telefono, formato del .txt di un messaggio, e in Stasis
# PIN via DTMF, bridge di attesa con musica e spostamento in un bridge mixing.
# Tutto gira in un container senza rete: Asterisk del tarball, i telefoni
# (spike.py, UA SIP minimo in Python con RTP e DTMF RFC 4733) e il driver ARI.
#   packaging/test/sipp/spike-voicemail/run.sh [prova…]
# Le prove sono mwi pin txt stasis (predefinito: tutte, in quest'ordine: txt
# legge il messaggio lasciato da mwi). Gli esiti vanno in
# packaging/test/sipp/spike-voicemail/out/ (ignorata da git). Ogni fatto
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

image=yggdrasil-spike-voicemail:latest
docker build -q --build-arg BASE="$DEBIAN_IMAGE" -t "$image" "$here" > /dev/null

out="$here/out"
rm -rf "$out"
mkdir -p "$out"
docker run --rm --name yggdrasil-spike-voicemail --network none \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
    -v "$tarball:/dist/asterisk.tar.gz:ro" \
    -v "$here:/spike:ro" \
    -v "$out:/out" \
    "$image" bash /spike/inside.sh "$@"
