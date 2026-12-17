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
#   run.sh py <secondi> <script> <argomenti…>
#       esegue /sipp/<script> con python3 in primo piano (al massimo
#       <secondi>), ne stampa sempre l'output e ne restituisce il codice
#       d'uscita (124 se scade). È il telefono TLS della sezione 16r
#       (tlsphone.py); con pystart lo stesso script gira in background e
#       pyout <nome> ne stampa l'output.
#   run.sh pyout <nome>
#       stampa l'output (/work/<nome>.out) di uno script avviato con pystart.
#   run.sh put-file <nome> <contenuto in base64 su una riga>
#       scrive /work/<nome> (certificati e chiavi dell'operatore TLS della
#       16r); il nome è di sole lettere, cifre, punti e trattini. Il file
#       compare già intero (scritto a parte e rinominato): la f5c lo usa per
#       dare a un telefono vmphone.py un comando senza aspettarne l'esito
#       (/work/<telefono>.cmd.<id>), che ctl non permette.
#   run.sh prov-ca <PEM in base64 su una riga>
#       scrive la CA del test in /work/ca.pem (questi container non montano
#       /relay): prov-get e prov-burst la usano per verificare il
#       certificato del pannello.
#   run.sh prov-get <nome> <url> [user-agent]
#       una richiesta GET con python3 (HTTPS verificato con /work/ca.pem,
#       oppure http://), senza seguire i reindirizzamenti; stampa
#       «status <codice>», una riga «header <nome>: <valore>» per
#       intestazione (nome in minuscolo), poi «body» e il corpo (salvato
#       anche in /work/<nome>.body). Codice 0 se la richiesta è avvenuta,
#       qualunque sia lo stato HTTP.
#   run.sh prov-burst <nome> <volte> <url> [user-agent]
#       <volte> richieste GET di fila, ognuna su una connessione nuova; nel
#       percorso «{i}» diventa il numero della richiesta su due cifre (01,
#       02, …). Stampa una riga «<n> <stato> <Retry-After o ->» per
#       richiesta. Codice 0 se tutte sono avvenute.
#   run.sh prov-sum <nome> <GET|HEAD> <url> [user-agent] [intestazione]
#       come prov-get, ma per i firmware: il corpo (binario) non si stampa;
#       dopo le intestazioni «size <byte>» e «sha256 <esadecimale>» del corpo
#       ricevuto. [intestazione] è una riga «Nome: valore» in più (per
#       esempio «Range: bytes=0-99»). Codice 0 se la richiesta è avvenuta.
#   run.sh tftp-get <nome> <hpa|curl|busybox> <host> <porta> <file remoto> [opzioni del client…]
#       scarica un file via TFTP con tftp-hpa (modo netascii di default; le
#       opzioni vanno prima di «-c», per esempio «-m binary»), curl (opzioni
#       come «--tftp-blksize 1428»; l'URL è tftp://host:porta/<file>, quindi
#       «/token/file» si chiede con un file che comincia per «/») oppure con
#       il tftp di busybox (per esempio «-b 1428»); non stampa mai il corpo:
#       «rc <codice>», «size <byte>» (o «-») e «sha256 <esadecimale>» (o «-»)
#       del file scaricato (/work/<nome>.bin), poi «log <ultima riga>» del client.
#       Codice 0 se il client è stato eseguito, qualunque sia il suo esito.
#   run.sh invite-from <nome>
#       stampa la riga «From:» del primo INVITE nel file dei messaggi di quel
#       sipp (ricevuto da un UAS o inviato da un UAC), senza il fine riga;
#       fallisce (codice 1) se il file manca o non ha un INVITE con il From.
#       È il nome del chiamante che la sezione 16t (rubrica) legge sul telefono.
#   run.sh invite-time <nome>
#       stampa l'istante del primo INVITE nel file dei messaggi, come
#       «AAAA-MM-GG HH:MM:SS.microsecondi» (l'orario dell'intestazione del
#       messaggio, nel fuso del container); fallisce come invite-from.
#   run.sh sipp-subscribe <nome> <utente> <password> <numero> <pbx>
#       sottoscrizione BLF (subscribe.xml): SUBSCRIBE con Event: dialog per
#       <numero> come l'utente SIP <utente> (digest con <password>) verso
#       <pbx> (indirizzo:porta del PBX: questi container non conoscono
#       PBX_IP); stampa il corpo del primo NOTIFY ricevuto dopo una riga
#       «notify». Codice d'uscita di sipp (0: scenario riuscito).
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
py)
    seconds=$1
    script=$2
    shift 2
    valid_name "${script%.py}"
    name="py-$$"
    status=0
    timeout -k 5 "$seconds" python3 -I "/sipp/$script" "$@" >"$work/$name.out" 2>&1 </dev/null || status=$?
    cat "$work/$name.out"
    rm -f "$work/$name.out"
    echo "script $script: codice $status"
    exit "$status"
    ;;
