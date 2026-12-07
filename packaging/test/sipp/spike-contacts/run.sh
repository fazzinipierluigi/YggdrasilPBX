#!/usr/bin/env bash
# Prova usa e getta (Fase 3, pezzo 6, Task 1): nome del chiamante cercato con
# CURL() verso un server HTTP locale, su Asterisk 22.11 della release, sul
# modello di spike-security e spike-tftp-pnp. Un solo container (Asterisk,
# server HTTP di prova, telefoni SIPp 101 e 102 come UAS, «provider» SIPp come
# UAC, collettore ARI finto) sulla rete bridge predefinita di Docker (serve un
# indirizzo che non risponde per il timeout di connessione).
#   packaging/test/sipp/spike-contacts/run.sh [TARBALL]
# Gli esiti vanno in out/ (ignorata da git). Container ed eventuali processi si
# rimuovono alla fine; il tag dell'immagine ygg-spike-p6:latest resta.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
# shellcheck source=/dev/null
. "$root/asterisk-build/versions.env"
tarball=${1:-$root/asterisk-build/dist/asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz}
[ -f "$tarball" ] || { echo "tarball assente: $tarball (passalo come primo argomento)" >&2; exit 1; }
out="$here/out"; rm -rf "$out"; mkdir -p "$out"
exec > >(tee "$out/run.log") 2>&1
A=ygg-spike-p6-ast
cleanup() { docker rm -f $A > /dev/null 2>&1; }
trap cleanup EXIT
step() { echo; echo "=== $* ==="; }
ex() { docker exec $A "$@"; }
sh_() { docker exec $A sh -c "$1"; }
cli() { ex /opt/asterisk/asterisk -C /etc/ast/asterisk.conf -rx "$1" | sed 's/\x1b\[[0-9;]*m//g'; }
ari() { # ari METODO PERCORSO [opzioni curl]
    local m=$1 p=$2; shift 2
    ex curl -s -u spike:spike -X "$m" "http://127.0.0.1:8088/ari/$p" -w ' [HTTP %{http_code}]' "$@"; echo
}
setg() { ari POST asterisk/variable --get --data-urlencode "variable=$1" --data-urlencode "value=$2"; }
getg() { ari GET asterisk/variable --get --data-urlencode "variable=$1"; }
mode() { sh_ "printf '%s' '$1' > /tmp/mode"; }
name() { docker exec -i $A sh -c 'cat > /tmp/name' <<< "$1"; }
logoff() { sh_ 'wc -c < /var/ast/log/asterisk.log'; }
logsince() { sh_ "tail -c +$(($1 + 1)) /var/ast/log/asterisk.log"; }
httpoff() { sh_ 'touch /tmp/http.log; wc -c < /tmp/http.log'; }
httpsince() { sh_ "tail -c +$(($1 + 1)) /tmp/http.log"; }
uasoff() { sh_ "touch /tmp/uas$1.msg; wc -c < /tmp/uas$1.msg"; }
uasfrom() { sleep 1; sh_ "tail -c +$(($2 + 1)) /tmp/uas$1.msg | awk '/^INVITE /{f=1} f && /^From:/{print; f=0}'"; }
# Un'esecuzione del provider: call NUMERO NOME PAI DID [N [RATE [MAXCONC]]]
call() {
    local n=${5:-1} r=${6:-5} l=${7:-50} d; d=/tmp/run$RANDOM
    docker exec -i $A sh -c "mkdir -p $d && cat > $d/in.csv" <<< "SEQUENTIAL
$1;$2;$3;$4"
    ex sh -c "cd $d && sipp -sf /spike/uac.xml -inf in.csv 127.0.0.1:5060 -i 127.0.0.1 -p 5080 -m $n -r $r -l $l -nostdin -trace_rtt -rtt_freq 1 -timeout 60 > sipp.out 2>&1; grep -E 'Successful call|Failed call' sipp.out | tail -2 | tr -s ' ' | tr '\n' ' '; echo; echo $d > /tmp/lastrun"
}
stat_rtt() { # mediana, 95° percentile, massimo, n (ms) dell'ultima esecuzione
    docker exec -i $A sh -c 'python3 -I - "$(cat /tmp/lastrun)"' <<'PY'
import sys, csv, statistics, math
import glob
rows = [float(r["response_time_ms"]) for r in csv.DictReader(open(glob.glob(sys.argv[1] + "/*rtt.csv")[0]), delimiter=";")]
rows.sort()
p95 = rows[min(len(rows) - 1, math.ceil(0.95 * len(rows)) - 1)]
print(f"INVITE->180 (ms): n={len(rows)} mediana={statistics.median(rows)} p95={p95} max={rows[-1]} min={rows[0]}")
PY
}
stat_us() { # tempi di CURL() in µs dalle righe CNAMT del log da OFFSET
    logsince "$1" | grep -a CNAMT | sed 's/.*us=\([0-9]*\) len=\([0-9]*\).*/\1 \2/' | python3 -I -c '
import sys, statistics, math
v = sorted(int(l.split()[0]) for l in sys.stdin if l.strip())
if not v: print("nessuna riga CNAMT"); sys.exit()
p95 = v[min(len(v) - 1, math.ceil(0.95 * len(v)) - 1)]
print(f"CURL() nel dialplan (µs): n={len(v)} mediana={statistics.median(v):.0f} p95={p95} max={v[-1]} min={v[0]}")'
}
cnamt() { logsince "$1" | grep -a CNAMT | sed 's/^\[[^]]*\] //'; }

