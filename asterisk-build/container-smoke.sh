#!/usr/bin/env bash
# Eseguito DENTRO il container pulito del sistema di prova, come root.
# Variabili attese: WORK (directory di lavoro dell'host, montata a un percorso
# corto, con il tarball estratto in data/versions/asterisk/<versione>),
# ASTERISK_VERSION, ARI_PORT, ARI_RELAY_PORT, ARI_USER, ARI_PASSWORD, HOST_UID,
# HOST_GID, HOSTS_NAME (nome presente solo in /etc/hosts del container),
# DNS_NAME (alias del container, risolto solo dal DNS interno di Docker).
# File attesi: /check-closure.sh e /tools/yggdrasil-asterisk-config (statico).
# Nessun pacchetto viene installato per
# Asterisk: solo gli strumenti della prova (curl, socat, setpriv, openssl) e,
# sulla famiglia Debian, i moduli NSS di systemd, che stanno nelle directory
# predefinite del loader incluso e NON devono entrare nel processo.
set -euo pipefail

system_nss=no
if command -v apt-get > /dev/null 2>&1; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y --no-install-recommends ca-certificates curl util-linux socat openssl \
        libnss-systemd libnss-myhostname
    system_nss=yes
elif command -v dnf > /dev/null 2>&1; then
    dnf install -y curl util-linux socat openssl
elif command -v apk > /dev/null 2>&1; then
    apk add --no-cache curl util-linux socat openssl
else
    echo "nessun gestore di pacchetti noto (apt-get, dnf, apk) per gli strumenti della prova" >&2
    exit 1
fi

# Famiglia Debian: i moduli NSS di systemd stanno in una directory predefinita
# del loader incluso e hanno lo stesso soname che glibc cercherebbe. Li si
# nomina in nsswitch.conf per hosts, passwd e group, con `myhostname` PRIMA di
# `dns`: la risoluzione di un nome assente da /etc/hosts li attraversa.
if [ "$system_nss" = yes ]; then
    for module in libnss_systemd.so.2 libnss_myhostname.so.2; do
        found=no
        for dir in /lib/x86_64-linux-gnu /usr/lib/x86_64-linux-gnu; do
            if [ -f "$dir/$module" ]; then
                found=yes
            fi
        done
        if [ "$found" != yes ]; then
            echo "modulo NSS di sistema $module non installato nelle directory predefinite del loader: la prova non è valida" >&2
            exit 1
        fi
    done
    sed -i -E 's/^(passwd|group):.*/\1: files systemd/; s/^hosts:.*/hosts: files myhostname dns/' /etc/nsswitch.conf
    echo "moduli NSS di sistema installati (libnss_systemd, libnss_myhostname) e nominati in /etc/nsswitch.conf"
fi

install_dir="$WORK/data/versions/asterisk/$ASTERISK_VERSION"
log="$WORK/asterisk-stdout.log"
conf="$WORK/etc/asterisk.conf"

echo "sistema: $(sed -n 's/^PRETTY_NAME=//p' /etc/os-release | tr -d '"')"
if [ -e /etc/nsswitch.conf ]; then
    echo "/etc/nsswitch.conf presente:"
    grep -E '^(passwd|group|hosts):' /etc/nsswitch.conf || true
else
    echo "/etc/nsswitch.conf assente"
fi

# glibc del sistema: su Alpine non deve essercene alcuna, e la prova è valida
# solo se è così anche dopo l'installazione degli strumenti.
system_loader=no
for candidate in /lib/ld-linux-x86-64.so.2 /lib64/ld-linux-x86-64.so.2; do
    if [ -e "$candidate" ]; then
        system_loader=yes
        echo "loader glibc del sistema: $candidate"
    fi
done
if [ "$system_loader" = no ]; then
    echo "loader glibc del sistema: assente (né /lib né /lib64 hanno ld-linux-x86-64.so.2)"
fi
if [ -f /etc/alpine-release ] && [ "$system_loader" = yes ]; then
    echo "su Alpine è presente un loader glibc: la prova senza glibc non è valida" >&2
    exit 1
fi

# Ogni ELF del tarball risolve tutto dentro il tarball, anche su questo sistema.
sh /check-closure.sh "$install_dir"

# Vero finché il processo esiste e non è terminato. `kill -0` non basta: un
# figlio terminato e non ancora raccolto con `wait` (zombie) risponde ancora.
is_running() {
    local state
    state=$(sed -n 's/^State:[[:space:]]*\([A-Za-z]\).*/\1/p' "/proc/$1/status" 2>/dev/null || true)
    [ -n "$state" ] && [ "$state" != "Z" ] && [ "$state" != "X" ]
}

as_user() {
    setpriv --reuid="$HOST_UID" --regid="$HOST_GID" --clear-groups "$@"
}
# Comandi della CLI di Asterisk, sempre tramite il wrapper.
asterisk_cli() {
    as_user timeout 60 "$install_dir/asterisk" -C "$conf" -rx "$1"
}

