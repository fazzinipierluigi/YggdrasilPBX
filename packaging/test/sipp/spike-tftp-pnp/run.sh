#!/usr/bin/env bash
# Prova usa e getta (Fase 3, pezzo 5, Task 1): TFTP e Plug-and-Play accanto
# all'Asterisk 22.11 della release, sul modello di spike-tls/run.sh.
# Rete Docker interna 10.1.5.0/24: ast 10.1.5.10 (Asterisk + prototipo TFTP,
# NET_ADMIN solo per la prova del reindirizzamento), c1 Debian 12 (tftp-hpa,
# curl, python3) 10.1.5.3, c2 Alpine 3.22 (busybox tftp) 10.1.5.4,
# dummy 10.1.5.20 (finto «Asterisk» con altre opzioni di bind).
#   packaging/test/sipp/spike-tftp-pnp/run.sh [TARBALL]
# Gli esiti vanno in out/ (ignorata da git). Container e rete si rimuovono alla fine.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
# shellcheck source=/dev/null
. "$root/asterisk-build/versions.env"
tarball=${1:-$root/asterisk-build/dist/asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz}
[ -f "$tarball" ] || { echo "tarball assente: $tarball (passalo come primo argomento)" >&2; exit 1; }
out="$here/out"; rm -rf "$out"; mkdir -p "$out"
exec > >(tee "$out/run.log") 2>&1
net=ygg-spike-p5-net; A=ygg-spike-p5-ast; C1=ygg-spike-p5-c1; C2=ygg-spike-p5-c2; D=ygg-spike-p5-dummy
cleanup() { docker rm -f $A $C1 $C2 $D > /dev/null 2>&1; docker network rm $net > /dev/null 2>&1; }
trap cleanup EXIT
step() { echo; echo "=== $* ==="; }
ast() { docker exec $A "$@"; }
c1() { docker exec $C1 "$@"; }
c2() { docker exec $C2 "$@"; }
d() { docker exec $D "$@"; }
nocap() { local u=$1; shift; setpriv --reuid="$u" --regid="$u" --clear-groups --bounding-set=-all "$@"; }

docker build -q --build-arg BASE="$DEBIAN_IMAGE" -t ygg-spike-p5:latest "$here" > /dev/null
docker build -q -f "$here/Dockerfile.alpine" -t ygg-spike-p5-alpine:latest "$here" > /dev/null
cleanup
docker network create --internal --subnet 10.1.5.0/24 $net > /dev/null
docker run -d --name $A --network $net --ip 10.1.5.10 --cap-add NET_ADMIN -v "$tarball:/dist/asterisk.tar.gz:ro" -v "$here:/spike:ro" ygg-spike-p5:latest bash /spike/inside.sh > /dev/null
docker run -d --name $C1 --network $net --ip 10.1.5.3 -v "$here:/spike:ro" ygg-spike-p5:latest > /dev/null
docker run -d --name $C2 --network $net --ip 10.1.5.4 -v "$here:/spike:ro" ygg-spike-p5-alpine:latest > /dev/null
docker run -d --name $D --network $net --ip 10.1.5.20 -v "$here:/spike:ro" ygg-spike-p5:latest > /dev/null
for _ in $(seq 1 120); do ast test -f /var/ast/run/pronto 2> /dev/null && break; sleep 0.5; done
docker logs $A | tail -1
ast sh -c 'cp /spike/bindtest.py /tmp/; : > /tmp/tftp.log'
docker exec -d $A python3 -I /spike/tftpd.py 6969 /tmp/tftp.log
docker exec -d $A python3 -I /spike/tftpd.py 6970 /tmp/tftp2.log --no-opts
sleep 1

step "1. Client TFTP: tftp-hpa, busybox, curl, python3 (porta 6969)"
c1 sh -c 'dpkg-query -W tftp-hpa; curl -V | head -1'; c2 sh -c 'apk info -v busybox-extras 2>/dev/null; busybox | head -1'
c1 sh -c 'cd /tmp; tftp 10.1.5.10 6969 -c get tok/f1000 a; tftp -m octet 10.1.5.10 6969 -c get /tok/f1000 b; printf "trace\nget tok/f1000 y\n" | tftp 10.1.5.10 6969' 2>&1 | grep -v faking
c2 sh -c 'cd /tmp; for a in "-r tok/f1000" "-b 1400 -r tok/f1000" "-r tok/f512" "-r tok/f0" "-r tok/err"; do echo "## busybox tftp -g $a"; tftp -g $a -l o 10.1.5.10 6969 > /dev/null; echo rc=$?; done'
c2 sh -c 'cd /tmp; tftp -g -b 1400 -r tok/f3000 -l o 10.1.5.10 6970; echo "rc=$? byte=$(wc -c < o) (server senza OACK)"'
c1 sh -c 'cd /tmp; curl -sS -o c tftp://10.1.5.10:6969/tok/f1000; echo rc=$?; curl -sS --tftp-blksize 1400 -o c tftp://10.1.5.10:6969/tok/f1000; echo rc=$?; curl -sS -o c tftp://10.1.5.10:6969/tok/err; echo "ERROR rc=$?"'
c1 python3 -I /spike/client.py 10.1.5.10 6969 tok/f1000
echo "-- pacchetti registrati dal prototipo:"; ast cat /tmp/tftp.log | grep -E '"ev": "(rrq|sent-oack|sent-error|done)"'
ast sh -c ': > /tmp/tftp.log'
echo "-- rollover (33600000 byte = 65625 blocchi da 512, blocco 65536 = numero 0):"
c1 sh -c 'cd /tmp; tftp 10.1.5.10 6969 -m octet -c get tok/big a; echo hpa $(wc -c < a)'
c2 sh -c 'cd /tmp; tftp -g -r tok/big -l a 10.1.5.10 6969 > /dev/null; echo busybox rc=$? $(wc -c < a)'
c1 sh -c 'cd /tmp; curl -sS -o a tftp://10.1.5.10:6969/tok/big; echo curl rc=$? $(wc -c < a)'
c1 python3 -I /spike/client.py 10.1.5.10 6969 tok/big
ast grep -E 'rollover|"done"' /tmp/tftp.log

