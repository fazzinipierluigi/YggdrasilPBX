#!/usr/bin/env bash
# Prova usa e getta su Asterisk reale (Fase 2, pezzo 7, Task 1): ACL SIP
# globale (sezione type = acl di pjsip.conf), ordine delle regole, reload di
# res_pjsip via ARI con una chiamata in corso, ACL di 2000 voci, ACL per
# endpoint, log di sicurezza (security.log) e sua rotazione copia-e-svuota.
#
# Rete Docker dedicata, interna, IPv4 e IPv6, con più container telefono a IP
# distinti (spike.py, UA SIP minimo in Python) e una seconda rete per gli
# indirizzi fuori da 10.0.0.0/8:
#   ygg-spike-sec-net  10.1.2.0/24      fd00:5ec::/64
#   ygg-spike-sec-out  192.168.77.0/24  2001:db8:77::/64
#   ygg-spike-sec-ast  Asterisk  10.1.2.10  fd00:5ec::10  192.168.77.10  2001:db8:77::10
#   ygg-spike-sec-c3   telefono  10.1.2.3   fd00:5ec::3
#   ygg-spike-sec-c4   telefono  10.1.2.4   fd00:5ec::4
#   ygg-spike-sec-c5   telefono  10.1.2.5   fd00:5ec::5
#   ygg-spike-sec-x    telefono  192.168.77.20  2001:db8:77::20
#
#   packaging/test/sipp/spike-security/run.sh [prova…]
# Le prove sono acl order reload big endpoint seclog rotation inject (predefinito:
# tutte, in quest'ordine). Gli esiti vanno in
# packaging/test/sipp/spike-security/out/ (ignorata da git). Ogni fatto
# verificato stampa PASS o FAIL; il codice d'uscita è 1 se c'è un FAIL.
# Alla fine container e reti si rimuovono (anche in caso d'errore); il tag
# dell'immagine ygg-spike-sec:latest resta finché non lo si toglie a mano.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
# shellcheck source=/dev/null
. "$root/asterisk-build/versions.env"
tarball="$root/asterisk-build/dist/asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"
[ -f "$tarball" ] || { echo "tarball assente: $tarball" >&2; exit 1; }

image=ygg-spike-sec:latest
ast=ygg-spike-sec-ast
phones=(ygg-spike-sec-c3 ygg-spike-sec-c4 ygg-spike-sec-c5 ygg-spike-sec-x)
out="$here/out"
rm -rf "$out"
mkdir -p "$out"
exec > >(tee "$out/run.log") 2>&1

failures=0
pass() { echo "PASS $*"; }
fail() { echo "FAIL $*"; failures=$((failures + 1)); }
check() { # check DESCRIZIONE ATTESO OTTENUTO
    if [ "$2" = "$3" ]; then pass "$1 ($3)"; else fail "$1: atteso «$2», ottenuto «$3»"; fi
}
step() { echo; echo "=== $* ==="; }

cleanup() {
    docker rm -f "$ast" "${phones[@]}" > /dev/null 2>&1 || true
    docker network rm ygg-spike-sec-net ygg-spike-sec-out > /dev/null 2>&1 || true
}
trap cleanup EXIT

# ---------------------------------------------------------------- strumenti

astcli() { docker exec "$ast" /opt/asterisk/asterisk -C /etc/ast/asterisk.conf -rx "$1"; }
ari() { # ari METODO PERCORSO [opzioni curl]
    local method=$1 path=$2
    shift 2
    docker exec "$ast" curl -s -u spike:spike -X "$method" "$@" "http://127.0.0.1:8088/ari$path"
}
# messages : dalle righe [json] di security.log (stdin) al solo testo degli
# eventi, una riga per evento; le righe non JSON passano com'erano.
messages() {
    python3 -c '
import json, sys
for line in sys.stdin:
    try:
        print(json.loads(line)["logmsg"]["message"].rstrip("\n").replace("\n", "\\n"))
    except (ValueError, KeyError, TypeError):
        print(line, end="")
'
}
channels() { ari GET /channels | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))'; }

