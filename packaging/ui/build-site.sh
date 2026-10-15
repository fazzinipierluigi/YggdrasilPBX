#!/usr/bin/env bash
# Costruisce il sito della UI web (WASM, JS, CSS, font) in target/site/ con
# cargo-leptos, dentro il container di packaging/ui/Dockerfile: sull'host
# servono solo Docker e la rete (crates.io, release di Tailwind).
#   packaging/ui/build-site.sh
# Esce con 0 solo se esistono target/site/pkg/yggdrasil.{wasm,js,css} e i font
# Inter in target/site/fonts/.
#
# Costruisce solo la parte front-end (--frontend-only): il binario server viene
# compilato dalla build normale (cargo build sull'host, la build musl di
# build-release.sh, la CI), che incorpora il contenuto di target/site e si
# ferma se manca (crates/yggdrasil-server/build.rs). Una build completa di
# cargo-leptos compilerebbe qui anche il server, per glibc e senza usarlo.
# Dopo ogni modifica della UI va rilanciato: cargo vede solo target/site.
set -euo pipefail
export LC_ALL=C

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)

# shellcheck source=../versions.env
. "$repo/packaging/versions.env"
# shellcheck source=versions.env
. "$here/versions.env"

image="yggdrasil-ui-build:${RUST_TOOLCHAIN}-leptos-${CARGO_LEPTOS_VERSION}"
# Cache del container (git-ignored): registro di cargo, target del WASM, HOME.
cache="$here/cache"
site="$repo/target/site"
mkdir -p "$cache/cargo-home" "$cache/target" "$cache/home"

name="yggdrasil-build-site-$$"
completed=0
cleanup() {
    docker rm -f "$name" >/dev/null 2>&1 || true
    # Build non arrivata in fondo: niente sito parziale in target/site.
    if [ "$completed" -ne 1 ]; then
        rm -rf "$site"
    fi
}
# Su INT/TERM il trap esce con un codice diverso da 0; EXIT esegue la pulizia.
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Il Dockerfile non copia file: build senza contesto (Dockerfile da stdin).
docker build \
    --build-arg RUST_TOOLCHAIN="$RUST_TOOLCHAIN" \
    --build-arg RUST_IMAGE_DIGEST="$RUST_IMAGE_DIGEST" \
    --build-arg CARGO_LEPTOS_VERSION="$CARGO_LEPTOS_VERSION" \
    --build-arg UI_CLI_VERSION="$UI_CLI_VERSION" \
    --build-arg WASM_BINDGEN_VERSION="$WASM_BINDGEN_VERSION" \
    --build-arg WASM_OPT_VERSION="$WASM_OPT_VERSION" \
    --build-arg TAILWIND_VERSION="$TAILWIND_VERSION" \
    --build-arg TAILWIND_LINUX_X64_SHA256="$TAILWIND_LINUX_X64_SHA256" \
    -t "$image" - < "$here/Dockerfile"

# docker run in background + wait: il trap scatta subito anche su INT/TERM.
# Utente dell'host: i file prodotti in target/ e nella cache restano suoi.
timeout -k 10 3600 docker run --rm --init --name "$name" \
    --user "$(id -u):$(id -g)" \
    -v "$repo:/src" -w /src \
    -e CARGO_HOME=/src/packaging/ui/cache/cargo-home \
    -e CARGO_TARGET_DIR=/src/packaging/ui/cache/target \
    -e HOME=/src/packaging/ui/cache/home \
    "$image" \
    cargo leptos build --release --project yggdrasil --frontend-only --cargo-locked &
wait $!

missing=0
for f in "$site/pkg/yggdrasil.wasm" "$site/pkg/yggdrasil.js" "$site/pkg/yggdrasil.css" \
    "$site/fonts/InterVariable.woff2" "$site/fonts/InterVariable-Italic.woff2"; do
    if [ ! -s "$f" ]; then
        echo "file del sito mancante o vuoto: $f" >&2
        missing=1
    fi
done
if [ "$missing" -ne 0 ]; then
    exit 1
fi
completed=1

echo "sito della UI: $site"
ls -l "$site/pkg" "$site/fonts"
