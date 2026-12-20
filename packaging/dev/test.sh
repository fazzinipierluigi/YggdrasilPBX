#!/usr/bin/env bash
# Unico modo di lanciare i test in sviluppo (anche dagli agenti).
#   packaging/dev/test.sh -p yggdrasil-server phones_api    un crate, un filtro
#   packaging/dev/test.sh -p yggdrasil-telephony            un crate intero
#   packaging/dev/test.sh --all                             tutto il workspace
# Gli argomenti vanno a `cargo nextest run`: filtri per nome (sottostringa del
# percorso del test, per esempio `phones_api::` o `it::ui_tftp`), `-E` per le
# espressioni di nextest, `--no-capture` e così via.
#
# Cosa fa in più di nextest:
# - avvia il pool MongoDB dei test se manca (packaging/dev/mongo-pool.sh);
# - con --all avvia anche il pool dei database degli script
#   (packaging/dev/db-pool.sh), salvo con YGG_TEST_DB_POOL_START=0 (la CI,
#   che esclude dal giro --all i test dei database e li lancia in un job a
#   sé); con un filtro ogni test avvia da sé l'istanza del motore che usa
#   (yggdrasil_testkit::db). I test che usano i database stanno nei moduli
#   `script_db_*` di crates/yggdrasil-server/tests/it/: la CI li separa con
#   il filtro `test(/^script_db_/)`;
# - rifiuta un giro senza filtro né crate, salvo `--all`: la suite completa si
#   lancia una volta, a fine lavoro;
# - limita la durata dell'intero giro (YGG_TEST_TIMEOUT secondi, predefinito
#   1800) e alla fine uccide l'intero gruppo di processi: nessun binario di
#   test o server di prova sopravvive al giro.
# Il singolo test appeso viene già ucciso da nextest dopo 3 minuti
# (.config/nextest.toml).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
cd "$repo"

all=0
filtered=0
args=()
for arg in "$@"; do
    case "$arg" in
        --all) all=1 ;;
        *)
            filtered=1
            args+=("$arg")
            ;;
    esac
done
if [ "$all" -eq 0 ] && [ "$filtered" -eq 0 ]; then
    echo "uso: $0 [-p crate] [filtro...] | --all" >&2
    echo "la suite completa solo con --all, a fine lavoro" >&2
    exit 2
fi
if [ "$all" -eq 1 ]; then
    args=(--workspace "${args[@]}")
fi

# `muspell` vero per i test del server sugli script (ServerScripts): senza la
# variabile quei test falliscono, non si saltano.
cargo build -p muspell --locked
export YGGDRASIL_TEST_MUSPELL="${CARGO_TARGET_DIR:-$repo/target}/debug/muspell"

"$here/mongo-pool.sh" start "${YGG_TEST_MONGO_POOL_SIZE:-8}" >/dev/null
if [ "$all" -eq 1 ] && [ "${YGG_TEST_DB_POOL_START:-1}" != 0 ]; then
    "$here/db-pool.sh" start >/dev/null
fi

limit=${YGG_TEST_TIMEOUT:-1800}
# Nuova sessione: tutti i discendenti (cargo, nextest, binari di test, server
# figli) stanno nel gruppo $pid e si possono uccidere insieme.
setsid timeout -k 15 "$limit" cargo nextest run "${args[@]}" &
pid=$!
cleanup() {
    kill -TERM -- "-$pid" 2>/dev/null || true
    sleep 1
    kill -KILL -- "-$pid" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
rc=0
wait "$pid" || rc=$?
if [ "$rc" -eq 124 ]; then
    echo "giro dei test interrotto dopo ${limit} s (YGG_TEST_TIMEOUT)" >&2
fi
exit "$rc"
