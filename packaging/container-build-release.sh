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

# Binari statici (musl): non dipendono dalla libc del sistema che li esegue.
# Oltre ai due della release, gli strumenti che gli script di asterisk-build/
# eseguono (e che i test di installazione eseguiranno in container Alpine e
# AlmaLinux 8) finiscono in /out/tools/.
cd /src
CARGO_TARGET_DIR=/out/cache/target cargo build --release --locked \
    --target x86_64-unknown-linux-musl \
    -p yggdrasil-server --bin yggdrasil \
    -p yggdrasil-tools --bin yggdrasil-sign \
    -p yggdrasil-tools --bin yggdrasil-asterisk-config \
    -p yggdrasil-tools --bin yggdrasil-ari-ping

release=/out/cache/target/x86_64-unknown-linux-musl/release
mkdir -p /out/tools
cp "$release/yggdrasil" /out/yggdrasil
cp "$release/yggdrasil-sign" /out/yggdrasil-sign-linux-x86_64
cp "$release/yggdrasil-sign" /out/tools/yggdrasil-sign
cp "$release/yggdrasil-asterisk-config" /out/tools/yggdrasil-asterisk-config
cp "$release/yggdrasil-ari-ping" /out/tools/yggdrasil-ari-ping

# Controllo di sanità: i binari devono essere statici. Un interprete dinamico
# (INTERP) o una dipendenza (NEEDED) significa che la libc di sistema è rientrata.
for binary in /out/yggdrasil /out/yggdrasil-sign-linux-x86_64 /out/tools/*; do
    if readelf -lW "$binary" | grep -q 'INTERP'; then
        echo "$binary ha un interprete dinamico: non è statico" >&2; exit 1
    fi
    if readelf -dW "$binary" | grep -q 'NEEDED'; then
        echo "$binary dipende da librerie condivise" >&2; exit 1
    fi
done
