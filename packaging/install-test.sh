#!/usr/bin/env bash
# Test di installazione: in un container Debian 12 con systemd esegue
# install.sh, avvia il servizio, percorre il wizard di setup e verifica che
# dopo il riavvio yggdrasil scarichi in HTTPS un Asterisk reale, lo avvii e ARI
# risponda; verifica anche i rifiuti (firma, symlink) e l'hardening della unit.
#   YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub packaging/install-test.sh
# Richiede Docker (container --privileged, solo per systemd), rete (apt e
# repository di MongoDB) e una CPU con AVX (MongoDB). Non tocca l'host.
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)

if [ -z "${YGGDRASIL_VERIFY_KEY:-}" ]; then
    echo "YGGDRASIL_VERIFY_KEY non impostata: indicare il percorso della chiave pubblica di firma" >&2
    exit 1
fi
if [ ! -f "$YGGDRASIL_VERIFY_KEY" ]; then
    echo "YGGDRASIL_VERIFY_KEY punta a un file inesistente: $YGGDRASIL_VERIFY_KEY" >&2
    exit 1
fi
if [ "$(wc -c <"$YGGDRASIL_VERIFY_KEY")" -ne 32 ]; then
    echo "YGGDRASIL_VERIFY_KEY non è una chiave pubblica di 32 byte: $YGGDRASIL_VERIFY_KEY" >&2
    exit 1
fi

# shellcheck source=../asterisk-build/versions.env
. "$repo/asterisk-build/versions.env"

# Stessa regola di build-release.sh: solo la sezione [package].
version=$(sed -n '/^\[package\]/,/^\[/{s/^version = "\(.*\)"$/\1/p}' "$repo/crates/yggdrasil-server/Cargo.toml" | head -n1)
if [ -z "$version" ]; then
    echo "versione di yggdrasil-server non trovata in Cargo.toml" >&2
    exit 1
fi

dist="$here/dist"
tarball_name="yggdrasil-${version}-linux-x86_64.tar.gz"
tool_name="yggdrasil-sign-linux-x86_64"
asterisk_name="asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"
asterisk_tarball="$repo/asterisk-build/dist/$asterisk_name"

missing=0
for f in "$dist/$tarball_name" "$dist/$tool_name" "$dist/$tool_name.sha256"; do
    if [ ! -f "$f" ]; then
        echo "artefatto mancante: $f (eseguire prima packaging/build-release.sh)" >&2
        missing=1
    fi
done
if [ ! -f "$asterisk_tarball" ]; then
    echo "artefatto mancante: $asterisk_tarball (eseguire prima asterisk-build/build.sh)" >&2
    missing=1
fi
for f in "$here/install.sh" "$here/test/in-container-test.sh" "$here/test/Dockerfile"; do
    if [ ! -f "$f" ]; then
        echo "file mancante: $f" >&2
        missing=1
    fi
done
if [ "$missing" -ne 0 ]; then
    exit 1
fi

# Lo SHA-256 pubblicato accanto allo strumento: se non corrisponde al file,
# install.sh lo rifiuta e il test fallisce.
verify_tool_sha256=$(awk 'NR == 1 { print $1 }' "$dist/$tool_name.sha256")
if ! [[ "$verify_tool_sha256" =~ ^[0-9a-f]{64}$ ]]; then
    echo "SHA-256 non valido in $dist/$tool_name.sha256" >&2
    exit 1
fi
public_key_b64=$(base64 -w0 <"$YGGDRASIL_VERIFY_KEY")

# Il container e la directory di lavoro spariscono comunque: a fine script,
# su errore e su interruzione (INT, TERM).
work=""
child_pid=""
name="yggdrasil-install-test-$$-$(date +%s)"
cleanup() {
    # Prima si ferma il comando docker in corso, poi si rimuove il container;
    # la seconda rimozione copre una creazione arrivata nel frattempo.
    if [ -n "$child_pid" ]; then
        kill "$child_pid" 2>/dev/null || true
    fi
    timeout -k 10 60 docker rm -f "$name" >/dev/null 2>&1 || true
    if [ -n "$child_pid" ]; then
        wait "$child_pid" 2>/dev/null || true
        timeout -k 10 60 docker rm -f "$name" >/dev/null 2>&1 || true
    fi
    if [ -n "$work" ]; then
        rm -rf "$work"
    fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Comando in background + wait: il trap scatta subito anche su INT/TERM,
# senza aspettare la fine di un comando docker lungo.
run() {
    "$@" &
    child_pid=$!
    local status=0
    wait "$child_pid" || status=$?
    child_pid=""
    return "$status"
}

work=$(mktemp -d "$dist/install-test.XXXXXX")
mkdir "$work/artifacts"
cp "$dist/$tarball_name" "$dist/$tool_name" "$asterisk_tarball" \
    "$here/install.sh" "$here/test/in-container-test.sh" "$work/artifacts/"
# Il bind mount conserva i permessi: i file devono essere leggibili dal
# server HTTP del test, qualunque sia la umask di chi lancia lo script.
chmod 0755 "$work" "$work/artifacts"
chmod 0644 "$work/artifacts"/*
chmod 0755 "$work/artifacts/$tool_name"

echo "==> immagine di test"
run timeout -k 10 900 docker build -t yggdrasil-install-test \
    --build-arg BASE="$DEBIAN_IMAGE" "$here/test"

echo "==> container con systemd: $name"
# --privileged è richiesto da systemd come PID 1; vale solo per questo
# container. Con cgroup v2 systemd lavora nel cgroup del container stesso.
run timeout -k 10 120 docker run -d --name "$name" --privileged --cgroupns=host \
    -v /sys/fs/cgroup:/sys/fs/cgroup:rw --tmpfs /run --tmpfs /run/lock \
    -v "$work/artifacts:/artifacts:ro" yggdrasil-install-test >/dev/null

state=""
deadline=$((SECONDS + 120))
while [ "$SECONDS" -lt "$deadline" ]; do
    state=$(timeout -k 5 30 docker exec "$name" systemctl is-system-running --wait 2>/dev/null || true)
    case "$state" in
    running | degraded) break ;;
    esac
    sleep 2
done
case "$state" in
running | degraded) echo "==> systemd avviato (stato: $state)" ;;
*)
    echo "systemd non si è avviato nel container entro 120 s (stato: '$state')" >&2
    timeout -k 5 30 docker logs "$name" 2>&1 | tail -n 50 >&2 || true
    exit 1
    ;;
esac

status=0
run timeout -k 10 1800 docker exec \
    -e VERIFY_TOOL_SHA256="$verify_tool_sha256" \
    -e PUBLIC_KEY_B64="$public_key_b64" \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e YGGDRASIL_VERSION="$version" \
    "$name" bash /artifacts/in-container-test.sh || status=$?

if [ "$status" -ne 0 ]; then
    echo "il test nel container è fallito (codice $status): diagnostica" >&2
    # journalctl -u yggdrasil -n 200 e ultimi log di Asterisk, con i segreti
    # (chiave di sessione, password ARI) oscurati dallo script nel container.
    run timeout -k 10 120 docker exec "$name" \
        bash /artifacts/in-container-test.sh --diagnostica >&2 || true
fi
exit "$status"
