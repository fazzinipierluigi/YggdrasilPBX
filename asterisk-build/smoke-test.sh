#!/usr/bin/env bash
# Verifica il tarball prodotto da build.sh: firma, estrazione, avvio in un
# container pulito, SENZA alcun pacchetto di runtime per Asterisk, con la
# configurazione generata dal codice reale del supervisor, risposta di ARI
# letta dal client reale (`AriClient::ping`).
#   YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub asterisk-build/smoke-test.sh
# Il sistema della prova si sceglie con ASTERISK_SMOKE_SYSTEM, tra le immagini
# fissate per digest in versions.env: `debian12` (default), `alpine` (nessuna
# glibc nel sistema), `almalinux8` (glibc più vecchia di quella inclusa),
# `debian13` e `ubuntu2404` (glibc più nuova). ASTERISK_SMOKE_IMAGE, se
# impostata, indica direttamente un'immagine e ha la precedenza.
# L'elenco dei moduli caricati viene salvato per sistema in dist/smoke-modules/
# e confrontato con quelli già salvati per lo stesso tarball: la directory
# serve al confronto tra esecuzioni distinte, quelle di altri tarball vengono
# rimosse.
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
if [ ! -f "$tarball" ]; then
    echo "tarball mancante in $here/dist: eseguire prima build.sh" >&2
    exit 1
fi
case "${ASTERISK_SMOKE_SYSTEM:-debian12}" in
    debian12) system_image=$DEBIAN_SLIM_IMAGE ;;
    alpine) system_image=$ALPINE_IMAGE ;;
    almalinux8) system_image=$ALMALINUX_IMAGE ;;
    debian13) system_image=$DEBIAN13_IMAGE ;;
    ubuntu2404) system_image=$UBUNTU_IMAGE ;;
    *)
        echo "ASTERISK_SMOKE_SYSTEM non valido: '${ASTERISK_SMOKE_SYSTEM}' (debian12, alpine, almalinux8, debian13, ubuntu2404)" >&2
        exit 1
        ;;
esac
image="${ASTERISK_SMOKE_IMAGE:-$system_image}"
echo "sistema della prova: $image"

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
# Rete Docker definita dall'utente: solo lì il DNS interno di Docker risolve
# l'alias del container, usato per la prova di risoluzione DNS.
network="yggdrasil-smoke-net-$$-$(date +%s)"
network_created=no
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
    if [ "$network_created" = yes ]; then
        docker network rm "$network" > /dev/null 2>&1 || true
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
for executable in asterisk asterisk.bin lib/ld-linux-x86-64.so.2; do
    if [ ! -x "$install_dir/$executable" ]; then
        echo "estrazione incompleta: $install_dir/$executable assente o non eseguibile" >&2
        exit 1
    fi
done
if [ ! -f "$install_dir/LIBRARIES.txt" ]; then
    echo "estrazione incompleta: $install_dir/LIBRARIES.txt assente" >&2
    exit 1
fi
if [ ! -d "$install_dir/modules" ]; then
    echo "estrazione incompleta: $install_dir/modules assente" >&2
    exit 1
fi
for required in data/documentation/core-en_US.xml data/sounds/it/hello-world.wav \
    data/sounds/it/hello-world.g722 data/sounds/en/hello-world.wav \
    data/sounds/en/hello-world.g722 data/moh/macroform-cold_day.wav; do
    if [ ! -f "$install_dir/$required" ]; then
        echo "estrazione incompleta: $install_dir/$required assente" >&2
        exit 1
    fi
done

ari_port=8088
# Asterisk ascolta solo sul loopback del container (come in produzione): un
# relay TCP nel container espone ARI su questa porta, pubblicata su una porta
# libera di 127.0.0.1 dell'host.
relay_port=18088
ari_user=smoke
ari_password=smoke-password
# La directory di lavoro è montata nel container a un percorso corto, e lì
# `yggdrasil-asterisk-config` (statico) genera la configurazione: il socket di
# controllo di Asterisk (`astrundir/asterisk.ctl`, usato da `asterisk -rx`)
# deve stare in un percorso di al più 107 caratteri (limite di `sun_path`),
# che il percorso dell'host sotto dist/ supera.
container_work=/smoke

