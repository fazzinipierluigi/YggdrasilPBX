#!/usr/bin/env bash
# Prova usa e getta su Asterisk reale (Fase 3, pezzo 4, Task 1): SIP su TLS e
# SRTP con l'Asterisk 22.11 della release (asterisk-build/dist), sul modello
# della prova della sicurezza (packaging/test/sipp/spike-security).
#
# Rete Docker dedicata, interna, IPv4, con tre container telefono (spike.py,
# UA SIP minimo in Python con TLS, SDES e SRTP via pylibsrtp):
#   ygg-spike-tls-net  10.1.3.0/24
#   ygg-spike-tls-ast  Asterisk  10.1.3.10
#   ygg-spike-tls-c3   telefono  10.1.3.3
#   ygg-spike-tls-c4   telefono  10.1.3.4
#   ygg-spike-tls-c5   telefono e operatore TLS (uas)  10.1.3.5
#
#   packaging/test/sipp/spike-tls/run.sh [prova…]
# Le prove sono tools add help method reload samename removeadd verify guard
# toudp srtp acl seclog (predefinito: tutte, in quest'ordine; «add» va
# sempre per prima perché le altre vogliono il TLS acceso). Gli esiti vanno
# in packaging/test/sipp/spike-tls/out/ (ignorata da git), i certificati in
# out/certs/ (generati al volo da certs.sh, mai committati). Ogni fatto
# verificato stampa PASS o FAIL; il codice d'uscita è 1 se c'è un FAIL.
# Alla fine container e rete si rimuovono (anche in caso d'errore); il tag
# dell'immagine ygg-spike-tls:latest resta finché non lo si toglie a mano.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
# shellcheck source=/dev/null
. "$root/asterisk-build/versions.env"
tarball="$root/asterisk-build/dist/asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"
[ -f "$tarball" ] || { echo "tarball assente: $tarball" >&2; exit 1; }

image=ygg-spike-tls:latest
net=ygg-spike-tls-net
ast=ygg-spike-tls-ast
phones=(ygg-spike-tls-c3 ygg-spike-tls-c4 ygg-spike-tls-c5)
out="$here/out"
rm -rf "$out"
mkdir -p "$out/certs"
exec > >(tee "$out/run.log") 2>&1

failures=0
pass() { echo "PASS $*"; }
fail() { echo "FAIL $*"; failures=$((failures + 1)); }
check() { # check DESCRIZIONE ATTESO OTTENUTO
    if [ "$2" = "$3" ]; then pass "$1 ($3)"; else fail "$1: atteso «$2», ottenuto «$3»"; fi
}
step() { echo; echo "=== $* ==="; }

cleanup() {
    docker rm -f "$ast" "${phones[@]}" ygg-spike-tls-certs > /dev/null 2>&1 || true
    docker network rm "$net" > /dev/null 2>&1 || true
}
trap cleanup EXIT

# ---------------------------------------------------------------- strumenti

astcli() { docker exec "$ast" /opt/asterisk/asterisk -C /etc/ast/asterisk.conf -rx "$1" | sed 's/\x1b\[[0-9;]*m//g'; }
ari() { # ari METODO PERCORSO [opzioni curl]
    local method=$1 path=$2
    shift 2
    docker exec "$ast" curl -s -u spike:spike -X "$method" "$@" "http://127.0.0.1:8088/ari$path"
}
channels() { ari GET /channels | python3 -c 'import json,sys; print(len(json.load(sys.stdin)))'; }
astlog_mark() { docker exec "$ast" sh -c 'wc -l < /var/ast/log/asterisk.log'; }
astlog_since() { docker exec "$ast" sh -c "tail -n +$(($1 + 1)) /var/ast/log/asterisk.log"; }

# ua TELEFONO [--tcp|--tls] [--crypto] PBX COMANDO… : spike.py nel telefono.
ua() {
    local phone=$1
    shift
    docker exec "ygg-spike-tls-$phone" python3 -I /spike/spike.py "$@"
}
first() { { ua "$@" --noauth || true; } | tee -a "$out/ua.log" | sed -n 's/.*prima \([0-9a-z]*\),.*/\1/p'; }
final() { { ua "$@" || true; } | tee -a "$out/ua.log" | sed -n "s/.*dopo l'autenticazione \([0-9a-z]*\).*/\1/p"; }

P=10.1.3.10
CA=/spike/out/certs/ca1.crt