step "1b. Reindirizzamento 69 -> 6969 con nftables nel container del sistema in prova"
ast sh -c 'nft add table inet ygg_tftp && nft add chain inet ygg_tftp prerouting "{ type nat hook prerouting priority dstnat; }" && nft add rule inet ygg_tftp prerouting udp dport 69 redirect to :6969 && nft list table inet ygg_tftp'
c1 sh -c 'cd /tmp; tftp 10.1.5.10 69 -m octet -c get tok/f3000 a; echo "hpa su 69: $(wc -c < a)"; curl -sS -o a tftp://10.1.5.10/tok/f3000; echo "curl su 69: rc=$? $(wc -c < a)"'
c2 sh -c 'cd /tmp; tftp -g -r tok/f3000 -l a 10.1.5.10 > /dev/null; echo "busybox su 69: rc=$? $(wc -c < a)"'
c1 python3 -I /spike/client.py 10.1.5.10 69 tok/f3000
echo "-- utente senza capability:"; ast setpriv --reuid=1500 --regid=1500 --clear-groups --bounding-set=-all nft list ruleset 2>&1 | head -1
echo "-- container senza NET_ADMIN:"; docker run --rm --network $net ygg-spike-p5:latest nft list ruleset 2>&1 | head -1

step "2a. Bind su 224.0.1.75:5060 accanto all'Asterisk reale (0.0.0.0:5060, uid 999)"
ast sh -c 'ss -lunp -e | grep 5060'
for u in 999 1500; do for o in none reuseaddr reuseport both; do ast setpriv --reuid=$u --regid=$u --clear-groups --bounding-set=-all python3 -I /tmp/bindtest.py $o 10.1.5.10; done; done
ast python3 -I /tmp/bindtest.py both 10.1.5.10
echo "-- opzioni del trasporto di Asterisk:"
ast /opt/asterisk/asterisk -C /etc/ast/asterisk.conf -rx "config show help res_pjsip transport" | sed 's/\x1b\[[0-9;]*m//g' | sed -n '/Config Options/,$p' | awk '{print $1}' | tr '\n' ' '; echo

step "2b. Stessa matrice contro un finto Asterisk (container dummy) con altre opzioni"
d useradd --uid 999 -M x 2> /dev/null; d useradd --uid 1500 -M y 2> /dev/null
holder() { # OPZIONE INDIRIZZO
    docker restart -t 1 $D > /dev/null; sleep 1
    d useradd --uid 999 -M x 2> /dev/null; d useradd --uid 1500 -M y 2> /dev/null
    echo "-- finto Asterisk (uid 999) opzioni=$1 indirizzo=$2"
    docker exec -d $D sh -c "setpriv --reuid=999 --regid=999 --clear-groups --bounding-set=-all python3 -I /spike/holder.py $1 $2 > /tmp/h.out 2>&1"; sleep 1
    for u in 999 1500; do for o in none reuseaddr reuseport both; do d setpriv --reuid=$u --regid=$u --clear-groups --bounding-set=-all python3 -I /spike/bindtest.py $o 10.1.5.20; done; done
}
holder none 0.0.0.0; holder reuseaddr 0.0.0.0; holder reuseport 0.0.0.0; holder both 0.0.0.0; holder none 10.1.5.20

step "2c. SUBSCRIBE ua-profile: unicast e multicast verso l'Asterisk reale"
echo "-- unicast a 10.1.5.10:5060"; d python3 -I /spike/sub.py 10.1.5.20 10.1.5.10 2
echo "-- multicast 224.0.1.75, nessuno ha unito il gruppo"; d python3 -I /spike/sub.py 10.1.5.20 224.0.1.75 2
docker exec -d $A python3 -I /spike/joiner.py 10.1.5.10; sleep 1
echo "-- multicast 224.0.1.75, gruppo unito sull'host (socket su un'altra porta)"; d python3 -I /spike/sub.py 10.1.5.20 224.0.1.75 2
echo "-- security.log:"; ast sh -c 'tail -n 4 /var/ast/log/security.log' | python3 -c 'import sys,json
for l in sys.stdin:
    try: print(json.loads(l)["logmsg"]["message"].strip()[:230])
    except Exception: pass'
echo; echo "FINE"
