#!/usr/bin/env bash
# Compila yggdrasil (statico, musl) in un container Debian 12 e produce in packaging/dist/ il
# tarball firmato e lo strumento di verifica. Prima costruisce il sito della
# UI web (packaging/ui/build-site.sh, nel container degli strumenti della UI),
# che il binario incorpora. Richiede Docker, rete e la chiave privata di firma:
#   YGGDRASIL_SIGNING_KEY=/percorso/chiave.priv packaging/build-release.sh
# YGGDRASIL_RELEASE_VERSION (facoltativa): versione della release al posto di
# quella di crates/yggdrasil-server/Cargo.toml.
set -euo pipefail
# Classi di caratteri ([A-Za-z], [0-9]) uguali per tutti: con una lingua come
# it_IT.UTF-8 un intervallo accetterebbe anche lettere accentate.
export LC_ALL=C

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

# Solo la sezione [package]: altre sezioni potrebbero avere una chiave "version".
version=$(sed -n '/^\[package\]/,/^\[/{s/^version = "\(.*\)"$/\1/p}' "$repo/crates/yggdrasil-server/Cargo.toml" | head -n1)
if [ -z "$version" ]; then
    echo "versione di yggdrasil-server non trovata in Cargo.toml" >&2
    exit 1
fi
# Versione della release (il tag): sostituisce quella di Cargo.toml nel nome
# del tarball e in VERSION. Stessa regola che install.sh applica a VERSION;
# il controllo avviene prima di avviare qualunque container.
if [ -n "${YGGDRASIL_RELEASE_VERSION:-}" ]; then
    if ! [[ "$YGGDRASIL_RELEASE_VERSION" =~ ^[0-9A-Za-z.+-]+$ ]] || [[ "$YGGDRASIL_RELEASE_VERSION" == .* ]]; then
        echo "YGGDRASIL_RELEASE_VERSION non valida (${YGGDRASIL_RELEASE_VERSION@Q}): ammessi lettere, cifre, '.', '+' e '-', non può iniziare con '.'" >&2
        exit 1
    fi
    version="$YGGDRASIL_RELEASE_VERSION"
fi

dist="$here/dist"
mkdir -p "$dist/cache"
artifact="yggdrasil-${version}-linux-x86_64"
tarball="$dist/$artifact.tar.gz"
unsigned="$tarball.unsigned"
rm -f "$unsigned" "$tarball" "$dist/yggdrasil" "$dist/muspell" "$dist/yggdrasil-sign-linux-x86_64" "$dist/yggdrasil-sign-linux-x86_64.sha256"
rm -rf "$dist/tools"

stage="$dist/stage"
name="yggdrasil-build-release-$$"
completed=0
cleanup() {
    docker rm -f "$name" >/dev/null 2>&1 || true
    rm -rf "$stage" "$dist/yggdrasil" "$dist/muspell" "$unsigned"
    # Build non arrivata in fondo: nessun binario resta in dist/ (gli
    # strumenti di dist/tools sono usati dagli smoke test, che altrimenti
    # eseguirebbero binari non verificati o di una build precedente).
    if [ "$completed" -ne 1 ]; then
        rm -rf "$dist/tools"
        rm -f "$tarball" "$dist/yggdrasil-sign-linux-x86_64" "$dist/yggdrasil-sign-linux-x86_64.sha256"
    fi
}
# Su INT/TERM il trap esce con un codice diverso da 0; EXIT esegue la pulizia
# (anche dopo un errore: nessun residuo in dist/).
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Sito della UI web in target/site, sempre ricostruito: il binario incorpora
# quello che trova (crates/yggdrasil-server/build.rs si ferma se manca), quindi
# un sito di una build precedente finirebbe nella release. Stesse immagine e
# versioni degli strumenti di packaging/ui/ (Dockerfile e versions.env).
"$here/ui/build-site.sh"

