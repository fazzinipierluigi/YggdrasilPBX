#!/bin/sh
# Eseguito DENTRO un container SIPp del test di installazione (immagine di
# packaging/test/sipp/Dockerfile), con `docker exec`, da install-test.sh su
# richiesta del test nel container del sistema (canale /relay/sipp). Gli
# scenari sono in /sipp, i file di lavoro in /work.
#   run.sh run <secondi> <argomenti di sipp…>
#       esegue sipp in primo piano (al massimo <secondi>) e ne restituisce il
#       codice d'uscita (0: tutte le chiamate riuscite).
#   run.sh start <nome> <argomenti di sipp…>
#       avvia sipp in background (per esempio un UAS che aspetta una chiamata).
#   run.sh pystart <nome> <script> <argomenti…>
#       come start, ma avvia /sipp/<script> con python3 (per esempio il
#       telefono di attended.py); wait e stop valgono anche per lui.
#   run.sh wait <nome> <secondi>
#       aspetta la fine di un sipp avviato con start; codice d'uscita di sipp,
#       124 se non finisce entro <secondi> (e allora viene fermato).
#   run.sh stop <nome>
#       ferma un sipp avviato con start (codice 0).
#   run.sh ctl <nome> <id> <comando…>
#       manda un comando al telefono <nome> avviato con pystart vmphone.py
#       (vedi vmphone.py) e ne aspetta la risposta (al massimo 170 s);
#       codice 0 se la risposta comincia con «ok», 1 altrimenti o se il
#       telefono non c'è più.
#   run.sh count <nome> <testo>
#       stampa quante righe dei messaggi ricevuti e inviati da quel sipp
#       contengono <testo> (per esempio "INVITE sip:"); fallisce (codice 1)
#       se il file dei messaggi manca: uno 0 deve venire da un sipp che ha
#       davvero tracciato i messaggi, non da un file assente.
# Ogni sipp scrive i messaggi in /work/<nome>.msg e gli errori in
# /work/<nome>.err; su un esito diverso da 0 run e wait ne stampano la coda.
set -eu

work=/work
command=${1:-}
[ $# -gt 0 ] && shift

valid_name() {
    case "$1" in
    '' | *[!A-Za-z0-9-]*) echo "nome non valido: $1" >&2; exit 2 ;;
    esac
}

report() {
    name=$1
    status=$2
    echo "sipp $name: codice $status"
    if [ "$status" -ne 0 ]; then
        for file in "$work/$name.err" "$work/$name.out"; do
            if [ -s "$file" ]; then
                echo "--- coda di $file"
                tail -n 40 "$file"
            fi
        done
        if [ -s "$work/$name.msg" ]; then
            echo "--- messaggi SIP (coda)"
            tail -n 80 "$work/$name.msg"
        fi
    fi
}

case "$command" in
run)
    seconds=$1
    shift
    name="run-$$"
    status=0
    timeout -k 5 "$seconds" sipp "$@" -nostdin \
        -trace_msg -message_file "$work/$name.msg" \
        -trace_err -error_file "$work/$name.err" \
        >"$work/$name.out" 2>&1 </dev/null || status=$?
    report "$name" "$status"
    exit "$status"
    ;;
start | pystart)
    name=$1
    shift
    valid_name "$name"
    if [ "$command" = pystart ]; then
        script=$1
        shift
        valid_name "${script%.py}"
    fi
    rm -f "$work/$name".*
    (
        if [ "$command" = pystart ]; then
            python3 -I "/sipp/$script" "$@" >"$work/$name.out" 2>&1 </dev/null &
        else
            sipp "$@" -nostdin \
                -trace_msg -message_file "$work/$name.msg" \
                -trace_err -error_file "$work/$name.err" \
                >"$work/$name.out" 2>&1 </dev/null &
        fi
        echo "$!" >"$work/$name.pid"
        status=0
        wait "$!" || status=$?
        echo "$status" >"$work/$name.exit.tmp"
        mv "$work/$name.exit.tmp" "$work/$name.exit"
    ) </dev/null >/dev/null 2>&1 &
    # Il PID è scritto dal sottoprocesso: lo si aspetta prima di rispondere,
    # così stop e wait lo trovano sempre.
    i=0
    while [ ! -s "$work/$name.pid" ] && [ "$i" -lt 50 ]; do
        sleep 0.1
        i=$((i + 1))
    done
    [ -s "$work/$name.pid" ]
    echo "sipp $name avviato (PID $(cat "$work/$name.pid"))"
    ;;
wait)
    name=$1
    valid_name "$name"
    deadline=$(($(date +%s) + $2))
    while [ ! -f "$work/$name.exit" ] && [ "$(date +%s)" -lt "$deadline" ]; do
        sleep 0.2
    done
    if [ ! -f "$work/$name.exit" ]; then
        kill "$(cat "$work/$name.pid")" 2>/dev/null || true
        report "$name" 124
        exit 124
    fi
    status=$(cat "$work/$name.exit")
    report "$name" "$status"
    exit "$status"
    ;;
stop)
    name=$1
    valid_name "$name"
    kill "$(cat "$work/$name.pid")" 2>/dev/null || true
    i=0
    while [ ! -f "$work/$name.exit" ] && [ "$i" -lt 50 ]; do
        sleep 0.1
        i=$((i + 1))
    done
    echo "sipp $name fermato"
    ;;
ctl)
    name=$1
    id=$2
    shift 2
    valid_name "$name"
    case "$id" in
    '' | *[!0-9]*) echo "id non valido: $id" >&2; exit 2 ;;
    esac
    printf '%s\n' "$*" >"$work/$name.cmdtmp.$id"
    mv -f "$work/$name.cmdtmp.$id" "$work/$name.cmd.$id"
    deadline=$(($(date +%s) + 170))
    while [ ! -f "$work/$name.done.$id" ]; do
        if [ -f "$work/$name.exit" ] || [ "$(date +%s)" -ge "$deadline" ]; then
            echo "telefono $name: nessuna risposta al comando $id ($*)"
            report "$name" 1
            exit 1
        fi
        sleep 0.1
    done
    result=$(cat "$work/$name.done.$id")
    echo "telefono $name, comando $id ($*): $result"
    case "$result" in
    ok*) exit 0 ;;
    *) exit 1 ;;
    esac
    ;;
count)
    name=$1
    valid_name "$name"
    if [ ! -f "$work/$name.msg" ]; then
        echo "file dei messaggi assente: $work/$name.msg" >&2
        exit 1
    fi
    # grep -c stampa 0 ed esce con 1 se non trova nulla.
    grep -c -F -e "$2" -- "$work/$name.msg" || true
    ;;
*)
    echo "uso: run.sh run|start|pystart|wait|stop|ctl|count …" >&2
    exit 2
    ;;
esac
