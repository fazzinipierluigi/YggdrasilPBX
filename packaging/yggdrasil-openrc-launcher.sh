#!/bin/sh
# Lanciatore di yggdrasil per il servizio OpenRC. È il `command` che
# supervise-daemon esegue a ogni avvio e a ogni riavvio, già come utente
# yggdrasil (mai come root) e con no_new_privs: può segnalare solo processi
# dello stesso utente. Installato da install.sh in
# /etc/yggdrasil/yggdrasil-openrc-launcher.sh (root:root 0755): il servizio
# lo esegue ma non lo può modificare.
#
# Perché esiste: se yggdrasil muore senza poter fermare Asterisk (SIGKILL,
# OOM), Asterisk resta orfano. systemd termina tutto il cgroup prima di
# riavviare; supervise-daemon riavvia e basta, e l'orfano continuerebbe a
# servire le chiamate con una configurazione che nessuno aggiorna più. Qui,
# prima di avviare yggdrasil, gli Asterisk rimasti vengono terminati: TERM,
# fino a 5 s di attesa, poi KILL. Se dopo il KILL ne resta ancora uno, il
# lanciatore esce con errore (supervise-daemon riproverà) invece di avviare
# yggdrasil accanto a un orfano.
#
# Un "Asterisk rimasto" è un processo dell'utente corrente il cui eseguibile
# (/proc/PID/exe) sta sotto la directory in cui yggdrasil installa Asterisk
# (con i symlink del percorso risolti, come in /proc/PID/exe).
# Non "tutti i processi dell'utente": fra quelli può esserci lo script che un
# install.sh in corso esegue come utente yggdrasil. L'ultima riga è un exec:
# il PID resta quello che supervise-daemon sorveglia.
set -u

asterisk_root=/var/lib/yggdrasil/asterisk
yggdrasil_binary=/var/lib/yggdrasil/current/yggdrasil

# I comandi esterni che servono qui sotto, cercati nel PATH che il servizio
# riceve da supervise-daemon. Senza readlink nessun Asterisk rimasto verrebbe
# riconosciuto, in silenzio, e yggdrasil partirebbe accanto a un orfano:
# meglio non partire, e dirlo.
missing=""
for needed in id readlink sleep; do
    command -v "$needed" >/dev/null 2>&1 || missing="$missing $needed"
done
if [ -n "$missing" ]; then
    echo "yggdrasil-openrc-launcher: comandi non trovati nel PATH del servizio:$missing: yggdrasil non viene avviato" >&2
    exit 1
fi

my_uid=$(id -u) || exit 1

# /proc/PID/exe dà il percorso con i symlink risolti: se /var o /var/lib sono
# un symlink (dati su un altro disco), il prefisso letterale non
# corrisponderebbe mai e nessun Asterisk rimasto verrebbe riconosciuto. Il
# prefisso si risolve allo stesso modo, con i builtin cd -P e pwd -P (nessun
# comando esterno in più). Se la directory non esiste resta quello letterale.
if resolved_root=$(cd -P -- "$asterisk_root" 2>/dev/null && pwd -P); then
    asterisk_root=$resolved_root
fi

# is_residual <PID>: il processo è dell'utente corrente (UID reale, da
# /proc/PID/status) e il suo eseguibile sta sotto $asterisk_root.
is_residual() {
    owner=""
    while read -r field value _; do
        if [ "$field" = "Uid:" ]; then
            owner=$value
            break
        fi
    done 2>/dev/null <"/proc/$1/status" || return 1
    [ "$owner" = "$my_uid" ] || return 1
    exe=$(readlink "/proc/$1/exe" 2>/dev/null) || return 1
    case "$exe" in
    "$asterisk_root"/*) return 0 ;;
    esac
    return 1
}

# signal_residuals <segnale>: segnala ogni Asterisk rimasto (il segnale 0 li
# conta soltanto). Il controllo di is_residual precede immediatamente ogni
# kill: fra l'elenco di /proc e il segnale un PID può essere passato a un
# altro processo. Esce con 0 se ne ha trovato almeno uno.
signal_residuals() {
    found=1
    for dir in /proc/[0-9]*; do
        pid=${dir#/proc/}
        [ "$pid" != "$$" ] || continue
        if is_residual "$pid" && kill -s "$1" "$pid" 2>/dev/null; then
            found=0
        fi
    done
    return "$found"
}

# wait_gone <secondi>: aspetta che non ne resti nessuno. Esce con 0 se sono
# spariti.
wait_gone() {
    waited=0
    while signal_residuals 0; do
        [ "$waited" -lt "$1" ] || return 1
        sleep 1
        waited=$((waited + 1))
    done
    return 0
}

if signal_residuals TERM; then
    echo "yggdrasil-openrc-launcher: Asterisk rimasto da un avvio precedente, lo termino" >&2
    if ! wait_gone 5; then
        signal_residuals KILL || true
        if ! wait_gone 5; then
            echo "yggdrasil-openrc-launcher: un Asterisk rimasto non termina nemmeno con KILL: yggdrasil non viene avviato" >&2
            exit 1
        fi
    fi
fi

exec "$yggdrasil_binary" "$@"