# Configurazione minima generata dal codice reale del supervisor, come
# l'utente che avvierà Asterisk.
as_user /tools/yggdrasil-asterisk-config \
    --data-dir "$WORK/data" --config-dir "$WORK/etc" \
    --version "$ASTERISK_VERSION" \
    --ari-port "$ARI_PORT" --ari-username "$ARI_USER" --ari-password "$ARI_PASSWORD"

# Avvio come utente non root, con lo stesso comando del supervisor e SEMPRE
# tramite il wrapper. La shell intermedia scrive il proprio PID prima di
# `exec`: serve a provare che il wrapper non cambia PID. LD_LIBRARY_PATH punta
# alle librerie del sistema: il wrapper deve neutralizzarla. `setpriv` è
# chiamato direttamente e non tramite la funzione `as_user`: così `$!` è il PID
# della catena di `exec` (setpriv, env, sh, wrapper, loader) e non di una
# subshell di bash.
# In più: LD_PRELOAD verso un file inesistente (se arrivasse al loader incluso
# resterebbe nell'ambiente del processo e il loader lo segnalerebbe) e una
# variabile LD_* di nome qualunque, fuori dall'elenco noto del wrapper.
pid_file="$WORK/pid-before-exec"
# shellcheck disable=SC2016
setpriv --reuid="$HOST_UID" --regid="$HOST_GID" --clear-groups \
    env LD_LIBRARY_PATH=/lib:/usr/lib:/lib64:/usr/lib64:/usr/lib/x86_64-linux-gnu \
    LD_PRELOAD=/yggdrasil-smoke-assente/preload.so LD_YGGDRASIL_SMOKE=1 \
    sh -c 'echo "$$" > "$1"; shift; exec "$@"' sh "$pid_file" \
    "$install_dir/asterisk" -C "$conf" -f > "$log" 2>&1 &
asterisk_pid=$!

status=000
start=$SECONDS
for _ in $(seq 1 60); do
    if ! is_running "$asterisk_pid"; then
        echo "Asterisk è terminato prima di rispondere su ARI" >&2
        break
    fi
    status=$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 \
        -u "$ARI_USER:$ARI_PASSWORD" \
        "http://127.0.0.1:$ARI_PORT/ari/asterisk/info" || true)
    if [ "$status" = "200" ]; then
        break
    fi
    sleep 1
done
echo "tempo di avvio di ARI: $((SECONDS - start))s (stato $status)"

dump_asterisk_logs() {
    echo "Log di Asterisk:" >&2
    cat "$log" >&2
    find "$WORK/data/asterisk-var/log" -type f -exec sh -c 'echo "== $1" >&2; cat "$1" >&2' _ {} \; 2>/dev/null || true
}
helper_pids=""
stop_helpers() {
    local helper
    for helper in $helper_pids; do
        kill "$helper" 2>/dev/null || true
        wait "$helper" 2>/dev/null || true
    done
    helper_pids=""
}
stop_asterisk() {
    stop_helpers
    kill "$asterisk_pid" 2>/dev/null || true
    wait "$asterisk_pid" 2>/dev/null || true
}
# Un controllo fallito ferma Asterisk, mostra i log ed esce con errore.
fail() {
    echo "$1" >&2
    stop_asterisk
    dump_asterisk_logs
    exit 1
}

if [ "$status" != "200" ]; then
    fail "ARI non ha risposto 200 (ultimo stato: $status)."
fi

unauthorized=$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 \
    -u "$ARI_USER:password-sbagliata" \
    "http://127.0.0.1:$ARI_PORT/ari/asterisk/info" || true)
if [ "$unauthorized" != "401" ]; then
    fail "ARI con password sbagliata deve rispondere 401, ha risposto $unauthorized"
fi

# Identità del processo: il PID scritto dalla shell prima di `exec` è quello
# del processo Asterisk in esecuzione, il cui eseguibile è il loader incluso.
pid_before_exec=$(cat "$pid_file")
if [ "$pid_before_exec" != "$asterisk_pid" ]; then
    fail "PID prima di exec ($pid_before_exec) diverso dal PID avviato ($asterisk_pid)"
fi
process_comm=$(cat "/proc/$asterisk_pid/comm")
process_cmdline=$(tr '\0' ' ' < "/proc/$asterisk_pid/cmdline")
process_exe=$(as_user readlink "/proc/$asterisk_pid/exe")
echo "processo Asterisk: PID $asterisk_pid (uguale al PID prima di exec)"
echo "  /proc/PID/comm:    $process_comm"
echo "  /proc/PID/cmdline: $process_cmdline"
echo "  /proc/PID/exe:     $process_exe"
if [ "$process_exe" != "$install_dir/lib/ld-linux-x86-64.so.2" ]; then
    fail "l'eseguibile del processo non è il loader incluso: $process_exe"
fi
case "$process_cmdline" in
    *"$install_dir/asterisk.bin -C $conf -f"*) ;;
    *) fail "la riga di comando del processo non contiene il binario e gli argomenti attesi" ;;