pyout)
    name=$1
    valid_name "$name"
    cat "$work/$name.out"
    ;;
put-file)
    case "$1" in
    '' | *[!A-Za-z0-9.-]*) echo "nome non valido: $1" >&2; exit 2 ;;
    esac
    printf '%s' "$2" | base64 -d >"$work/.put-file.$$"
    size=$(wc -c <"$work/.put-file.$$")
    mv -f "$work/.put-file.$$" "$work/$1"
    echo "scritto $work/$1 ($size byte)"
    ;;
prov-ca)
    printf '%s' "$1" | base64 -d >"$work/ca.pem"
    grep -q 'BEGIN CERTIFICATE' "$work/ca.pem"
    echo "CA scritta in $work/ca.pem"
    ;;
prov-get | prov-burst)
    name=$1
    valid_name "$name"
    if [ "$command" = prov-get ]; then
        times=0
    else
        times=$2
        shift
        case "$times" in
        '' | *[!0-9]*) echo "numero di richieste non valido: $times" >&2; exit 2 ;;
        esac
    fi
    python3 -I - "$work/ca.pem" "$work/$name.body" "$times" "$2" "${3:-}" <<'PYEOF'
import http.client, ssl, sys, urllib.parse

ca, body_file, times, url, agent = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4], sys.argv[5]


def get(target):
    parts = urllib.parse.urlsplit(target)
    if parts.scheme == "https":
        context = ssl.create_default_context(cafile=ca)
        conn = http.client.HTTPSConnection(parts.hostname, parts.port or 443, timeout=10, context=context)
    else:
        conn = http.client.HTTPConnection(parts.hostname, parts.port or 80, timeout=10)
    path = parts.path + ("?" + parts.query if parts.query else "")
    headers = {"User-Agent": agent} if agent else {}
    conn.request("GET", path, headers=headers)
    response = conn.getresponse()
    data = response.read()
    conn.close()
    return response, data


if times == 0:
    response, data = get(url)
    with open(body_file, "wb") as f:
        f.write(data)
    print("status %d" % response.status)
    for key, value in response.getheaders():
        print("header %s: %s" % (key.lower(), value))
    print("body")
    sys.stdout.write(data.decode("utf-8", "replace"))
else:
    for i in range(1, times + 1):
        response, _ = get(url.replace("{i}", "%02d" % i))
        print("%d %d %s" % (i, response.status, response.getheader("Retry-After") or "-"))
PYEOF
    ;;
prov-sum)
    valid_name "$1"
    case "$2" in
    GET | HEAD) ;;
    *) echo "metodo non valido: $2" >&2; exit 2 ;;
    esac
    python3 -I - "$work/ca.pem" "$2" "$3" "${4:-}" "${5:-}" <<'PYEOF'
import hashlib, http.client, ssl, sys, urllib.parse

ca, method, url, agent, extra = sys.argv[1:6]
parts = urllib.parse.urlsplit(url)
if parts.scheme == "https":
    context = ssl.create_default_context(cafile=ca)
    conn = http.client.HTTPSConnection(parts.hostname, parts.port or 443, timeout=60, context=context)
else:
    conn = http.client.HTTPConnection(parts.hostname, parts.port or 80, timeout=60)
headers = {"User-Agent": agent} if agent else {}
if extra:
    key, _, value = extra.partition(":")
    headers[key.strip()] = value.strip()
conn.request(method, parts.path + ("?" + parts.query if parts.query else ""), headers=headers)
response = conn.getresponse()
digest, size = hashlib.sha256(), 0
while True:
    chunk = response.read(65536)
    if not chunk:
        break
    digest.update(chunk)
    size += len(chunk)
