#!/usr/bin/env bash
# Eseguito DENTRO il container di build (debian:12), come root.
# Variabili attese: RUST_TOOLCHAIN, HOST_UID, HOST_GID. Sorgenti in /src
# (sola lettura), output in /out, cache di cargo in /out/cache.
set -euo pipefail

trap 'chown -R "$HOST_UID:$HOST_GID" /out' EXIT

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends ca-certificates curl build-essential pkg-config musl-tools

export RUSTUP_HOME=/out/cache/rustup CARGO_HOME=/out/cache/cargo
export PATH="$CARGO_HOME/bin:$PATH"
if [ ! -x "$CARGO_HOME/bin/cargo" ]; then
    curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain "$RUST_TOOLCHAIN"
fi
rustup default "$RUST_TOOLCHAIN"
rustup target add x86_64-unknown-linux-musl

# yggdrasil incorpora il sito della UI web, /src/target/site, costruito da
# build-release.sh (packaging/ui/build-site.sh) prima di avviare questo
# container: senza, la compilazione si ferma (crates/yggdrasil-server/build.rs).
# LEPTOS_OUTPUT_NAME arriva da /src/.cargo/config.toml.
#
# Binari statici (musl): non dipendono dalla libc del sistema che li esegue.
# Oltre ai due della release, gli strumenti che gli script di asterisk-build/
# eseguono (e che i test di installazione eseguiranno in container Alpine e
# AlmaLinux 8) finiscono in /out/tools/.
#
# muspell (esecutore isolato degli script, ADR-0008) incorpora QuickJS-NG,
# compilato in C da rquickjs-sys con cc: per il target musl serve musl-gcc
# (pacchetto musl-tools), altrimenti cc cerca x86_64-linux-musl-gcc.
#
# muspell incorpora anche RustPython (Fase 5, pezzo 5): `pymath` dichiara
# `#[link(name = "m")]` e il linker, che per il target musl usa la `libc.a`
# della toolchain (self-contained) ma cerca `-lm` nei percorsi di sistema,
# troverebbe la `libm.a` di glibc («undefined reference to errno»). In musl la
# libm sta già in `libc.a` e la `libm.a` del pacchetto musl-dev è vuota: una
# cartella che contiene solo quella soddisfa `-lm` senza portare altro. Mai
# `-L native=/usr/lib/x86_64-linux-musl`: da lì arriverebbe anche la `libc.a`
# di Debian al posto di quella della toolchain (verificato con la mappa del
# linker, docs/progress/tasks/2026-12-19-prova-python.md).
musl_libm=/tmp/musl-libm
mkdir -p "$musl_libm"
cp /usr/lib/x86_64-linux-musl/libm.a "$musl_libm/libm.a"
cd /src
CC_x86_64_unknown_linux_musl=musl-gcc \
CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS="-L native=$musl_libm" \
CARGO_TARGET_DIR=/out/cache/target cargo build --release --locked \
    --target x86_64-unknown-linux-musl \
    -p yggdrasil-server --bin yggdrasil \
    -p yggdrasil-tools --bin yggdrasil-sign \
    -p yggdrasil-tools --bin yggdrasil-asterisk-config \
    -p yggdrasil-tools --bin yggdrasil-ari-ping \
    -p muspell --bin muspell

release=/out/cache/target/x86_64-unknown-linux-musl/release
binaries=(yggdrasil yggdrasil-sign yggdrasil-asterisk-config yggdrasil-ari-ping muspell)

# Controllo di sanità, PRIMA di copiare qualunque cosa in /out: i binari devono
# essere statici. Un interprete dinamico (INTERP) o una dipendenza (NEEDED)
# significa che la libc di sistema è rientrata. L'output di readelf viene letto
# per intero in una variabile e cercato dopo: con `readelf | grep -q` e
# pipefail, un SIGPIPE a readelf (codice 141) renderebbe falso l'`if` e un
# binario dinamico passerebbe in silenzio.
check_static() {
    local binary="$1" headers dynamic
    headers=$(readelf -lW "$binary") || { echo "readelf -l fallito su $binary" >&2; return 1; }
    dynamic=$(readelf -dW "$binary") || { echo "readelf -d fallito su $binary" >&2; return 1; }
    case "$headers" in
    *INTERP*) echo "$binary ha un interprete dinamico: non è statico" >&2; return 1 ;;
    esac
    case "$dynamic" in
    *NEEDED*) echo "$binary dipende da librerie condivise" >&2; return 1 ;;
    esac
}
for binary in "${binaries[@]}"; do
    check_static "$release/$binary" || exit 1
done

# Budget di muspell (Fase 5, pezzo 5): con RustPython il binario statico deve
# restare entro 36 MiB (37 748 736 byte). Controllo prima di copiare in /out.
muspell_budget=37748736
muspell_size=$(stat -c %s "$release/muspell")
echo "muspell: $muspell_size byte (budget $muspell_budget)"
if [ "$muspell_size" -gt "$muspell_budget" ]; then
    echo "muspell supera il budget di 36 MiB ($muspell_size > $muspell_budget byte)" >&2
    exit 1
fi

mkdir -p /out/tools
cp "$release/yggdrasil" /out/yggdrasil
cp "$release/muspell" /out/muspell
cp "$release/yggdrasil-sign" /out/yggdrasil-sign-linux-x86_64
cp "$release/yggdrasil-sign" /out/tools/yggdrasil-sign
cp "$release/yggdrasil-asterisk-config" /out/tools/yggdrasil-asterisk-config
cp "$release/yggdrasil-ari-ping" /out/tools/yggdrasil-ari-ping