# ua TELEFONO [--tcp] PBX COMANDO… : esegue spike.py nel container del telefono.
ua() {
    local phone=$1
    shift
    docker exec "ygg-spike-sec-$phone" python3 -I /spike/spike.py "$@"
}
# first TELEFONO … : la prima risposta di Asterisk a una richiesta senza sfida.
# Non falliscono mai: spike.py esce con 1 quando la risposta non è 200.
first() { { ua "$@" --noauth || true; } | sed -n 's/.*prima \([0-9a-z]*\),.*/\1/p'; }
# final TELEFONO … : la risposta finale dopo l'autenticazione.
final() { { ua "$@" || true; } | tee -a "$out/ua.log" | sed -n "s/.*dopo l'autenticazione \([0-9a-z]*\).*/\1/p"; }

# Endpoint 300 senza regole d'accesso: lo vogliono tutte le configurazioni.
endpoint300='[300](phone)
aors = 300
auth = 300'

# setconf TESTO : pjsip.conf = base + endpoint 300 (se TESTO non lo definisce)
# + TESTO, poi reload di res_pjsip.so via ARI. Stampa il tempo del reload in
# secondi (time_total di curl) e lascia il codice HTTP in $out/last-reload.
setconf() {
    local text=$1
    case "$text" in
        *'[300](phone)'*) ;;
        *) text="$endpoint300"$'\n\n'"$text" ;;
    esac
    printf '%s\n' "$text" | docker exec -i "$ast" sh -c 'cat /spike/pjsip.conf - > /etc/ast/pjsip.conf'
    local res
    res=$(ari PUT /asterisk/modules/res_pjsip.so -o /dev/null -w '%{http_code} %{time_total}')
    echo "${res%% *}" > "$out/last-reload"
    echo "${res##* }"
}

# ---------------------------------------------------------------- ambiente

docker build -q --build-arg BASE="$DEBIAN_IMAGE" -t "$image" "$here" > /dev/null
cleanup
docker network create --internal --ipv6 --subnet 10.1.2.0/24 --subnet fd00:5ec::/64 \
    ygg-spike-sec-net > /dev/null
docker network create --internal --ipv6 --subnet 192.168.77.0/24 --subnet 2001:db8:77::/64 \
    ygg-spike-sec-out > /dev/null
docker create --name "$ast" --network ygg-spike-sec-net --ip 10.1.2.10 --ip6 fd00:5ec::10 \
    -v "$tarball:/dist/asterisk.tar.gz:ro" -v "$here:/spike:ro" \
    "$image" bash /spike/inside.sh > /dev/null
docker network connect --ip 192.168.77.10 --ip6 2001:db8:77::10 ygg-spike-sec-out "$ast"
docker start "$ast" > /dev/null
for n in 3 4 5; do
    docker run -d --name "ygg-spike-sec-c$n" --network ygg-spike-sec-net \
        --ip "10.1.2.$n" --ip6 "fd00:5ec::$n" -v "$here:/spike:ro" "$image" > /dev/null
done
docker run -d --name ygg-spike-sec-x --network ygg-spike-sec-out \
    --ip 192.168.77.20 --ip6 2001:db8:77::20 -v "$here:/spike:ro" "$image" > /dev/null
for _ in $(seq 1 60); do
    docker exec "$ast" test -f /var/ast/run/pronto 2> /dev/null && break
    sleep 0.5
done
docker logs "$ast"
setconf '' > /dev/null

P4=10.1.2.10
P6=fd00:5ec::10
OUT4=192.168.77.10
OUT6=2001:db8:77::10

# ---------------------------------------------------------------- prove

