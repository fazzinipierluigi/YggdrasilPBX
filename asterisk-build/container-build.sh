#!/usr/bin/env bash
# Eseguito DENTRO il container di build (debian:12), come root.
# Variabili attese: ASTERISK_VERSION, ASTERISK_SOURCE_URL,
# ASTERISK_SOURCE_SHA256, ARTIFACT_NAME, HOST_UID, HOST_GID. Output in /out.
set -euo pipefail
trap 'echo "errore alla riga $LINENO: $BASH_COMMAND" >&2' ERR

REQUIRED_MODULES="chan_pjsip res_pjsip res_pjsip_session res_ari res_ari_asterisk res_http_websocket res_stasis app_dial app_queue pbx_config"

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends ca-certificates curl build-essential patchelf file

mkdir -p /work/src
cd /work
curl -fsSL -o asterisk.tar.gz "$ASTERISK_SOURCE_URL"
echo "$ASTERISK_SOURCE_SHA256  asterisk.tar.gz" | sha256sum -c -
tar -xzf asterisk.tar.gz -C src --strip-components=1
cd src

contrib/scripts/install_prereq install
./configure --prefix=/opt/asterisk --with-jansson-bundled --with-pjproject-bundled
make menuselect.makeopts
enable_args=""
for module in $REQUIRED_MODULES; do
    enable_args="$enable_args --enable $module"
done
# shellcheck disable=SC2086
menuselect/menuselect $enable_args menuselect.makeopts
make -j"$(nproc)"
make install DESTDIR=/stage

# Layout del tarball: `asterisk` alla radice, `lib/`, `modules/`.
pkg=/work/pkg
mkdir -p "$pkg/lib" "$pkg/modules"
cp /stage/opt/asterisk/sbin/asterisk "$pkg/asterisk"
cp -a /stage/opt/asterisk/lib/libasterisk*.so* "$pkg/lib/"
cp /stage/opt/asterisk/lib/asterisk/modules/*.so "$pkg/modules/"
# Dati statici (astdatadir): documentazione XML e definizioni rest-api di ARI.
cp -a /stage/opt/asterisk/var/lib/asterisk "$pkg/data"
for required in data/documentation/core-en_US.xml data/rest-api/resources.json; do
    if [ ! -f "$pkg/$required" ]; then
        echo "dato statico richiesto assente: $required" >&2
        exit 1
    fi
done

for module in $REQUIRED_MODULES; do
    if [ ! -f "$pkg/modules/$module.so" ]; then
        echo "modulo richiesto non compilato: $module" >&2
        exit 1
    fi
done

# Rilocabilità: librerie cercate rispetto alla posizione del file.
patchelf --set-rpath '$ORIGIN/lib' "$pkg/asterisk"
for lib in "$pkg"/lib/*.so*; do
    [ -L "$lib" ] || patchelf --set-rpath '$ORIGIN' "$lib"
done
for module in "$pkg"/modules/*.so; do
    patchelf --set-rpath '$ORIGIN/../lib' "$module"
done

# Prova della rilocabilità: senza LD_LIBRARY_PATH nessuna dipendenza deve mancare.
unset LD_LIBRARY_PATH
missing=$(ldd "$pkg/asterisk" "$pkg"/modules/*.so "$pkg"/lib/*.so* 2>&1 | grep 'not found' || true)
if [ -n "$missing" ]; then
    echo "dipendenze non risolte via rpath \$ORIGIN:" >&2
    echo "$missing" >&2
    exit 1
fi

# Librerie di sistema richieste a runtime e pacchetti che le forniscono.
deps_file="/out/$ARTIFACT_NAME.runtime-deps.txt"
{
    echo "# Pacchetti Debian 12 richiesti a runtime da Asterisk $ASTERISK_VERSION."
    echo "# Generato da asterisk-build/container-build.sh con ldd + dpkg -S."
    { ldd "$pkg/asterisk" "$pkg"/modules/*.so "$pkg"/lib/*.so* 2>/dev/null || true; } \
        | awk '/=> \// { print $3 }' \
        | sort -u \
        | grep -v "^$pkg/" \
        | while read -r library; do
            # Con usrmerge dpkg conosce il percorso /lib/..., non quello risolto in /usr/lib/...
            owner=$(dpkg -S "$library" 2>/dev/null || dpkg -S "$(readlink -f "$library")" 2>/dev/null) || {
                echo "nessun pacchetto Debian fornisce $library" >&2
                exit 1
            }
            echo "$owner" | head -n1 | cut -d: -f1
        done \
        | sort -u
} > "$deps_file"
if ! grep -qv '^#' "$deps_file"; then
    echo "nessun pacchetto di runtime individuato in $deps_file" >&2
    exit 1
fi

tar -C "$pkg" -czf "/out/$ARTIFACT_NAME.tar.gz" .
chown "$HOST_UID:$HOST_GID" "/out/$ARTIFACT_NAME.tar.gz" "$deps_file"