conn.close()
print("status %d" % response.status)
for key, value in response.getheaders():
    print("header %s: %s" % (key.lower(), value))
print("size %d" % size)
print("sha256 %s" % digest.hexdigest())
PYEOF
    ;;
tftp-get)
    name=$1
    client=$2
    host=$3
    port=$4
    remote=$5
    shift 5
    valid_name "$name"
    file="$work/$name.bin"
    rm -f "$file" "$work/$name.log"
    status=0
    case "$client" in
    hpa) timeout -k 5 40 tftp "$host" "$port" "$@" -c get "$remote" "$file" >"$work/$name.log" 2>&1 </dev/null || status=$? ;;
    curl) timeout -k 5 40 curl -sS --max-time 30 -o "$file" "$@" "tftp://$host:$port/$remote" >"$work/$name.log" 2>&1 </dev/null || status=$? ;;
    busybox) timeout -k 5 40 busybox tftp -g -r "$remote" -l "$file" "$@" "$host" "$port" >"$work/$name.log" 2>&1 </dev/null || status=$? ;;
    *) echo "client non valido: $client" >&2; exit 2 ;;
    esac
    echo "rc $status"
    if [ -s "$file" ]; then
        echo "size $(wc -c <"$file")"
        echo "sha256 $(sha256sum "$file" | cut -d' ' -f1)"
    else
        echo "size -"
        echo "sha256 -"
    fi
    echo "log $(tail -n 1 "$work/$name.log" 2>/dev/null || true)"
    ;;
invite-from | invite-time)
    name=$1
    valid_name "$name"
    if [ ! -f "$work/$name.msg" ]; then
        echo "file dei messaggi assente: $work/$name.msg" >&2
        exit 1
    fi
    # Ogni messaggio comincia con «---- AAAA-MM-GG HH:MM:SS.micro», poi una
    # riga «UDP message sent/received», una vuota e il messaggio.
    if [ "$command" = invite-from ]; then
        found=$(awk '/^INVITE sip:/ { inside = 1 } inside && /^From:/ { sub(/\r$/, ""); print; exit }' "$work/$name.msg")
    else
        found=$(awk '/^-----------------------------------------------/ { stamp = $2 " " $3 } /^INVITE sip:/ { print stamp; exit }' "$work/$name.msg")
    fi
    if [ -z "$found" ]; then
        echo "nessun INVITE in $work/$name.msg" >&2
        exit 1
    fi
    printf '%s\n' "$found"
    ;;
sipp-subscribe)
    name=$1
    valid_name "$name"
    rm -f "$work/$name".*
    status=0
    timeout -k 5 40 sipp "$5" -sf /sipp/subscribe.xml -s "$4" -key user "$2" -au "$2" -ap "$3" \
        -m 1 -nostdin -trace_msg -message_file "$work/$name.msg" \
        -trace_err -error_file "$work/$name.err" \
        >"$work/$name.out" 2>&1 </dev/null || status=$?
    report "$name" "$status"
    echo "notify"
    # Il primo NOTIFY ricevuto nel file dei messaggi: il corpo, dopo la
    # riga vuota che chiude le intestazioni.
    if [ -f "$work/$name.msg" ]; then
        python3 -I - "$work/$name.msg" <<'PYEOF'
import sys

text = open(sys.argv[1], encoding="utf-8", errors="replace").read()
for chunk in text.split("\n-----------------------------------------------"):
    lines = chunk.split("\n")
    if not any("message received" in line for line in lines[:2]):
        continue
    rest = "\n".join(lines[2:]).lstrip("\n")
    if not rest.startswith("NOTIFY "):
        continue
    parts = rest.replace("\r\n", "\n").split("\n\n", 1)
    sys.stdout.write(parts[1].strip() + "\n" if len(parts) > 1 else "")
    break
PYEOF
    fi
    exit "$status"
    ;;
*)
    echo "uso: run.sh run|start|pystart|py|pyout|put-file|wait|stop|ctl|count|prov-ca|prov-get|prov-burst|prov-sum|sipp-subscribe …" >&2
    exit 2
    ;;
esac