docker build -q --build-arg BASE="$DEBIAN_IMAGE" -t ygg-spike-p6:latest "$here" > /dev/null
cleanup
docker run -d --name $A -v "$tarball:/dist/asterisk.tar.gz:ro" -v "$here:/spike:ro" ygg-spike-p6:latest bash /spike/inside.sh > /dev/null
for _ in $(seq 1 120); do ex test -f /var/ast/run/pronto 2> /dev/null && break; sleep 0.5; done
docker logs $A | tail -1
docker exec -d $A python3 -I /spike/httpd.py 8090
docker exec -d $A sipp -sf /spike/uas.xml -i 127.0.0.1 -p 5070 -nostdin -m 1000000 -trace_msg -message_file /tmp/uas101.msg
docker exec -d $A sipp -sf /spike/uas.xml -i 127.0.0.1 -p 5071 -nostdin -m 1000000 -trace_msg -message_file /tmp/uas102.msg
docker exec -d $A python3 -I /spike/listen.py spike
sleep 2
KEY=0123456789abcdef0123456789abcdef
BASE=http://127.0.0.1:8090
DID=0612000101

step "1. Moduli caricati nell'artefatto"
cli "module show like curl"; cli "module show like func_uri"; cli "module show like app_queue"
cli 'dialplan eval function URIENCODE(Rossi&Figli/é(+39))'
echo "-- CURLOPT dalla guida del modulo (opzioni di tempo, intestazioni, codici d'errore):"
cli "core show function CURLOPT" | grep -E "conntimeout|dnstimeout|httptimeout|httpheader|failurecodes|Multiple calls"

step "2. Latenza aggiunta da CURL() verso 127.0.0.1 (100 chiamate, 5/s, interno 101)"
echo "-- globale YGG_LOOKUP vuota (riferimento: il Gosub ritorna subito)"
setg YGG_LOOKUP ''; setg YGG_LOOKUP_KEY "$KEY"; getg YGG_LOOKUP
mode ok; name 'Rossi Mario'
o=$(logoff); call +390212345678 'Chiamante' '' $DID 100 5; stat_rtt
echo "-- YGG_LOOKUP = $BASE, risposta 200 immediata"
setg YGG_LOOKUP "$BASE"
o=$(logoff); h=$(httpoff); call +390212345678 'Chiamante' '' $DID 100 5; stat_rtt; stat_us "$o"
echo "richieste ricevute dal server: $(httpsince "$h" | wc -l)"
echo "-- 100 chiamate, 20/s, fino a 30 contemporanee"
o=$(logoff); call +390212345678 'Chiamante' '' $DID 100 20 30; stat_rtt; stat_us "$o"

step "3. Timeout e risposte del server (una chiamata per caso; httptimeout=1, conntimeout=1)"
for m in ok empty 403 500 403b 500b mute slow:3 drip; do
    echo "## server in modo «$m»"
    mode "$m"; o=$(logoff); u=$(uasoff 101)
    call +390212345678 'Chiamante' '' $DID 1; stat_rtt; cnamt "$o"; uasfrom 101 "$u"
    logsince "$o" | grep -a -E "WARNING|ERROR" | sed 's/^\[[^]]*\] //' | head -3