esac
inherited=$(as_user cat "/proc/$asterisk_pid/environ" | tr '\0' '\n' | grep '^LD_' || true)
if [ -n "$inherited" ]; then
    fail "variabili LD_* arrivate al processo Asterisk: $inherited"
fi
echo "nessuna variabile LD_* nell'ambiente del processo Asterisk"

# Elenco dei moduli caricati, letto dalla CLI tramite il wrapper: lo script
# dell'host lo confronta con quello degli altri sistemi.
if ! asterisk_cli 'module show' > "$WORK/modules.txt" 2> "$WORK/modules.err"; then
    cat "$WORK/modules.err" >&2
    fail "'module show' tramite il wrapper è fallito"
fi
modules_loaded=$(grep -c '\.so' "$WORK/modules.txt" || true)
echo "moduli caricati: $(tail -n 1 "$WORK/modules.txt"), di cui $modules_loaded file .so"
if [ "$modules_loaded" -lt 1 ]; then
    fail "'module show' non elenca alcun modulo"
fi

# Relay TCP verso ARI (che ascolta solo sul loopback): serve al client reale
# sull'host, tramite la porta pubblicata, e alla prova DNS, che raggiunge il
# container dal suo indirizzo sulla rete Docker.
socat "TCP-LISTEN:$ARI_RELAY_PORT,fork,reuseaddr" "TCP:127.0.0.1:$ARI_PORT" &
relay_pid=$!
helper_pids="$relay_pid"

# Nessuna libreria presa dal sistema: ogni file `.so` mappato dal processo sta
# nella directory del tarball estratto. Controllo positivo: la lettura di maps
# è quella giusta solo se contiene il loader e la glibc inclusi, e una libreria
# richiesta solo da un modulo (libcurl, da res_curl) con una sua dipendenza
# (libnghttp2): provano che `--library-path` vale anche per i `dlopen`.
check_maps() {
    local moment=$1 mapped_files inside outside outside_libraries expected
    as_user cat "/proc/$asterisk_pid/maps" > "$WORK/maps.txt"
    mapped_files=$(awk '$6 ~ /^\// { print $6 }' "$WORK/maps.txt" | sort -u)
    inside=$(printf '%s\n' "$mapped_files" | grep -c "^$install_dir/" || true)
    outside=$(printf '%s\n' "$mapped_files" | grep -v "^$install_dir/" || true)
    # Vietati: ogni `.so` e ogni file di gconv (moduli, `gconv-modules.cache`).
    outside_libraries=$(printf '%s\n' "$outside" | grep -E '\.so([.0-9]*)?$|/gconv/' || true)
    echo "maps ($moment): $inside file mappati dentro il tarball"
    if [ -n "$outside" ]; then
        echo "maps ($moment): file mappati fuori dal tarball:"
        printf '%s\n' "$outside"
    else
        echo "maps ($moment): nessun file mappato fuori dal tarball"
    fi
    if [ -n "$outside_libraries" ]; then
        fail "librerie o file gconv del sistema mappati dal processo Asterisk ($moment): $outside_libraries"
    fi
    for expected in lib/ld-linux-x86-64.so.2 lib/libc.so.6 lib/libcurl.so.4 lib/libnghttp2.so.14 modules/res_curl.so; do
        if ! printf '%s\n' "$mapped_files" | grep -x "$install_dir/$expected" > /dev/null; then
            fail "il processo non ha mappato $install_dir/$expected ($moment)"
        fi
    done
}
check_maps "dopo l'avvio"

# Funzioni di dialplan valutate da Asterisk, tramite la CLI e il wrapper.
eval_function() {
    asterisk_cli "dialplan eval function $1" 2>&1 || true
}
# Vero se la risposta è quella di ARI (`/ari/asterisk/info`).
is_ari_answer() {
    case "$1" in
        *"\"version\":\"$ASTERISK_VERSION\""*) return 0 ;;
        *) return 1 ;;
    esac
}
ari_url_path="$ARI_USER:$ARI_PASSWORD@"
last_curl_warning() {
    sed "s/$(printf '\033')\[[0-9;]*m//g" "$log" | grep 'acf_curl_helper' | tail -n 1 | sed 's/.*acf_curl_helper: //' | sed "s/$ARI_PASSWORD/***/g"
}

# Risoluzione dei nomi con la glibc inclusa: la funzione di dialplan CURL
# (func_curl, libcurl, `getaddrinfo` di glibc) legge ARI passando per un nome.
# - nome definito solo in /etc/hosts del container (modulo NSS `files`);
# - alias risolto solo dal DNS interno di Docker (modulo NSS `dns`, libresolv);
# - nome inesistente (dominio riservato .invalid): attraversa tutta la catena
#   di nsswitch.conf, moduli di sistema compresi, e non deve dare la risposta.
if grep -q "$DNS_NAME" /etc/hosts; then
    fail "il nome $DNS_NAME è in /etc/hosts: la prova DNS non passerebbe dal DNS"
