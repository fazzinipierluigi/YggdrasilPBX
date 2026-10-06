#!/usr/bin/env bash
# Verifica il tarball prodotto da build.sh: firma, estrazione, avvio in un
# container Debian 12 pulito con la configurazione generata dal codice reale
# del supervisor, risposta di ARI letta dal client reale (`AriClient::ping`).
#   YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub asterisk-build/smoke-test.sh
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)

if [ -z "${YGGDRASIL_VERIFY_KEY:-}" ] || [ ! -f "$YGGDRASIL_VERIFY_KEY" ]; then
    echo "YGGDRASIL_VERIFY_KEY deve indicare il file della chiave pubblica di firma" >&2
    exit 1
fi

# shellcheck source=versions.env
. "$here/versions.env"

artifact="asterisk-${ASTERISK_VERSION}-linux-x86_64"
tarball="$here/dist/$artifact.tar.gz"
deps="$here/dist/$artifact.runtime-deps.txt"
if [ ! -f "$tarball" ] || [ ! -f "$deps" ]; then
    echo "artefatti mancanti in $here/dist: eseguire prima build.sh" >&2
    exit 1
fi

# Gli strumenti sono i binari statici (musl) prodotti da packaging/build-release.sh:
# gli stessi girano su qualunque sistema, anche nei container Alpine e AlmaLinux.
tools="$repo/packaging/dist/tools"
for tool in yggdrasil-sign yggdrasil-asterisk-config yggdrasil-ari-ping; do
    if [ ! -x "$tools/$tool" ]; then
        echo "manca $tools/$tool: eseguire prima packaging/build-release.sh" >&2
        exit 1
    fi
done
run_tool() {
    "$tools/$1" "${@:2}"
}

# Il container e la directory di lavoro spariscono comunque: a fine script,
# su errore e su interruzione (INT, TERM).
work=""
docker_pid=""
container="yggdrasil-smoke-$$-$(date +%s)"
cleanup() {
    # Prima si ferma il client `docker run` (potrebbe non aver ancora creato
    # il container), poi si rimuove il container; la seconda rimozione copre
    # una creazione arrivata nel frattempo.
    if [ -n "$docker_pid" ]; then
        kill "$docker_pid" 2> /dev/null || true
    fi
    docker rm -f "$container" > /dev/null 2>&1 || true
    if [ -n "$docker_pid" ]; then
        wait "$docker_pid" 2> /dev/null || true
        docker rm -f "$container" > /dev/null 2>&1 || true
    fi
    if [ -n "$work" ]; then
        rm -rf "$work"
    fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

run_tool yggdrasil-sign verify "$YGGDRASIL_VERIFY_KEY" "$tarball"

work=$(mktemp -d "$here/dist/smoke.XXXXXX")

install_dir="$work/data/versions/asterisk/$ASTERISK_VERSION"
mkdir -p "$install_dir"
# Il tarball firmato ha dati dopo il flusso gzip (la firma): gzip li segnala
# con codice 2 (avviso), l'unico codice diverso da 0 che qui non è un errore.
# Un errore di tar fa fallire lo script.
set +e
gzip -dc "$tarball" 2> "$work/gzip-stderr.log" | tar -x -C "$install_dir"
pipe_status=("${PIPESTATUS[@]}")
set -e
if [ "${pipe_status[0]}" -ne 0 ] && [ "${pipe_status[0]}" -ne 2 ]; then
    echo "estrazione fallita: gzip è uscito con codice ${pipe_status[0]}" >&2
    cat "$work/gzip-stderr.log" >&2
    exit 1
fi
if [ "${pipe_status[1]}" -ne 0 ]; then
    echo "estrazione fallita: tar è uscito con codice ${pipe_status[1]}" >&2
    exit 1
fi
if [ ! -x "$install_dir/asterisk" ]; then
    echo "estrazione incompleta: $install_dir/asterisk assente o non eseguibile" >&2
    exit 1
fi
if [ ! -d "$install_dir/modules" ]; then
    echo "estrazione incompleta: $install_dir/modules assente" >&2
    exit 1
fi
if [ ! -f "$install_dir/data/documentation/core-en_US.xml" ]; then
    echo "estrazione incompleta: $install_dir/data/documentation/core-en_US.xml assente" >&2
    exit 1
fi

ari_port=8088
# Asterisk ascolta solo sul loopback del container (come in produzione): un
# relay TCP nel container espone ARI su questa porta, pubblicata su una porta
# libera di 127.0.0.1 dell'host.
relay_port=18088
ari_user=smoke
ari_password=smoke-password
run_tool yggdrasil-asterisk-config \
    --data-dir "$work/data" --config-dir "$work/etc" \
    --version "$ASTERISK_VERSION" \
    --ari-port "$ari_port" --ari-username "$ari_user" --ari-password "$ari_password"

packages=$(grep -v '^#' "$deps" | tr '\n' ' ')

timeout -k 10 600 docker run --rm --init --name "$container" \
    -p "127.0.0.1::$relay_port" \
    -v "$here/container-smoke.sh:/container-smoke.sh:ro" \
    -v "$work:$work" \
    -e WORK="$work" \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e ARI_PORT="$ari_port" \
    -e ARI_RELAY_PORT="$relay_port" \
    -e ARI_USER="$ari_user" \
    -e ARI_PASSWORD="$ari_password" \
    -e HOST_UID="$(id -u)" \
    -e HOST_GID="$(id -g)" \
    -e RUNTIME_PACKAGES="$packages" \
    "$DEBIAN_SLIM_IMAGE" \
    bash /container-smoke.sh &
docker_pid=$!

# Il container segnala con `ari-ready` che ARI risponde 200, poi aspetta
# `ping-result`: qui gira il client reale, sull'host, contro la porta pubblicata.
ping_ok=no
while kill -0 "$docker_pid" 2> /dev/null; do
    if [ -f "$work/ari-ready" ]; then
        published=$(docker port "$container" "$relay_port/tcp" | head -n1)
        host_port=${published##*:}
        if version=$(run_tool yggdrasil-ari-ping \
            --url "http://127.0.0.1:$host_port/ari" \
            --username "$ari_user" --password "$ari_password"); then
            if [ "$version" = "$ASTERISK_VERSION" ]; then
                ping_ok=yes
                echo "AriClient::ping riuscito: versione $version"
            else
                echo "AriClient::ping ha letto la versione '$version', attesa '$ASTERISK_VERSION'" >&2
            fi
        else
            echo "AriClient::ping fallito contro l'Asterisk reale" >&2
        fi
        echo "$ping_ok" > "$work/ping-result"
        break
    fi
    sleep 1
done

docker_status=0
wait "$docker_pid" || docker_status=$?
if [ "$docker_status" -ne 0 ]; then
    echo "il container dello smoke test è uscito con codice $docker_status" >&2
    exit 1
fi
if [ "$ping_ok" != "yes" ]; then
    echo "il client ARI reale non ha letto la risposta di Asterisk" >&2
    exit 1
fi
echo "smoke test superato"