done
mode ok
echo "## porta chiusa (YGG_LOOKUP = http://127.0.0.1:9)"
setg YGG_LOOKUP http://127.0.0.1:9
o=$(logoff); u=$(uasoff 101); call +390212345678 'Chiamante' '' $DID 1; stat_rtt; cnamt "$o"; uasfrom 101 "$u"
logsince "$o" | grep -a -E "WARNING|ERROR|127.0.0.1:9" | sed 's/^\[[^]]*\] //' | head -3
echo "## indirizzo che non risponde (10.255.255.1), conntimeout 1 e 2"
setg YGG_LOOKUP http://10.255.255.1:8090
for ct in 1 2; do setg YGG_CT $ct; o=$(logoff); call +390212345678 'Chiamante' '' $DID 1; stat_rtt; cnamt "$o"; done
setg YGG_CT ''
echo "## indirizzo che non risponde con httptimeout 5 (isola conntimeout): conntimeout 1 e 2"
setg YGG_LOOKUP http://10.255.255.1:8090; setg YGG_HT 5
for ct in 1 2; do setg YGG_CT $ct; o=$(logoff); call +390212345678 'Chiamante' '' $DID 1; echo "conntimeout=$ct"; cnamt "$o"; logsince "$o" | grep -a WARNING | sed 's/^\[[^]]*\] //' | head -2; done
setg YGG_CT ''; setg YGG_HT ''
echo "## nome host che non si risolve (dnstimeout), conntimeout 1"
setg YGG_LOOKUP http://nessun-host.invalid:8090
o=$(logoff); call +390212345678 'Chiamante' '' $DID 1; stat_rtt; cnamt "$o"
setg YGG_LOOKUP "$BASE"
echo "## unità di httptimeout, server muto: 1, 2, 0.5, 1500 (millisecondi?)"
mode mute
for ht in 1 2 0.5 1500; do setg YGG_HT $ht; o=$(logoff); call +390212345678 'Chiamante' '' $DID 1; echo "httptimeout=$ht"; stat_rtt; cnamt "$o"; done
echo "## httptimeout=1 con corpo a goccia (4 s in tutto): tempo totale o di inattività?"
mode drip; setg YGG_HT 1; o=$(logoff); call +390212345678 'Chiamante' '' $DID 1; stat_rtt; cnamt "$o"
echo "## failurecodes=403,500 con 403 e 500 con corpo"
setg YGG_HT ''; setg YGG_FC '403,500'
for m in 403b 500b ok; do mode $m; o=$(logoff); u=$(uasoff 101); call +390212345678 'Chiamante' '' $DID 1; echo "modo $m"; cnamt "$o"; uasfrom 101 "$u"; logsince "$o" | grep -a -E "WARNING|ERROR" | sed 's/^\[[^]]*\] //' | head -2; done
setg YGG_FC ''; mode ok
echo "## 10 chiamate contemporanee con server muto (si serializzano?)"
mode mute; o=$(logoff); call +390212345678 'Chiamante' '' $DID 10 10 10; stat_rtt; stat_us "$o"; mode ok

step "4. Chiave: intestazione e log"
mode ok
h=$(httpoff); call +390212345678 'Chiamante' '' $DID 1
echo "-- intestazioni viste dal server (X-Ygg-Key presente? User-Agent?):"
httpsince "$h" | python3 -I -c 'import sys,json
for l in sys.stdin:
    r=json.loads(l); print(r["path"], r["hlist"])'
echo "-- due Gosub nella stessa chiamata (DID ...108): intestazioni duplicate?"
h=$(httpoff); call +390212345678 'Chiamante' '' 0612000108 1
httpsince "$h" | python3 -I -c 'import sys,json
for l in sys.stdin:
    r=json.loads(l); print([x for x in r["hlist"] if x[0].lower()=="x-ygg-key"])'