fi
answer=$(eval_function "CURL(http://$ari_url_path$HOSTS_NAME:$ARI_PORT/ari/asterisk/info)")
if ! is_ari_answer "$answer"; then
    echo "risposta per '$HOSTS_NAME': $answer" >&2
    fail "Asterisk non ha risolto il nome '$HOSTS_NAME' di /etc/hosts"
fi
echo "nomi: '$HOSTS_NAME' (solo in /etc/hosts) risolto da Asterisk, CURL ha letto ARI"
answer=$(eval_function "CURL(http://$ari_url_path$DNS_NAME:$ARI_RELAY_PORT/ari/asterisk/info)")
if ! is_ari_answer "$answer"; then
    echo "risposta per '$DNS_NAME': $answer" >&2
    fail "Asterisk non ha risolto il nome '$DNS_NAME' tramite il DNS (ultimo avviso: $(last_curl_warning))"
fi
echo "nomi: '$DNS_NAME' (solo nel DNS interno di Docker, server $(sed -n 's/^nameserver //p' /etc/resolv.conf | tr '\n' ' ')) risolto da Asterisk, CURL ha letto ARI"
missing_name=yggdrasil-smoke-assente.invalid
answer=$(eval_function "CURL(http://$ari_url_path$missing_name:$ARI_PORT/ari/asterisk/info)")
if is_ari_answer "$answer"; then
    fail "il nome inesistente '$missing_name' ha dato la risposta di ARI: la prova dei nomi non distingue"
fi
echo "nomi: '$missing_name' non risolto, come atteso ($(last_curl_warning))"
if ! is_running "$asterisk_pid"; then
    fail "Asterisk è terminato durante la prova di risoluzione dei nomi"
fi

if [ -d /usr/lib/locale/C.utf8 ]; then
    echo "localizzazione: /usr/lib/locale/C.utf8 esiste nel sistema"
else
    echo "localizzazione: /usr/lib/locale/C.utf8 assente nel sistema"
fi

# TLS in loopback: due terminatori TLS (socat) davanti ad ARI, ciascuno con un
# certificato autofirmato per il nome di /etc/hosts. La richiesta HTTPS la fa
# Asterisk con CURL() (libcurl e OpenSSL del tarball).
# - certificato B, mai messo in alcun archivio: senza CA esplicita DEVE
#   fallire (la verifica è attiva), con CURLOPT(ssl_cainfo) DEVE riuscire;
# - certificato A, aggiunto all'archivio delle CA del sistema: richiesta senza
#   CA esplicita, esito da registrare (dipende da dove la libreria inclusa
#   cerca l'archivio predefinito: non è un fallimento della prova).
tls_dir="$WORK/tls"
as_user mkdir -p "$tls_dir"
tls_port_a=18443
tls_port_b=18444
for id in a b; do
    if ! as_user openssl req -x509 -newkey rsa:2048 -nodes -days 2 \
        -keyout "$tls_dir/$id.key" -out "$tls_dir/$id.crt" \
        -subj "/CN=$HOSTS_NAME" -addext "subjectAltName=DNS:$HOSTS_NAME" > "$tls_dir/$id.log" 2>&1; then
        cat "$tls_dir/$id.log" >&2
        fail "generazione del certificato autofirmato $id fallita"
    fi
done
socat "OPENSSL-LISTEN:$tls_port_a,bind=127.0.0.1,fork,reuseaddr,cert=$tls_dir/a.crt,key=$tls_dir/a.key,verify=0" "TCP:127.0.0.1:$ARI_PORT" 2> "$tls_dir/socat-a.log" &
helper_pids="$helper_pids $!"
socat "OPENSSL-LISTEN:$tls_port_b,bind=127.0.0.1,fork,reuseaddr,cert=$tls_dir/b.crt,key=$tls_dir/b.key,verify=0" "TCP:127.0.0.1:$ARI_PORT" 2> "$tls_dir/socat-b.log" &
helper_pids="$helper_pids $!"
# I terminatori funzionano: li prova il curl del sistema, con la CA esplicita.
for id in a b; do
    port=$tls_port_a
    [ "$id" = a ] || port=$tls_port_b
    tls_status=000
    for _ in $(seq 1 15); do
        tls_status=$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 --cacert "$tls_dir/$id.crt" \
            -u "$ARI_USER:$ARI_PASSWORD" "https://$HOSTS_NAME:$port/ari/asterisk/info" || true)
        [ "$tls_status" = 200 ] && break
        sleep 1
    done
    if [ "$tls_status" != 200 ]; then
        cat "$tls_dir/socat-$id.log" >&2
        fail "il terminatore TLS $id non risponde al curl del sistema (stato $tls_status)"
    fi
done
answer=$(eval_function "CURL(https://$ari_url_path$HOSTS_NAME:$tls_port_b/ari/asterisk/info)")
if is_ari_answer "$answer"; then
    fail "TLS: una richiesta verso un certificato autofirmato sconosciuto è riuscita: la verifica dei certificati non è attiva"