# tls CERT [riga…] : sezione [transport-tls] della spec §8.5 con i file
# /etc/ast/tls/CERT.crt e .key, più le righe date (method, …).
tls() {
    local cert=$1
    shift
    printf '[transport-tls]\ntype = transport\nprotocol = tls\nbind = 0.0.0.0:5061\n'
    printf 'cert_file = /etc/ast/tls/%s.crt\npriv_key_file = /etc/ast/tls/%s.key\n' "$cert" "$cert"
    printf 'verify_client = no\nverify_server = yes\nca_list_file = /etc/ast/tls/ca1.crt\nallow_reload = yes\n'
    # Senza method pjproject accetta solo TLS 1.0 (prova «method»): tutte le
    # altre prove usano sslv23, il valore scelto per la spec §8.5.
    [ -z "${TLS_METHOD-sslv23}" ] || printf 'method = %s\n' "${TLS_METHOD-sslv23}"
    [ $# -eq 0 ] || printf '%s\n' "$@"
}

# setconf TESTO : pjsip.conf = base + TESTO, poi reload di res_pjsip.so via
# ARI. Lascia il codice HTTP in $out/last-reload.
setconf() {
    printf '%s\n' "$1" | docker exec -i "$ast" sh -c 'cat /spike/pjsip.conf - > /etc/ast/pjsip.conf'
    ari PUT /asterisk/modules/res_pjsip.so -o /dev/null -w '%{http_code}' > "$out/last-reload"
    sleep 0.5
}

# serial [opzioni di s_client] : seriale del certificato presentato su 5061
# (verificato con la CA della prova), o «nessuno» se l'handshake fallisce.
serial() {
    local s
    s=$(docker exec ygg-spike-tls-c4 sh -c "echo | timeout 5 openssl s_client -connect $P:5061 -CAfile $CA -verify_return_error $* 2>/dev/null | openssl x509 -noout -serial 2>/dev/null" || true)
    echo "${s:-nessuno}"
}
expected_serial() { docker exec ygg-spike-tls-c4 openssl x509 -in "/spike/out/certs/$1.crt" -noout -serial; }
# proto OPZIONI : protocollo negoziato da s_client OPZIONI (handshake
# completo, -brief), o «no».
proto() {
    local p
    p=$(docker exec ygg-spike-tls-c4 sh -c "echo | timeout 5 openssl s_client -brief -connect $P:5061 -CAfile $CA $* 2>&1 | sed -n 's/^Protocol version: //p' | head -n 1" || true)
    echo "${p:-no}"
}
# pyproto : protocollo negoziato dal modulo ssl di python3 (il telefono
# della prova), o l'errore.
pyproto() {
    docker exec ygg-spike-tls-c4 python3 -c "
import socket, ssl
ctx = ssl.create_default_context(cafile='$CA')
try:
    s = ctx.wrap_socket(socket.create_connection(('$P', 5061)), server_hostname='$P')
    print(s.version())
except Exception as e:
    print('errore:', e)
" 2>&1
}
# restart_ast : riavvio del container di Asterisk (inside.sh rimette il
# pjsip.conf di base, senza TLS) e attesa che sia pronto.
restart_ast() {
    docker restart "$ast" > /dev/null
    sleep 2
    for _ in $(seq 1 120); do
        docker exec "$ast" test -f /var/ast/run/pronto 2> /dev/null && break
        sleep 0.5
    done
}
listening() { docker exec "$ast" sh -c "ss -ltnH 'sport = :5061' | wc -l"; }

# ---------------------------------------------------------------- ambiente

docker build -q --build-arg BASE="$DEBIAN_IMAGE" -t "$image" "$here" > /dev/null
cleanup
docker run --rm --name ygg-spike-tls-certs --user "$(id -u):$(id -g)" \
    -v "$out/certs:/out" -v "$here:/spike:ro" "$image" sh /spike/certs.sh | tee "$out/certs.txt"
docker network create --internal --subnet 10.1.3.0/24 "$net" > /dev/null
docker run -d --name "$ast" --network "$net" --ip 10.1.3.10 \
    -v "$tarball:/dist/asterisk.tar.gz:ro" -v "$here:/spike:ro" \
    "$image" bash /spike/inside.sh > /dev/null
for n in 3 4 5; do
    # c5 è anche l'operatore TLS: prov.example lo risolve il DNS di Docker.
    alias=()
    [ "$n" != 5 ] || alias=(--network-alias prov.example)
    docker run -d --name "ygg-spike-tls-c$n" --network "$net" --ip "10.1.3.$n" "${alias[@]}" \
        -v "$here:/spike:ro" "$image" > /dev/null
done
for _ in $(seq 1 120); do
    docker exec "$ast" test -f /var/ast/run/pronto 2> /dev/null && break
    sleep 0.5
done
docker logs "$ast"

# ---------------------------------------------------------------- prove

test_tools() {
    step "Strumenti: SIPp di Debian 12, pylibsrtp, moduli dell'artefatto"
    docker exec ygg-spike-tls-c4 sh -c 'dpkg-query -W sip-tester python3-pylibsrtp openssl'
    docker exec ygg-spike-tls-c4 sh -c 'sipp -v 2>&1 | grep -m1 SIPp'
    echo "-- sipp -t l1:"
    docker exec ygg-spike-tls-c4 sh -c "sipp -t l1 -sn uac $P:5061 -m 1 -timeout 2s 2>&1 | head -n 1" || true
    check "SIPp 3.6.1 di Debian senza TLS" 1 \
        "$(docker exec ygg-spike-tls-c4 sh -c "sipp -t l1 -sn uac $P:5061 -m 1 -timeout 2s 2>&1 | grep -c 'must compile SIPp with OpenSSL'" | sed 's/^[1-9][0-9]*$/1/')"
    check "SIPp: nessuna opzione SRTP in -h" 0 \
        "$(docker exec ygg-spike-tls-c4 sh -c 'sipp -h 2>&1 | grep -ci srtp' || true)"
    echo "-- moduli"
    astcli "module show like srtp"
    astcli "module show like res_pjsip_transport"
    astcli "module show like res_crypto"
    check "res_srtp.so in esecuzione" 1 "$(astcli 'module show like srtp' | grep -c 'res_srtp.so.*Running')"
    astcli "pjproject show buildopts" | tee "$out/buildopts.txt" | grep -i -E 'ssl|tls|srtp' || true
    docker exec "$ast" sh -c 'grep -E "libssl|libcrypto|libsrtp" /opt/asterisk/LIBRARIES.txt' || true
    docker exec "$ast" sh -c 'sha256sum /dist/asterisk.tar.gz'
}

test_add() {
    step "Aggiunta di [transport-tls] con una ricarica (Asterisk partito senza)"
    check "5061 chiusa all'avvio" 0 "$(listening)"
    setconf "$(tls pbx-a)"
    check "reload via ARI" 204 "$(cat "$out/last-reload")"
    astcli "pjsip show transports"
    check "5061 in ascolto dopo la ricarica" 1 "$(listening)"
    check "certificato presentato = pbx-a" "$(expected_serial pbx-a)" "$(serial)"
    check "REGISTER su TLS" 200 "$(final c4 --tls $P register 187 Prova-tls-187)"
    astcli "pjsip show transport transport-tls" | tee "$out/transport-tls.txt"
}

test_help() {
    step "Opzioni di res_pjsip (config show help): obbligo del trasporto, method, verify_server"
    astcli "config show help res_pjsip endpoint" > "$out/help-endpoint.txt"
    astcli "config show help res_pjsip transport" > "$out/help-transport.txt"
    echo "-- opzioni dell'endpoint che parlano di secure/tls/transport/signal:"
    grep -i -E 'secure|tls|transport|signal|srtp|encrypt' "$out/help-endpoint.txt" || true
    for o in method verify_server verify_client allow_reload ca_list_file cipher; do
        echo "-- transport $o"
        astcli "config show help res_pjsip transport $o" | tee -a "$out/help-transport-options.txt"
    done
    for o in transport media_encryption media_encryption_optimistic; do
        echo "-- endpoint $o"
        astcli "config show help res_pjsip endpoint $o" | tee -a "$out/help-endpoint-options.txt"
    done
}

test_method() {
    step "method: protocolli accettati dal server"
    local m line
    printf '%-10s %-8s %-8s %-8s %-8s %s\n' method tls1 tls1_1 tls1_2 tls1_3 python3 | tee "$out/method.txt"
    for m in '' default tlsv1 tlsv1_1 tlsv1_2 tlsv1_3 sslv23; do
        TLS_METHOD=$m setconf "$(TLS_METHOD=$m tls pbx-a)"
        printf '%-10s %-8s %-8s %-8s %-8s %s\n' "${m:-(assente)}" \
            "$(proto -tls1 -cipher DEFAULT@SECLEVEL=0)" "$(proto -tls1_1 -cipher DEFAULT@SECLEVEL=0)" \
            "$(proto -tls1_2)" "$(proto -tls1_3)" "$(pyproto)" | tee -a "$out/method.txt"
    done
    echo "-- errori di pjproject per TLS 1.0/1.1 con sslv23:"
    setconf "$(tls pbx-a)"
    local mark
    mark=$(astlog_mark)
    proto -tls1_1 -cipher DEFAULT@SECLEVEL=0 > /dev/null
    astlog_since "$mark" | grep -o 'err: .*peer' | head -n 2
    echo "-- OPENSSLDIR del libcrypto dell'artefatto e righe di sistema di openssl.cnf (Debian 12):"
    docker exec "$ast" sh -c 'grep -a -o "OPENSSLDIR: \"[^\"]*\"" /opt/asterisk/lib/libcrypto.so.3'
    echo "righe MinProtocol/CipherString/system_default: $(docker exec "$ast" sh -c 'grep -c -E "^[^#]*(MinProtocol|CipherString|system_default)" /usr/lib/ssl/openssl.cnf' || true)"
    setconf "$(tls pbx-a)"
}

test_reload() {
    step "Ricarica con il nome dei file che cambia, con chiamate UDP, TCP e TLS in corso"
    setconf "$(tls pbx-a)"
    check "prima: certificato pbx-a" "$(expected_serial pbx-a)" "$(serial)"
    ua c5 $P answer 100 Prova-tls-100 40 30 > "$out/reload-a100.log" 2>&1 &
    local a1=$!
    ua c5 --tcp $P answer 187 Prova-tls-187 40 30 > "$out/reload-a187.log" 2>&1 &
    local a2=$!
    ua c3 --tls --crypto $P answer 186 Prova-tls-186 40 30 > "$out/reload-a186.log" 2>&1 &
    local a3=$!
    ua c3 --tls $P answer 188 Prova-tls-188 5 75 > "$out/reload-a188.log" 2>&1 &
    local a4=$!
    sleep 2.5
    ua c4 $P call 200 Prova-tls-200 100 20 > "$out/reload-c-udp.log" 2>&1 &
    local c1=$!
    ua c4 --tcp $P call 200 Prova-tls-200 187 20 > "$out/reload-c-tcp.log" 2>&1 &
    local c2=$!
    ua c4 --tls --crypto $P call 185 Prova-tls-185 186 20 > "$out/reload-c-tls.log" 2>&1 &
    local c3=$!
    sleep 5
    check "canali prima della ricarica" 6 "$(channels)"
    astcli "pjsip show contacts" | grep -E 'Contact:' || true
    local mark
    mark=$(astlog_mark)
    setconf "$(tls pbx-b)"
    check "reload via ARI" 204 "$(cat "$out/last-reload")"
    check "dopo: certificato pbx-b (file con nome nuovo)" "$(expected_serial pbx-b)" "$(serial)"
    check "canali subito dopo la ricarica" 6 "$(channels)"
    astlog_since "$mark" | grep -i -E 'transport|tls|reload' | head -n 20 || true
    check "REGISTER su TLS nuovo dopo la ricarica" 200 "$(final c4 --tls $P register 187 Prova-tls-187)"
    local rc
    for pid in $c1 $c2 $c3 $a1 $a2 $a3; do
        rc=0; wait "$pid" || rc=$?
        echo "processo $pid: uscita $rc"
    done
    for f in reload-c-udp reload-c-tcp reload-c-tls reload-a100 reload-a187 reload-a186; do
        echo "--- $f"; cat "$out/$f.log"
    done
    check "chiamata UDP: nessuna caduta" 0 "$(grep -c -E 'CADUTA|CHIUSA' "$out/reload-c-udp.log" "$out/reload-a100.log" | awk -F: '{s+=$2} END {print s}')"
    check "chiamata TCP: nessuna caduta" 0 "$(grep -c -E 'CADUTA|CHIUSA' "$out/reload-c-tcp.log" "$out/reload-a187.log" | awk -F: '{s+=$2} END {print s}')"
    echo "chiamata TLS (185 -> 186): cadute o chiusure $(grep -c -E 'CADUTA|CHIUSA' "$out/reload-c-tls.log" "$out/reload-a186.log" | awk -F: '{s+=$2} END {print s}')"
    echo "-- registrazione TLS di prima (188, connessione aperta prima della ricarica): chiamata verso 188"
    ua c4 $P invite 200 Prova-tls-200 188 >> "$out/reload-c188.log" 2>&1 || true
    cat "$out/reload-c188.log"
    wait "$a4" || true
    cat "$out/reload-a188.log"
    astcli "pjsip show contacts" | grep -E 'Contact:' || true
}

test_samename() {
    step "Ricarica con lo stesso nome dei file e il contenuto cambiato"
    docker exec "$ast" runuser -u yggdrasil -- sh -c 'cd /etc/ast/tls && cp pbx-a.crt sip-same.crt && cp pbx-a.key sip-same.key'
    setconf "$(tls sip-same)"
    check "prima: pbx-a sotto sip-same" "$(expected_serial pbx-a)" "$(serial)"
    docker exec "$ast" runuser -u yggdrasil -- sh -c 'cd /etc/ast/tls && cp pbx-b.crt sip-same.crt && cp pbx-b.key sip-same.key'
    setconf "$(tls sip-same)"
    echo "pjsip.conf identico, reload: seriale $(serial) (pbx-a $(expected_serial pbx-a), pbx-b $(expected_serial pbx-b))"
    setconf "$(tls sip-same '; commento che cambia il file')"
    echo "pjsip.conf cambiato fuori dalla sezione, reload: seriale $(serial)"
    setconf "$(tls sip-same 'allow_wildcard_certs = no')"
    echo "sezione TLS cambiata, reload: seriale $(serial)"
    echo "-- pjsip.conf non riscritto (stessa data), file del certificato cambiati, reload"
    docker exec "$ast" runuser -u yggdrasil -- sh -c 'cd /etc/ast/tls && cp pbx-a.crt sip-same.crt && cp pbx-a.key sip-same.key'
    ari PUT /asterisk/modules/res_pjsip.so -o /dev/null -w 'reload %{http_code}\n'
    sleep 0.5
    echo "pjsip.conf intatto, reload: seriale $(serial)"
    astcli "module reload res_pjsip.so"
    sleep 0.5
    echo "pjsip.conf intatto, module reload da CLI: seriale $(serial)"
}

test_removeadd() {
    step "Rimozione e nuova aggiunta di [transport-tls] con una ricarica"
    setconf "$(tls pbx-a)"
    ua c3 --tls $P answer 188 Prova-tls-188 5 20 > "$out/remove-a188.log" 2>&1 &
    local a=$!
    sleep 2
    setconf ''
    check "reload via ARI (sezione tolta)" 204 "$(cat "$out/last-reload")"
    astcli "pjsip show transports" | grep -E 'Transport:' || true
    echo "5061 in ascolto dopo la rimozione: $(listening)"
    echo "handshake dopo la rimozione: seriale $(serial)"
    echo "REGISTER su TLS dopo la rimozione: $(final c4 --tls $P register 187 Prova-tls-187)"
    wait "$a" || true
    cat "$out/remove-a188.log"
    setconf "$(tls pbx-b)"
    check "reload via ARI (sezione rimessa)" 204 "$(cat "$out/last-reload")"
    echo "5061 in ascolto dopo la nuova aggiunta: $(listening)"
    check "handshake dopo la nuova aggiunta: pbx-b" "$(expected_serial pbx-b)" "$(serial)"
    check "REGISTER su TLS dopo la nuova aggiunta" 200 "$(final c4 --tls $P register 187 Prova-tls-187)"
    echo "-- rimozione con riavvio"
    setconf ''
    restart_ast
    check "5061 chiusa dopo rimozione e riavvio" 0 "$(listening)"
    setconf "$(tls pbx-a)"
    check "5061 riaperta con una ricarica dopo il riavvio" 1 "$(listening)"
    docker exec "$ast" grep -i -E 'transport-tls|5061' /var/ast/log/asterisk.log | tail -n 10 || true
}

test_verify() {
    step "verify_server: catena e nome dell'host verso un operatore TLS"
    docker exec -d ygg-spike-tls-c5 sh -c 'cd /spike/out/certs && python3 -I /spike/spike.py uas 5061:uas-ip.crt:uas-ip.key 5062:uas-name.crt:uas-name.key 5063:uas-otherca.crt:uas-otherca.key 5064:uas-dns.crt:uas-dns.key >> /tmp/uas.log 2>&1'
    sleep 1
    local label
    for label in 'yes (ricarica)' 'no (ricarica)' 'no (dopo un riavvio)' 'yes (dopo un riavvio)'; do
        case $label in *riavvio*) restart_ast ;; esac
        setconf "$(tls pbx-a | sed "s/^verify_server = yes/verify_server = ${label%% *}/")"
        echo "-- verify_server = $label: pjsip show transport dice «$(astcli 'pjsip show transport transport-tls' | sed -n 's/^ *verify_server *: *//p')»"
        originate_ops
    done | tee -a "$out/verify.txt"
}

# originate_ops : una chiamata verso ogni operatore TLS e cosa vede l'UAS.
originate_ops() {
    local op mark
    for op in op-ip op-name op-otherca op-dns; do
        mark=$(astlog_mark)
        docker exec ygg-spike-tls-c5 sh -c ': > /tmp/uas.log'
        astcli "channel originate PJSIP/$op application Wait 1" > /dev/null 2>&1 || true
        sleep 4
        echo "$op: $(docker exec ygg-spike-tls-c5 cat /tmp/uas.log | grep -a -E 'handshake|ricevuto' | sed 's/^\[[0-9:]*\] //' | tr '\n' ' ')"
        astlog_since "$mark" | grep -a -E 'ERROR|WARNING|NOTICE' | grep -a -v 'res_pjsip_logger' | sed 's/^\[[^]]*\] //' | head -n 3 || true
    done
}

# guard PATTERN… : riscrive guard.conf con la guardia della spec §9.3 per
# ognuno dei pattern e ricarica il dialplan.
guard() {
    local text='' pat
    for pat in "$@"; do
        text+="exten => $pat,1,GotoIf(\$[\"\${CHANNEL(pjsip,secure)}\" = \"1\"]?ok)
 same => n,Log(NOTICE,GUARDIA rifiuta exten=\${EXTEN} secure=\${CHANNEL(pjsip,secure)})
 same => n,Hangup(58)
 same => n(ok),Log(NOTICE,GUARDIA passa exten=\${EXTEN})
 same => n,Goto(\${YGG_SECURE_CTX},\${EXTEN},1)
"
    done
    printf '%s' "$text" | docker exec -i "$ast" sh -c 'cat > /etc/ast/guard.conf'
    astcli "dialplan reload" > /dev/null
}

test_guard() {
    step "Guardia: CHANNEL(pjsip,secure) e pattern per *, #, +"
    setconf "$(tls pbx-a)"
    local variant pats num mark code kind
    for variant in 'X.' 'lettere.' 'lettere!' 'cifre!'; do
        case $variant in
            X.) pats=('_X.') ;;
            lettere.) pats=('_[*#+0-9a-zA-Z].' '_[*#+0-9a-zA-Z]') ;;
            lettere!) pats=('_[*#+0-9a-zA-Z]!') ;;
            cifre!) pats=('_[*#+0-9]!') ;;
        esac
        guard "${pats[@]}"
        echo "-- variante ${pats[*]}"
        for kind in --tls ''; do
            for num in 42 5 '*97' '*' '%23' '%2321%23' '#21#' '+390612345678' 600; do
                mark=$(astlog_mark)
                # shellcheck disable=SC2086
                code=$(final c4 $kind --crypto $P invite 185 Prova-tls-185 "$num")
                printf '%-6s %-16s %-6s %s\n' "${kind:-udp}" "$num" "${code:-?}" \
                    "$(astlog_since "$mark" | grep -o -E 'GUARDIA [a-z]+ exten=[^ ]* ?(secure=[^ ]*)?|ARRIVATO exten=[^ ]*' | tr '\n' ' ')"
            done
        done | tee -a "$out/guard.txt"
    done
    guard '_[*#+0-9]!'
    echo "-- CHANNEL(pjsip,secure) con valori: vedi le righe GUARDIA sopra"
}