test_acl() {
    step "Step 1: ACL globale (deny sull'IP di un telefono)"
    setconf '[ygg-firewall]
type = acl
deny = 10.1.2.3/32' > /dev/null
    check "reload via ARI" 204 "$(cat "$out/last-reload")"
    check "REGISTER UDP dal telefono bloccato, prima risposta" 403 "$(first c3 $P4 register 100 Prova-sicura-100)"
    check "REGISTER TCP dal telefono bloccato, prima risposta" 403 "$(first c3 --tcp $P4 register 100 Prova-sicura-100)"
    check "INVITE UDP dal telefono bloccato, prima risposta" 403 "$(first c3 $P4 invite 100 Prova-sicura-100 600)"
    check "REGISTER dal telefono bloccato con la password giusta" "" "$(final c3 $P4 register 100 Prova-sicura-100)"
    check "REGISTER da un IP non bloccato, prima risposta (sfida)" 401 "$(first c4 $P4 register 100 Prova-sicura-100)"
    check "REGISTER da un IP non bloccato con la password" 200 "$(final c4 $P4 register 100 Prova-sicura-100)"
    check "INVITE da un IP non bloccato con la password" 200 "$(final c4 $P4 invite 100 Prova-sicura-100 600)"
    check "nessun evento di sicurezza per l'ACL globale" 0 \
        "$(docker exec "$ast" grep -c '/10.1.2.3/' /var/ast/log/security.log || true)"
    docker exec "$ast" grep -E 'ACL' /var/ast/log/asterisk.log | tail -n 4
}

test_order() {
    step "Step 2: ordine delle regole (vince l'ultima che combacia)"
    setconf '[ygg-firewall]
type = acl
deny = 0.0.0.0/0
permit = 10.0.0.0/8
deny = 10.1.2.3/32
deny = ::/0
permit = fd00::/8
deny = fd00:5ec::3/128' > /dev/null
    check "IPv4: 10.1.2.3 (deny /32 dopo permit /8)" 403 "$(first c3 $P4 register 100 x)"
    check "IPv4: 10.1.2.4 (permit /8 dopo deny /0)" 401 "$(first c4 $P4 register 100 x)"
    check "IPv4: 192.168.77.20 (solo deny /0)" 403 "$(first x $OUT4 register 100 x)"
    check "IPv6: fd00:5ec::3 (deny /128 dopo permit /8)" 403 "$(first c3 $P6 register 100 x)"
    check "IPv6: fd00:5ec::4 (permit /8 dopo deny ::/0)" 401 "$(first c4 $P6 register 100 x)"
    check "IPv6: 2001:db8:77::20 (solo deny ::/0)" 403 "$(first x $OUT6 register 100 x)"
    echo "-- stesse regole con il /32 prima del /8: se vince l'ultima, 10.1.2.3 passa"
    setconf '[ygg-firewall]
type = acl
deny = 0.0.0.0/0
deny = 10.1.2.3/32
permit = 10.0.0.0/8
deny = ::/0
deny = fd00:5ec::3/128
permit = fd00::/8' > /dev/null
    check "IPv4: 10.1.2.3 (permit /8 dopo deny /32)" 401 "$(first c3 $P4 register 100 x)"
    check "IPv6: fd00:5ec::3 (permit /8 dopo deny /128)" 401 "$(first c3 $P6 register 100 x)"
    check "IPv4: 192.168.77.20 (sempre solo deny /0)" 403 "$(first x $OUT4 register 100 x)"
    echo "-- due sezioni type = acl: si applicano tutte e due (una sola che nega basta)"
    setconf '[ygg-firewall]
type = acl
permit = 0.0.0.0/0

[ygg-firewall-2]
type = acl
deny = 10.1.2.3/32' > /dev/null
    check "due sezioni, 10.1.2.3 negato dalla seconda" 403 "$(first c3 $P4 register 100 x)"
    check "due sezioni, 10.1.2.4 ammesso" 401 "$(first c4 $P4 register 100 x)"
}