fi
echo "TLS: certificato sconosciuto rifiutato, come atteso ($(last_curl_warning))"
system_store=nessuno
for candidate in /etc/ssl/certs/ca-certificates.crt /etc/pki/tls/certs/ca-bundle.crt; do
    if [ -f "$candidate" ]; then
        system_store=$candidate
        break
    fi
done
if [ "$system_store" != nessuno ]; then
    cat "$tls_dir/a.crt" >> "$system_store"
fi
answer=$(eval_function "CURL(https://$ari_url_path$HOSTS_NAME:$tls_port_a/ari/asterisk/info)")
if is_ari_answer "$answer"; then
    echo "TLS senza CA esplicita, CA aggiunta all'archivio del sistema ($system_store): RIUSCITA"
else
    echo "TLS senza CA esplicita, CA aggiunta all'archivio del sistema ($system_store): FALLITA ($(last_curl_warning))"
fi
for path in /etc/ssl/certs/ca-certificates.crt /usr/lib/ssl/cert.pem /usr/lib/ssl/certs /usr/lib/ssl/openssl.cnf; do
    if [ -e "$path" ]; then
        echo "TLS: $path esiste nel sistema"
    else
        echo "TLS: $path assente nel sistema"
    fi
done
# CURLOPT senza canale imposta l'opzione globale di func_curl: si scrive
# tramite ARI (`POST /asterisk/variable` accetta una funzione di dialplan).
set_status=$(curl -s -o /dev/null -w '%{http_code}' --max-time 5 -u "$ARI_USER:$ARI_PASSWORD" -X POST \
    --data-urlencode "variable=CURLOPT(ssl_cainfo)" --data-urlencode "value=$tls_dir/b.crt" \
    "http://127.0.0.1:$ARI_PORT/ari/asterisk/variable" || true)
if [ "$set_status" != 204 ]; then
    fail "impostazione di CURLOPT(ssl_cainfo) tramite ARI fallita (stato $set_status)"
fi
answer=$(eval_function "CURL(https://$ari_url_path$HOSTS_NAME:$tls_port_b/ari/asterisk/info)")
if ! is_ari_answer "$answer"; then
    echo "risposta: $answer" >&2
    fail "TLS con CA esplicita (CURLOPT(ssl_cainfo)) fallita ($(last_curl_warning))"
fi
echo "TLS con CA esplicita (CURLOPT(ssl_cainfo)=certificato B): RIUSCITA, CURL ha letto ARI in HTTPS"
# Con la sola CA B, il certificato A deve essere rifiutato: su ogni sistema la
# verifica è davvero attiva (dove manca l'archivio predefinito il primo rifiuto
# qui sopra è un errore di lettura dell'archivio, non una verifica).
answer=$(eval_function "CURL(https://$ari_url_path$HOSTS_NAME:$tls_port_a/ari/asterisk/info)")
if is_ari_answer "$answer"; then
    fail "TLS: con la sola CA B la richiesta verso il certificato A è riuscita: la verifica dei certificati non è attiva"
fi
echo "TLS con CA esplicita B, certificato A: rifiutato, come atteso ($(last_curl_warning))"
if ! is_running "$asterisk_pid"; then
    fail "Asterisk è terminato durante le prove TLS"
fi

# Lo stesso controllo, dopo avere esercitato NSS (files, dns, moduli di
# sistema) e TLS.
check_maps "dopo NSS e TLS"

# gconv: i moduli di conversione sono nel tarball (lib/gconv) e il wrapper li
# indica con GCONV_PATH. Conversioni non interne a glibc, con byte non ASCII
# passati così come sono alla CLI; il risultato si confronta byte per byte.
# - ISO-8859-1 -> UTF-8, "caffè": modulo ISO8859-1.so;
# - EUC-JP -> UTF-8, "日本": modulo EUC-JP.so con la libreria ausiliaria libJIS.so.
process_gconv=$(as_user cat "/proc/$asterisk_pid/environ" | tr '\0' '\n' | sed -n 's/^GCONV_PATH=//p')
if [ "$process_gconv" != "$install_dir/lib/gconv" ]; then
    fail "GCONV_PATH del processo Asterisk è '$process_gconv', atteso '$install_dir/lib/gconv'"
