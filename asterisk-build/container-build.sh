#!/usr/bin/env bash
# Eseguito DENTRO il container di build (debian:12), come root.
# Variabili attese: ASTERISK_VERSION, ASTERISK_SOURCE_URL,
# ASTERISK_SOURCE_SHA256, SOUNDS_BASE_URL, CORE_SOUNDS_VERSION, MOH_VERSION,
# gli SHA-256 dei pacchetti di suoni (CORE_SOUNDS_{IT,EN}_{WAV,G722}_SHA256,
# MOH_OPSOUND_{WAV,G722}_SHA256), ARTIFACT_NAME, HOST_UID, HOST_GID. Output
# in /out.
# File attesi: /asterisk-wrapper.sh (wrapper di avvio) e /check-closure.sh
# (verifica di chiusura), montati da build.sh.
set -euo pipefail
trap 'echo "errore alla riga $LINENO: $BASH_COMMAND" >&2' ERR

# Il tarball esce con un nome provvisorio: build.sh gli dà il nome finale
# solo dopo la firma riuscita.
tarball="/out/$ARTIFACT_NAME.tar.gz.unsigned"

# Il tarball scritto in /out passa all'utente dell'host anche quando lo script
# fallisce: altrimenti resterebbe di root nella directory dell'host.
give_output_to_host_user() {
    if [ -e "$tarball" ]; then
        chown "$HOST_UID:$HOST_GID" "$tarball" || true
    fi
}
trap give_output_to_host_user EXIT

# Applicazioni di chiamata (Fase 2 pezzo 3): riproduzione e registrazione di
# audio (app_playback, app_record, ARI playbacks e recordings con i rispettivi
# res_stasis_*), menu IVR (app_read; Background, WaitExten e SayNumber sono nel
# core), salti con ritorno e condizioni (app_stack, app_exec), musica d'attesa
# (res_musiconhold), formati dei file (format_wav, format_sln per `.sln16`,
# format_pcm per `.g722`) e codec G.722, stato in AstDB (func_db).
#
# Telefono nel browser (Fase 4, pezzo 12): trasporto WebSocket di PJSIP
# (res_pjsip_transport_websocket), che usa il server HTTP di Asterisk.
REQUIRED_MODULES="chan_pjsip res_pjsip res_pjsip_session res_ari res_ari_asterisk res_http_websocket res_stasis app_dial app_queue pbx_config res_ari_channels res_ari_bridges res_ari_endpoints res_ari_applications res_ari_events res_pjsip_registrar res_pjsip_outbound_registration res_pjsip_authenticator_digest res_pjsip_endpoint_identifier_user res_pjsip_sdp_rtp res_rtp_asterisk res_pjsip_endpoint_identifier_ip res_pjsip_outbound_authenticator_digest codec_alaw codec_ulaw func_logic func_callerid func_strings app_verbose app_playback app_record app_read app_stack app_exec res_musiconhold format_wav format_sln format_pcm codec_g722 func_db res_stasis_playback res_stasis_recording res_ari_playbacks res_ari_recordings res_srtp res_pjsip_transport_websocket"

# Pacchetti di suoni ufficiali: `nome<TAB>SHA-256<TAB>cartella sotto data/`.
SOUND_PACKAGES="asterisk-core-sounds-it-wav-$CORE_SOUNDS_VERSION	$CORE_SOUNDS_IT_WAV_SHA256	sounds/it
asterisk-core-sounds-it-g722-$CORE_SOUNDS_VERSION	$CORE_SOUNDS_IT_G722_SHA256	sounds/it
asterisk-core-sounds-en-wav-$CORE_SOUNDS_VERSION	$CORE_SOUNDS_EN_WAV_SHA256	sounds/en
asterisk-core-sounds-en-g722-$CORE_SOUNDS_VERSION	$CORE_SOUNDS_EN_G722_SHA256	sounds/en
asterisk-moh-opsound-wav-$MOH_VERSION	$MOH_OPSOUND_WAV_SHA256	moh
asterisk-moh-opsound-g722-$MOH_VERSION	$MOH_OPSOUND_G722_SHA256	moh"