echo "-- la chiave compare nel log con il logger.conf della release (verbose senza livello)?"
echo "conteggio nel log: asterisk.log=$(sh_ "grep -ac $KEY /var/ast/log/asterisk.log") stdout.log=$(sh_ "grep -ac $KEY /var/ast/log/stdout.log")"
echo "-- porta chiusa, 403, muto: l'errore di CURL() scrive l'URL nel log?"
for m in 403 mute; do mode $m; o=$(logoff); call +390212345678 'Chiamante' '' $DID 1; echo "modo $m: righe del log con 'cnam' o 127.0.0.1: $(logsince "$o" | grep -a -c -E 'cnam/|127.0.0.1:8090')"; done
mode ok
echo "-- chiave nel percorso (DID ...106) con server muto, verbosità predefinita: l'avviso di CURL() la scrive?"
mode mute; o=$(logoff); call +390212345678 'Chiamante' '' 0612000106 1; echo "righe con la chiave: $(logsince "$o" | grep -a -c "$KEY")"
logsince "$o" | grep -a WARNING | sed 's/^\[[^]]*\] //' | head -2; mode ok
echo "-- verbosità 5 nel log di file (verbose(5)): la chiave compare?"
sh_ "sed -i 's#=> notice,warning,error,verbose,debug#=> notice,warning,error,verbose(5),debug#' /etc/ast/logger.conf"
cli "logger reload" > /dev/null; sleep 1
o=$(logoff); call +390212345678 'Chiamante' '' $DID 1; sleep 1
echo "intestazione (cnam): righe con la chiave: $(logsince "$o" | grep -a -c "$KEY")"
logsince "$o" | grep -a "$KEY" | sed 's/^\[[^]]*\] //' | head -3
echo "-- stessa verbosità con la chiave nel percorso (DID ...106)"
o=$(logoff); call +390212345678 'Chiamante' '' 0612000106 1; sleep 1
logsince "$o" | grep -a "$KEY" | sed 's/^\[[^]]*\] //' | head -3
sh_ "sed -i 's#verbose(5)#verbose#' /etc/ast/logger.conf"; cli "logger reload" > /dev/null

step "4b. CURLOPT(httpheader) globale via ARI (la chiave fuori dal dialplan)?"
ari POST asterisk/variable --get --data-urlencode "variable=CURLOPT(httpheader)" --data-urlencode "value=X-Glob: uno"
ari POST asterisk/variable --get --data-urlencode "variable=CURLOPT(httpheader)" --data-urlencode "value=X-Glob: uno"
h=$(httpoff); call +390212345678 'Chiamante' '' $DID 1
httpsince "$h" | python3 -I -c 'import sys,json
for l in sys.stdin:
    r=json.loads(l); print("intestazioni X-Glob viste:", [x for x in r["hlist"] if x[0].lower()=="x-glob"])'

step "5. Variabili globali: ricarica del dialplan, ricarica del supervisore, riavvio"
setg YGG_LOOKUP "$BASE"; setg YGG_LOOKUP_KEY "$KEY"
echo "-- dopo module reload pbx_config.so da CLI:"; cli "module reload pbx_config.so"; getg YGG_LOOKUP; getg YGG_LOOKUP_KEY
echo "-- dopo dialplan reload:"; cli "dialplan reload"; getg YGG_LOOKUP
echo "-- dopo la sequenza del supervisore (PUT /asterisk/modules/…, nell'ordine di RELOAD_MODULES):"
for m in res_pjsip.so pbx_config.so res_musiconhold.so app_queue.so app_voicemail.so; do echo -n "$m "; ari PUT "asterisk/modules/$m"; done
getg YGG_LOOKUP; getg YGG_LOOKUP_KEY
echo "-- una chiamata dopo le ricariche: il nome arriva?"
name 'Dopo Ricarica'; o=$(logoff); u=$(uasoff 101); call +390212345678 'Chiamante' '' $DID 1; cnamt "$o"; uasfrom 101 "$u"
echo "-- riavvio di Asterisk (SIGTERM al PID, stessa riga di comando di inside.sh)"
astpid() { sh_ "ps -eo pid,args | grep -a '[a]sterisk.bin -C' | awk '{print \$1}' | head -1"; }
pid=$(astpid); echo "pid prima: $pid"; ex kill -TERM "$pid"
for _ in $(seq 1 40); do [ -z "$(astpid)" ] && break; sleep 0.5; done
docker exec -d $A sh -c 'cd /; umask 0022; setsid runuser -u yggdrasil -- /opt/asterisk/asterisk -C /etc/ast/asterisk.conf -f >> /var/ast/log/stdout.log 2>&1 < /dev/null'
for _ in $(seq 1 60); do ex curl -sf -u spike:spike http://127.0.0.1:8088/ari/asterisk/info > /dev/null 2>&1 && break; sleep 0.5; done
echo "pid dopo: $(astpid)"
echo "-- il WebSocket del collettore cade col riavvio: lo si riapre (come fa il servizio a ogni connessione)"
docker exec -d $A python3 -I /spike/listen.py spike; sleep 1
getg YGG_LOOKUP; getg YGG_LOOKUP_KEY
echo "-- chiamata subito dopo il riavvio, senza globali: parte lo stesso?"
o=$(logoff); u=$(uasoff 101); call +390212345678 'Chiamante' '' $DID 1; cnamt "$o"; uasfrom 101 "$u"
echo "-- globali riscritte (come il ciclo ogni 30 s): il nome torna"
setg YGG_LOOKUP "$BASE"; setg YGG_LOOKUP_KEY "$KEY"
o=$(logoff); u=$(uasoff 101); call +390212345678 'Chiamante' '' $DID 1; cnamt "$o"; uasfrom 101 "$u"
echo "-- POST con valore vuoto = variabile vuota? e con una chiave di 32 byte letterali con caratteri speciali:"
setg YGG_LOOKUP ''; getg YGG_LOOKUP; setg YGG_LOOKUP "$BASE"