fi
convert_hex() {
    asterisk_cli "dialplan eval function ICONV($1,UTF-8,$2)" > "$WORK/iconv.out" 2>&1 || true
    sed -n 's/^Result: //p' "$WORK/iconv.out" | tr -d '\n' | od -An -tx1 | tr -d ' \n'
}
# Dopo ogni conversione riuscita i moduli usati (argomenti dal quinto in poi)
# devono risultare mappati dal tarball. `grep` senza `-q`: con `pipefail`
# un `grep -q` che esce al primo riscontro fa fallire per SIGPIPE il comando
# che lo alimenta.
check_conversion() {
    local charset=$1 input=$2 expected=$3 label=$4 got module
    got=$(convert_hex "$charset" "$input")
    if ! is_running "$asterisk_pid"; then
        fail "Asterisk è terminato valutando ICONV($charset,UTF-8,$label)"
    fi
    if [ "$got" != "$expected" ]; then
        cat "$WORK/iconv.out" >&2
        fail "gconv: ICONV($charset,UTF-8,$label) ha dato i byte '$got', attesi '$expected'"
    fi
    as_user cat "/proc/$asterisk_pid/maps" > "$WORK/maps-gconv.txt"
    shift 4
    for module in "$@"; do
        if ! awk '{ print $6 }' "$WORK/maps-gconv.txt" | grep -x "$install_dir/lib/gconv/$module" > /dev/null; then
            fail "dopo ICONV($charset,UTF-8,$label) il processo non ha mappato $install_dir/lib/gconv/$module"
        fi
    done
    echo "gconv: ICONV($charset,UTF-8,$label) riuscita nel processo, byte $got, moduli mappati dal tarball: $*"
}
check_conversion ISO-8859-1 $'caff\xe8' 63616666c3a8 'caffè' ISO8859-1.so
check_conversion EUC-JP $'\xc6\xfc\xcb\xdc' e697a5e69cac '日本' EUC-JP.so libJIS.so
if [ -d /usr/lib/x86_64-linux-gnu/gconv ]; then
    echo "gconv: /usr/lib/x86_64-linux-gnu/gconv esiste nel sistema"
else
    echo "gconv: /usr/lib/x86_64-linux-gnu/gconv assente nel sistema"
fi

# Lo stesso controllo severo, dopo le conversioni: nessun `.so` e nessun file
# gconv del sistema.
check_maps "dopo ICONV"
echo "gconv: file di lib/gconv del tarball mappati dopo le conversioni: $(awk '{ print $6 }' "$WORK/maps.txt" | sort -u | grep "^$install_dir/lib/gconv/" | sed 's|.*/||' | tr '\n' ' ')"

# Costo di GCONV_PATH: i processi figli di Asterisk la ereditano e usano la
# libc del sistema. Si misura con un figlio lanciato da Asterisk che esegue
# l'`iconv` del sistema, con la variabile ereditata e senza. L'esito è un dato
# da registrare: fa fallire la prova solo la caduta di Asterisk.
# Il figlio nasce dall'applicazione System() del dialplan: la funzione SHELL()
# dalla CLI è rifiutata da Asterisk (funzione "pericolosa" fuori dal
# dialplan). Serve quindi un dialplan minimo, scritto e caricato solo adesso,
# dopo l'elenco dei moduli e tutti i controlli: `pbx_config`, che all'avvio
# declina per configurazione assente, viene caricato a mano.
cat > "$WORK/child-iconv.sh" <<'CHILD'
#!/bin/sh
# $1: con | senza (GCONV_PATH ereditata o tolta); $2: file dell'esito.
if [ "$1" = senza ]; then
    unset GCONV_PATH
fi
{
    echo "GCONV_PATH=${GCONV_PATH-<non impostata>}"
    if command -v iconv > /dev/null 2>&1; then
        echo "iconv=$(command -v iconv)"
        out=$(printf 'caff\350' | iconv -f ISO-8859-1 -t UTF-8 2> "$2.err1")
        echo "ISO-8859-1 rc=$? hex=$(printf '%s' "$out" | od -An -tx1 | tr -d ' \n')"
        out=$(printf '\306\374\313\334' | iconv -f EUC-JP -t UTF-8 2> "$2.err2")
        echo "EUC-JP rc=$? hex=$(printf '%s' "$out" | od -An -tx1 | tr -d ' \n')"
    else
        echo "iconv=assente"
    fi
} > "$2"
CHILD
chmod 0755 "$WORK/child-iconv.sh"
chown "$HOST_UID:$HOST_GID" "$WORK/child-iconv.sh"
cat > "$WORK/etc/extensions.conf" <<DIALPLAN
[yggdrasil-smoke]
exten => con,1,Answer()
 same => n,System($WORK/child-iconv.sh con $WORK/child-con.txt)
 same => n,Hangup()
exten => senza,1,Answer()
 same => n,System($WORK/child-iconv.sh senza $WORK/child-senza.txt)
 same => n,Hangup()
; Suoni di sistema: \${EXTEN} è la lingua del canale. hello-world esiste in
; entrambe le lingue, vm-nuovi solo in italiano.
exten => _[ie][tn],1,Answer()
 same => n,Set(CHANNEL(language)=\${EXTEN})
 same => n,Playback(hello-world)
 same => n,Set(HELLO=\${PLAYBACKSTATUS})
 same => n,Playback(vm-nuovi)
 same => n,System(echo "\${CHANNEL(language)} \${HELLO} \${PLAYBACKSTATUS}" > $WORK/playback-\${EXTEN}.txt)
 same => n,Hangup()