# Nome risolto solo da /etc/hosts del container (`--add-host`): Asterisk deve
# risolverlo con la glibc inclusa.
hosts_name=yggdrasil-smoke-host
# Nome risolto solo dal DNS interno di Docker (alias del container sulla rete
# della prova): non compare in /etc/hosts.
dns_name=yggdrasil-smoke-dns

docker network create "$network" > /dev/null
network_created=yes

timeout -k 10 600 docker run --rm --init --name "$container" \
    -p "127.0.0.1::$relay_port" \
    --network "$network" --network-alias "$dns_name" \
    --add-host "$hosts_name:127.0.0.1" \
    -v "$here/container-smoke.sh:/container-smoke.sh:ro" \
    -v "$here/check-closure.sh:/check-closure.sh:ro" \
    -v "$tools:/tools:ro" \
    -v "$work:$container_work" \
    -e WORK="$container_work" \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e ARI_PORT="$ari_port" \
    -e ARI_RELAY_PORT="$relay_port" \
    -e ARI_USER="$ari_user" \
    -e ARI_PASSWORD="$ari_password" \
    -e HOST_UID="$(id -u)" \
    -e HOST_GID="$(id -g)" \
    -e HOSTS_NAME="$hosts_name" \
    -e DNS_NAME="$dns_name" \
    "$image" \
    sh -c 'command -v bash > /dev/null 2>&1 || apk add --no-cache bash || exit 1; exec bash /container-smoke.sh' &
docker_pid=$!

# Il container segnala con `ari-ready` che ARI risponde 200, poi aspetta
# `ping-result`: qui gira il client reale, sull'host, contro la porta pubblicata.
ping_ok=no
while kill -0 "$docker_pid" 2> /dev/null; do
    if [ -f "$work/ari-ready" ]; then
        # Prima riga senza pipeline (con pipefail `head` potrebbe dare un
        # errore SIGPIPE spurio): docker port può stampare IPv4 e IPv6.
        published=$(docker port "$container" "$relay_port/tcp")
        published=${published%%$'\n'*}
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

# Elenco dei moduli caricati: salvato per sistema e confrontato con quelli
# degli altri sistemi già provati con lo STESSO tarball (stesso SHA-256).
modules_list="$work/modules.txt"
if [ ! -s "$modules_list" ]; then
    echo "il container non ha lasciato l'elenco dei moduli caricati" >&2
    exit 1
fi
tarball_sha=$(sha256sum "$tarball" | cut -d' ' -f1)
modules_dir="$here/dist/smoke-modules/$tarball_sha"
mkdir -p "$modules_dir"
for stale in "$here/dist/smoke-modules"/*; do
    if [ -d "$stale" ] && [ "$stale" != "$modules_dir" ]; then
        rm -rf "$stale"
    fi
done
label=$(printf '%s' "$image" | tr -c 'A-Za-z0-9._-' '_')
cp "$modules_list" "$modules_dir/$label.txt"
echo "moduli caricati su $image: $(tail -n 1 "$modules_list") (elenco in $modules_dir/$label.txt)"
compared=0
for other in "$modules_dir"/*.txt; do
    if [ "$other" = "$modules_dir/$label.txt" ]; then
        continue
    fi
    compared=$((compared + 1))
    if ! diff "$other" "$modules_dir/$label.txt"; then
        echo "l'elenco dei moduli caricati su $image differisce da $other" >&2
        exit 1
    fi
    echo "elenco dei moduli identico a $(basename "$other")"
done
if [ "$compared" -eq 0 ]; then
    echo "nessun altro sistema già provato con questo tarball: confronto degli elenchi non eseguito"
fi
echo "smoke test superato"
