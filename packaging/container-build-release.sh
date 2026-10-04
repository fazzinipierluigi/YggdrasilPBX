#!/usr/bin/env bash
# Eseguito DENTRO il container di build (debian:12), come root.
# Variabili attese: RUST_TOOLCHAIN, HOST_UID, HOST_GID. Sorgenti in /src
# (sola lettura), output in /out, cache di cargo in /out/cache.
set -euo pipefail

trap 'chown -R "$HOST_UID:$HOST_GID" /out' EXIT

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends ca-certificates curl build-essential pkg-config

export RUSTUP_HOME=/out/cache/rustup CARGO_HOME=/out/cache/cargo
export PATH="$CARGO_HOME/bin:$PATH"
if [ ! -x "$CARGO_HOME/bin/cargo" ]; then
    curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain "$RUST_TOOLCHAIN"
fi
rustup default "$RUST_TOOLCHAIN"

cd /src
CARGO_TARGET_DIR=/out/cache/target cargo build --release --locked \
    -p yggdrasil-server --bin yggdrasil \
    -p yggdrasil-tools --bin yggdrasil-sign

cp /out/cache/target/release/yggdrasil /out/yggdrasil
cp /out/cache/target/release/yggdrasil-sign /out/yggdrasil-sign-linux-x86_64

# Controllo di sanità: ldd gira nello stesso container della build, quindi non
# può rivelare una glibc troppo nuova (è quella di Debian 12 per costruzione).
# Verifica solo che il binario non dipenda da librerie assenti nell'immagine.
if ldd /out/yggdrasil | grep -q 'not found'; then
    echo "librerie mancanti per il binario yggdrasil" >&2
    ldd /out/yggdrasil >&2
    exit 1
fi