test_toudp() {
    step "Chiamata verso 185 (transport = transport-tls) registrato su UDP"
    setconf "$(tls pbx-a)"
    ua c5 --crypto $P answer 185 Prova-tls-185 3 12 > "$out/toudp-a185.log" 2>&1 &
    local a=$!
    sleep 2
    astcli "pjsip show contacts" | grep -E 'Contact:.*185' || true
    local mark
    mark=$(astlog_mark)
    ua c4 $P invite 187 Prova-tls-187 185 > "$out/toudp-c.log" 2>&1 || true
    cat "$out/toudp-c.log"
    wait "$a" || true
    cat "$out/toudp-a185.log"
    check "il telefono 185 su UDP non riceve l'INVITE" 0 "$(grep -c 'INVITE ricevuto' "$out/toudp-a185.log" || true)"
    astlog_since "$mark" | grep -a -v res_pjsip_logger | grep -a -i -E 'error|warning|pjsip/185|called|busy|unable|fail|transport' | grep -a -v -E '^(Via|Contact):' | sed 's/^\[[^]]*\] //' | head -n 15 || true
    echo "-- lo stesso con 185 registrato su TLS (controllo)"
    ua c3 --tls --crypto $P answer 185 Prova-tls-185 3 12 > "$out/toudp-a185tls.log" 2>&1 &
    a=$!
    sleep 2
    ua c4 $P invite 187 Prova-tls-187 185 >> "$out/toudp-c.log" 2>&1 || true
    wait "$a" || true
    cat "$out/toudp-a185tls.log"
    check "il telefono 185 su TLS riceve l'INVITE" 1 "$(grep -c 'INVITE ricevuto su TLS' "$out/toudp-a185tls.log" || true)"
}

