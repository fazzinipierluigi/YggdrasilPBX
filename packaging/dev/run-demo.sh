#!/usr/bin/env bash
# Demo di sviluppo di Yggdrasil PBX in Docker: un container con systemd in cui
# install.sh installa la release locale (packaging/dist/) e Asterisk
# (asterisk-build/dist/), più un container MongoDB. Il pannello web è
# pubblicato SOLO su 127.0.0.1:$YGGDRASIL_DEMO_PORT (default 8090), pensato
# per un reverse proxy locale in HTTPS (per esempio un virtual host httpd
# https://yggdrasil.local -> http://127.0.0.1:8090 con X-Forwarded-Proto
# https). Il cookie di sessione di Yggdrasil è sempre Secure: in HTTP il
# browser lo accetta solo da localhost (http://localhost:8090), non da un
# nome come yggdrasil.local.
#
#   packaging/dev/run-demo.sh build    compila la release (build-release.sh)
#   packaging/dev/run-demo.sh start    crea la demo la prima volta, poi la riavvia
#   packaging/dev/run-demo.sh stop     ferma i container, i dati restano
#   packaging/dev/run-demo.sh status   stato dei container e del servizio
#   packaging/dev/run-demo.sh logs     log del servizio (journalctl -f)
#   packaging/dev/run-demo.sh tui      apre la TUI nel container
#   packaging/dev/run-demo.sh reset    rimuove container, volume e immagine
#
# Variabili (facoltative):
#   YGGDRASIL_DEMO_KEY      chiave privata di firma per "build" (default
#                           ~/.config/yggdrasil-dev/asterisk-signing.priv; solo
#                           il percorso, il file non viene letto da qui)
#   YGGDRASIL_VERIFY_KEY    chiave pubblica di firma (default
#                           ~/.config/yggdrasil-dev/asterisk-signing.pub)
#   YGGDRASIL_DEMO_PORT     porta del pannello web (default 8090)
#
# Solo per sviluppo: credenziali note (admin / mrossi, password
# "password123"), MongoDB senza autenticazione, container --privileged per
# systemd. Nulla viene installato sull'host.
set -euo pipefail
export LC_ALL=C

here=$(cd "$(dirname "$0")" && pwd)
packaging=$(cd "$here/.." && pwd)
repo=$(cd "$packaging/.." && pwd)

port="${YGGDRASIL_DEMO_PORT:-8090}"
sign_key="${YGGDRASIL_DEMO_KEY:-$HOME/.config/yggdrasil-dev/asterisk-signing.priv}"
verify_key="${YGGDRASIL_VERIFY_KEY:-$HOME/.config/yggdrasil-dev/asterisk-signing.pub}"
tenant=demo
password=password123

name=yggdrasil-demo
mongo_name=yggdrasil-demo-mongo
mongo_volume=yggdrasil-demo-mongo-data
network=yggdrasil-demo
image=yggdrasil-demo:debian-12
work="$packaging/dist/demo"

# shellcheck source=../../asterisk-build/versions.env
. "$repo/asterisk-build/versions.env"
version=$(sed -n '/^\[package\]/,/^\[/{s/^version = "\(.*\)"$/\1/p}' "$repo/crates/yggdrasil-server/Cargo.toml" | head -n1)
tarball="$packaging/dist/yggdrasil-$version-linux-x86_64.tar.gz"
tool="$packaging/dist/yggdrasil-sign-linux-x86_64"
asterisk="$repo/asterisk-build/dist/asterisk-$ASTERISK_VERSION-linux-x86_64.tar.gz"

die() {
    echo "run-demo.sh: $*" >&2
    exit 1
}

exists() { docker container inspect "$1" >/dev/null 2>&1; }
running() { [ "$(docker container inspect -f '{{.State.Running}}' "$1" 2>/dev/null)" = "true" ]; }

build() {
    [ -f "$sign_key" ] || die "chiave privata di firma non trovata: $sign_key (YGGDRASIL_DEMO_KEY)"
    YGGDRASIL_SIGNING_KEY="$sign_key" "$packaging/build-release.sh"
}

check_artifacts() {
    local f
    for f in "$tarball" "$tool" "$tool.sha256" "$asterisk"; do
        [ -f "$f" ] || die "artefatto mancante: $f (release: 'run-demo.sh build'; Asterisk: asterisk-build/build.sh)"
    done
    [ -f "$verify_key" ] || die "chiave pubblica di firma non trovata: $verify_key (YGGDRASIL_VERIFY_KEY)"
    [ "$(wc -c <"$verify_key")" -eq 32 ] || die "$verify_key non è una chiave pubblica di 32 byte"
    # Avviso, non errore: una release più vecchia dell'ultimo commit non
    # contiene le ultime modifiche.
    local built head
    built=$(stat -c %Y "$tarball")
    head=$(git -C "$repo" log -1 --format=%ct)
    if [ "$built" -lt "$head" ]; then
        echo "attenzione: $(basename "$tarball") è più vecchio dell'ultimo commit; 'run-demo.sh build' per ricompilarlo" >&2
    fi
}