export DEBIAN_FRONTEND=noninteractive
apt-get update
apt-get install -y --no-install-recommends ca-certificates curl build-essential patchelf file

mkdir -p /work/src
cd /work
curl -fsSL -o asterisk.tar.gz "$ASTERISK_SOURCE_URL"
echo "$ASTERISK_SOURCE_SHA256  asterisk.tar.gz" | sha256sum -c -
tar -xzf asterisk.tar.gz -C src --strip-components=1

# Suoni scaricati qui, con lo SHA-256 fissato: `make install` non ne scarica
# più (vedi menuselect sotto), perché lo farebbe senza verifica.
mkdir -p /work/sounds
while IFS=$'\t' read -r package sha256 _; do
    curl -fsSL -o "/work/sounds/$package.tar.gz" "$SOUNDS_BASE_URL/$package.tar.gz"
    echo "$sha256  /work/sounds/$package.tar.gz" | sha256sum -c -
done <<< "$SOUND_PACKAGES"
cd src

contrib/scripts/install_prereq install
./configure --prefix=/opt/asterisk --with-jansson-bundled --with-pjproject-bundled
make menuselect.makeopts
enable_args=""
for module in $REQUIRED_MODULES; do
    enable_args="$enable_args --enable $module"
done
# I pacchetti di suoni attivi in menuselect per impostazione predefinita
# (inglese GSM, musica d'attesa WAV) si spengono: i suoni entrano più avanti,
# dai file verificati.
# shellcheck disable=SC2086
menuselect/menuselect $enable_args --disable CORE-SOUNDS-EN-GSM --disable MOH-OPSOUND-WAV menuselect.makeopts
make -j"$(nproc)"
make install DESTDIR=/stage