test_srtp() {
    step "SRTP: SDES obbligatorio, su UDP, ottimistico in entrata e in uscita"
    setconf "$(tls pbx-a)"
    guard '_[*#+0-9]!'
    echo "-- 185 (sdes) su TLS con crypto -> 600 (Echo), media SRTP"
    ua c4 --tls --crypto $P call 185 Prova-tls-185 600 1 --media | tee "$out/srtp-185-tls-crypto.log" || true
    check "185 TLS crypto: risposta RTP/SAVP" 1 "$(grep -c 'm=RTP/SAVP crypto=AES_CM_128_HMAC_SHA1_80' "$out/srtp-185-tls-crypto.log" || true)"
    echo "-- 185 (sdes) su TLS senza crypto"
    check "185 TLS senza crypto" 488 "$(final c4 --tls $P invite 185 Prova-tls-185 600)"
    echo "-- 189 (sdes, nessun trasporto, nessuna guardia) su UDP con e senza crypto"
    ua c4 --crypto $P call 189 Prova-tls-189 600 1 --media | tee "$out/srtp-189-udp-crypto.log" || true
    echo "189 UDP senza crypto: $(final c4 $P invite 189 Prova-tls-189 600)"
    echo "-- 186 (sdes ottimistico) in entrata"
    echo "186 TLS senza crypto: $(ua c4 --tls $P invite 186 Prova-tls-186 600 | grep -E 'risposte|SDP' | tr '\n' ' ')"
    echo "186 UDP senza crypto: $(ua c4 $P invite 186 Prova-tls-186 600 | grep -E 'risposte|SDP' | tr '\n' ' ')"
    ua c4 --tls --crypto $P call 186 Prova-tls-186 600 1 --media | tee "$out/srtp-186-tls-crypto.log" || true
    echo "-- controllo: 187 (nessuna) senza crypto, media RTP"
    ua c4 --tls $P call 187 Prova-tls-187 600 1 --media || true
    echo "-- 186 in uscita (offerta di Asterisk verso un ottimistico), il telefono risponde con crypto"
    ua c3 --tls --crypto $P answer 186 Prova-tls-186 6 12 > "$out/srtp-out186.log" 2>&1 &
    local a=$!
    sleep 2
    ua c4 $P call 187 Prova-tls-187 186 3 || true
    wait "$a" || true
    cat "$out/srtp-out186.log"
    echo "-- 186 in uscita, il telefono risponde in chiaro"
    ua c3 --tls $P answer 186 Prova-tls-186 6 12 > "$out/srtp-out186p.log" 2>&1 &
    a=$!
    sleep 2
    ua c4 $P call 187 Prova-tls-187 186 3 || true
    wait "$a" || true
    cat "$out/srtp-out186p.log"
    echo "-- 185 in uscita (sdes non ottimistico), il telefono risponde con crypto"
    ua c3 --tls --crypto $P answer 185 Prova-tls-185 6 12 > "$out/srtp-out185.log" 2>&1 &
    a=$!
    sleep 2
    ua c4 $P call 187 Prova-tls-187 185 3 || true
    wait "$a" || true
    cat "$out/srtp-out185.log"
    echo "-- 185 in uscita, il telefono risponde in chiaro"
    ua c3 --tls $P answer 185 Prova-tls-185 6 12 > "$out/srtp-out185p.log" 2>&1 &
    a=$!
    sleep 2
    ua c4 $P call 187 Prova-tls-187 185 3 || true
    wait "$a" || true
    cat "$out/srtp-out185p.log"
}