# call_across_reload ETICHETTA ACL… : una chiamata 100 (c5) -> 200 (c4) è su;
# durante la chiamata si scrive l'ACL e si ricarica; la chiamata deve restare
# su e 10.1.2.3 deve essere rifiutato. Il tempo del reload va in $reload_s.
call_across_reload() {
    local label=$1 acl=$2
    setconf '' > /dev/null
    ua c4 $P4 answer 200 Prova-sicura-200 40 > "$out/$label-answer.log" 2>&1 &
    local answer=$!
    sleep 1.5
    ua c5 $P4 call 100 Prova-sicura-100 200 20 > "$out/$label-call.log" 2>&1 &
    local call=$!
    sleep 4
    check "$label: canali prima del reload" 2 "$(channels)"
    check "$label: 10.1.2.3 ammesso prima del reload" 401 "$(first c3 $P4 register 100 x)"
    reload_s=$(setconf "$acl")
    check "$label: reload via ARI" 204 "$(cat "$out/last-reload")"
    echo "$label: reload in $reload_s s (time_total di curl, PUT /asterisk/modules/res_pjsip.so)"
    check "$label: canali subito dopo il reload" 2 "$(channels)"
    check "$label: 10.1.2.3 rifiutato dopo il reload" 403 "$(first c3 $P4 register 100 x)"
    check "$label: 10.1.2.4 ammesso dopo il reload" 401 "$(first c4 $P4 register 100 x)"
    local rc_call=0 rc_answer=0
    wait "$call" || rc_call=$?
    wait "$answer" || rc_answer=$?
    cat "$out/$label-call.log" "$out/$label-answer.log"
    check "$label: la chiamata resta su per 20 s e si chiude col nostro BYE" 0 "$rc_call"
    check "$label: il chiamato riceve il BYE solo alla fine" 0 "$rc_answer"
    check "$label: nessuna caduta nei log dei telefoni" 0 \
        "$(cat "$out/$label-call.log" "$out/$label-answer.log" | grep -c CADUTA || true)"
}

test_reload() {
    step "Step 3: reload senza cadute"
    call_across_reload reload '[ygg-firewall]
type = acl
deny = 10.1.2.3/32'
}

acl2000() { # 2000 voci deny /32 (1999 in 10.200.0.0/16 più 10.1.2.3), più $1
    echo '[ygg-firewall]'
    echo 'type = acl'
    python3 -c '
for i in range(1999):
    print(f"deny = 10.200.{i // 250}.{i % 250 + 1}/32")
'
    echo 'deny = 10.1.2.3/32'
    printf '%s' "${1:-}"
}

test_big() {
    step "Step 4: 2000 voci"
    local acl
    acl=$(acl2000)
    check "voci deny nell'ACL" 2000 "$(printf '%s\n' "$acl" | grep -c '^deny')"
    call_across_reload big "$acl"
    echo "big: reload da 0 a 2000 voci in $reload_s s" | tee -a "$out/tempi.txt"
    local times=() t
    for i in 1 2 3 4 5; do
        # Ogni giro cambia una voce, perché il file risulti modificato.
        t=$(setconf "$(acl2000 "deny = 10.201.0.$i/32")")
        times+=("$t")
    done
    echo "big: reload da 2000 a 2000 voci (una cambiata): ${times[*]} s" | tee -a "$out/tempi.txt"
    t=$(setconf '')
    echo "big: reload da 2000 a 0 voci: $t s" | tee -a "$out/tempi.txt"
    python3 -c '
import sys
worst = max(float(x) for x in sys.argv[1:])
print(("PASS" if worst < 1 else "FAIL") + f" reload con 2000 voci sotto 1 s (peggiore {worst:.3f} s)")
' "$reload_s" "${times[@]}" | tee -a "$out/tempi.txt"
    grep -q '^FAIL' "$out/tempi.txt" && failures=$((failures + 1))
    echo "-- controllo: il reload via CLI, misurato dentro il container, e le righe del reload nel log"
    docker exec "$ast" sh -c 'cat /spike/pjsip.conf > /etc/ast/pjsip.conf'
    printf '%s\n' "$endpoint300" "$(acl2000 'deny = 10.202.0.1/32')" \
        | docker exec -i "$ast" sh -c 'cat >> /etc/ast/pjsip.conf'
    docker exec "$ast" sh -c 's=$(date +%s%N); /opt/asterisk/asterisk -C /etc/ast/asterisk.conf -rx "module reload res_pjsip.so" > /dev/null; e=$(date +%s%N); echo "big: reload via CLI (asterisk -rx, compreso il client) con 2000 voci in $(( (e - s) / 1000000 )) ms"' \
        | tee -a "$out/tempi.txt"
    docker exec "$ast" grep -E "pjsip_wizard.conf|Type 'system' is not reloadable" /var/ast/log/asterisk.log | tail -n 3
    echo "-- riprova con l'ACL letta: 2000 voci attive"
    setconf "$acl" > /dev/null
    check "big: 10.1.2.3 (ultima voce) rifiutato" 403 "$(first c3 $P4 register 100 x)"
    check "big: 10.1.2.4 ammesso" 401 "$(first c4 $P4 register 100 x)"
    local t0 t1
    t0=$(date +%s.%N)
    for _ in $(seq 1 20); do first c4 $P4 register 100 x > /dev/null; done
    t1=$(date +%s.%N)
    echo "big: 20 REGISTER con 2000 voci in $(python3 -c "print(f'{$t1 - $t0:.2f}')") s (compreso docker exec)" \
        | tee -a "$out/tempi.txt"
}

