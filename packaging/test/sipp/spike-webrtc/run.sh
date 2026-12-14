#!/usr/bin/env bash
# Prova usa e getta su Asterisk reale (Fase 4, pezzo 12a, Task 1): dispositivo
# WebRTC `acme-166.web` registrato via il trasporto `ws` di PJSIP (server HTTP
# di Asterisk in loopback, percorso /ws), accanto al telefono `acme-166`.
#   packaging/test/sipp/spike-webrtc/run.sh [suffisso]
# Il suffisso predefinito è `.web`; `~web` ripete le prove col ripiego del
# Dubbio 1. Gli esiti vanno in packaging/test/sipp/spike-webrtc/out/
# (ignorata da git). Ogni fatto verificato stampa PASS o FAIL; il codice
# d'uscita è 1 se c'è un FAIL. Il `docker build` scarica pacchetti Debian:
# serve la rete, oppure l'immagine yggdrasil-spike-webrtc:latest già
# presente. La prova gira senza rete, in un container con un nome univoco.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
# shellcheck source=/dev/null
. "$root/asterisk-build/versions.env"
tarball="$root/asterisk-build/dist/asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"
[ -f "$tarball" ] || { echo "tarball assente: $tarball" >&2; exit 1; }

image=yggdrasil-spike-webrtc:latest
docker build -q --build-arg BASE="$DEBIAN_IMAGE" -t "$image" "$here" > /dev/null

out="$here/out"
rm -rf "$out"
mkdir -p "$out"
docker run --rm --network none --name "ygg-spike-webrtc-$$" \
    -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" \
    -e SPIKE_SUFFIX="${1:-.web}" \
    -v "$tarball:/dist/asterisk.tar.gz:ro" \
    -v "$here:/spike:ro" \
    -v "$out:/out" \
    "$image" bash /spike/inside.sh