# demo_exec <argomenti di docker exec...>: comando nel container della demo
# con le variabili che servono a demo-provision.sh.
demo_exec() {
    docker exec \
        -e YGGDRASIL_VERSION="$version" -e ASTERISK_VERSION="$ASTERISK_VERSION" \
        -e VERIFY_TOOL_SHA256="$(awk 'NR == 1 { print $1 }' "$tool.sha256")" \
        -e PUBLIC_KEY_B64="$(base64 -w0 <"$verify_key")" \
        -e DEMO_PORT="$port" -e DEMO_TENANT="$tenant" -e DEMO_PASSWORD="$password" \
        "$@"
}

wait_systemd() {
    local i state
    for ((i = 0; i < 60; i++)); do
        state=$(docker exec "$name" systemctl is-system-running 2>/dev/null || true)
        case "$state" in
        running | degraded) return 0 ;;
        esac
        sleep 2
    done
    die "systemd non si è avviato nel container (stato: '$state')"
}

create() {
    check_artifacts
    echo "==> preparazione degli artefatti in $work"
    rm -rf "$work"
    mkdir -p "$work"
    cp "$tarball" "$tool" "$asterisk" "$packaging/install.sh" "$here/demo-provision.sh" "$work/"
    chmod 0755 "$work"
    chmod 0644 "$work"/*
    chmod 0755 "$work/$(basename "$tool")"

    echo "==> immagine $image"
    docker build -q -t "$image" --build-arg BASE=debian:12 \
        -f "$packaging/test/Dockerfile.deb" "$packaging/test" >/dev/null

    docker network inspect "$network" >/dev/null 2>&1 || docker network create "$network" >/dev/null
    if ! exists "$mongo_name"; then
        echo "==> MongoDB ($mongo_name, dati nel volume $mongo_volume)"
        docker run -d --name "$mongo_name" --network "$network" --network-alias mongodb \
            -v "$mongo_volume:/data/db" mongo:8 >/dev/null
    fi

    echo "==> container $name (pannello su 127.0.0.1:$port)"
    docker run -d --name "$name" --hostname yggdrasil-demo --privileged \
        --cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw --tmpfs /run --tmpfs /run/lock \
        --network "$network" -p "127.0.0.1:$port:$port" \
        -v "$work:/artifacts:ro" "$image" >/dev/null
    wait_systemd

    echo "==> installazione e setup (alcuni minuti: Asterisk viene scaricato e verificato)"
    if ! demo_exec "$name" bash /artifacts/demo-provision.sh install; then
        die "installazione fallita: 'run-demo.sh logs' o 'docker exec -it $name bash' (log in /root/demo-*.log)"
    fi
}

start() {
    if exists "$name"; then
        echo "==> riavvio della demo esistente"
        exists "$mongo_name" && { running "$mongo_name" || docker start "$mongo_name" >/dev/null; }
        running "$name" || docker start "$name" >/dev/null
        wait_systemd
        demo_exec "$name" bash /artifacts/demo-provision.sh serve
        docker exec "$name" systemctl start yggdrasil
    else
        create
    fi
    cat <<EOF

Demo avviata.
  Pannello:   https://yggdrasil.local (proxy HTTPS verso http://127.0.0.1:$port)
              oppure direttamente http://localhost:$port
  Piattaforma: /platform/login   utente admin   password $password
  Tenant:      /$tenant/login     utente mrossi  password $password
  TUI:         packaging/dev/run-demo.sh tui
  Fermare:     packaging/dev/run-demo.sh stop   (i dati restano; 'reset' li cancella)
EOF
}

stop() {
    exists "$name" && docker stop "$name" >/dev/null
    exists "$mongo_name" && docker stop "$mongo_name" >/dev/null
    echo "demo fermata"
}

status() {
    docker ps -a --filter "name=^yggdrasil-demo" --format '{{.Names}}\t{{.Status}}\t{{.Ports}}'
    if running "$name"; then
        docker exec "$name" systemctl --no-pager --lines=0 status yggdrasil || true
    fi
}

reset() {
    docker rm -f -v "$name" "$mongo_name" >/dev/null 2>&1 || true
    docker volume rm "$mongo_volume" >/dev/null 2>&1 || true
    docker network rm "$network" >/dev/null 2>&1 || true
    docker image rm "$image" >/dev/null 2>&1 || true
    rm -rf "$work"
    echo "demo rimossa"
}

case "${1:-}" in
build) build ;;
start) start ;;
stop) stop ;;
status) status ;;
logs)
    running "$name" || die "la demo non è avviata"
    docker exec -it "$name" journalctl -u yggdrasil -f
    ;;
tui)
    running "$name" || die "la demo non è avviata"
    docker exec -it "$name" /var/lib/yggdrasil/current/yggdrasil tui
    ;;
reset) reset ;;
*)
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
    exit 2
    ;;
esac