test_endpoint() {
    step "Step 5: ACL per endpoint (Reti ammesse)"
    setconf '[300](phone)
aors = 300
auth = 300
deny = 0.0.0.0/0.0.0.0
deny = ::/0
permit = 192.168.77.0/24

[ygg-firewall]
type = acl
deny = 10.1.2.3/32' > /dev/null
    astcli "pjsip show endpoint 300" | grep -E '^ acl ' || true
    local mark
    mark=$(docker exec "$ast" sh -c 'wc -l < /var/ast/log/security.log')
    check "300 da 10.1.2.4 senza sfida, prima risposta" 401 "$(first c4 $P4 register 300 x)"
    check "300 da 10.1.2.4 con la password giusta" 401 "$(final c4 $P4 register 300 Prova-sicura-300)"
    check "300 da fd00:5ec::4 con la password giusta" 401 "$(final c4 $P6 register 300 Prova-sicura-300)"
    check "INVITE di 300 da 10.1.2.4 con la password giusta" 401 "$(final c4 $P4 invite 300 Prova-sicura-300 600)"
    check "300 da 192.168.77.20 (rete ammessa)" 200 "$(final x $OUT4 register 300 Prova-sicura-300)"
    check "300 da 2001:db8:77::20 (IPv6 non ammesso)" 401 "$(final x $OUT6 register 300 Prova-sicura-300)"
    check "100 da 10.1.2.4 (altro interno, senza regole)" 200 "$(final c4 $P4 register 100 Prova-sicura-100)"
    check "300 da 10.1.2.3 (ACL globale prima di quella dell'endpoint)" 403 "$(first c3 $P4 register 300 x)"
    docker exec "$ast" sh -c "tail -n +$((mark + 1)) /var/ast/log/security.log" | messages > "$out/endpoint-security.log"
    check "FailedACL dell'endpoint con ACLName" 1 \
        "$(grep -c 'FailedACL.*ACLName="not_match_endpoint_acl"' "$out/endpoint-security.log" | sed 's/^[1-9][0-9]*$/1/')"
    grep -o 'ACLName="[^"]*"' "$out/endpoint-security.log" | sort | uniq -c
    grep -o 'SecurityEvent="[^"]*"' "$out/endpoint-security.log" | sort | uniq -c
}