test_acl() {
    step "ACL su 5061: [ygg-firewall] (blocco e «solo fidate») e righe dell'endpoint"
    setconf "$(tls pbx-a)
[ygg-firewall]
type = acl
deny = 10.1.3.3/32"
    check "blocco: REGISTER TLS da 10.1.3.3, prima risposta" 403 "$(first c3 --tls $P register 187 x)"
    check "blocco: INVITE TLS da 10.1.3.3, prima risposta" 403 "$(first c3 --tls --crypto $P invite 185 x 600)"
    check "blocco: REGISTER TLS da 10.1.3.4 (sfida)" 401 "$(first c4 --tls $P register 187 x)"
    setconf "$(tls pbx-a)
[ygg-firewall]
type = acl
deny = 0.0.0.0/0
deny = ::/0
permit = 10.1.3.4/32"
    check "solo fidate: REGISTER TLS da 10.1.3.3 (non fidato)" 403 "$(first c3 --tls $P register 187 x)"
    check "solo fidate: REGISTER TLS da 10.1.3.4 (fidato)" 200 "$(final c4 --tls $P register 187 Prova-tls-187)"
    setconf "$(tls pbx-a)
[300](phone)
aors = 300
auth = 300
deny = 0.0.0.0/0.0.0.0
deny = ::/0
permit = 10.1.3.5/32"
    check "Reti ammesse: 300 su TLS da 10.1.3.4 (fuori)" 401 "$(final c4 --tls $P register 300 Prova-tls-300)"
    check "Reti ammesse: 300 su TLS da 10.1.3.5 (dentro)" 200 "$(final c5 --tls $P register 300 Prova-tls-300)"
}