DIALPLAN
chown "$HOST_UID:$HOST_GID" "$WORK/etc/extensions.conf"
asterisk_cli 'module load pbx_config.so' > "$WORK/pbx-config-load.txt" 2>&1 || true
if ! asterisk_cli 'dialplan show yggdrasil-smoke' 2>&1 | grep "'con' =>" > /dev/null; then
    cat "$WORK/pbx-config-load.txt" >&2
    fail "il dialplan di prova per il processo figlio non è stato caricato"
fi
report_child() {
    local mode=$1 result="$WORK/child-$1.txt" line charset expected rc hex verdict
    rm -f "$result" "$result.err1" "$result.err2"
    asterisk_cli "channel originate Local/$mode@yggdrasil-smoke application Wait 1" > /dev/null 2>&1 || true
    for _ in $(seq 1 20); do
        if [ -s "$result" ] && grep -q '^iconv=assente\|^EUC-JP ' "$result"; then
            break
        fi
        sleep 1
    done
    if ! is_running "$asterisk_pid"; then
        fail "Asterisk è terminato lanciando il processo figlio ($mode GCONV_PATH)"
    fi
    if [ ! -s "$result" ] || ! grep -q '^iconv=assente\|^EUC-JP ' "$result"; then
        fail "il processo figlio lanciato da Asterisk con System() non ha scritto l'esito ($mode GCONV_PATH)"
    fi
    echo "figlio ($mode GCONV_PATH): $(sed -n '1p' "$result"), $(sed -n '2p' "$result")"
    if grep -qx 'iconv=assente' "$result"; then
        echo "figlio ($mode GCONV_PATH): nessun iconv nel sistema, niente da misurare"
        return 0
    fi
    for charset in ISO-8859-1 EUC-JP; do
        expected=63616666c3a8
        [ "$charset" = ISO-8859-1 ] || expected=e697a5e69cac
        line=$(grep "^$charset " "$result" || true)
        rc=$(printf '%s' "$line" | sed -n 's/.* rc=\([0-9]*\) .*/\1/p')
        hex=$(printf '%s' "$line" | sed -n 's/.* hex=//p')
        if [ "$rc" = 0 ] && [ "$hex" = "$expected" ]; then
            verdict="RIESCE"
        elif [ -n "$rc" ] && [ "$rc" -ge 128 ]; then
            verdict="CRASH (codice $rc)"
        else
            verdict="FALLISCE in modo pulito (codice '$rc', byte '$hex')"
        fi
        echo "figlio ($mode GCONV_PATH): iconv del sistema $charset -> UTF-8: $verdict"
    done
    # Le prime 6 righe dei due file, senza pipeline: con pipefail un `head`
    # che chiude la pipe prima della fine darebbe un errore (SIGPIPE) che
    # non c'è. sed numera le righe di seguito attraverso i file.
    sed -e "s/^/figlio ($mode GCONV_PATH) stderr: /" -e 6q "$result.err1" "$result.err2" 2> /dev/null
}
report_child con
report_child senza

# Suoni di sistema del tarball: Playback con la lingua del canale. In
# italiano riescono hello-world e vm-nuovi (che c'è solo in italiano); in
# inglese hello-world riesce e vm-nuovi no: la lingua sceglie la cartella.
check_playback() {
    local language=$1 expected=$2 result="$WORK/playback-$1.txt"
    rm -f "$result"
    asterisk_cli "channel originate Local/$language@yggdrasil-smoke application Wait 20" > /dev/null 2>&1 || true
    for _ in $(seq 1 20); do
        [ -s "$result" ] && break
        sleep 1
    done
    if ! is_running "$asterisk_pid"; then
        fail "Asterisk è terminato riproducendo i suoni di sistema ($language)"
    fi
    if [ ! -s "$result" ]; then
        fail "il dialplan di prova non ha scritto l'esito della riproduzione in $language"
    fi
    if [ "$(cat "$result")" != "$expected" ]; then
        fail "Playback in $language: esito '$(cat "$result")', atteso '$expected' (lingua, hello-world, vm-nuovi)"
    fi
    echo "suoni di sistema: Playback in $language riuscito come atteso ($expected)"
}
check_playback it "it SUCCESS SUCCESS"
check_playback en "en SUCCESS FAILED"

# Musica d'attesa: la classe `default` di musiconhold.conf (generato dal
# supervisor) suona i file di data/moh del tarball.
moh_files=$(asterisk_cli 'moh show files' 2>&1 || true)
for track in macroform-cold_day macroform-robot_dity macroform-the_simplicity manolo_camp-morning_coffee reno_project-system; do
    if ! printf '%s\n' "$moh_files" | grep -F "$install_dir/data/moh/$track" > /dev/null; then
        printf '%s\n' "$moh_files" >&2
        fail "la classe di musica d'attesa non elenca $install_dir/data/moh/$track"
    fi
done
if ! printf '%s\n' "$moh_files" | grep -x 'Class: default' > /dev/null; then
    printf '%s\n' "$moh_files" >&2
    fail "nessuna classe di musica d'attesa 'default'"