# Layout del tarball: `asterisk` (wrapper di avvio) e `asterisk.bin` (binario
# vero) alla radice, `lib/` (tutte le librerie, glibc e loader compresi),
# `modules/`, `data/`, `LIBRARIES.txt`.
pkg=/work/pkg
mkdir -p "$pkg/lib" "$pkg/modules"
cp /stage/opt/asterisk/sbin/asterisk "$pkg/asterisk.bin"
install -m 0755 /asterisk-wrapper.sh "$pkg/asterisk"
cp -a /stage/opt/asterisk/lib/libasterisk*.so* "$pkg/lib/"
cp /stage/opt/asterisk/lib/asterisk/modules/*.so "$pkg/modules/"
# Dati statici (astdatadir): documentazione XML e definizioni rest-api di ARI.
cp -a /stage/opt/asterisk/var/lib/asterisk "$pkg/data"
# Suoni di sistema in data/sounds/<lingua> e musica d'attesa in data/moh
# (come li installa Asterisk), con i file LICENSE e CREDITS di ogni pacchetto.
# Nient'altro: un suono rimasto da `make install` sarebbe non verificato.
for leftover in "$pkg/data/sounds" "$pkg/data/moh"; do
    if [ -n "$(find "$leftover" -type f 2> /dev/null)" ]; then
        echo "suoni installati da make install nonostante menuselect: $leftover" >&2
        exit 1
    fi
done
while IFS=$'\t' read -r package _ target; do
    mkdir -p "$pkg/data/$target"
    tar -xzf "/work/sounds/$package.tar.gz" -C "$pkg/data/$target" --no-same-owner
done <<< "$SOUND_PACKAGES"
for required in data/documentation/core-en_US.xml data/rest-api/resources.json \
    data/sounds/it/hello-world.wav data/sounds/it/hello-world.g722 \
    data/sounds/en/hello-world.wav data/sounds/en/hello-world.g722 \
    "data/sounds/it/LICENSE-asterisk-core-it-$CORE_SOUNDS_VERSION" \
    "data/sounds/en/LICENSE-asterisk-core-en-$CORE_SOUNDS_VERSION" \
    data/moh/macroform-cold_day.wav data/moh/macroform-cold_day.g722 \
    data/moh/LICENSE-asterisk-moh-opsound-wav; do
    if [ ! -f "$pkg/$required" ]; then
        echo "dato statico richiesto assente: $required" >&2
        exit 1
    fi
done
echo "suoni di sistema: $(find "$pkg/data/sounds" -type f | wc -l) file in data/sounds, $(find "$pkg/data/moh" -type f | wc -l) in data/moh"

for module in $REQUIRED_MODULES; do
    if [ ! -f "$pkg/modules/$module.so" ]; then
        echo "modulo richiesto non compilato: $module" >&2
        exit 1
    fi
done

# Rilocabilità di ciò che Asterisk costruisce: librerie cercate rispetto alla
# posizione del file. `$ORIGIN` è letterale: lo espande il loader, non la shell.
# shellcheck disable=SC2016
{
patchelf --set-rpath '$ORIGIN/lib' "$pkg/asterisk.bin"
for lib in "$pkg"/lib/*.so*; do
    [ -L "$lib" ] || patchelf --set-rpath '$ORIGIN' "$lib"
done
for module in "$pkg"/modules/*.so; do
    patchelf --set-rpath '$ORIGIN/../lib' "$module"
done
}

# Loader di glibc: il wrapper lo invoca per nome, con queste opzioni.
loader_name=ld-linux-x86-64.so.2
system_loader=/lib64/$loader_name
loader_help=$("$system_loader" --help)
for option in --library-path --inhibit-cache --argv0 --list; do
    if ! printf '%s\n' "$loader_help" | grep -- "^  $option" > /dev/null; then
        echo "il loader $system_loader non conosce l'opzione $option usata dal wrapper" >&2
        exit 1
    fi
done

# Origine di ogni file copiato in lib/: `nome<TAB>percorso nel sistema di build`.
origins=/work/library-origins.txt
: > "$origins"
copy_library() {
    local name=$1 source=$2
    if [[ "$name" == */* ]]; then
        echo "nome di libreria con un percorso, non gestito: $name ($source)" >&2
        exit 1
    fi
    # Una variante scelta per la CPU della macchina di build non è portabile.
    case "$source" in
        */glibc-hwcaps/* | */haswell/* | */tls/*)
            echo "libreria risolta in una directory specifica della CPU di build: $source" >&2
            exit 1
            ;;
    esac
    cp -L "$source" "$pkg/lib/$name"
    printf '%s\t%s\n' "$name" "$source" >> "$origins"
}
copy_library "$loader_name" "$system_loader"
chmod 0755 "$pkg/lib/$loader_name"

# Chiusura: ogni libreria risolta fuori da $pkg entra in lib/ con il proprio
# soname (il file vero, seguendo i symlink), glibc compresa. Le librerie
# copiate hanno dipendenze proprie: si ripete finché non ne compaiono di nuove.
# `ldd` gira file per file: se fallisce o non risolve una dipendenza la build
# si ferma con il nome del file.
unset LD_LIBRARY_PATH
declare -A scanned=()
scan_dependencies() {
    local elf=$1 resolved name source
    if ! resolved=$(ldd "$elf" 2>&1); then
        echo "ldd fallito su $elf:" >&2
        echo "$resolved" >&2
        exit 1
    fi
    if printf '%s\n' "$resolved" | grep 'not found' >&2; then
        echo "dipendenze non risolte di $elf (elenco sopra)" >&2
        exit 1
    fi
    while read -r name source; do
        [ -n "$name" ] || continue
        case "$source" in "$pkg"/*) continue ;; esac
        if [ ! -e "$pkg/lib/$name" ]; then
            copy_library "$name" "$source"
            added=$((added + 1))
        fi
    done < <(printf '%s\n' "$resolved" | awk '$2 == "=>" && $3 ~ /^\// { print $1, $3 }')
}

# Librerie del pacchetto libc6 che `ldd` può non vedere: i moduli NSS, che
# glibc apre a runtime con `dlopen`, e le librerie rimaste come stub dopo la
# fusione in libc.so.6 (libdl, librt, libutil, libanl, libpthread...), che una
# libreria non inclusa e più vecchia potrebbe ancora chiedere. Si copiano tutte
# le librerie di libc6 che stanno accanto a libc.so.6, tranne quelle di solo
# debug e profilazione, che si usano con LD_PRELOAD o da un debugger e che il
# wrapper non può mai caricare: libmemusage.so, libpcprofile.so,
# libc_malloc_debug.so.0, libthread_db.so.1.
libc_path=$(ldd "$pkg/asterisk.bin" | awk '$1 == "libc.so.6" && $2 == "=>" { print $3 }')
if [ -z "$libc_path" ]; then
    echo "libc.so.6 non trovata tra le dipendenze di asterisk.bin" >&2
    exit 1
fi
libc_dir=$(dirname "$libc_path")
echo "glibc dell'immagine di build: $(dpkg-query -W -f '${Package} ${Version}' libc6)"
echo "moduli NSS presenti in $libc_dir:"
ls -l "$libc_dir"/libnss_*.so.2
libc6_files=$(dpkg -L libc6)
libc6_copied=0
while read -r libc6_file; do
    case "$libc6_file" in *.so | *.so.*) ;; *) continue ;; esac
    [ "$(dirname "$libc6_file")" = "$libc_dir" ] || continue
    [ -f "$libc6_file" ] || continue
    libc6_name=$(basename "$libc6_file")
    case "$libc6_name" in
        libmemusage.so | libpcprofile.so | libc_malloc_debug.so.0 | libthread_db.so.1) continue ;;
    esac
    if [ ! -e "$pkg/lib/$libc6_name" ]; then
        copy_library "$libc6_name" "$libc6_file"
        libc6_copied=$((libc6_copied + 1))
    fi
done <<< "$libc6_files"
echo "librerie del pacchetto libc6 copiate da $libc_dir: $libc6_copied"
for required in libc.so.6 libnss_files.so.2 libnss_dns.so.2 libdl.so.2 librt.so.1 libutil.so.1 libanl.so.1 libpthread.so.0; do
    if [ ! -f "$pkg/lib/$required" ]; then
        echo "libreria di libc6 attesa e non copiata: $required" >&2
        exit 1
    fi
done

# Moduli gconv di glibc (conversioni di `iconv` diverse da quelle interne):
# glibc li apre con `dlopen` da un percorso assoluto compilato, che fuori da
# Debian non esiste e su Debian contiene i moduli della glibc del sistema.
# Entrano in lib/gconv/ (accanto alla glibc a cui appartengono, dentro la
# directory che la verifica di chiusura già copre) e il wrapper li indica con
# GCONV_PATH. Si copiano i file del pacchetto libc6: `gconv-modules`,
# `gconv-modules.d/`, i moduli e le loro librerie ausiliarie (libJIS, libGB,
# libCNS, libKSC, libISOIR165...). `gconv-modules.cache` non si copia: vale
# solo per il percorso predefinito, glibc la ignora quando GCONV_PATH è
# impostata.
gconv_source="$(readlink -f "$libc_dir")/gconv"
gconv_count=0
while read -r gconv_file; do
    case "$gconv_file" in "$gconv_source"/*) ;; *) continue ;; esac
    [ -f "$gconv_file" ] || continue
    gconv_relative=${gconv_file#"$gconv_source"/}
    [ "$gconv_relative" != gconv-modules.cache ] || continue
    mkdir -p "$(dirname "$pkg/lib/gconv/$gconv_relative")"
    cp -L "$gconv_file" "$pkg/lib/gconv/$gconv_relative"
    printf 'gconv/%s\t%s\n' "$gconv_relative" "$gconv_file" >> "$origins"
    gconv_count=$((gconv_count + 1))
done <<< "$libc6_files"
echo "file gconv del pacchetto libc6 copiati da $gconv_source: $gconv_count"
for required in gconv-modules ISO8859-1.so EUC-JP.so libJIS.so GBK.so libGB.so; do
    if [ ! -f "$pkg/lib/gconv/$required" ]; then
        echo "file gconv atteso e non copiato: $required" >&2
        exit 1
    fi
done

# Vero se il file è un ELF (in lib/ ci sono anche i `.chk` e i file di
# configurazione di gconv).
is_elf() {
    [ "$(head -c 4 "$1" | od -An -tx1 | tr -d ' \n')" = "7f454c46" ]
}
# Vero se il file ha accanto la propria firma `.chk`: sono le librerie di NSS
# di Mozilla che NSS verifica in modalità FIPS. `patchelf` ne cambierebbe i
# byte e invaliderebbe la firma: non si toccano mai.
is_signed() {
    case "$1" in
        *.so) [ -f "${1%.so}.chk" ] ;;
        *) return 1 ;;
    esac
}

pass=0
close_over_dependencies() {
    local lib elf candidates
    while :; do
        pass=$((pass + 1))
        added=0
        candidates=("$pkg/asterisk.bin" "$pkg"/modules/*.so)
        for lib in "$pkg"/lib/*.so*; do
            [ -L "$lib" ] || [ "$lib" = "$pkg/lib/$loader_name" ] || candidates+=("$lib")
        done
        for elf in "${candidates[@]}"; do
            if [ -z "${scanned[$elf]:-}" ]; then
                scan_dependencies "$elf"
                scanned[$elf]=1
            fi
        done
        echo "chiusura delle librerie, passata $pass: $added librerie aggiunte"
        [ "$added" -gt 0 ] || break
    done
}
close_over_dependencies

# Altri plugin aperti con `dlopen`, che `ldd` non vede. Emersi dallo smoke
# test (strace sull'avvio): la libsrtp2 di Debian usa NSS di Mozilla, che
# all'inizializzazione apre libsoftokn3.so e questa libfreeblpriv3.so; senza,
# res_srtp non si inizializza e Asterisk non parte. Si copiano tutti i plugin
# del pacchetto libnss3, con i file `.chk` che NSS verifica in modalità FIPS,
# dalla directory di libnss3.so.
nss3_source=$(awk -F'\t' '$1 == "libnss3.so" { print $2 }' "$origins")
if [ -n "$nss3_source" ]; then
    nss3_dir=$(dirname "$nss3_source")
    for plugin in libsoftokn3.so libsoftokn3.chk libfreeblpriv3.so libfreeblpriv3.chk \
        libfreebl3.so libfreebl3.chk libnssdbm3.so libnssdbm3.chk libnssckbi.so; do
        if [ ! -f "$nss3_dir/$plugin" ]; then
            echo "plugin di NSS atteso e assente: $nss3_dir/$plugin" >&2
            exit 1
        fi
        copy_library "$plugin" "$nss3_dir/$plugin"
    done
    close_over_dependencies
else
    # La build si fermerà più avanti, al controllo delle librerie firmate
    # (senza NSS non ce n'è nessuna): qui lo si dice, perché la causa è questa.
    echo "libnss3.so non è tra le librerie incluse: nessun plugin di NSS da copiare (il controllo delle librerie firmate, più avanti, fermerà la build)"
fi

# rpath/runpath assoluti nelle librerie copiate: punterebbero a directory del
# sistema di build. Si riscrivono, e solo quelli; il loader e libc.so.6 non si
# toccano mai.
while IFS=$'\t' read -r name source; do
    case "$name" in "$loader_name" | libc.so.6) continue ;; esac
    is_elf "$pkg/lib/$name" || continue
    rpath=$(patchelf --print-rpath "$pkg/lib/$name")
    if is_signed "$pkg/lib/$name"; then
        case ":$rpath" in
            *:/*)
                echo "libreria firmata con rpath assoluto, non modificabile: $name ($rpath)" >&2
                exit 1
                ;;
        esac
        continue
    fi
    case ":$rpath" in
        *:/*)
            # shellcheck disable=SC2016
            patchelf --set-rpath '$ORIGIN' "$pkg/lib/$name"
            echo "rpath assoluto riscritto in \$ORIGIN: $name (era: $rpath)"
            ;;
    esac
done < "$origins"

# Directory predefinite del loader (/lib/x86_64-linux-gnu, /usr/lib/x86_64-linux-gnu,
# /lib, /usr/lib): il loader incluso le cercherebbe dopo lib/, e un `dlopen`
# per nome di una libreria assente dal tarball prenderebbe quella del sistema
# (osservato: libnss_myhostname.so.2 di Debian caricata nel processo). Il flag
# ELF DF_1_NODEFLIB sull'oggetto che chiede il caricamento le esclude: si
# imposta su ogni ELF del tarball, glibc e moduli gconv compresi (è libc.so.6
# a fare `dlopen` dei moduli NSS). Non si toccano il loader e le librerie
# firmate di NSS di Mozilla (vedi `is_signed`), che restano senza il flag: ciò
# che aprono con `dlopen` sta in lib/ e si risolve da `--library-path`.
echo "versione di patchelf: $(patchelf --version)"
nodeflib_count=0
signed_count=0
while read -r elf; do
    is_elf "$elf" || continue
    if is_signed "$elf"; then
        echo "libreria firmata, non modificata: ${elf#"$pkg"/}"
        signed_count=$((signed_count + 1))
        continue
    fi
    patchelf --no-default-lib "$elf"
    if ! readelf -d "$elf" | grep 'NODEFLIB' > /dev/null; then
        echo "flag NODEFLIB non impostato da patchelf su $elf" >&2
        exit 1
    fi
    nodeflib_count=$((nodeflib_count + 1))
done < <({
    echo "$pkg/asterisk.bin"
    find "$pkg/modules" -type f -name '*.so'
    find "$pkg/lib" -type f ! -name "$loader_name"
} | sort)
echo "flag NODEFLIB impostato su $nodeflib_count file ELF (tutti tranne il loader e $signed_count librerie firmate)"

# Integrità delle librerie firmate: ogni file che ha un `.chk` accanto, e il
# `.chk` stesso, devono essere byte per byte quelli del sistema di build, e
# questi quelli del pacchetto Debian (md5sums di dpkg). Altrimenti la firma
# che NSS verifica non vale più.
signed_checked=0
for chk in "$pkg"/lib/*.chk; do
    signed="${chk%.chk}.so"
    if [ ! -f "$signed" ]; then
        echo "firma senza libreria: $chk" >&2
        exit 1
    fi
    for file in "$signed" "$chk"; do
        name=$(basename "$file")
        source=$(awk -F'\t' -v name="$name" '$1 == name { print $2 }' "$origins")
        if [ -z "$source" ]; then
            echo "origine sconosciuta per il file firmato $name" >&2
            exit 1
        fi
        if [ "$(sha256sum < "$file")" != "$(sha256sum < "$source")" ]; then
            echo "file firmato modificato rispetto al sistema di build: $name ($source)" >&2
            exit 1
        fi
        # md5sums di dpkg usa il percorso reale, senza la barra iniziale.
        resolved=$(readlink -f "$source")
        package_md5=$({ grep -h "  ${resolved#/}\$" /var/lib/dpkg/info/libnss3*.md5sums || true; } | cut -d' ' -f1)
        if [ -z "$package_md5" ] || [ "$package_md5" != "$(md5sum < "$file" | cut -d' ' -f1)" ]; then
            echo "file firmato diverso da quello del pacchetto Debian (md5sums di dpkg): $name" >&2
            exit 1
        fi
        echo "file firmato identico al pacchetto Debian: $name sha256=$(sha256sum < "$file" | cut -d' ' -f1)"
    done
    signed_checked=$((signed_checked + 1))
done
# Nessuna libreria firmata: i plugin di NSS di Mozilla non sono nel tarball
# (libnss3.so non è più fra le dipendenze). Non è un errore di integrità, ma
# questo controllo e la copia dei plugin vanno rivisti: lo si dice così.
if [ "$signed_count" -lt 1 ]; then
    echo "nessuna libreria firmata (con il proprio .chk) in lib/: i plugin di NSS di Mozilla non sono nel tarball, probabilmente perché libnss3.so non è più fra le librerie incluse; rivedere la copia dei plugin di NSS e questo controllo prima di proseguire" >&2
    exit 1
fi
if [ "$signed_checked" -ne "$signed_count" ]; then
    echo "librerie firmate: $signed_count escluse da patchelf, $signed_checked verificate" >&2
    exit 1
fi

# LIBRARIES.txt: per ogni file di lib/ non costruito da Asterisk, il pacchetto
# Debian d'origine e la versione.
libraries_file="$pkg/LIBRARIES.txt"
{
    echo "# Librerie incluse in lib/ con Asterisk $ASTERISK_VERSION, non costruite da Asterisk."
    echo "# Generato da asterisk-build/container-build.sh con ldd, dpkg -S e dpkg-query -W."
    echo "# Colonne (separate da tabulazione): file in lib/, pacchetto Debian 12, versione."
} > "$libraries_file"
while IFS=$'\t' read -r name source; do
    # Con usrmerge dpkg conosce il percorso /lib/..., non quello risolto in /usr/lib/...
    owner=$(dpkg -S "$source" 2>/dev/null || dpkg -S "$(readlink -f "$source")" 2>/dev/null) || {
        echo "nessun pacchetto Debian fornisce $source" >&2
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
        echo "risposta di dpkg -S non interpretabile per $source: $owner" >&2
        exit 1
    fi
    while read -r package; do
        if ! [[ "$package" =~ ^[a-z0-9][a-z0-9+.-]*$ ]]; then
            echo "nome di pacchetto non valido per $source: '$package' (da: $owner)" >&2
            exit 1
        fi
        version=$(dpkg-query -W -f '${Version}\n' "$package" | sort -u)
        if [ -z "$version" ] || [ "$(printf '%s\n' "$version" | wc -l)" -ne 1 ]; then
            echo "versione non univoca del pacchetto $package per $source: '$version'" >&2
            exit 1
        fi
        printf '%s\t%s\t%s\n' "$name" "$package" "$version"
    done <<< "$names"
done < <(sort "$origins") >> "$libraries_file"
if ! grep -qv '^#' "$libraries_file"; then
    echo "nessuna libreria elencata in $libraries_file" >&2
    exit 1
fi
echo "librerie incluse: $(grep -cv '^#' "$libraries_file") righe in LIBRARIES.txt, $(find "$pkg/lib" -type f | wc -l) file in lib/"

# Verifica di chiusura con il loader INCLUSO: ogni ELF del tarball risolve
# tutto dentro $pkg. Fallisce con il nome del file.
sh /check-closure.sh "$pkg"

# Il wrapper avvia davvero il binario con il loader e le librerie incluse.
wrapper_version=$("$pkg/asterisk" -V)
echo "versione letta tramite il wrapper: $wrapper_version"
if [ "$wrapper_version" != "Asterisk $ASTERISK_VERSION" ]; then
    echo "il wrapper non ha stampato la versione attesa 'Asterisk $ASTERISK_VERSION'" >&2
    exit 1
fi

tar -C "$pkg" -czf "$tarball" .