# docker run in background + wait: il trap scatta subito anche su INT/TERM,
# senza dipendere dal process group in cui timeout mette docker.
timeout -k 10 3600 docker run --rm --init --name "$name" \
    -v "$repo:/src:ro" \
    -v "$here/container-build-release.sh:/container-build-release.sh:ro" \
    -v "$dist:/out" \
    -e RUST_TOOLCHAIN="$RUST_TOOLCHAIN" \
    -e HOST_UID="$(id -u)" \
    -e HOST_GID="$(id -g)" \
    "$DEBIAN_IMAGE" \
    bash /container-build-release.sh &
wait $!

rm -rf "$stage"
mkdir -p "$stage"
install -m 0755 "$dist/yggdrasil" "$stage/yggdrasil"
# Esecutore isolato degli script (ADR-0008): stessa versione di yggdrasil,
# accanto a lui in versions/<ver>/ (il server lo cerca accanto a se stesso).
install -m 0755 "$dist/muspell" "$stage/muspell"
# Licenze dei componenti incorporati in muspell: libreria standard di Python
# (PSF), malachite (LGPL-3.0, che incorpora la GPL-3.0) e l'elenco delle terze
# parti con l'avviso del ricollegamento.
install -d -m 0755 "$stage/licenses"
install -m 0644 "$repo/muspell/pylib/PSF-LICENSE" "$stage/licenses/PSF-LICENSE"
for f in LGPL-3.0 GPL-3.0 THIRD-PARTY.md; do
    install -m 0644 "$here/licenses/$f" "$stage/licenses/$f"
done
install -m 0644 "$here/yggdrasil.service" "$stage/yggdrasil.service"
install -m 0755 "$here/yggdrasil.openrc" "$stage/yggdrasil.openrc"
install -m 0755 "$here/yggdrasil-openrc-launcher.sh" "$stage/yggdrasil-openrc-launcher.sh"
printf '%s\n' "$version" > "$stage/VERSION"
chmod 0644 "$stage/VERSION"

# Tarball riproducibile: proprietario 0/0, ordine dei file e mtime fissi
# (SOURCE_DATE_EPOCH, altrimenti la data del commit), niente voce "./",
# gzip senza nome e data.
epoch="${SOURCE_DATE_EPOCH:-$(git -C "$repo" log -1 --format=%ct)}"
tar --owner=0 --group=0 --numeric-owner --sort=name --mtime="@$epoch" \
    -C "$stage" -cf - VERSION licenses/GPL-3.0 licenses/LGPL-3.0 licenses/PSF-LICENSE licenses/THIRD-PARTY.md muspell yggdrasil yggdrasil-openrc-launcher.sh yggdrasil.openrc yggdrasil.service \
    | gzip -n > "$unsigned"
rm -rf "$stage" "$dist/yggdrasil" "$dist/muspell"

cargo run --quiet --locked --manifest-path "$repo/Cargo.toml" -p yggdrasil-tools --bin yggdrasil-sign -- \
    sign "$YGGDRASIL_SIGNING_KEY" "$unsigned"
(cd "$dist" && sha256sum yggdrasil-sign-linux-x86_64 > yggdrasil-sign-linux-x86_64.sha256)

# Budget del tarball firmato (Fase 5, pezzo 6: driver dei database negli
# script). Soglia = misura del Task 1 più il 5 %: ⌈102 102 848 × 1,05⌉ =
# 107 207 991 byte (docs/progress/tasks/2026-12-19-prova-db.md). La misura
# del Task 1 conteneva una sonda dei quattro driver, non il codice vero dei
# motori: il Task 14 rimisura il tarball dopo l'unione dei motori e corregge
# la soglia se serve. Il controllo sta qui e non in container-build-release.sh
# perché il tarball nasce qui, fuori dal container; oltre la soglia la build
# fallisce e la pulizia toglie il tarball da dist/.
tarball_budget=107207991
tarball_size=$(stat -c %s "$unsigned")
echo "tarball: $tarball_size byte (budget $tarball_budget)"
if [ "$tarball_size" -gt "$tarball_budget" ]; then
    echo "il tarball supera il budget di $tarball_budget byte ($tarball_size byte)" >&2
    exit 1
fi
mv "$unsigned" "$tarball"
completed=1

echo "tarball firmato: $tarball"
echo "strumento di verifica: $dist/yggdrasil-sign-linux-x86_64"