fi
echo "musica d'attesa: classe default con i 5 brani di data/moh"

# Riavvio chiesto ad Asterisk (`core restart now`): Asterisk riesegue il
# proprio argv[0], che deve essere il wrapper. Stesso PID, di nuovo il loader
# incluso, ARI di nuovo 200. Il log (stdout) resta lo stesso file: il secondo
# "Asterisk Ready." è quello dopo il riavvio.
count_ready() {
    grep -c 'Asterisk Ready\.' "$log" || true
}
if [ "$(count_ready)" != "1" ]; then
    fail "prima del riavvio il log deve contenere un solo 'Asterisk Ready.', ne contiene $(count_ready)"
fi
asterisk_cli 'core restart now' > /dev/null 2>&1 || true
for _ in $(seq 1 60); do
    if [ "$(count_ready)" = "2" ] || ! is_running "$asterisk_pid"; then
        break
    fi
    sleep 1
done
if ! is_running "$asterisk_pid"; then
    fail "dopo 'core restart now' il processo $asterisk_pid è terminato invece di riavviarsi"
fi
if [ "$(count_ready)" != "2" ]; then
    fail "dopo 'core restart now' Asterisk non è tornato pronto entro 60 secondi"
fi
restarted_exe=$(as_user readlink "/proc/$asterisk_pid/exe")
if [ "$restarted_exe" != "$install_dir/lib/ld-linux-x86-64.so.2" ]; then
    fail "dopo il riavvio l'eseguibile del processo non è il loader incluso: $restarted_exe"
fi
restarted_status=000
for _ in $(seq 1 30); do
    restarted_status=$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 \
        -u "$ARI_USER:$ARI_PASSWORD" \
        "http://127.0.0.1:$ARI_PORT/ari/asterisk/info" || true)
    if [ "$restarted_status" = "200" ]; then
        break
    fi
    sleep 1
done
if [ "$restarted_status" != "200" ]; then
    fail "dopo il riavvio ARI non risponde 200 (ultimo stato: $restarted_status)"
fi
echo "'core restart now': Asterisk riavviato tramite il wrapper, stesso PID $asterisk_pid, ARI risponde 200"

# Il client reale (`yggdrasil-ari-ping`, cioè `AriClient::ping`) gira
# sull'host. ARI ascolta solo sul loopback del container, quindi un relay TCP
# lo espone sulla porta pubblicata. Lo script dell'host scrive l'esito in
# `ping-result`.
ping_result=assente
touch "$WORK/ari-ready"
for _ in $(seq 1 60); do
    if [ -f "$WORK/ping-result" ]; then
        ping_result=$(cat "$WORK/ping-result")
        break
    fi
    sleep 1
done
stop_helpers
if [ "$ping_result" != "yes" ]; then
    fail "il client ARI reale (AriClient::ping) non è riuscito: esito '$ping_result'"
fi

# SIGTERM al PID del wrapper: Asterisk termina da solo, con il proprio codice
# di uscita, e non resta alcun processo del tarball.
kill -TERM "$asterisk_pid"
for _ in $(seq 1 30); do
    if ! is_running "$asterisk_pid"; then
        break
    fi
    sleep 1
done
if is_running "$asterisk_pid"; then
    kill -KILL "$asterisk_pid" 2>/dev/null || true
    wait "$asterisk_pid" 2>/dev/null || true
    dump_asterisk_logs
    echo "Asterisk non è terminato entro 30 secondi da SIGTERM" >&2
    exit 1
fi
term_status=0
wait "$asterisk_pid" || term_status=$?
echo "SIGTERM al PID $asterisk_pid: Asterisk terminato con codice $term_status"
if [ "$term_status" -ne 0 ]; then
    dump_asterisk_logs
    echo "dopo SIGTERM Asterisk deve uscire con il proprio codice 0, è uscito con $term_status" >&2
    exit 1
fi
residual=""
for proc in /proc/[0-9]*; do
    cmdline=$(tr '\0' ' ' < "$proc/cmdline" 2>/dev/null || true)
    case "$cmdline" in
        *"$install_dir"*) residual="$residual ${proc#/proc/}:$cmdline" ;;
    esac
done
if [ -n "$residual" ]; then
    echo "processi residui del tarball dopo SIGTERM:$residual" >&2
    exit 1
fi
echo "nessun processo residuo del tarball dopo SIGTERM"

# Il log contiene due avvii (il secondo dopo `core restart now`): ogni modulo una volta.
echo "Moduli che non si caricano (configurazione assente, non fatale: ARI risponde):"
sed "s/$(printf '\033')\[[0-9;]*m//g" "$log" | sed -n 's/.*load_modules: \([a-z0-9_]*\) declined to load\./\1/p' | awk '!seen[$0]++' | tr '\n' ' '
echo
echo "ARI risponde 200 con le credenziali configurate e 401 con credenziali sbagliate; AriClient::ping legge la risposta"
