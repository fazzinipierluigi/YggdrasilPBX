#!/usr/bin/env bash
# Test di installazione su tutta la matrice: esegue packaging/install-test.sh
# per ogni riga non commentata di packaging/test/systems.txt, in sequenza, e
# non si ferma al primo fallimento.
#   YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub \
#       packaging/install-test-matrix.sh [--mode explicit|rendered|both] --logs <directory>
# --mode     modalità di install-test.sh (default: both, prima explicit e poi
#            rendered per ogni sistema);
# --logs     directory dei log (obbligatoria; creata se manca): un file
#            <id>-<modalità>.log per esecuzione e riepilogo.txt.
# Riepilogo finale, una riga per esecuzione: `id modalità esito verifiche
# secondi` (esito OK o FALLITO; verifiche dalla riga "verifiche superate: N"
# del log, "-" se manca). Esce con 0 solo se tutte le esecuzioni sono verdi.
# L'immagine di test di un sistema è costruita una volta e usata da tutte le
# sue modalità (YGGDRASIL_INSTALL_TEST_KEEP_IMAGE=1), poi rimossa; a fine
# script, anche su errore o interruzione, non ne resta nessuna.
set -euo pipefail
export LC_ALL=C

here=$(cd "$(dirname "$0")" && pwd)
systems_file="$here/test/systems.txt"

usage() {
    echo "uso: install-test-matrix.sh [--mode explicit|rendered|both] --logs <directory>" >&2
    exit 2
}

mode=both
logs=""
while [ $# -gt 0 ]; do
    case "$1" in
    --mode)
        [ $# -ge 2 ] || usage
        mode="$2"
        shift 2
        ;;
    --logs)
        [ $# -ge 2 ] || usage
        logs="$2"
        shift 2
        ;;
    *) usage ;;
    esac
done
case "$mode" in
explicit) modes=(explicit) ;;
rendered) modes=(rendered) ;;
both) modes=(explicit rendered) ;;
*) usage ;;
esac
[ -n "$logs" ] || usage
if [ -z "${YGGDRASIL_VERIFY_KEY:-}" ]; then
    echo "YGGDRASIL_VERIFY_KEY non impostata: indicare il percorso della chiave pubblica di firma" >&2
    exit 1
fi
if [ ! -f "$systems_file" ]; then
    echo "file mancante: $systems_file" >&2
    exit 1
fi
mkdir -p "$logs"

ids=()
while read -r id _; do
    case "$id" in
    '' | '#'*) continue ;;
    esac
    ids+=("$id")
done <"$systems_file"
if [ ${#ids[@]} -eq 0 ]; then
    echo "nessun sistema in $systems_file" >&2
    exit 1
fi

current_image=""
child_pid=""
# shellcheck disable=SC2329 # Invocata dai trap.
cleanup() {
    if [ -n "$child_pid" ]; then
        kill "$child_pid" 2>/dev/null || true
        wait "$child_pid" 2>/dev/null || true
    fi
    if [ -n "$current_image" ]; then
        timeout -k 10 60 docker image rm "$current_image" >/dev/null 2>&1 || true
    fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

summary="$logs/riepilogo.txt"
: >"$summary"
failures=0
for id in "${ids[@]}"; do
    current_image="yggdrasil-install-test-matrix:$id"
    for m in "${modes[@]}"; do
        log="$logs/$id-$m.log"
        start=$SECONDS
        status=0
        YGGDRASIL_INSTALL_TEST_MODE="$m" YGGDRASIL_INSTALL_TEST_KEEP_IMAGE=1 \
            "$here/install-test.sh" "$id" >"$log" 2>&1 &
        child_pid=$!
        wait "$child_pid" || status=$?
        child_pid=""
        elapsed=$((SECONDS - start))
        count=$(sed -n 's/^verifiche superate: \([0-9][0-9]*\)$/\1/p' "$log" | tail -n 1)
        if [ "$status" -eq 0 ]; then
            outcome=OK
        else
            outcome=FALLITO
            failures=$((failures + 1))
        fi
        echo "$id $m $outcome ${count:--} $elapsed" | tee -a "$summary"
    done
    timeout -k 10 60 docker image rm "$current_image" >/dev/null 2>&1 || true
    current_image=""
done

echo "== riepilogo (id modalità esito verifiche secondi)"
cat "$summary"
if [ "$failures" -ne 0 ]; then
    echo "esecuzioni fallite: $failures" >&2
    exit 1
fi
echo "tutte le esecuzioni sono verdi"
