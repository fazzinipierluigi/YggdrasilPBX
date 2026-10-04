#!/usr/bin/env bash
# Eseguito DENTRO il container pulito (debian:12-slim), come root.
# Variabili attese: WORK (directory montata allo stesso percorso dell'host),
# ASTERISK_VERSION, ARI_PORT, ARI_RELAY_PORT, ARI_USER, ARI_PASSWORD, HOST_UID,
# HOST_GID, RUNTIME_PACKAGES (nomi separati da spazi).
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive
apt-get update
# shellcheck disable=SC2086
apt-get install -y --no-install-recommends ca-certificates curl util-linux socat $RUNTIME_PACKAGES

install_dir="$WORK/data/versions/asterisk/$ASTERISK_VERSION"
log="$WORK/asterisk-stdout.log"

# Avvio come utente non root, con lo stesso comando del supervisor.
setpriv --reuid="$HOST_UID" --regid="$HOST_GID" --clear-groups \
    "$install_dir/asterisk" -C "$WORK/etc/asterisk.conf" -f > "$log" 2>&1 &
asterisk_pid=$!

status=000
start=$SECONDS
for _ in $(seq 1 60); do
    if ! kill -0 "$asterisk_pid" 2>/dev/null; then
        echo "Asterisk è terminato prima di rispondere su ARI" >&2
        break
    fi
    status=$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 \
        -u "$ARI_USER:$ARI_PASSWORD" \
        "http://127.0.0.1:$ARI_PORT/ari/asterisk/info" || true)
    if [ "$status" = "200" ]; then
        break
    fi
    sleep 1
done
echo "tempo di avvio di ARI: $((SECONDS - start))s (stato $status)"

unauthorized=$(curl -s -o /dev/null -w '%{http_code}' --max-time 2 \
    -u "$ARI_USER:password-sbagliata" \
    "http://127.0.0.1:$ARI_PORT/ari/asterisk/info" || true)

# Il client reale (`yggdrasil-ari-ping`, cioè `AriClient::ping`) gira
# sull'host: è linkato alla glibc dell'host, più recente di quella di Debian
# 12. ARI ascolta solo sul loopback del container, quindi un relay TCP lo
# espone sulla porta pubblicata. Lo script dell'host scrive l'esito in
# `ping-result`.
ping_result=assente
if [ "$status" = "200" ]; then
    socat "TCP-LISTEN:$ARI_RELAY_PORT,fork,reuseaddr" "TCP:127.0.0.1:$ARI_PORT" &
    relay_pid=$!
    touch "$WORK/ari-ready"
    for _ in $(seq 1 60); do
        if [ -f "$WORK/ping-result" ]; then
            ping_result=$(cat "$WORK/ping-result")
            break
        fi
        sleep 1
    done
    kill "$relay_pid" 2>/dev/null || true
    wait "$relay_pid" 2>/dev/null || true
fi

kill "$asterisk_pid" 2>/dev/null || true
wait "$asterisk_pid" 2>/dev/null || true

if [ "$status" != "200" ]; then
    echo "ARI non ha risposto 200 (ultimo stato: $status). Log di Asterisk:" >&2
    cat "$log" >&2
    find "$WORK/data/asterisk-var/log" -type f -exec sh -c 'echo "== $1" >&2; cat "$1" >&2' _ {} \; 2>/dev/null || true
    exit 1
fi
if [ "$unauthorized" != "401" ]; then
    echo "ARI con password sbagliata deve rispondere 401, ha risposto $unauthorized" >&2
    exit 1
fi
if [ "$ping_result" != "yes" ]; then
    echo "il client ARI reale (AriClient::ping) non è riuscito: esito '$ping_result'" >&2
    exit 1
fi
echo "Moduli che non si caricano (configurazione assente, non fatale: ARI risponde):"
sed 's/\x1b\[[0-9;]*m//g' "$log" | sed -n 's/.*load_modules: \([a-z0-9_]*\) declined to load\./\1/p' | tr '\n' ' '
echo
echo "ARI risponde 200 con le credenziali configurate e 401 con credenziali sbagliate; AriClient::ping legge la risposta"