step "6. Nome nel From verso l'interno (risposta del server -> CALLERID(name) -> INVITE al 101)"
mode ok
while IFS= read -r nm; do
    name "$nm"; u=$(uasoff 101); o=$(logoff)
    call +390212345678 'Chiamante' '' $DID 1 > /dev/null
    echo "server: «$nm»"; uasfrom 101 "$u"; cnamt "$o"
done <<'NAMES'
José Müller-Łukasz Ñandú
L'Oréal S.p.A.
Rossi & Figli
A/B (Srl) +39 - 3.5
Smith, John "JJ"; $x ${EXTEN} \ | } {
Mario,Rossi)
日本語 Тест
NAMES
echo "## lunghezza massima del nome (server risponde N byte)"
for n in 50 63 64 100 127 255 1000 2000; do
    mode "long:$n"; u=$(uasoff 101); call +390212345678 'Chiamante' '' $DID 1 > /dev/null
    echo "N=$n -> From: $(uasfrom 101 "$u" | head -1 | wc -c) byte di riga From, nome di $(uasfrom 101 "$u" | head -1 | sed -n 's/^From: "\([^"]*\)".*/\1/p' | wc -c) byte"
done
mode ok
echo "## variante con ExecIf (DID ...107) e nome con virgola e parentesi"
name 'Rossi, Mario (Srl)'; u=$(uasoff 101); call +390212345678 'Chiamante' '' 0612000107 1 > /dev/null; uasfrom 101 "$u"
name 'Rossi Mario'
echo "## nome del provider (From e PAI) in CALLERID(name) prima del Gosub (parametro c= visto dal server)"
for t in "Provider Ñame|" "Provider Ñame|P-Asserted-Identity: \"PAI Name\" <sip:+390299999999@127.0.0.1>" "|" "L'Oréal & C. (Italia)|"; do
    nm=${t%%|*}; pai=${t#*|}
    h=$(httpoff); call +390212345678 "$nm" "$pai" $DID 1 > /dev/null
    echo "From=«$nm» PAI=«$pai»"; httpsince "$h" | python3 -I -c 'import sys,json
for l in sys.stdin: r=json.loads(l); print("  il server vede n=%s c=%s d=%s" % (r["query"].get("n"), r["query"].get("c"), r["query"].get("d")))'
done
echo "-- INVITE del provider con più dati nel From (esempio): nome lunghissimo (200 caratteri)"
long=$(python3 -I -c "print('Provider'*25)"); h=$(httpoff); call +390212345678 "$long" '' $DID 1 > /dev/null
httpsince "$h" | python3 -I -c 'import sys,json
for l in sys.stdin: r=json.loads(l); print("  lunghezza di c=", len(r["query"].get("c")[0]), "; riga richiesta di", len(r["raw"]), "byte")'

step "7. Destinazioni: ring group, coda, follow-me, Stasis (collettore)"
name 'Rossi Mario'
cli "queue show q1" | head -8
for t in "0612000102 ring group (101&102)" "0612000103 coda q1" "0612000104 follow-me (103 irraggiungibile, poi 102)"; do
    d=${t%% *}; echo "## $t"
    u1=$(uasoff 101); u2=$(uasoff 102)
    call +390212345678 'Chiamante' '' $d 1 > /dev/null; sleep 3
    echo "101:"; uasfrom 101 "$u1"; echo "102:"; uasfrom 102 "$u2"
done
echo "## collettore finto (ARI subscribeAll) su una chiamata normale: nome del chiamante per tipo di evento"
name 'Rossi Mario'; sh_ ': > /tmp/ari.log'; call +390212345678 'Chiamante' '' $DID 1 > /dev/null; sleep 1
ex python3 -I /spike/summarize.py

step "Fine"
sh_ 'ls /tmp/*.log /tmp/*.msg' ; docker exec $A sh -c 'cat /tmp/http.log | wc -l'