test_seclog() {
    step "Step 6: log di sicurezza"
    local log=/var/ast/log/security.log
    check "res_security_log.so via ARI" Running \
        "$(ari GET /asterisk/modules/res_security_log.so | python3 -c 'import json,sys; print(json.load(sys.stdin)["status"])')"
    ari GET /asterisk/modules/res_security_log.so > "$out/ari-res_security_log.json"
    cat "$out/ari-res_security_log.json"; echo
    echo "ARI su un modulo non caricato: $(ari GET /asterisk/modules/res_nonesiste.so -o /dev/null -w '%{http_code}')"
    check "modo di security.log creato da Asterisk (umask 0022)" "-rw-r--r-- yggdrasil" \
        "$(docker exec "$ast" stat -c '%A %U' $log)"
    setconf '[300](phone)
aors = 300
auth = 300
deny = 0.0.0.0/0.0.0.0
deny = ::/0
permit = 192.168.77.0/24

[ygg-firewall]
type = acl
deny = 10.1.2.3/32' > /dev/null
    local mark
    mark=$(docker exec "$ast" sh -c "wc -l < $log")
    echo "-- autenticazione riuscita: IPv4 UDP, IPv4 TCP, IPv6 UDP, IPv6 TCP"
    final c4 $P4 register 100 Prova-sicura-100 > /dev/null
    final c4 --tcp $P4 register 100 Prova-sicura-100 > /dev/null
    final c4 $P6 register 100 Prova-sicura-100 > /dev/null
    final c4 --tcp $P6 register 100 Prova-sicura-100 > /dev/null
    echo "-- password errata: REGISTER e INVITE, UDP e TCP"
    final c4 $P4 register 100 sbagliata > /dev/null
    final c4 --tcp $P6 register 100 sbagliata > /dev/null
    final c4 $P4 invite 100 sbagliata 600 > /dev/null
    echo "-- account inesistente"
    final c4 $P4 register 999 qualunque > /dev/null
    first c4 $P4 register 998 qualunque > /dev/null
    echo "-- ACL globale"
    first c3 $P4 register 100 x > /dev/null
    first c3 --tcp $P4 register 100 x > /dev/null
    echo "-- ACL dell'endpoint"
    final c4 $P4 register 300 Prova-sicura-300 > /dev/null
    sleep 1
    docker exec "$ast" sh -c "tail -n +$((mark + 1)) $log" > "$out/security-sample.json"
    messages < "$out/security-sample.json" > "$out/security-sample.log"
    grep -o 'SecurityEvent="[^"]*"' "$out/security-sample.log" | sort | uniq -c
    local ev
    for ev in SuccessfulAuth ChallengeResponseFailed InvalidAccountID FailedACL ChallengeSent; do
        if grep -q "SecurityEvent=\"$ev\"" "$out/security-sample.log"; then pass "evento $ev presente"; else fail "evento $ev assente"; fi
    done
    check "evento InvalidPassword (non atteso con PJSIP)" 0 "$(grep -c 'SecurityEvent="InvalidPassword"' "$out/security-sample.log" || true)"
    check "nessun evento dall'IP dell'ACL globale" 0 "$(grep -c '/10.1.2.3/' "$out/security-sample.log" || true)"
    echo "-- formati di RemoteAddress osservati"
    grep -o 'RemoteAddress="[^"]*"' "$out/security-sample.log" | sed 's#/[0-9]*"$#/<porta>"#' | sort -u
}

test_rotation() {
    step "Step 7: rotazione copia-e-svuota"
    local log=/var/ast/log/security.log
    local pid
    # Il wrapper del tarball avvia asterisk.bin attraverso il loader: si cerca
    # il processo che ha security.log aperto (non la shell che lo cerca). Le
    # voci di /proc/<pid>/fd si leggono solo come yggdrasil: root nel
    # container non ha CAP_SYS_PTRACE.
    pid=$(docker exec -u yggdrasil "$ast" sh -c 'for p in /proc/[0-9]*; do ls -l $p/fd 2>/dev/null | grep -q security.log && basename $p; done; true' | head -n 1)
    local fd
    fd=$(docker exec -u yggdrasil "$ast" sh -c "ls -l /proc/$pid/fd | grep 'security.log' | awk '{print \$9}'")
    echo "processo $pid: $(docker exec "$ast" sh -c "tr '\\0' ' ' < /proc/$pid/cmdline" | cut -c1-120)"
    echo "fd di security.log: $fd"
    local flags
    flags=$(docker exec -u yggdrasil "$ast" sh -c "grep flags /proc/$pid/fdinfo/$fd | awk '{print \$2}'")
    echo "flags dell'apertura: $flags (O_APPEND = 02000)"
    check "security.log aperto in append" 1 "$(python3 -c "print(1 if int('$flags', 8) & 0o2000 else 0)")"
    local inode_before size_before
    inode_before=$(docker exec "$ast" stat -c %i $log)
    size_before=$(docker exec "$ast" stat -c %s $log)
    # Copia-e-svuota come log_file.rs: copia in .1, poi set_len(0) sul posto.
    docker exec "$ast" runuser -u yggdrasil -- sh -c "cp $log $log.1 && truncate -s 0 $log"
    check "svuotato" 0 "$(docker exec "$ast" stat -c %s $log)"
    final c4 $P4 register 100 sbagliata > /dev/null
    sleep 0.5
    check "stesso inode dopo la rotazione" "$inode_before" "$(docker exec "$ast" stat -c %i $log)"
    local size_after
    size_after=$(docker exec "$ast" stat -c %s $log)
    echo "dimensione prima $size_before, dopo un evento $size_after"
    check "il primo byte è l'inizio di una riga (nessun buco di NUL)" "{" "$(docker exec "$ast" head -c 1 $log)"
    check "nessun NUL nel file" 0 "$(docker exec "$ast" sh -c "tr -cd '\\000' < $log | wc -c")"
    check "dimensione dopo un evento sotto 2 KiB" 1 "$([ "$size_after" -lt 2048 ] && echo 1 || echo 0)"
    docker exec "$ast" cat $log
    echo "-- file creato prima da Yggdrasil con modo 0600: Asterisk lo conserva?"
    docker exec "$ast" runuser -u yggdrasil -- sh -c "rm -f $log && install -m 0600 /dev/null $log"
    astcli "logger reload" > /dev/null
    final c4 $P4 register 100 sbagliata > /dev/null
    sleep 0.5
    check "modo dopo logger reload su file 0600 già esistente" "-rw------- yggdrasil" \
        "$(docker exec "$ast" stat -c '%A %U' $log)"
    check "eventi scritti nel file 0600" 1 \
        "$(docker exec "$ast" grep -c ChallengeResponseFailed $log | sed 's/^[1-9][0-9]*$/1/')"
    echo "-- file rimosso senza logger reload: Asterisk non lo ricrea da solo?"
    docker exec "$ast" rm -f $log
    final c4 $P4 register 100 sbagliata > /dev/null
    sleep 0.5
    echo "esiste dopo un evento: $(docker exec "$ast" sh -c "test -f $log && echo sì || echo no")"
    astcli "logger reload" > /dev/null
    echo "esiste dopo logger reload: $(docker exec "$ast" sh -c "test -f $log && stat -c '%A %U' $log || echo no")"
}

