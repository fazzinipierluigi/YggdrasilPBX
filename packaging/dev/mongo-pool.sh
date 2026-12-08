#!/usr/bin/env bash
# Pool persistente di MongoDB per i test (crate yggdrasil-testkit).
#   packaging/dev/mongo-pool.sh start [N]   avvia N istanze (predefinito 8)
#   packaging/dev/mongo-pool.sh stop        ferma e rimuove le istanze
#   packaging/dev/mongo-pool.sh status      istanze, porte e lucchetti presi
#
# Ogni istanza è un container `mongo` (stessa versione di testcontainers) con
# i dati su tmpfs, in ascolto solo su 127.0.0.1. Il file $POOL_DIR/slots
# elenca gli URI: i test lo leggono e prendono un'istanza con un flock
# esclusivo su $POOL_DIR/slot-<i>.lock, cancellandone i database. Il pool fa
# da tetto ai MongoDB attivi: niente più un container per test.
set -euo pipefail

# Deve coincidere con DEFAULT_POOL_DIR di crates/yggdrasil-testkit.
POOL_DIR=${YGG_TEST_MONGO_POOL:-/tmp/yggdrasil-mongo-pool}
# Stessa immagine di testcontainers-modules 0.15 (`Mongo::default()`).
IMAGE=mongo:5.0.6
BASE_PORT=27100
PREFIX=yggdrasil-test-mongo
LABEL=org.yggdrasil.test-mongo-pool=1

running_count() {
    docker ps -q --filter "label=$LABEL" | wc -l
}

wait_ready() {
    local name=$1
    for _ in $(seq 1 120); do
        if docker exec "$name" mongo --quiet --eval 'db.runCommand({ping:1}).ok' 2>/dev/null | grep -q 1; then
            return 0
        fi
        sleep 0.25
    done
    echo "istanza $name non pronta" >&2
    return 1
}

start() {
    local n=${1:-8}
    mkdir -p "$POOL_DIR"
    if [ "$(running_count)" -eq "$n" ] && [ -s "$POOL_DIR/slots" ]; then
        echo "pool già avviato ($n istanze)"
        return 0
    fi
    stop >/dev/null
    mkdir -p "$POOL_DIR"
    local slots=""
    for i in $(seq 0 $((n - 1))); do
        local port=$((BASE_PORT + i))
        docker run -d --name "$PREFIX-$i" --label "$LABEL" \
            --restart unless-stopped \
            -p "127.0.0.1:$port:27017" \
            --tmpfs /data/db:rw,size=2g \
            --memory 768m \
            "$IMAGE" --wiredTigerCacheSizeGB 0.25 --nojournal >/dev/null
        slots+="mongodb://127.0.0.1:$port/"$'\n'
    done
    for i in $(seq 0 $((n - 1))); do
        wait_ready "$PREFIX-$i"
    done
    # Scrittura atomica: i test non leggono mai un file a metà.
    printf '%s' "$slots" > "$POOL_DIR/slots.tmp"
    mv "$POOL_DIR/slots.tmp" "$POOL_DIR/slots"
    echo "pool avviato: $n istanze da 127.0.0.1:$BASE_PORT"
}

stop() {
    rm -f "$POOL_DIR/slots"
    local ids
    ids=$(docker ps -aq --filter "label=$LABEL")
    if [ -n "$ids" ]; then
        # shellcheck disable=SC2086
        docker rm -f $ids >/dev/null
    fi
    rm -rf "$POOL_DIR"
    echo "pool fermato"
}

status() {
    if [ ! -s "$POOL_DIR/slots" ]; then
        echo "pool non avviato"
        return 0
    fi
    echo "istanze attive: $(running_count)"
    local i=0
    while read -r uri; do
        local state=libera
        if ! flock -n "$POOL_DIR/slot-$i.lock" true 2>/dev/null; then
            state=occupata
        fi
        echo "  slot $i $uri $state"
        i=$((i + 1))
    done < "$POOL_DIR/slots"
}

case "${1:-}" in
    start) start "${2:-8}" ;;
    stop) stop ;;
    status) status ;;
    *)
        echo "uso: $0 start [N] | stop | status" >&2
        exit 2
        ;;
esac
