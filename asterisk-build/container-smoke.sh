#!/usr/bin/env bash
# Eseguito DENTRO il container pulito del sistema di prova, come root.
# Variabili attese: WORK (directory di lavoro dell'host, montata a un percorso
# corto, con il tarball estratto in data/versions/asterisk/<versione>),
# ASTERISK_VERSION, ARI_PORT, ARI_RELAY_PORT, ARI_USER, ARI_PASSWORD, HOST_UID,
# HOST_GID, HOSTS_NAME (nome presente solo in /etc/hosts del container).
# File attesi: /check-closure.sh e /tools/yggdrasil-asterisk-config (statico).
# Nessun pacchetto viene installato per
# Asterisk: solo gli strumenti della prova (curl, socat, setpriv).
set -euo pipefail

if command -v apt-get > /dev/null 2>&1; then
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y --no-install-recommends ca-certificates curl util-linux socat
elif command -v dnf > /dev/null 2>&1; then
    dnf install -y curl util-linux socat
elif command -v apk > /dev/null 2>&1; then
    apk add --no-cache curl util-linux socat
else
    echo "nessun gestore di pacchetti noto (apt-get, dnf, apk) per gli strumenti della prova" >&2
    exit 1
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
pid_file="$WORK/pid-before-exec"
# shellcheck disable=SC2016
setpriv --reuid="$HOST_UID" --regid="$HOST_GID" --clear-groups \
    env LD_LIBRARY_PATH=/lib:/usr/lib:/lib64:/usr/lib64:/usr/lib/x86_64-linux-gnu \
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
stop_asterisk() {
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

# Risoluzione dei nomi con la glibc inclusa: la funzione di dialplan CURL
# (func_curl, libcurl, `getaddrinfo` di glibc) legge ARI passando per un nome.
# `localhost` e il nome definito solo in /etc/hosts devono dare la risposta
# di ARI; un nome inesistente (dominio riservato .invalid) non deve darla.
resolve_through_asterisk() {
    asterisk_cli "dialplan eval function CURL(http://$ARI_USER:$ARI_PASSWORD@$1:$ARI_PORT/ari/asterisk/info)" 2>&1 || true
}
for name in localhost "$HOSTS_NAME"; do
    answer=$(resolve_through_asterisk "$name")
    case "$answer" in
        *"\"version\":\"$ASTERISK_VERSION\""*)
            echo "nome '$name' risolto da Asterisk (CURL ha letto ARI, versione $ASTERISK_VERSION)"
            ;;
        *)
            echo "risposta per '$name': $answer" >&2
            fail "Asterisk non ha risolto il nome '$name'"
            ;;
    esac
done
missing_name=yggdrasil-smoke-assente.invalid
answer=$(resolve_through_asterisk "$missing_name")
case "$answer" in
    *"\"version\":\"$ASTERISK_VERSION\""*)
        fail "il nome inesistente '$missing_name' ha dato la risposta di ARI: la prova dei nomi non distingue"
        ;;
esac
echo "nome inesistente '$missing_name' non risolto, come atteso. Risposta: $(printf '%s' "$answer" | tr '\n' ' ')"
if ! is_running "$asterisk_pid"; then
    fail "Asterisk è terminato durante la prova di risoluzione dei nomi"
fi

# Nessuna libreria presa dal sistema: ogni file `.so` mappato dal processo sta
# nella directory del tarball estratto. Si controlla dopo la risoluzione dei
# nomi, che fa caricare a glibc i moduli NSS.
as_user cat "/proc/$asterisk_pid/maps" > "$WORK/maps.txt"
mapped_files=$(awk '$6 ~ /^\// { print $6 }' "$WORK/maps.txt" | sort -u)
inside=$(printf '%s\n' "$mapped_files" | grep -c "^$install_dir/" || true)
outside=$(printf '%s\n' "$mapped_files" | grep -v "^$install_dir/" || true)
outside_libraries=$(printf '%s\n' "$outside" | grep -E '\.so([.0-9]*)?$' || true)
echo "file mappati dal processo: $inside dentro il tarball"
if [ -n "$outside" ]; then
    echo "file mappati fuori dal tarball:"
    printf '%s\n' "$outside"
else
    echo "nessun file mappato fuori dal tarball"
fi
if [ -n "$outside_libraries" ]; then
    fail "librerie del sistema caricate dal processo Asterisk: $outside_libraries"
fi
# Controllo positivo: la lettura di maps è quella giusta solo se contiene il
# loader e la glibc inclusi, e una libreria richiesta solo da un modulo
# (libcurl, da res_curl) con una sua dipendenza (libnghttp2): provano che
# `--library-path` vale anche per i `dlopen`.
for expected in lib/ld-linux-x86-64.so.2 lib/libc.so.6 lib/libcurl.so.4 lib/libnghttp2.so.14 modules/res_curl.so; do
    if ! printf '%s\n' "$mapped_files" | grep -qx "$install_dir/$expected"; then
        fail "il processo non ha mappato $install_dir/$expected"
    fi
done
echo "loader, glibc, moduli e librerie dei moduli mappati dal tarball"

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
socat "TCP-LISTEN:$ARI_RELAY_PORT,fork,reuseaddr" "TCP:127.0.0.1:$ARI_PORT" &
relay_pid=$!
touch "$WORK/ari-ready"
for _ in $(seq 1 60); do
    if [ -f "$WORK/ping-result" ]; then
        ping_result=$(cat "$WORK/ping-result")
        break
    fi
    sleep 1
done
kill "$relay_pid" 2>/dev/null || true
wait "$relay_pid" 2>/dev/null || true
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