# logformat FORMATO : riscrive la riga del canale security di logger.conf
# con il formato dato ('' semplice, '[json]') e fa logger reload.
logformat() {
    docker exec "$ast" sh -c "sed -i 's#^\(/var/ast/log/security.log =>\) .*security\$#\1 $1security#' /etc/ast/logger.conf && grep security.log /etc/ast/logger.conf"
    astcli "logger reload" > /dev/null
}

# Iniezione nel log (revisione finale, I1): utenti del From/To con %XX che,
# se pjsip li decodifica e res_security_log non fa escape, aggiungerebbero
# campi (RemoteAddress di un'altra macchina) o righe intere. Le richieste
# partono da c4 (10.1.2.4); la «vittima» è c5 (10.1.2.5), che non manda
# niente. Le righe nuove si salvano in out/inject-security.log e se ne
# stampa anche il dump esadecimale, per vedere virgolette e ritorni a capo.
test_inject() {
    step "Step 8: iniezione nel log di sicurezza"
    local log=/var/ast/log/security.log
    setconf '' > /dev/null
    echo "-- formato semplice del canale security (quello di prima della correzione)"
    logformat ''
    local mark
    mark=$(docker exec "$ast" sh -c "wc -c < $log")
    local victim='%22%2CRemoteAddress%3D%22IPV4%2FUDP%2F10.1.2.5%2F5060%22'
    # Riga intera forgiata (i «:» vanno codificati, se no pjsip li prende
    # per il separatore della password) e un utente lungo per misurare
    # quanto dell'AccountID arriva nel log.
    local line='x%0A%5B2026-12-01 00%3A00%3A00.000%5D SECURITY%5B1%5D res_security_log.c%3A SecurityEvent%3D%22SuccessfulAuth%22%2CAccountID%3D%22y%22%2CRemoteAddress%3D%22IPV4%2FUDP%2F10.1.2.5%2F5060%22'
    line=${line// /%20}
    local long=0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789
    local user
    for user in "$victim" "$line" 'x%0Ay' 'a%0Db%09c%5Cd' 'q%22w%3De%2Cr' "$long"; do
        echo "-- utente: $user"
        { ua c4 $P4 register "$user" qualunque --noauth || true; } | tail -n 1
        { ua c4 $P4 register "$user" qualunque || true; } | tail -n 1
        { ua c4 --tcp $P4 invite "$user" qualunque 600 || true; } | tail -n 1
    done
    sleep 1
    docker exec "$ast" sh -c "tail -c +$((mark + 1)) $log" > "$out/inject-security.log"
    cat "$out/inject-security.log"
    echo "-- dump esadecimale (righe con AccountID)"
    grep -a 'InvalidAccountID' "$out/inject-security.log" | sed 's/^.*AccountID="//; s/",SessionID.*$//; s/,SessionID.*$//' | sort -u | od -c
    echo "-- righe fisiche e righe che iniziano con «[»"
    wc -l < "$out/inject-security.log"
    grep -c '^\[' "$out/inject-security.log" || true
    echo "-- occorrenze di 10.1.2.5"
    grep -c '10\.1\.2\.5' "$out/inject-security.log" || true
    echo "-- response del digest (stringa fra virgolette) per l'account 100, che esiste"
    mark=$(docker exec "$ast" sh -c "wc -c < $log")
    local resp
    for resp in 'x\",RemoteAddress=\"IPV4//10.1.2.5/' 'x",RemoteAddress="IPV4//10.1.2.5/'; do
        echo "response: $resp"
        { docker exec -e SPIKE_RESPONSE="$resp" ygg-spike-sec-c4 python3 -I /spike/spike.py $P4 register 100 x || true; } | tail -n 1
    done
    sleep 1
    docker exec "$ast" sh -c "tail -c +$((mark + 1)) $log" | grep -a 'ChallengeResponseFailed' | tee "$out/inject-response.log"
    echo "-- formato [json] del canale security (quello generato da asterisk_config.rs)"
    logformat '[json]'
    mark=$(docker exec "$ast" sh -c "wc -c < $log")
    for user in "$victim" 'x%0Ay' 'q%22w%3De%2Cr'; do
        { ua c4 $P4 register "$user" qualunque || true; } | tail -n 1
    done
    final c4 $P4 register 100 Prova-sicura-100 > /dev/null
    final c4 $P4 register 100 sbagliata > /dev/null
    sleep 1
    docker exec "$ast" sh -c "tail -c +$((mark + 1)) $log" > "$out/inject-security-json.log"
    cat "$out/inject-security-json.log"
    echo "-- digest e Call-ID scelti dal client verso l'account 100 (esiste), formato [json]"
    mark=$(docker exec "$ast" sh -c "wc -c < $log")
    local inj='x%22%2CRemoteAddress%3D%22IPV4%2FUDP%2F10.1.2.5%2F5060'
    local var val
    for var in "SPIKE_RESPONSE_RAW=$inj" "SPIKE_NONCE_RAW=$inj" \
        'SPIKE_RESPONSE_RAW=x",RemoteAddress="IPV4/UDP/10.1.2.5/5060' \
        'SPIKE_NONCE_RAW=x",RemoteAddress="IPV4/UDP/10.1.2.5/5060' \
        'SPIKE_CALL_ID=a",RemoteAddress="IPV4/UDP/10.1.2.5/5060' "SPIKE_CALL_ID=$inj"; do
        echo "variante: $var"
        { docker exec -e "$var" ygg-spike-sec-c4 python3 -I /spike/spike.py $P4 register 100 x || true; } | tail -n 1
    done
    sleep 1
    docker exec "$ast" sh -c "tail -c +$((mark + 1)) $log" > "$out/inject-digest-json.log"
    messages < "$out/inject-digest-json.log"
    echo "-- righe JSON valide / righe fisiche"
    python3 -c '
import json, sys
ok = bad = 0
for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
    try:
        json.loads(line); ok += 1
    except ValueError:
        bad += 1
print(f"valide {ok}, non valide {bad}")
' "$out/inject-security-json.log"
}

tests=("$@")
[ ${#tests[@]} -gt 0 ] || tests=(acl order reload big endpoint seclog rotation inject)
for t in "${tests[@]}"; do
    "test_$t"
done

docker exec "$ast" cat /var/ast/log/asterisk.log > "$out/asterisk.log" 2> /dev/null || true
docker exec "$ast" cat /var/ast/log/security.log.1 > "$out/security.log.1" 2> /dev/null || true
echo
echo "FAIL: $failures"
[ "$failures" -eq 0 ]
