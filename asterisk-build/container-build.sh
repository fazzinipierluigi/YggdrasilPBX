#!/usr/bin/env bash
# Eseguito DENTRO il container di build (debian:12), come root.
# Variabili attese: ASTERISK_VERSION, ASTERISK_SOURCE_URL,
# ASTERISK_SOURCE_SHA256, ARTIFACT_NAME, HOST_UID, HOST_GID. Output in /out.
set -euo pipefail
trap 'echo "errore alla riga $LINENO: $BASH_COMMAND" >&2' ERR

# Il tarball esce con un nome provvisorio: build.sh gli dà il nome finale
# solo dopo la firma riuscita.
tarball="/out/$ARTIFACT_NAME.tar.gz.unsigned"
deps_file="/out/$ARTIFACT_NAME.runtime-deps.txt"

# I file scritti in /out passano all'utente dell'host anche quando lo script
# fallisce: altrimenti resterebbero di root nella directory dell'host.
give_output_to_host_user() {
    for output in "$tarball" "$deps_file"; do
        if [ -e "$output" ]; then
            chown "$HOST_UID:$HOST_GID" "$output" || true
        fi
    done
}
trap give_output_to_host_user EXIT

REQUIRED_MODULES="chan_pjsip res_pjsip res_pjsip_session res_ari res_ari_asterisk res_http_websocket res_stasis app_dial app_queue pbx_config res_ari_channels res_ari_bridges res_ari_endpoints res_ari_applications res_ari_events res_pjsip_registrar res_pjsip_outbound_registration res_pjsip_authenticator_digest res_pjsip_endpoint_identifier_user res_pjsip_sdp_rtp res_rtp_asterisk"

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
# `ldd` gira file per file: se fallisce su un file che deve essere dinamico
# la build si ferma con il nome del file, invece di proseguire con un elenco
# di dipendenze incompleto.
unset LD_LIBRARY_PATH
elf_files=("$pkg/asterisk" "$pkg"/modules/*.so)
for lib in "$pkg"/lib/*.so*; do
    [ -L "$lib" ] || elf_files+=("$lib")
done
ldd_output=/work/ldd-output.txt
: > "$ldd_output"
for elf in "${elf_files[@]}"; do
    if ! resolved=$(ldd "$elf" 2>&1); then
        echo "ldd fallito su $elf:" >&2
        echo "$resolved" >&2
        exit 1
    fi
    printf '%s\n' "$resolved" | sed "s|^|$elf:|" >> "$ldd_output"
done
if grep 'not found' "$ldd_output" >&2; then
    echo "dipendenze non risolte via rpath \$ORIGIN (elenco sopra)" >&2
    exit 1
fi

# Librerie di sistema richieste a runtime e pacchetti che le forniscono.
libraries=/work/runtime-libraries.txt
awk '/=> \// { print $(NF-1) }' "$ldd_output" | sort -u | { grep -v "^$pkg/" || true; } > "$libraries"
packages=/work/runtime-packages.txt
: > "$packages"
while read -r library; do
    # Con usrmerge dpkg conosce il percorso /lib/..., non quello risolto in /usr/lib/...
    owner=$(dpkg -S "$library" 2>/dev/null || dpkg -S "$(readlink -f "$library")" 2>/dev/null) || {
        echo "nessun pacchetto Debian fornisce $library" >&2
        exit 1
    }
    # `dpkg -S` stampa `pacchetto: percorso`, `pacchetto:arch: percorso` oppure,
    # per un file di più pacchetti, `a, b: percorso`: una riga per pacchetto,
    # senza architettura, spazi né virgole.
    names=$(printf '%s\n' "$owner" \
        | { grep -v '^diversion ' || true; } \
        | sed 's|: /.*$||' \
        | tr ',' '\n' \
        | sed 's/^ *//; s/ *$//; s/:[^:]*$//')
    if [ -z "$names" ]; then
        echo "risposta di dpkg -S non interpretabile per $library: $owner" >&2
        exit 1
    fi
    while read -r name; do
        if ! [[ "$name" =~ ^[a-z0-9][a-z0-9+.-]*$ ]]; then
            echo "nome di pacchetto non valido per $library: '$name' (da: $owner)" >&2
            exit 1
        fi
        echo "$name" >> "$packages"
    done <<< "$names"
done < "$libraries"
{
    echo "# Pacchetti Debian 12 richiesti a runtime da Asterisk $ASTERISK_VERSION."
    echo "# Generato da asterisk-build/container-build.sh con ldd + dpkg -S."
    sort -u "$packages"
} > "$deps_file"
if ! grep -qv '^#' "$deps_file"; then
    echo "nessun pacchetto di runtime individuato in $deps_file" >&2
    exit 1
fi

tar -C "$pkg" -czf "$tarball" .