test_seclog() {
    step "security.log su TLS"
    setconf "$(tls pbx-a)
[300](phone)
aors = 300
auth = 300
deny = 0.0.0.0/0.0.0.0
deny = ::/0
permit = 10.1.3.5/32"
    local log=/var/ast/log/security.log mark
    mark=$(docker exec "$ast" sh -c "wc -l < $log")
    final c4 --tls $P register 187 sbagliata > /dev/null
    final c4 --tls $P register 999 qualunque > /dev/null
    final c4 --tls $P register 300 Prova-tls-300 > /dev/null
    final c4 --tls $P register 187 Prova-tls-187 > /dev/null
    sleep 1
    docker exec "$ast" sh -c "tail -n +$((mark + 1)) $log" > "$out/security-tls.json"
    cat "$out/security-tls.json"
    check "ChallengeResponseFailed con RemoteAddress IPV4/TLS" 1 \
        "$(grep -c 'ChallengeResponseFailed.*RemoteAddress=\\"IPV4/TLS/10.1.3.4/' "$out/security-tls.json" | sed 's/^[1-9][0-9]*$/1/')"
    grep -o 'RemoteAddress=\\"[^\\]*' "$out/security-tls.json" | sort -u
    echo "-- handshake fallito (byte a caso su 5061): nessuna riga nuova?"
    mark=$(docker exec "$ast" sh -c "wc -l < $log")
    docker exec ygg-spike-tls-c4 python3 -c "
import socket
s = socket.create_connection(('$P', 5061)); s.sendall(b'REGISTER sip:x SIP/2.0\r\n\r\n'); s.settimeout(2)
try: print('risposta:', s.recv(100))
except Exception as e: print('errore:', e)
"
    docker exec ygg-spike-tls-c4 sh -c "echo | timeout 5 openssl s_client -connect $P:5061 -CAfile /spike/out/certs/uas-otherca.crt -verify_return_error > /dev/null 2>&1; echo s_client con la CA sbagliata: uscita \$?"
    sleep 1
    check "righe nuove in security.log dopo handshake falliti" 0 \
        "$(docker exec "$ast" sh -c "tail -n +$((mark + 1)) $log | wc -l")"
}

# Solo per guardare a mano: tiene in piedi l'ambiente per SPIKE_HOLD secondi.
test_hold() { sleep "${SPIKE_HOLD:-600}"; }

tests=("$@")
[ ${#tests[@]} -gt 0 ] || tests=(tools add help method reload samename removeadd verify guard toudp srtp acl seclog)
[ "${tests[0]}" = add ] || [ "${tests[0]}" = tools ] || tests=(add "${tests[@]}")
for t in "${tests[@]}"; do
    "test_$t"
done

docker exec "$ast" cat /var/ast/log/asterisk.log > "$out/asterisk.log" 2> /dev/null || true
echo
echo "FAIL: $failures"
[ "$failures" -eq 0 ]
