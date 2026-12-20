#!/usr/bin/env bash
# Test di installazione: in un container del sistema scelto, con il suo init
# (systemd oppure OpenRC), esegue install.sh, avvia il servizio, percorre il
# wizard di setup e verifica che dopo il riavvio yggdrasil scarichi in HTTPS
# un Asterisk reale, lo avvii e ARI risponda; verifica anche i rifiuti
# (requisiti, firma, symlink) e, con systemd, l'hardening della unit.
#   YGGDRASIL_VERIFY_KEY=/percorso/chiave.pub packaging/install-test.sh [id-sistema]
# <id-sistema> è una riga di packaging/test/systems.txt (default: debian-12).
# Tutta la matrice, un sistema dopo l'altro: packaging/install-test-matrix.sh.
# MongoDB non viene installato da install.sh: gira in un container separato,
# con autenticazione, su una rete Docker creata per il test; install.sh ne
# riceve l'URI dall'ambiente.
# YGGDRASIL_INSTALL_TEST_MODE (facoltativa):
#   explicit (default)  install.sh del repository, con tutti i parametri;
#   rendered            l'installazione reale usa l'install.sh generato da
#                       render-install.sh, senza alcun parametro, come farà chi
#                       scarica una release.
# Quale tarball: quello di YGGDRASIL_RELEASE_VERSION, se impostata (in
# entrambe le modalità); altrimenti in explicit quello della versione di
# crates/yggdrasil-server/Cargo.toml, in rendered l'unico
# yggdrasil-*-linux-x86_64.tar.gz in packaging/dist/.
# YGGDRASIL_ARTIFACTS_DIR (facoltativa): directory da cui prendere il tarball
#   di yggdrasil, quello di Asterisk, lo strumento di verifica e il suo
#   .sha256 (per esempio i file di una release assemblata da
#   assemble-release.sh), al posto di packaging/dist/ e asterisk-build/dist/.
#   La directory di lavoro del test resta in packaging/dist/.
# YGGDRASIL_INSTALL_TEST_KEEP_IMAGE (facoltativa): con il valore 1 l'immagine
#   di test prende il nome fisso yggdrasil-install-test-matrix:<id-sistema> e
#   NON viene rimossa a fine script: un'esecuzione successiva per lo stesso
#   sistema la ritrova e non reinstalla i pacchetti dalla rete. La rimuove chi
#   l'ha chiesta (lo fa install-test-matrix.sh).
# E2E_SECTIONS (facoltativa): elenco, separato da virgole, delle sezioni del
#   test nel container da eseguire (per esempio E2E_SECTIONS=16s,16r), per
#   non rifare ogni volta i ~45 minuti dell'esecuzione completa. Assente o
#   "all": gira tutto. Con un elenco girano sempre l'installazione e le
#   sezioni 1-16b, poi solo le sezioni scelte e quelle da cui dipendono (la
#   16r e la 16s vogliono la 16o, la 16q la 16p e la 16o, ogni 16d..16s la 16c, la 16f
#   la 16d, la 16g la 16f, la 16k la 16i e la 16j, la 16l anche la 16f, la 16n la 16k, la f4a, la f4b, la f4c, la f4d, la f4e, la f4f,
#   la f4g, la f4h, la f4i, la f4j e la f4k la 16c, la 19b la 17); le altre stampano «SALTATA <id> (E2E_SECTIONS)». Le sezioni 17-21
#   girano solo se scelte ("post" = tutte). Mappa delle dipendenze in testa a
#   packaging/test/in-container-test.sh.
# Chiamate end-to-end (sezione 16c del test nel container): tre container
# SIPp (immagine di packaging/test/sipp/Dockerfile, costruita e rimossa da
# questo script) sulla rete del test, "prov" (il provider finto del trunk per
# IP), "tel" (i telefoni degli interni) e "alt" (un secondo provider, con un
# indirizzo suo: due trunk dello stesso tenant non possono condividere
# l'host; serve al failover e alla scelta per costo della sezione 16h). Il
# test nel container li comanda attraverso /relay (vedi relay_loop).
# Database degli script (sezione f5f, che chiede la 16c): con la f5f fra le
# sezioni scelte (o con tutte) quattro container di database sulla stessa
# rete, PostgreSQL, MariaDB, SQL Server 2022 e un secondo MongoDB (vedi
# f5f_start), comandati dal test attraverso /relay (f5f_relay) e rimossi a
# fine script anche dopo un errore.
# Richiede Docker (container --privileged, solo quello con l'init), rete (i
# pacchetti delle immagini di test) e una CPU con AVX (MongoDB). Non tocca
# l'host: container, rete e immagini di test vengono rimossi a fine script.
set -euo pipefail
# Classi di caratteri ([A-Za-z], [0-9]) uguali per tutti: con una lingua come
# it_IT.UTF-8 un intervallo accetterebbe anche lettere accentate.
export LC_ALL=C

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

# E2E_SECTIONS: solo id noti (l'elenco completo e le dipendenze sono nel test
# nel container, che li controlla di nuovo).
if ! [[ "${E2E_SECTIONS:-all}" =~ ^(all|post|[0-9a-z]+([,][0-9a-z]+)*)$ ]]; then
    echo "E2E_SECTIONS non valida: ${E2E_SECTIONS@Q} (elenco di id come 16r,16q, oppure all)" >&2
    exit 1
fi

# Immagine di MongoDB: la serie 8, quella corrente (la suite di test del
# progetto usa ancora la 5.0.6 di testcontainers-modules, fuori supporto).
mongo_image="mongo:8"

system_id="${1:-debian-12}"
if [ $# -gt 1 ]; then
    echo "uso: install-test.sh [id-sistema]" >&2
    exit 1
fi
systems_file="$here/test/systems.txt"
if [ ! -f "$systems_file" ]; then
    echo "file mancante: $systems_file" >&2
    exit 1
fi
system_image=""
system_family=""
system_init=""
while read -r id image family init _; do
    case "$id" in
    '' | '#'*) continue ;;
    esac
    if [ "$id" = "$system_id" ]; then
        system_image="$image"
        system_family="$family"
        system_init="$init"
        break
    fi
done <"$systems_file"
if [ -z "$system_image" ] || [ -z "$system_family" ] || [ -z "$system_init" ]; then
    echo "sistema sconosciuto o riga incompleta in $systems_file: ${system_id@Q}" >&2
    exit 1
fi
case "$system_init" in
systemd | openrc) ;;
*)
    echo "init non previsto per $system_id in $systems_file: ${system_init@Q}" >&2
    exit 1
    ;;
esac
dockerfile="$here/test/Dockerfile.$system_family"

mode="${YGGDRASIL_INSTALL_TEST_MODE:-explicit}"
case "$mode" in
explicit | rendered) ;;
*)
    echo "YGGDRASIL_INSTALL_TEST_MODE non valida (${mode@Q}): ammessi explicit e rendered" >&2
    exit 1
    ;;
esac

# shellcheck source=../asterisk-build/versions.env
. "$repo/asterisk-build/versions.env"

dist="$here/dist"
# Da dove vengono gli artefatti: packaging/dist/ e asterisk-build/dist/,
# oppure un'unica directory indicata da YGGDRASIL_ARTIFACTS_DIR.
if [ -n "${YGGDRASIL_ARTIFACTS_DIR:-}" ]; then
    if [ ! -d "$YGGDRASIL_ARTIFACTS_DIR" ]; then
        echo "YGGDRASIL_ARTIFACTS_DIR non è una directory: $YGGDRASIL_ARTIFACTS_DIR" >&2
        exit 1
    fi
    artifacts=$(cd -- "$YGGDRASIL_ARTIFACTS_DIR" && pwd)
    asterisk_dist="$artifacts"
    artifacts_hint="YGGDRASIL_ARTIFACTS_DIR deve contenere i file di una release"
    asterisk_hint="$artifacts_hint"
else
    artifacts="$dist"
    asterisk_dist="$repo/asterisk-build/dist"
    artifacts_hint="eseguire prima packaging/build-release.sh"
    asterisk_hint="eseguire prima asterisk-build/build.sh"
fi
if [ -n "${YGGDRASIL_RELEASE_VERSION:-}" ]; then
    # Come in build-release.sh, in entrambe le modalità. Stessa regola che
    # install.sh applica a VERSION.
    if ! [[ "$YGGDRASIL_RELEASE_VERSION" =~ ^[0-9A-Za-z.+-]+$ ]] || [[ "$YGGDRASIL_RELEASE_VERSION" == .* ]]; then
        echo "YGGDRASIL_RELEASE_VERSION non valida (${YGGDRASIL_RELEASE_VERSION@Q})" >&2
        exit 1
    fi
    version="$YGGDRASIL_RELEASE_VERSION"
elif [ "$mode" = "explicit" ]; then
    # Stessa regola di build-release.sh: solo la sezione [package].
    version=$(sed -n '/^\[package\]/,/^\[/{s/^version = "\(.*\)"$/\1/p}' "$repo/crates/yggdrasil-server/Cargo.toml" | head -n1)
    if [ -z "$version" ]; then
        echo "versione di yggdrasil-server non trovata in Cargo.toml" >&2
        exit 1
    fi
else
    # Il tarball di una release ha la versione del tag, non quella di
    # Cargo.toml: si usa quello presente, se è uno solo.
    shopt -s nullglob
    candidates=("$artifacts"/yggdrasil-*-linux-x86_64.tar.gz)
    shopt -u nullglob
    if [ "${#candidates[@]}" -ne 1 ]; then
        echo "modalità rendered: in $artifacts ci sono ${#candidates[@]} tarball yggdrasil-*-linux-x86_64.tar.gz, ne serve uno solo (oppure indicare la versione con YGGDRASIL_RELEASE_VERSION)" >&2
        exit 1
    fi
    version=$(basename "${candidates[0]}")
    version=${version#yggdrasil-}
    version=${version%-linux-x86_64.tar.gz}
fi
tarball_name="yggdrasil-${version}-linux-x86_64.tar.gz"
tool_name="yggdrasil-sign-linux-x86_64"
asterisk_name="asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"
asterisk_tarball="$asterisk_dist/$asterisk_name"

missing=0
for f in "$artifacts/$tarball_name" "$artifacts/$tool_name" "$artifacts/$tool_name.sha256"; do
    if [ ! -f "$f" ]; then
        echo "artefatto mancante: $f ($artifacts_hint)" >&2
        missing=1
    fi
done
if [ ! -f "$asterisk_tarball" ]; then
    echo "artefatto mancante: $asterisk_tarball ($asterisk_hint)" >&2
    missing=1
fi
for f in "$here/install.sh" "$here/render-install.sh" "$here/test/in-container-test.sh" "$dockerfile" \
    "$here/test/sipp/Dockerfile" "$here/test/sipp/run.sh" "$repo/crates/yggdrasil-server/vendor/scalar/SHA256SUMS" \
    "$repo/crates/yggdrasil-ui/assets/webphone/SHA256SUMS"; do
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
verify_tool_sha256=$(awk 'NR == 1 { print $1 }' "$artifacts/$tool_name.sha256")
if ! [[ "$verify_tool_sha256" =~ ^[0-9a-f]{64}$ ]]; then
    echo "SHA-256 non valido in $artifacts/$tool_name.sha256" >&2
    exit 1
fi
public_key_b64=$(base64 -w0 <"$YGGDRASIL_VERIFY_KEY")

# Modalità rendered: la versione scritta nello script generato è quella del
# file VERSION del tarball in uso, che deve coincidere con quella del nome.
# Il tarball è seguito dalla firma: gzip lo segnala con il codice 2, l'unico
# codice non zero tollerato (come in install.sh).
read_tarball_version() {
    local statuses
    gzip -dc "$1" 2>/dev/null | tar -xO VERSION 2>/dev/null
    statuses=("${PIPESTATUS[@]}")
    { [ "${statuses[0]}" -eq 0 ] || [ "${statuses[0]}" -eq 2 ]; } && [ "${statuses[1]}" -eq 0 ]
}
if [ "$mode" = "rendered" ]; then
    if ! tarball_version=$(read_tarball_version "$artifacts/$tarball_name"); then
        echo "impossibile leggere VERSION da $artifacts/$tarball_name" >&2
        exit 1
    fi
    if [ "$tarball_version" != "$version" ]; then
        echo "VERSION nel tarball (${tarball_version@Q}) diversa dalla versione nel nome di $tarball_name" >&2
        exit 1
    fi
fi
# URL del server HTTPS che in-container-test.sh avvia nel container: la porta
# è fissa, quindi lo script generato si può produrre qui, sull'host. Il test
# nel container confronta i default generati con il proprio URL.
rendered_base_url=https://localhost:18443

# Container, rete, immagine di test e directory di lavoro spariscono comunque:
# a fine script, su errore e su interruzione (INT, TERM).
work=""
child_pid=""
relay_pid=""
name="yggdrasil-install-test-$$-$(date +%s)"
mongo_name="yggdrasil-test-mongo-$$"
network="yggdrasil-test-$$"
# Container e immagine SIPp: sempre rimossi a fine script (l'immagine si
# costruisce in poche decine di secondi).
sipp_prov_name="yggdrasil-test-sipp-prov-$$"
sipp_tel_name="yggdrasil-test-sipp-tel-$$"
sipp_alt_name="yggdrasil-test-sipp-alt-$$"
sipp_image="yggdrasil-install-test-sipp-$$:latest"
# Database della sezione f5f (vedi più sotto): avviati solo se la f5f gira.
f5f_pg_name="yggdrasil-f5f-pg-$$"
f5f_my_name="yggdrasil-f5f-my-$$"
f5f_ms_name="yggdrasil-f5f-ms-$$"
f5f_mo_name="yggdrasil-f5f-mo-$$"
keep_image="${YGGDRASIL_INSTALL_TEST_KEEP_IMAGE:-0}"
case "$keep_image" in
0) test_image="yggdrasil-install-test-$$:$system_id" ;;
1) test_image="yggdrasil-install-test-matrix:$system_id" ;;
*)
    echo "YGGDRASIL_INSTALL_TEST_KEEP_IMAGE non valida (${keep_image@Q}): ammessi 0 e 1" >&2
    exit 1
    ;;
esac
# Invocata dal trap EXIT qui sotto: shellcheck non lo vede.
# shellcheck disable=SC2329
remove_docker_objects() {
    # -v: anche i volumi anonimi (i dati di MongoDB).
    timeout -k 10 60 docker rm -f -v "$name" "$mongo_name" "$sipp_prov_name" "$sipp_tel_name" "$sipp_alt_name" >/dev/null 2>&1 || true
    timeout -k 10 120 docker rm -f -v "$f5f_pg_name" "$f5f_my_name" "$f5f_ms_name" "$f5f_mo_name" >/dev/null 2>&1 || true
    timeout -k 10 60 docker network rm "$network" >/dev/null 2>&1 || true
    timeout -k 10 60 docker image rm "$sipp_image" >/dev/null 2>&1 || true
    if [ "$keep_image" != "1" ]; then
        timeout -k 10 60 docker image rm "$test_image" >/dev/null 2>&1 || true
    fi
}
# shellcheck disable=SC2329
cleanup() {
    # Prima si fermano i comandi in corso, poi si rimuove tutto; la seconda
    # rimozione copre una creazione arrivata nel frattempo.
    if [ -n "$relay_pid" ]; then
        kill "$relay_pid" 2>/dev/null || true
    fi
    if [ -n "$child_pid" ]; then
        kill "$child_pid" 2>/dev/null || true
    fi
    remove_docker_objects
    if [ -n "$child_pid" ]; then
        wait "$child_pid" 2>/dev/null || true
    fi
    if [ -n "$relay_pid" ]; then
        wait "$relay_pid" 2>/dev/null || true
    fi
    if [ -n "$child_pid" ] || [ -n "$relay_pid" ]; then
        remove_docker_objects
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

# random_token <byte>: lettere e cifre casuali.
random_token() {
    head -c "$1" /dev/urandom | base64 -w0 | tr -d '+/='
}

# percent_encode <testo>: tutto ciò che non è un carattere "unreserved" di un
# URI (RFC 3986) diventa %XX, byte per byte (LC_ALL=C).
percent_encode() {
    local text="$1" out="" i char
    for ((i = 0; i < ${#text}; i++)); do
        char=${text:i:1}
        case "$char" in
        [A-Za-z0-9._~-]) out+="$char" ;;
        *) out+=$(printf '%%%02X' "'$char") ;;
        esac
    done
    printf '%s' "$out"
}

# Credenziali di MongoDB, nuove a ogni esecuzione. Non compaiono mai negli
# argomenti di un comando: passano a docker dall'ambiente (-e NOME senza
# valore). La password dell'utente applicativo contiene caratteri che
# nell'URI vanno scritti con il percent-encoding ('@', ':', '/', '?', '#',
# '%', '&', '=', '+', '$', '!' e lo spazio).
mongo_root_user="root-$(random_token 6)"
mongo_root_password=$(random_token 24)
mongo_app_user="yggdrasil-$(random_token 6)"
mongo_app_password="p@ss:$(random_token 12)/w?rd#%&=+\$! $(random_token 6)"
mongo_app_password_encoded=$(percent_encode "$mongo_app_password")
# L'URI che riceve install.sh. appName contiene un '$' letterale: né il file
# env né l'init devono espanderlo.
mongodb_uri="mongodb://${mongo_app_user}:${mongo_app_password_encoded}@mongodb:27017/?authSource=admin&appName=yggdrasil\$install\$test"

# packaging/dist/ manca in un checkout pulito (per esempio nel job
# install-test del workflow, che prende gli artefatti da YGGDRASIL_ARTIFACTS_DIR).
mkdir -p "$dist"
work=$(mktemp -d "$dist/install-test.XXXXXX")
mkdir "$work/artifacts"
# Canale per le letture da MongoDB chieste dal test nel container (che non
# ha un client): vedi relay_loop.
mkdir -m 0700 "$work/relay"
cp "$artifacts/$tarball_name" "$artifacts/$tool_name" "$asterisk_tarball" \
    "$here/install.sh" "$here/test/in-container-test.sh" "$work/artifacts/"
# Per la sezione f4j: le somme SHA-256 dei file vendorizzati di Scalar, con
# cui la sezione confronta il bundle servito da /api/v1/docs.
cp "$repo/crates/yggdrasil-server/vendor/scalar/SHA256SUMS" "$work/artifacts/scalar-SHA256SUMS"
# Per la sezione f4n (caso 15): le somme SHA-256 dei file vendorizzati di
# JsSIP, con cui la sezione confronta il bundle servito da /webphone/.
cp "$repo/crates/yggdrasil-ui/assets/webphone/SHA256SUMS" "$work/artifacts/webphone-SHA256SUMS"
# Facoltativo, per la prova 16n (caso 8: backup con una migrazione inventata,
# decifrato e ricifrato nel test): age e age-keygen 1.3 o più recenti, che
# aprono le identità post-quantistiche dei backup. Si prendono da
# YGGDRASIL_AGE_DIR, o dal PATH dell'host; il test li cerca in /relay/age.
age_src=""
if [ -n "${YGGDRASIL_AGE_DIR:-}" ]; then
    age_src="$YGGDRASIL_AGE_DIR"
elif command -v age >/dev/null 2>&1 && command -v age-keygen >/dev/null 2>&1; then
    age_src=$(dirname "$(command -v age)")
fi
if [ -n "$age_src" ] && [ -x "$age_src/age" ] && [ -x "$age_src/age-keygen" ]; then
    mkdir -m 0755 "$work/relay/age"
    cp "$age_src/age" "$age_src/age-keygen" "$work/relay/age/"
fi
# MP3 di prova per il caricamento degli audio (sezione 16i).
cp "$repo/crates/yggdrasil-telephony/tests/fixtures/sounds/tone-44k-stereo-1s.mp3" \
    "$work/artifacts/audio-prova.mp3"
# Il bind mount conserva i permessi: i file devono essere leggibili dal
# server HTTP del test, qualunque sia la umask di chi lancia lo script.
if [ "$mode" = "rendered" ]; then
    "$here/render-install.sh" \
        --base-url "$rendered_base_url" \
        --version "$tarball_version" \
        --verify-tool-sha256 "$verify_tool_sha256" \
        --public-key "$public_key_b64" \
        --asterisk-version "$ASTERISK_VERSION" \
        --output "$work/artifacts/install-rendered.sh"
fi
chmod 0755 "$work" "$work/artifacts"
chmod 0644 "$work/artifacts"/*
chmod 0755 "$work/artifacts/$tool_name"

echo "==> sistema: $system_id (immagine $system_image, famiglia $system_family, init $system_init)"
echo "==> immagine di test"
# --force-rm: con il builder classico un passo fallito lascerebbe un container.
run timeout -k 10 900 docker build --force-rm -t "$test_image" \
    --build-arg BASE="$system_image" -f "$dockerfile" "$here/test"

echo "==> immagine SIPp ($sipp_image)"
run timeout -k 10 600 docker build --force-rm -t "$sipp_image" \
    --build-arg BASE="$DEBIAN_IMAGE" -f "$here/test/sipp/Dockerfile" "$here/test/sipp"

echo "==> rete Docker: $network"
run timeout -k 10 60 docker network create "$network" >/dev/null

# container_ip <nome>: l'indirizzo del container sulla rete del test.
container_ip() {
    timeout -k 5 30 docker inspect -f "{{(index .NetworkSettings.Networks \"$network\").IPAddress}}" "$1"
}
echo "==> container SIPp: $sipp_prov_name (provider), $sipp_tel_name (telefoni), $sipp_alt_name (secondo provider)"
# Non privilegiati; scenari e run.sh in sola lettura.
for sipp_name in "$sipp_prov_name" "$sipp_tel_name" "$sipp_alt_name"; do
    run timeout -k 10 120 docker run -d --name "$sipp_name" --network "$network" \
        -v "$here/test/sipp:/sipp:ro" --tmpfs /work "$sipp_image" >/dev/null
done
sipp_prov_ip=$(container_ip "$sipp_prov_name")
sipp_tel_ip=$(container_ip "$sipp_tel_name")
sipp_alt_ip=$(container_ip "$sipp_alt_name")
if ! [[ "$sipp_prov_ip" =~ ^[0-9.]+$ ]] || ! [[ "$sipp_tel_ip" =~ ^[0-9.]+$ ]] ||
    ! [[ "$sipp_alt_ip" =~ ^[0-9.]+$ ]]; then
    echo "indirizzi dei container SIPp non validi: '$sipp_prov_ip' '$sipp_tel_ip' '$sipp_alt_ip'" >&2
    exit 1
fi
echo "==> SIPp: provider $sipp_prov_ip, telefoni $sipp_tel_ip, secondo provider $sipp_alt_ip"

echo "==> container MongoDB ($mongo_image), con autenticazione: $mongo_name"
# Non privilegiato. Raggiungibile dagli altri container della rete con il
# nome "mongodb".
MONGO_INITDB_ROOT_USERNAME="$mongo_root_user" MONGO_INITDB_ROOT_PASSWORD="$mongo_root_password" \
    run timeout -k 10 300 docker run -d --name "$mongo_name" --network "$network" --network-alias mongodb \
    -e MONGO_INITDB_ROOT_USERNAME -e MONGO_INITDB_ROOT_PASSWORD "$mongo_image" >/dev/null

# Utente applicativo con il ruolo readWriteAnyDatabase su admin, creato con
# mongosh: è ciò che la guida prescrive. La connessione usa il nome del
# container e non 127.0.0.1: durante l'inizializzazione l'immagine avvia un
# mongod provvisorio che ascolta solo su 127.0.0.1 e poi lo ferma.
# shellcheck disable=SC2016 # JavaScript per mongosh: nessuna espansione di bash.
create_user_js='
const enc = encodeURIComponent;
const conn = new Mongo("mongodb://" + enc(process.env.ROOT_USER) + ":" + enc(process.env.ROOT_PASSWORD) + "@" + require("os").hostname() + ":27017/admin");
conn.getDB("admin").createUser({user: process.env.APP_USER, pwd: process.env.APP_PASSWORD, roles: [{role: "readWriteAnyDatabase", db: "admin"}]});
print("utente-applicativo-creato");
'
create_app_user() {
    ROOT_USER="$mongo_root_user" ROOT_PASSWORD="$mongo_root_password" \
        APP_USER="$mongo_app_user" APP_PASSWORD="$mongo_app_password" \
        timeout -k 5 60 docker exec -e ROOT_USER -e ROOT_PASSWORD -e APP_USER -e APP_PASSWORD \
        "$mongo_name" mongosh --quiet --nodb --eval "$create_user_js" 2>&1
}
created=""
deadline=$((SECONDS + 120))
while [ "$SECONDS" -lt "$deadline" ]; do
    created=$(create_app_user || true)
    case "$created" in
    *utente-applicativo-creato*) break ;;
    esac
    sleep 2
done
case "$created" in
*utente-applicativo-creato*)
    echo "==> MongoDB pronto ($(timeout -k 5 30 docker exec "$mongo_name" mongod --version 2>/dev/null | head -n 1 || true)), utente applicativo creato"
    ;;
*)
    echo "MongoDB non è pronto o l'utente applicativo non è stato creato entro 120 s" >&2
    timeout -k 5 30 docker logs "$mongo_name" 2>&1 | tail -n 30 >&2 || true
    exit 1
    ;;
esac

# Database degli script (sezione f5f del test nel container; Fase 5, pezzo
# 6, spec 2026-12-19-phase5-db-design.md §30.2, P10 e P11 del piano): quattro
# container di database sulla rete del test, accanto al MongoDB del
# centralino, avviati solo se la f5f gira (E2E_SECTIONS assente, "all" o con
# f5f nell'elenco) e rimossi a fine script con gli altri (remove_docker_objects):
# - PostgreSQL ($f5f_pg_image) con TLS su un certificato di una CA di prova
#   generata qui con openssl (CN e SAN f5f-pg); alias di rete f5f-pg e
#   f5f-pg-alias (il secondo non è nel certificato: caso 10 della f5f);
# - MariaDB ($f5f_my_image), alias f5f-my, senza TLS;
# - SQL Server 2022 (la stessa immagine del pool dei test), 2 GiB di memoria,
#   attesa dell'avvio fino a 120 s, alias f5f-ms, certificato autofirmato
#   dell'immagine (la f5f usa encrypt=false, ammesso verso gli interni);
# - un secondo MongoDB (l'immagine del centralino) con autenticazione, sulla
#   porta 27018: la 27017 della rete è quella del MongoDB del centralino, che
#   la lista della piattaforma non può comprendere; alias f5f-mo.
# L'utente f5f di ogni database ha la stessa password, il marcatore della
# sezione: il test la scrive nelle stringhe di connessione e la cerca in ciò
# che il servizio scrive. Le tabelle di prova (clienti, chiamate, eco) le
# crea questo script; eco ha già una riga con la password (caso 13). Le
# password non compaiono mai negli argomenti di un comando: passano a docker
# dall'ambiente (-e NOME senza valore) e i testi SQL vanno sullo stdin.
# La CA di prova va al test nel container in /relay/f5f/ca.crt (la installa
# nell'archivio di sistema). Un database che non parte non ferma lo script:
# F5F_READY resta 0 e la f5f fallisce al primo controllo (i casi di SQL
# Server falliscono, non si saltano).
f5f_pg_image=postgres:17
f5f_my_image=mariadb:11.4
f5f_ms_image=mcr.microsoft.com/mssql/server:2022-CU27-ubuntu-22.04
# Numeri dei clienti di prova: gli stessi chiamanti della f5f.
f5f_bad=0699887911
f5f_good=0699887912
f5f_wanted=0
case ",${E2E_SECTIONS:-all}," in
,all, | *,f5f,*) f5f_wanted=1 ;;
esac
f5f_ready=0
f5f_net=""
f5f_db_password="f5f-$(head -c 16 /dev/urandom | od -An -tx1 | tr -d ' \n')-Z7k8L9"
f5f_my_root_password=$(random_token 18)
f5f_ms_sa_password="Sa-$(random_token 18)-9x"
f5f_tls="$work/f5f-tls"
# Il MongoDB di prova si raggiunge col nome del container: durante
# l'inizializzazione l'immagine avvia un mongod provvisorio solo su 127.0.0.1.
# shellcheck disable=SC2016 # JavaScript per mongosh: nessuna espansione di bash.
f5f_mo_prelude='
const f5f = new Mongo("mongodb://f5f:" + encodeURIComponent(process.env.F5F_PW) + "@" + require("os").hostname() + ":27018/admin").getDB("f5f");
'
# f5f_exec <pg|my|ms|mo> [database di SQL Server]: esegue lo stdin (SQL, o
# JavaScript per mongosh con f5f, il database f5f) nel container del motore
# e stampa l'uscita. PostgreSQL per il socket locale (trust dell'immagine),
# MariaDB come root, SQL Server come sa, MongoDB come f5f.
f5f_exec() {
    case "$1" in
    pg) timeout -k 5 60 docker exec -i "$f5f_pg_name" psql -X -q -tA -v ON_ERROR_STOP=1 -U f5f -d f5f -f - ;;
    my)
        MYSQL_PWD="$f5f_my_root_password" timeout -k 5 60 docker exec -i -e MYSQL_PWD "$f5f_my_name" \
            mariadb -h 127.0.0.1 -uroot -N -B f5f
        ;;
    ms)
        SQLCMDPASSWORD="$f5f_ms_sa_password" timeout -k 5 60 docker exec -i -e SQLCMDPASSWORD "$f5f_ms_name" \
            /opt/mssql-tools18/bin/sqlcmd -C -b -l 5 -S 127.0.0.1 -U sa -d "${2:-f5f}" -h -1 -W -s '|' -i /dev/stdin
        ;;
    mo)
        F5F_PW="$f5f_db_password" timeout -k 5 60 docker exec -i -e F5F_PW "$f5f_mo_name" \
            mongosh --quiet --nodb --eval "$f5f_mo_prelude$(cat)"
        ;;
    *) return 2 ;;
    esac
}
# f5f_health <motore>: il server del motore accetta connessioni (quello
# definitivo, non quello provvisorio dell'inizializzazione dell'immagine).
f5f_health() {
    case "$1" in
    pg) timeout -k 5 20 docker exec "$f5f_pg_name" pg_isready -q -h 127.0.0.1 -U f5f >/dev/null 2>&1 ;;
    my) timeout -k 5 20 docker exec "$f5f_my_name" healthcheck.sh --connect --innodb_initialized >/dev/null 2>&1 ;;
    ms) printf 'SELECT 1\n' | f5f_exec ms master >/dev/null 2>&1 ;;
    mo) printf 'print(f5f.runCommand({ping: 1}).ok)\n' | f5f_exec mo 2>/dev/null | grep -qx 1 ;;
    esac
}
f5f_wait() {
    local deadline=$((SECONDS + $2))
    while [ "$SECONDS" -lt "$deadline" ]; do
        if f5f_health "$1"; then
            return 0
        fi
        sleep 2
    done
    echo "database di prova $1 non pronto entro $2 s" >&2
    return 1
}
f5f_make_tls() {
    mkdir -m 0755 "$f5f_tls" &&
        openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
            -keyout "$f5f_tls/ca.key" -out "$f5f_tls/ca.crt" -days 2 -subj "/CN=yggdrasil f5f CA" \
            -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" 2>/dev/null &&
        openssl req -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes \
            -keyout "$f5f_tls/server.key" -out "$f5f_tls/server.csr" -subj "/CN=f5f-pg" 2>/dev/null &&
        printf 'subjectAltName=DNS:f5f-pg\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' >"$f5f_tls/server.ext" &&
        openssl x509 -req -in "$f5f_tls/server.csr" -CA "$f5f_tls/ca.crt" -CAkey "$f5f_tls/ca.key" \
            -CAcreateserial -days 2 -extfile "$f5f_tls/server.ext" -out "$f5f_tls/server.crt" 2>/dev/null &&
        chmod 0644 "$f5f_tls"/* &&
        chmod 0600 "$f5f_tls/ca.key"
}
f5f_start() {
    # PostgreSQL rifiuta una chiave leggibile da altri o non sua: la copia
    # nel container diventa di postgres, 0600.
    POSTGRES_PASSWORD="$f5f_db_password" run timeout -k 10 600 docker run -d --name "$f5f_pg_name" \
        --network "$network" --network-alias f5f-pg --network-alias f5f-pg-alias --memory 512m \
        -v "$f5f_tls:/tls:ro" -e POSTGRES_USER=f5f -e POSTGRES_DB=f5f -e POSTGRES_PASSWORD \
        --entrypoint sh "$f5f_pg_image" -c \
        'cp /tls/server.key /tmp/server.key && chown postgres:postgres /tmp/server.key && chmod 600 /tmp/server.key && exec docker-entrypoint.sh postgres -c ssl=on -c ssl_cert_file=/tls/server.crt -c ssl_key_file=/tmp/server.key' \
        >/dev/null || return 1
    MARIADB_ROOT_PASSWORD="$f5f_my_root_password" MARIADB_PASSWORD="$f5f_db_password" \
        run timeout -k 10 600 docker run -d --name "$f5f_my_name" --network "$network" --network-alias f5f-my \
        --memory 768m -e MARIADB_ROOT_PASSWORD -e MARIADB_USER=f5f -e MARIADB_PASSWORD -e MARIADB_DATABASE=f5f \
        "$f5f_my_image" --innodb-buffer-pool-size=64M >/dev/null || return 1
    MSSQL_SA_PASSWORD="$f5f_ms_sa_password" run timeout -k 10 900 docker run -d --name "$f5f_ms_name" \
        --network "$network" --network-alias f5f-ms --memory 2560m \
        -e ACCEPT_EULA=Y -e MSSQL_SA_PASSWORD -e MSSQL_MEMORY_LIMIT_MB=2048 -e MSSQL_PID=Developer \
        "$f5f_ms_image" >/dev/null || return 1
    MONGO_INITDB_ROOT_USERNAME=f5f MONGO_INITDB_ROOT_PASSWORD="$f5f_db_password" \
        run timeout -k 10 300 docker run -d --name "$f5f_mo_name" --network "$network" --network-alias f5f-mo \
        -e MONGO_INITDB_ROOT_USERNAME -e MONGO_INITDB_ROOT_PASSWORD "$mongo_image" --port 27018 >/dev/null
}
# Tabelle di prova (P11): clienti (id, nome, telefono, scaduto), chiamate
# (cliente_id, ora), eco (testo) con la password; in MongoDB la collezione
# clienti e la collezione eco.
f5f_init() {
    printf '%s\n' \
        "CREATE TABLE clienti (id integer PRIMARY KEY, nome text NOT NULL, telefono text NOT NULL, scaduto boolean NOT NULL);" \
        "CREATE TABLE chiamate (cliente_id integer NOT NULL, ora timestamptz NOT NULL);" \
        "CREATE TABLE eco (testo text NOT NULL);" \
        "INSERT INTO clienti VALUES (1, 'Moroso Srl', '$f5f_bad', true), (2, 'Buono Spa', '$f5f_good', false);" \
        "INSERT INTO eco VALUES ('$f5f_db_password');" | f5f_exec pg >/dev/null || return 1
    printf '%s\n' \
        "CREATE TABLE clienti (id INT PRIMARY KEY, nome VARCHAR(100) NOT NULL, telefono VARCHAR(32) NOT NULL, scaduto BOOLEAN NOT NULL);" \
        "CREATE TABLE chiamate (cliente_id INT NOT NULL, ora DATETIME NOT NULL);" \
        "CREATE TABLE eco (testo VARCHAR(200) NOT NULL);" \
        "INSERT INTO clienti VALUES (1, 'Moroso Srl', '$f5f_bad', TRUE), (2, 'Buono Spa', '$f5f_good', FALSE);" \
        "INSERT INTO eco VALUES ('$f5f_db_password');" | f5f_exec my >/dev/null || return 1
    printf '%s\n' \
        "CREATE DATABASE f5f;" "GO" \
        "CREATE LOGIN f5f WITH PASSWORD = '$f5f_db_password', CHECK_POLICY = OFF;" "GO" \
        "USE f5f;" "GO" \
        "CREATE USER f5f FOR LOGIN f5f;" \
        "ALTER ROLE db_owner ADD MEMBER f5f;" \
        "CREATE TABLE clienti (id INT PRIMARY KEY, nome NVARCHAR(100) NOT NULL, telefono NVARCHAR(32) NOT NULL, scaduto BIT NOT NULL);" \
        "CREATE TABLE chiamate (cliente_id INT NOT NULL, ora DATETIME2 NOT NULL);" \
        "CREATE TABLE eco (testo NVARCHAR(200) NOT NULL);" \
        "INSERT INTO clienti VALUES (1, N'Moroso Srl', N'$f5f_bad', 1), (2, N'Buono Spa', N'$f5f_good', 0);" \
        "INSERT INTO eco VALUES (N'$f5f_db_password');" "GO" | f5f_exec ms master >/dev/null || return 1
    printf '%s\n' \
        "f5f.clienti.insertMany([{_id: 1, nome: \"Moroso Srl\", telefono: \"$f5f_bad\", scaduto: true}, {_id: 2, nome: \"Buono Spa\", telefono: \"$f5f_good\", scaduto: false}]);" \
        'f5f.eco.insertOne({testo: process.env.F5F_PW});' \
        'print("f5f-mongo-pronto");' | f5f_exec mo | grep -qx f5f-mongo-pronto
}
if [ "$f5f_wanted" = 1 ]; then
    echo "==> database della f5f: $f5f_pg_name, $f5f_my_name, $f5f_ms_name, $f5f_mo_name"
    f5f_net=$(timeout -k 5 30 docker network inspect -f '{{(index .IPAM.Config 0).Subnet}}' "$network" || true)
    if f5f_make_tls && mkdir -m 0755 "$work/relay/f5f" && cp "$f5f_tls/ca.crt" "$work/relay/f5f/ca.crt" &&
        f5f_start && f5f_wait pg 60 && f5f_wait my 120 && f5f_wait ms 120 && f5f_wait mo 120 && f5f_init &&
        [[ "$f5f_net" =~ ^[0-9.]+/[0-9]+$ ]]; then
        f5f_ready=1
        echo "==> database della f5f pronti (rete $f5f_net)"
    else
        echo "database della f5f non pronti: la sezione f5f fallirà" >&2
        for f5f_name in "$f5f_pg_name" "$f5f_my_name" "$f5f_ms_name" "$f5f_mo_name"; do
            timeout -k 5 30 docker logs "$f5f_name" 2>&1 | tail -n 15 >&2 || true
        done
    fi
fi

# Il test nel container non ha un client MongoDB (non esiste un pacchetto
# comune a tutte le distribuzioni). Quando gli serve il documento "asterisk"
# di yggdrasil_control.platform_config crea /relay/richiesta: questo ciclo
# lo legge con mongosh nel container di MongoDB, collegandosi con l'URI
# dell'utente applicativo (lo stesso dato a install.sh), e scrive la
# risposta in /relay/risposta: URL, versione, "utente:password" di ARI, una
# riga ciascuno. La directory è 0700 e sparisce con $work.
# shellcheck disable=SC2016 # JavaScript per mongosh: nessuna espansione di bash.
platform_config_js='
const conn = new Mongo(process.env.MONGODB_URI);
const d = conn.getDB("yggdrasil_control").platform_config.findOne({_id: "asterisk"});
if (d) { print(d.download_url); print(d.version); print(d.ari_username + ":" + d.ari_password); }
'
# Utente senza il modulo Stato, per la prova del 403 della dashboard (sezione
# 16b del test nel container, che crea /relay/crea-utente-senza-stato e legge
# /relay/esito-utente-senza-stato). Nel tenant "acme" creato dal wizard: il
# ruolo "senza-stato" ha le grant di tenant-admin tranne quella di Stato;
# l'utente "senzastato" ha solo quel ruolo e lo stesso hash di password di
# mrossi (quindi la stessa password, nota al test). Documenti con la forma di
# quelli scritti da yggdrasil (Role, User, RoleAssignment). L'esito stampa il
# numero di grant di Stato rimaste nel ruolo (deve essere 0).
# shellcheck disable=SC2016 # JavaScript per mongosh: nessuna espansione di bash.
no_stato_user_js='
const db = new Mongo(process.env.MONGODB_URI).getDB("tenant_acme");
const admin = db.users.findOne({username: "mrossi"});
const role = db.roles.findOne({_id: "tenant-admin"});
if (!admin || !role) { print("mrossi o tenant-admin mancanti"); quit(1); }
db.roles.insertOne({_id: "senza-stato", name: "Senza Stato", priority: role.priority,
    grants: role.grants.filter(g => g.module !== "Stato"), is_system: false});
const id = require("crypto").randomUUID();
db.users.insertOne({_id: id, display_name: "Senza Stato", username: "senzastato", email: null,
    password_hash: admin.password_hash, created_at: new Date()});
db.role_assignments.insertOne({_id: id, role_slugs: ["senza-stato"]});
const saved = db.roles.findOne({_id: "senza-stato"});
print("utente-senza-stato-creato grant-stato=" + saved.grants.filter(g => g.module === "Stato").length);
'
# Utente con il solo modulo Stato, per la prova del 403 delle pagine di
# gestione (sezione 16d del test nel container, che crea
# /relay/crea-utente-solo-stato e legge /relay/esito-utente-solo-stato). Nel
# tenant "acme": il ruolo "solo-stato" ha soltanto le grant di tenant-admin
# del modulo Stato (vede la dashboard, non interni, trunk, rotte, code né
# chiamate); l'utente "solostato" ha solo quel ruolo e lo stesso hash di
# password di mrossi. L'esito stampa i moduli rimasti nel ruolo (deve essere
# solo Stato).
# shellcheck disable=SC2016 # JavaScript per mongosh: nessuna espansione di bash.
solo_stato_user_js='
const db = new Mongo(process.env.MONGODB_URI).getDB("tenant_acme");
const admin = db.users.findOne({username: "mrossi"});
const role = db.roles.findOne({_id: "tenant-admin"});
if (!admin || !role) { print("mrossi o tenant-admin mancanti"); quit(1); }
db.roles.insertOne({_id: "solo-stato", name: "Solo Stato", priority: role.priority,
    grants: role.grants.filter(g => g.module === "Stato"), is_system: false});
const id = require("crypto").randomUUID();
db.users.insertOne({_id: id, display_name: "Solo Stato", username: "solostato", email: null,
    password_hash: admin.password_hash, created_at: new Date()});
db.role_assignments.insertOne({_id: id, role_slugs: ["solo-stato"]});
const saved = db.roles.findOne({_id: "solo-stato"});
print("utente-solo-stato-creato moduli=" + [...new Set(saved.grants.map(g => g.module))].join(","));
'
# Utente che vede i numeri completi del registro chiamate (sezione 16f del
# test nel container, che crea /relay/crea-utente-registro e legge
# /relay/esito-utente-registro). Nel tenant "acme": il ruolo
# "registro-completo" ha soltanto Cdr: Lettura e PersonalData: Lettura
# (nessun ruolo del seed li ha insieme); l'utente "registro" ha solo quel
# ruolo e lo stesso hash di password di mrossi. L'esito stampa le grant del
# ruolo salvato.
# shellcheck disable=SC2016 # JavaScript per mongosh: nessuna espansione di bash.
cdr_user_js='
const db = new Mongo(process.env.MONGODB_URI).getDB("tenant_acme");
const admin = db.users.findOne({username: "mrossi"});
const role = db.roles.findOne({_id: "tenant-admin"});
if (!admin || !role) { print("mrossi o tenant-admin mancanti"); quit(1); }
db.roles.insertOne({_id: "registro-completo", name: "Registro completo", priority: role.priority,
    grants: [{module: "Cdr", level: "Lettura"}, {module: "PersonalData", level: "Lettura"}],
    is_system: false});
const id = require("crypto").randomUUID();
db.users.insertOne({_id: id, display_name: "Registro", username: "registro", email: null,
    password_hash: admin.password_hash, created_at: new Date()});
db.role_assignments.insertOne({_id: id, role_slugs: ["registro-completo"]});
const saved = db.roles.findOne({_id: "registro-completo"});
print("utente-registro-creato grant=" + saved.grants.map(g => g.module + ":" + g.level).join(","));
'
# Tenant "beta" per la prova di isolamento delle chiamate (sezione 16c del
# test nel container, che crea /relay/crea-tenant-beta e legge
# /relay/esito-tenant-beta): il documento del tenant, attivo, e nel suo
# database l'utente "mrossi" con lo stesso hash di password di mrossi di acme
# e il ruolo tenant-admin. Ruoli e collezioni della telefonia li crea
# yggdrasil al riavvio successivo (migrate_tenants), come per ogni tenant.
# shellcheck disable=SC2016 # JavaScript per mongosh: nessuna espansione di bash.
beta_tenant_js='
const conn = new Mongo(process.env.MONGODB_URI);
const admin = conn.getDB("tenant_acme").users.findOne({username: "mrossi"});
if (!admin) { print("mrossi mancante"); quit(1); }
conn.getDB("yggdrasil_control").tenants.insertOne({_id: "beta", display_name: "Beta",
    status: "active", created_at: new Date()});
const db = conn.getDB("tenant_beta");
const id = require("crypto").randomUUID();
db.users.insertOne({_id: id, display_name: "Admin Beta", username: "mrossi", email: null,
    password_hash: admin.password_hash, created_at: new Date()});
db.role_assignments.insertOne({_id: id, role_slugs: ["tenant-admin"]});
print("tenant-beta-creato");
'
# Registrazioni (sezione 16l del test nel container, che scrive
# /relay/rec-richiesta, un'operazione e un argomento su due righe, e legge
# /relay/rec-esito). Operazioni:
# - utenti: in "acme" il ruolo "solo-registrazioni" (CallRecordings:
#   Lettura) con l'utente "ascolto", e l'utente "privacy" con il ruolo
#   privacy-admin del seed; in "beta" un altro utente "privacy" con
#   privacy-admin. Stesso hash di password di mrossi;
# - audit: le voci di audit_log di acme sulle registrazioni e
#   sull'esportazione, una per riga: azione, oggetto, nome dell'utente;
# - invecchia <id>: la registrazione di acme finisce 3 giorni fa;
# - impronta, indici, elimina (sezione 16n, backup): impronta e indici di un
#   database e cancellazione di tutte le sue collezioni;
# - sicurezza (sezione 16m): i documenti di yggdrasil_control.security_bans
#   e platform_audit, uno per riga, preceduti da "ban " o "audit ".
# - telefoni-ruoli (sezione 16o): in "acme" il ruolo "solo-telefoni-lettura"
#   (Phones: Lettura) con l'utente "tecnico", e il ruolo "senza-telefoni" (le
#   grant di tenant-admin tranne Phones) con l'utente "senza-telefoni". Stesso
#   hash di password di mrossi;
# - stato-tenant <slug>:<active|suspended> (16o): cambia lo stato del tenant
#   in yggdrasil_control.tenants;
# - prov-registri (16o): le voci di audit_log di acme e di platform_audit,
#   una per riga, precedute da "acme " o "piattaforma ".
# - ruolo-interni-lettura (16r): in "acme" il ruolo "solo-interni-lettura"
#   (Extensions: Lettura) con l'utente "lettore-interni", con lo stesso hash
#   di password di mrossi;
# - rubrica-ruoli (sezione 16t): in "acme" il ruolo "solo-rubrica-elenco"
#   (Contacts: Elenco) con l'utente "rubrica-elenco", il ruolo "senza-rubrica"
#   (le grant di tenant-admin tranne Contacts) con l'utente "senza-rubrica" e il
#   ruolo "registro-rubrica" (Cdr, PersonalData e Contacts: Lettura) con l'utente
#   "rubrica-registro". Stesso hash di password di mrossi;
# - rubrica-seed (16t): le grant di Contacts dei ruoli tenant-admin e
#   privacy-admin, le versioni di migrazione di ogni proprietario e gli indici
#   della collezione contacts di acme.
# - personali-utenti (sezione 16u): in "acme" gli utenti "pc178" e "pc179"
#   senza ruoli e il ruolo "registro-personali" (Cdr, PersonalData,
#   ActiveCalls e Contacts: Lettura: senza Contacts il registro non mostra
#   l'id del contatto) con l'utente "pc16u-registro"; stampa gli id dei
#   due utenti. Stesso hash di password di mrossi;
# - personali-seed (16u): versioni di migrazione di ogni proprietario e
#   indici di personal_contacts ed extensions di acme;
# - personali-togli <username> (16u): toglie l'utente da users (e la sua
#   assegnazione dei ruoli), come una rimozione fatta da MongoDB;
# - personali-stato <id> (16u): contatti personali, personal_settings e
#   interni legati dell'utente con quell'id;
# - personali-pulizia [id,…] (16u): toglie gli utenti della 16u, il ruolo,
#   i loro contatti personali, le scelte e i legami (anche degli id passati).
# - directory-utenti (sezione 16v): in "acme" l'utente "pd161" senza ruoli e il
#   ruolo "dv16v-lettura" (Phones: Lettura) con l'utente "dv16v-tecnico"; stampa
#   l'id di pd161. Stesso hash di password di mrossi;
# - directory-pulizia (16v): toglie gli utenti della 16v, il ruolo, i
#   contatti personali, le scelte e i legami di pd161 e il documento
#   provisioning/_id "directory" (impostazioni della directory per i telefoni).
# - cifratura-forza <numero>:<valore> (16r): scrive `encryption` di un interno
#   di acme direttamente in MongoDB, come una modifica fuori dal prodotto
#   (la REST rifiuta «obbligatoria» a TLS spento): serve allo stato
#   incoerente da cui la generazione chiude l'interno (spec §9.4).
# - f4a-stato <id> (sezione f4a, utenti e ruoli): utente, assegnazione dei
#   ruoli, sessioni, contatti personali, scelte e interni legati dell'utente
#   di acme con quell'id, su una riga;
# - f4a-audit (f4a): le voci di audit_log di acme sugli utenti e sui ruoli
#   (azione, oggetto, attore) e quelle tenant_user.* di platform_audit
#   (azione, oggetto), una per riga, precedute da "acme " o "piattaforma ",
#   poi le stesse voci intere in EJSON precedute da "voce ".
# - f4b-registri (sezione f4b, applicazioni e token): le voci di audit_log
#   di acme con un'azione application.* o con un attore applicazione:<id>
#   (azione, oggetto, attore), una per riga e precedute da "acme ", poi le
#   stesse voci intere in EJSON precedute da "voce ", poi i documenti di
#   app_tokens di acme in EJSON preceduti da "token ".
# - f4f-audit (sezione f4f, presenza e non disturbare): le voci di audit_log
#   di acme con un'azione presence.* (azione, oggetto, attore), una per riga
#   e precedute da "acme ".
# - f4g-audit (sezione f4g, configurazione del tenant nella v1): le voci di
#   audit_log di acme con un'azione della configurazione (extension.*,
#   hot_desk.*, trunk.*, outbound_route.*, inbound_route.*,
#   class_of_service.*, schedule.*, settings.*: azione, oggetto, attore), una
#   per riga e precedute da "acme ", poi le stesse voci intere in EJSON
#   precedute da "voce " (la sezione vi cerca i segreti, senza stamparle).
# - f4h-ruolo (sezione f4h, applicazioni di chiamata e code nella v1): in
#   "acme" il ruolo "f4h-privacy" (le grant di tenant-admin con CallRecordings:
#   Scrittura e PersonalData: Lettura) e l'utente "f4h-admin" con quel ruolo e
#   lo stesso hash di password di mrossi (rifatti da capo se esistono già);
#   stampa "f4h-ruolo-creato <id utente>". f4h-ruolo-via li toglie.
# - f4h-audit (f4h): le voci di audit_log di acme della configurazione di
#   audio, IVR, ring group, paging, parcheggio, conferenze, caselle vocali,
#   code e registrazioni (sound.*, ivr.*, ring_group.*, page_group.*,
#   parking_lot.*, conference_room.*, voicemail_box.*, voicemail.*, queue.*,
#   recording.*, settings.recordings, inbound_route.*), una per riga e
#   precedute da "acme " (azione, oggetto, attore), poi le stesse voci intere
#   in EJSON precedute da "voce " (la sezione vi cerca i segreti, senza
#   stamparli).
# - f5b-dump (f5b, attuatori): le collezioni actuators e flow_runs e l audit di
#   acme, un documento EJSON per riga ("attuatore ", "esecuzione ", "voce "),
#   dopo una riga di conteggi;
# - f5c-dump (f5c, instradamenti dinamici): le collezioni dynamic_routes e
#   flow_runs e l audit di acme, un documento EJSON per riga ("instradamento ",
#   "esecuzione ", "voce "), dopo una riga di conteggi;
# - f5d-dump (f5d, script isolati): le collezioni scripts e flow_runs e l audit
#   di acme, un documento EJSON per riga ("script ", "esecuzione ", "voce "),
#   dopo una riga di conteggi;
# - f5d-exec-pulizia <tenant> [prefisso] (f5d e f5e, programmi approvati):
#   toglie da yggdrasil_control le approvazioni script_exec_approvals del
#   tenant (nessuna rotta le cancella), con il prefisso solo quelle degli
#   script il cui nome comincia così (f5e), e scrive "rimaste=<quante dello
#   stesso insieme>";
# - fm-copia <numero> (16i): la copia dello stato «attivo» del follow-me
#   (follow_me.active_copy) dell'interno di acme, "copia=true" o
#   "copia=false" ("copia=assente" senza follow-me): la v1 dà lo stato di
#   AstDB, la sezione verifica che la copia lo segua.
# shellcheck disable=SC2016 # JavaScript per mongosh: nessuna espansione di bash.
recordings_js='
const conn = new Mongo(process.env.MONGODB_URI);
const op = process.env.REC_OP || "", arg = process.env.REC_ARG || "";
const acme = conn.getDB("tenant_acme"), beta = conn.getDB("tenant_beta");
if (op === "utenti") {
    const admin = acme.users.findOne({username: "mrossi"});
    const role = acme.roles.findOne({_id: "tenant-admin"});
    if (!admin || !role || !acme.roles.findOne({_id: "privacy-admin"}) || !beta.roles.findOne({_id: "privacy-admin"})) {
        print("mrossi, tenant-admin o privacy-admin mancanti"); quit(1);
    }
    acme.roles.insertOne({_id: "solo-registrazioni", name: "Solo registrazioni", priority: role.priority,
        grants: [{module: "CallRecordings", level: "Lettura"}], is_system: false});
    for (const [db, username, slug] of [[acme, "privacy", "privacy-admin"], [acme, "ascolto", "solo-registrazioni"],
                                        [beta, "privacy", "privacy-admin"]]) {
        const id = require("crypto").randomUUID();
        db.users.insertOne({_id: id, display_name: username, username: username, email: null,
            password_hash: admin.password_hash, created_at: new Date()});
        db.role_assignments.insertOne({_id: id, role_slugs: [slug]});
    }
    print("utenti-registrazioni-creati");
} else if (op === "audit") {
    acme.audit_log.find({action: {$in: ["recording.listen", "recording.download", "recording.delete", "cdr.export"]}})
        .sort({at: 1, _id: 1}).forEach(e => {
            const u = acme.users.findOne({_id: e.user});
            print(e.action + " " + e.subject + " " + (u ? u.username : "?"));
        });
} else if (op === "invecchia") {
    const ended = new Date(Date.now() - 3 * 86400000);
    const r = acme.recordings.updateOne({_id: arg},
        {$set: {ended_at: ended, started_at: new Date(ended.getTime() - 60000)}});
    print("invecchiate=" + r.modifiedCount);
} else if (op === "sicurezza") {
    const control = conn.getDB("yggdrasil_control");
    control.security_bans.find().sort({start: 1}).forEach(d => print("ban " + EJSON.stringify(d)));
    control.platform_audit.find().sort({at: 1}).forEach(d => print("audit " + EJSON.stringify(d)));
} else if (op === "telefoni-ruoli") {
    const admin = acme.users.findOne({username: "mrossi"});
    const role = acme.roles.findOne({_id: "tenant-admin"});
    if (!admin || !role || !role.grants.some(g => g.module === "Phones")) {
        print("mrossi o tenant-admin (con Phones) mancanti"); quit(1);
    }
    acme.roles.insertOne({_id: "solo-telefoni-lettura", name: "Solo telefoni in lettura", priority: role.priority,
        grants: [{module: "Phones", level: "Lettura"}], is_system: false});
    acme.roles.insertOne({_id: "senza-telefoni", name: "Senza telefoni", priority: role.priority,
        grants: role.grants.filter(g => g.module !== "Phones"), is_system: false});
    for (const [username, slug] of [["tecnico", "solo-telefoni-lettura"], ["senza-telefoni", "senza-telefoni"]]) {
        const id = require("crypto").randomUUID();
        acme.users.insertOne({_id: id, display_name: username, username: username, email: null,
            password_hash: admin.password_hash, created_at: new Date()});
        acme.role_assignments.insertOne({_id: id, role_slugs: [slug]});
    }
    print("ruoli-telefoni-creati senza-telefoni-phones=" +
        acme.roles.findOne({_id: "senza-telefoni"}).grants.filter(g => g.module === "Phones").length);
} else if (op === "stato-tenant") {
    const [slug, status] = arg.split(":");
    if (!["active", "suspended"].includes(status)) { print("stato non valido"); quit(1); }
    const r = conn.getDB("yggdrasil_control").tenants.updateOne({_id: slug}, {$set: {status: status}});
    print("tenant " + slug + " " + status + " trovati=" + r.matchedCount);
} else if (op === "prov-registri") {
    acme.audit_log.find().sort({at: 1, _id: 1}).forEach(d => print("acme " + EJSON.stringify(d)));
    conn.getDB("yggdrasil_control").platform_audit.find().sort({at: 1})
        .forEach(d => print("piattaforma " + EJSON.stringify(d)));
} else if (op === "ruolo-interni-lettura") {
    const admin = acme.users.findOne({username: "mrossi"});
    const role = acme.roles.findOne({_id: "tenant-admin"});
    if (!admin || !role) { print("mrossi o tenant-admin mancanti"); quit(1); }
    acme.roles.insertOne({_id: "solo-interni-lettura", name: "Solo interni in lettura", priority: role.priority,
        grants: [{module: "Extensions", level: "Lettura"}], is_system: false});
    const id = require("crypto").randomUUID();
    acme.users.insertOne({_id: id, display_name: "lettore-interni", username: "lettore-interni", email: null,
        password_hash: admin.password_hash, created_at: new Date()});
    acme.role_assignments.insertOne({_id: id, role_slugs: ["solo-interni-lettura"]});
    print("ruolo-interni-lettura-creato");
} else if (op === "rubrica-ruoli") {
    const admin = acme.users.findOne({username: "mrossi"});
    const role = acme.roles.findOne({_id: "tenant-admin"});
    if (!admin || !role || !role.grants.some(g => g.module === "Contacts")) {
        print("mrossi o tenant-admin (con Contacts) mancanti"); quit(1);
    }
    acme.roles.insertOne({_id: "solo-rubrica-elenco", name: "Solo rubrica (elenco)", priority: role.priority,
        grants: [{module: "Contacts", level: "Elenco"}], is_system: false});
    acme.roles.insertOne({_id: "senza-rubrica", name: "Senza rubrica", priority: role.priority,
        grants: role.grants.filter(g => g.module !== "Contacts"), is_system: false});
    acme.roles.insertOne({_id: "registro-rubrica", name: "Registro e rubrica", priority: role.priority,
        grants: [{module: "Cdr", level: "Lettura"}, {module: "PersonalData", level: "Lettura"},
                 {module: "Contacts", level: "Lettura"}], is_system: false});
    for (const [username, slug] of [["rubrica-elenco", "solo-rubrica-elenco"], ["senza-rubrica", "senza-rubrica"],
                                    ["rubrica-registro", "registro-rubrica"]]) {
        const id = require("crypto").randomUUID();
        acme.users.insertOne({_id: id, display_name: username, username: username, email: null,
            password_hash: admin.password_hash, created_at: new Date()});
        acme.role_assignments.insertOne({_id: id, role_slugs: [slug]});
    }
    print("ruoli-rubrica-creati senza-rubrica-contacts=" +
        acme.roles.findOne({_id: "senza-rubrica"}).grants.filter(g => g.module === "Contacts").length);
} else if (op === "rubrica-seed") {
  try {
    for (const slug of ["tenant-admin", "privacy-admin"]) {
        const r = acme.roles.findOne({_id: slug});
        print("grant " + slug + " " + (r ? r.grants.filter(g => g.module === "Contacts")
            .map(g => g.module + ":" + g.level).join(",") : "ruolo-mancante"));
    }
    const byOwner = {};
    acme.getCollection("_schema_migrations").find().forEach(m => { (byOwner[m.owner] = byOwner[m.owner] || []).push(Number(m.version)); });
    for (const o of Object.keys(byOwner).sort()) {
        print("migrazioni " + o + " " + byOwner[o].sort((a, b) => a - b).join(","));
    }
    try {
        print("indici-contacts " + acme.contacts.getIndexes().map(i => EJSON.stringify(i.key)).sort().join(" "));
    } catch (e) { print("indici-contacts errore " + e.message); }
  } catch (e) { print("errore-seed " + e.message); }
} else if (op === "personali-utenti") {
    const admin = acme.users.findOne({username: "mrossi"});
    const role = acme.roles.findOne({_id: "tenant-admin"});
    if (!admin || !role) { print("mrossi o tenant-admin mancanti"); quit(1); }
    acme.roles.insertOne({_id: "registro-personali", name: "Registro (contatti personali)", priority: role.priority,
        grants: [{module: "Cdr", level: "Lettura"}, {module: "PersonalData", level: "Lettura"},
                 {module: "ActiveCalls", level: "Lettura"},
                 {module: "Contacts", level: "Lettura"}], is_system: false});
    const ids = {};
    for (const [username, display, slugs] of [["pc178", "Paola Conti", []], ["pc179", "Piero Costa", []],
                                              ["pc16u-registro", "pc16u-registro", ["registro-personali"]]]) {
        const id = require("crypto").randomUUID();
        acme.users.insertOne({_id: id, display_name: display, username: username, email: null,
            password_hash: admin.password_hash, created_at: new Date()});
        acme.role_assignments.insertOne({_id: id, role_slugs: slugs});
        ids[username] = id;
    }
    print("personali-utenti-creati pc178=" + ids.pc178 + " pc179=" + ids.pc179);
} else if (op === "personali-seed") {
  try {
    const byOwner = {};
    acme.getCollection("_schema_migrations").find().forEach(m => { (byOwner[m.owner] = byOwner[m.owner] || []).push(Number(m.version)); });
    for (const o of Object.keys(byOwner).sort()) {
        print("migrazioni " + o + " " + byOwner[o].sort((a, b) => a - b).join(","));
    }
    for (const n of ["personal_contacts", "extensions"]) {
        try {
            acme.getCollection(n).getIndexes().forEach(i => print("indice " + n + " " + EJSON.stringify(i.key) +
                " unique=" + (i.unique === true) + " partial=" + EJSON.stringify(i.partialFilterExpression || null)));
        } catch (e) { print("indici " + n + " errore " + e.message); }
    }
  } catch (e) { print("errore-seed " + e.message); }
} else if (op === "personali-togli") {
    const u = acme.users.findOne({username: arg});
    if (!u) { print("utente " + arg + " mancante"); quit(1); }
    const r = acme.users.deleteOne({_id: u._id});
    acme.role_assignments.deleteOne({_id: u._id});
    print("tolto " + arg + " utenti=" + r.deletedCount);
} else if (op === "personali-stato") {
    const interni = acme.extensions.find({user_id: arg}).toArray().map(e => e._id);
    print("contatti=" + acme.personal_contacts.countDocuments({owner: arg}) +
        " impostazioni=" + acme.personal_settings.countDocuments({_id: arg}) +
        " interni=" + (interni.length ? interni.join(",") : "-"));
} else if (op === "personali-pulizia") {
    const names = ["pc178", "pc179", "pc16u-registro"];
    const ids = acme.users.find({username: {$in: names}}).toArray().map(u => u._id).concat(arg ? arg.split(",") : []);
    const c = acme.personal_contacts.deleteMany({owner: {$in: ids}});
    const s = acme.personal_settings.deleteMany({_id: {$in: ids}});
    const l = acme.extensions.updateMany({user_id: {$in: ids}}, {$unset: {user_id: ""}});
    acme.role_assignments.deleteMany({_id: {$in: ids}});
    const u = acme.users.deleteMany({username: {$in: names}});
    acme.roles.deleteOne({_id: "registro-personali"});
    print("pulizia-personali utenti=" + u.deletedCount + " contatti=" + c.deletedCount +
        " impostazioni=" + s.deletedCount + " legami=" + l.modifiedCount);
} else if (op === "directory-utenti") {
    const admin = acme.users.findOne({username: "mrossi"});
    const role = acme.roles.findOne({_id: "tenant-admin"});
    if (!admin || !role) { print("mrossi o tenant-admin mancanti"); quit(1); }
    acme.roles.insertOne({_id: "dv16v-lettura", name: "Telefoni in lettura (16v)", priority: role.priority,
        grants: [{module: "Phones", level: "Lettura"}], is_system: false});
    const ids = {};
    for (const [username, display, slugs] of [["pd161", "Paola Diretti", []],
                                              ["dv16v-tecnico", "dv16v-tecnico", ["dv16v-lettura"]]]) {
        const id = require("crypto").randomUUID();
        acme.users.insertOne({_id: id, display_name: display, username: username, email: null,
            password_hash: admin.password_hash, created_at: new Date()});
        acme.role_assignments.insertOne({_id: id, role_slugs: slugs});
        ids[username] = id;
    }
    print("directory-utenti-creati pd161=" + ids.pd161);
} else if (op === "directory-pulizia") {
    const names = ["pd161", "dv16v-tecnico"];
    const ids = acme.users.find({username: {$in: names}}).toArray().map(u => u._id);
    const c = acme.personal_contacts.deleteMany({owner: {$in: ids}});
    const s = acme.personal_settings.deleteMany({_id: {$in: ids}});
    const l = acme.extensions.updateMany({user_id: {$in: ids}}, {$unset: {user_id: ""}});
    acme.role_assignments.deleteMany({_id: {$in: ids}});
    const u = acme.users.deleteMany({username: {$in: names}});
    acme.roles.deleteOne({_id: "dv16v-lettura"});
    const d = acme.provisioning.deleteOne({_id: "directory"});
    print("pulizia-directory utenti=" + u.deletedCount + " contatti=" + c.deletedCount +
        " impostazioni=" + s.deletedCount + " legami=" + l.modifiedCount + " rubrica=" + d.deletedCount);
} else if (op === "cifratura-forza") {
    const [number, value] = arg.split(":");
    if (!["nessuna", "preferita", "obbligatoria"].includes(value)) { print("valore non valido"); quit(1); }
    const r = acme.extensions.updateOne({_id: number}, {$set: {encryption: value}});
    print("interno " + number + " " + value + " trovati=" + r.matchedCount);
} else if (op === "f4a-stato") {
    const interni = acme.extensions.find({user_id: arg}).toArray().map(e => e._id);
    print("utenti=" + acme.users.countDocuments({_id: arg}) +
        " ruoli=" + acme.role_assignments.countDocuments({_id: arg}) +
        " sessioni=" + acme.sessions.countDocuments({subject_id: arg}) +
        " contatti=" + acme.personal_contacts.countDocuments({owner: arg}) +
        " impostazioni=" + acme.personal_settings.countDocuments({_id: arg}) +
        " interni=" + (interni.length ? interni.join(",") : "-"));
} else if (op === "f4a-audit") {
    const control = conn.getDB("yggdrasil_control");
    const tenantEntries = acme.audit_log.find({action: /^(user|role)\./}).sort({at: 1, _id: 1}).toArray();
    const platformEntries = control.platform_audit.find({action: /^tenant_user\./}).sort({at: 1, _id: 1}).toArray();
    tenantEntries.forEach(e => print("acme " + e.action + " " + e.subject + " " + e.user));
    platformEntries.forEach(e => print("piattaforma " + e.action + " " + e.subject));
    tenantEntries.concat(platformEntries).forEach(e => print("voce " + EJSON.stringify(e)));
} else if (op === "f4b-registri") {
    const entries = acme.audit_log.find({$or: [{action: /^application\./}, {user: /^applicazione:/}]})
        .sort({at: 1, _id: 1}).toArray();
    entries.forEach(e => print("acme " + e.action + " " + e.subject + " " + e.user));
    entries.forEach(e => print("voce " + EJSON.stringify(e)));
    acme.app_tokens.find().sort({_id: 1}).forEach(d => print("token " + EJSON.stringify(d)));
} else if (op === "f4f-audit") {
    acme.audit_log.find({action: /^presence\./}).sort({at: 1, _id: 1})
        .forEach(e => print("acme " + e.action + " " + e.subject + " " + e.user));
} else if (op === "f4g-audit") {
    const entries = acme.audit_log
        .find({action: /^(extension|hot_desk|trunk|outbound_route|inbound_route|class_of_service|schedule|settings)\./})
        .sort({at: 1, _id: 1}).toArray();
    entries.forEach(e => print("acme " + e.action + " " + e.subject + " " + e.user));
    entries.forEach(e => print("voce " + EJSON.stringify(e)));
} else if (op === "f4h-ruolo") {
    const admin = acme.users.findOne({username: "mrossi"});
    const role = acme.roles.findOne({_id: "tenant-admin"});
    if (!admin || !role) { print("mrossi o tenant-admin mancanti"); quit(1); }
    const old = acme.users.findOne({username: "f4h-admin"});
    if (old) { acme.users.deleteOne({_id: old._id}); acme.role_assignments.deleteOne({_id: old._id}); }
    acme.roles.deleteOne({_id: "f4h-privacy"});
    const levels = {CallRecordings: "Scrittura", PersonalData: "Lettura"};
    const grants = role.grants.filter(g => !(g.module in levels))
        .concat(Object.entries(levels).map(([module, level]) => ({module: module, level: level})));
    acme.roles.insertOne({_id: "f4h-privacy", name: "F4h privacy", priority: role.priority, grants: grants, is_system: false});
    const id = require("crypto").randomUUID();
    acme.users.insertOne({_id: id, display_name: "F4h admin", username: "f4h-admin", email: null,
        password_hash: admin.password_hash, created_at: new Date()});
    acme.role_assignments.insertOne({_id: id, role_slugs: ["f4h-privacy"]});
    print("f4h-ruolo-creato " + id);
} else if (op === "f4h-ruolo-via") {
    const old = acme.users.findOne({username: "f4h-admin"});
    if (old) { acme.users.deleteOne({_id: old._id}); acme.role_assignments.deleteOne({_id: old._id}); }
    acme.roles.deleteOne({_id: "f4h-privacy"});
    print("f4h-ruolo-tolto");
} else if (op === "f4h-audit") {
    const entries = acme.audit_log
        .find({action: /^(sound|ivr|ring_group|page_group|parking_lot|conference_room|voicemail_box|voicemail|queue|recording|inbound_route)\.|^settings\.recordings$/})
        .sort({at: 1, _id: 1}).toArray();
    entries.forEach(e => print("acme " + e.action + " " + e.subject + " " + e.user));
    entries.forEach(e => print("voce " + EJSON.stringify(e)));
} else if (op === "fm-copia") {
    const e = acme.extensions.findOne({_id: arg});
    print("copia=" + (e && e.follow_me ? String(e.follow_me.active_copy) : "assente"));
} else if (op === "impronta") {
    // Backup (sezione 16n). Argomento: "db" oppure "db:coll1,coll2". Una riga
    // per collezione con numero di documenti e SHA-256 dei documenti in
    // ordine di _id; le sessioni sono escluse (scadono da sole).
    const [dbName, only] = arg.split(":");
    const d = conn.getDB(dbName);
    const wanted = only ? only.split(",") : null;
    const names = d.getCollectionNames()
        .filter(n => !n.startsWith("system.") && !/session/.test(n) && (!wanted || wanted.includes(n))).sort();
    print("collezioni=" + names.length);
    for (const n of names) {
        const h = require("crypto").createHash("sha256");
        d.getCollection(n).find().sort({_id: 1}).forEach(x => h.update(EJSON.stringify(x)));
        print(n + " " + d.getCollection(n).countDocuments({}) + " " + h.digest("hex"));
    }
} else if (op === "indici") {
    // Backup (16n): gli indici di ogni collezione del database <arg>.
    const d = conn.getDB(arg);
    print("indici-di=" + arg);
    d.getCollectionNames().filter(n => !n.startsWith("system.")).sort().forEach(n =>
        d.getCollection(n).getIndexes().map(i => n + " " + i.name + " " + EJSON.stringify(i.key) +
            " unique=" + (i.unique === true) + " ttl=" + (i.expireAfterSeconds !== undefined)).sort()
            .forEach(l => print(l)));
} else if (op === "f5a-dump") {
    // Portafoglio credenziali (f5a): quello che un mongoexport di
    // vault_secrets e dell audit di acme mostrerebbe, una riga EJSON per
    // documento (il test cerca il marcatore del valore).
    const secrets = acme.vault_secrets.find().sort({_id: 1}).toArray();
    const audit = acme.audit_log.find().sort({at: 1, _id: 1}).toArray();
    print("segreti=" + secrets.length + " audit=" + audit.length +
        " audit-vault=" + audit.filter(e => /^vault\./.test(e.action)).length);
    secrets.forEach(e => print("segreto " + EJSON.stringify(e)));
    audit.forEach(e => print("voce " + EJSON.stringify(e)));
} else if (op === "f5b-dump") {
    // Attuatori (f5b): quello che un mongoexport di actuators e di flow_runs
    // di acme e l audit di acme mostrerebbero, una riga EJSON per documento
    // (il test cerca il marcatore del segreto e i numeri in chiaro).
    const attuatori = acme.actuators.find().sort({_id: 1}).toArray();
    const esecuzioni = acme.flow_runs.find().sort({_id: 1}).toArray();
    const audit = acme.audit_log.find().sort({at: 1, _id: 1}).toArray();
    print("attuatori=" + attuatori.length + " esecuzioni=" + esecuzioni.length + " audit=" + audit.length +
        " audit-attuatori=" + audit.filter(e => /^actuator\./.test(e.action)).length);
    attuatori.forEach(e => print("attuatore " + EJSON.stringify(e)));
    esecuzioni.forEach(e => print("esecuzione " + EJSON.stringify(e)));
    audit.forEach(e => print("voce " + EJSON.stringify(e)));
} else if (op === "f5c-dump") {
    // Instradamenti dinamici (f5c): quello che un mongoexport di
    // dynamic_routes e di flow_runs di acme e l audit di acme mostrerebbero,
    // una riga EJSON per documento (il test cerca il marcatore del segreto).
    const instradamenti = acme.dynamic_routes.find().sort({_id: 1}).toArray();
    const esecuzioni = acme.flow_runs.find({"flow.kind": "dynamic_route"}).sort({_id: 1}).toArray();
    const audit = acme.audit_log.find().sort({at: 1, _id: 1}).toArray();
    print("instradamenti=" + instradamenti.length + " esecuzioni=" + esecuzioni.length + " audit=" + audit.length +
        " audit-instradamenti=" + audit.filter(e => /^dynamic_route\./.test(e.action)).length);
    instradamenti.forEach(e => print("instradamento " + EJSON.stringify(e)));
    esecuzioni.forEach(e => print("esecuzione " + EJSON.stringify(e)));
    audit.forEach(e => print("voce " + EJSON.stringify(e)));
} else if (op === "f5d-dump") {
    // Script isolati (f5d): quello che un mongoexport di scripts e di
    // flow_runs di acme e l audit di acme mostrerebbero, una riga EJSON per
    // documento (il test cerca il marcatore del segreto).
    const script = acme.scripts.find().sort({_id: 1}).toArray();
    const esecuzioni = acme.flow_runs.find().sort({_id: 1}).toArray();
    const audit = acme.audit_log.find().sort({at: 1, _id: 1}).toArray();
    print("script=" + script.length + " esecuzioni=" + esecuzioni.length + " audit=" + audit.length +
        " audit-script=" + audit.filter(e => /^script\./.test(e.action)).length);
    script.forEach(e => print("script " + EJSON.stringify(e)));
    esecuzioni.forEach(e => print("esecuzione " + EJSON.stringify(e)));
    audit.forEach(e => print("voce " + EJSON.stringify(e)));
} else if (op === "f5d-exec-pulizia") {
    const approvals = conn.getDB("yggdrasil_control").script_exec_approvals;
    // arg: «<tenant>» oppure «<tenant> <prefisso del nome dello script>».
    const parti = arg.split(" ");
    const filtro = {tenant: parti[0]};
    if (parti.length > 1 && parti[1] !== "") {
        filtro.script_name = {$regex: "^" + parti[1].replace(/[.*+?^${}()|[\]\\]/g, "\\$&")};
    }
    approvals.deleteMany(filtro);
    print("rimaste=" + approvals.countDocuments(filtro));
} else if (op === "elimina") {
    // Backup (16n): cancella tutte le collezioni del database <arg>, indici
    // compresi (il ruolo dell applicazione non ha dropDatabase, ma può
    // cancellare le collezioni; il DB vuoto sparisce da sé).
    const d = conn.getDB(arg);
    d.getCollectionNames().filter(n => !n.startsWith("system.")).forEach(n => d.getCollection(n).drop());
    print("eliminato");
} else {
    print("operazione sconosciuta"); quit(1);
}
'
# Comandi SIPp chiesti dal test nel container: /relay/sipp-richiesta ha un
# argomento per riga, il primo è il container ("prov", "tel" o "alt"), gli altri
# vanno a /sipp/run.sh in quel container. Risposta in /relay/sipp-risposta:
# il codice d'uscita sulla prima riga, poi l'output.
# shellcheck disable=SC2329
sipp_relay() {
    local -a args
    local container status output
    mapfile -t args <"$work/relay/sipp-richiesta"
    case "${args[0]:-}" in
    prov) container="$sipp_prov_name" ;;
    tel) container="$sipp_tel_name" ;;
    alt) container="$sipp_alt_name" ;;
    *) container="" ;;
    esac
    status=0
    if [ -z "$container" ]; then
        output="container SIPp sconosciuto: '${args[0]:-}'"
        status=2
    else
        output=$(timeout -k 5 180 docker exec "$container" /sipp/run.sh "${args[@]:1}" 2>&1) || status=$?
    fi
    printf '%s\n%s\n' "$status" "$output" >"$work/relay/sipp-risposta.parziale"
    mv -f "$work/relay/sipp-risposta.parziale" "$work/relay/sipp-risposta"
    rm -f "$work/relay/sipp-richiesta"
}
# Comandi sui database della f5f chiesti dal test nel container:
# /relay/f5f-richiesta ha il motore (pg, my, ms, mo) sulla prima riga e il
# comando (SQL, o JavaScript per mongosh) in base64 sulla seconda; f5f_exec
# lo esegue nel container del motore. Risposta in /relay/f5f-risposta: il
# codice d'uscita sulla prima riga, poi l'output.
# shellcheck disable=SC2329
f5f_relay() {
    local engine="" payload="" status output
    { read -r engine && read -r payload; } <"$work/relay/f5f-richiesta" || true
    status=0
    case "$engine" in
    pg | my | ms | mo)
        output=$(printf '%s' "$payload" | base64 -d | f5f_exec "$engine" 2>&1) || status=$?
        ;;
    *)
        output="motore sconosciuto: '$engine'"
        status=2
        ;;
    esac
    printf '%s\n%s\n' "$status" "$output" >"$work/relay/f5f-risposta.parziale"
    mv -f "$work/relay/f5f-risposta.parziale" "$work/relay/f5f-risposta"
    rm -f "$work/relay/f5f-richiesta"
}
# Eseguita in background: shellcheck non vede la chiamata.
# shellcheck disable=SC2329
relay_loop() {
    local answer
    local -a rec_args
    while :; do
        if [ -e "$work/relay/richiesta" ]; then
            answer=$(MONGODB_URI="$mongodb_uri" timeout -k 5 60 docker exec -e MONGODB_URI \
                "$mongo_name" mongosh --quiet --nodb --eval "$platform_config_js" 2>/dev/null) || answer=""
            (umask 077 && printf '%s\n' "$answer" >"$work/relay/risposta.parziale")
            mv -f "$work/relay/risposta.parziale" "$work/relay/risposta"
            rm -f "$work/relay/richiesta"
        fi
        if [ -e "$work/relay/crea-utente-senza-stato" ]; then
            answer=$(MONGODB_URI="$mongodb_uri" timeout -k 5 60 docker exec -e MONGODB_URI \
                "$mongo_name" mongosh --quiet --nodb --eval "$no_stato_user_js" 2>/dev/null) || answer="errore di mongosh"
            printf '%s\n' "$answer" >"$work/relay/esito-utente-senza-stato.parziale"
            mv -f "$work/relay/esito-utente-senza-stato.parziale" "$work/relay/esito-utente-senza-stato"
            rm -f "$work/relay/crea-utente-senza-stato"
        fi
        if [ -e "$work/relay/crea-utente-solo-stato" ]; then
            answer=$(MONGODB_URI="$mongodb_uri" timeout -k 5 60 docker exec -e MONGODB_URI \
                "$mongo_name" mongosh --quiet --nodb --eval "$solo_stato_user_js" 2>/dev/null) || answer="errore di mongosh"
            printf '%s\n' "$answer" >"$work/relay/esito-utente-solo-stato.parziale"
            mv -f "$work/relay/esito-utente-solo-stato.parziale" "$work/relay/esito-utente-solo-stato"
            rm -f "$work/relay/crea-utente-solo-stato"
        fi
        if [ -e "$work/relay/crea-utente-registro" ]; then
            answer=$(MONGODB_URI="$mongodb_uri" timeout -k 5 60 docker exec -e MONGODB_URI \
                "$mongo_name" mongosh --quiet --nodb --eval "$cdr_user_js" 2>/dev/null) || answer="errore di mongosh"
            printf '%s\n' "$answer" >"$work/relay/esito-utente-registro.parziale"
            mv -f "$work/relay/esito-utente-registro.parziale" "$work/relay/esito-utente-registro"
            rm -f "$work/relay/crea-utente-registro"
        fi
        if [ -e "$work/relay/crea-tenant-beta" ]; then
            answer=$(MONGODB_URI="$mongodb_uri" timeout -k 5 60 docker exec -e MONGODB_URI \
                "$mongo_name" mongosh --quiet --nodb --eval "$beta_tenant_js" 2>/dev/null) || answer="errore di mongosh"
            printf '%s\n' "$answer" >"$work/relay/esito-tenant-beta.parziale"
            mv -f "$work/relay/esito-tenant-beta.parziale" "$work/relay/esito-tenant-beta"
            rm -f "$work/relay/crea-tenant-beta"
        fi
        if [ -e "$work/relay/rec-richiesta" ]; then
            mapfile -t rec_args <"$work/relay/rec-richiesta"
            answer=$(MONGODB_URI="$mongodb_uri" REC_OP="${rec_args[0]:-}" REC_ARG="${rec_args[1]:-}" \
                timeout -k 5 60 docker exec -e MONGODB_URI -e REC_OP -e REC_ARG \
                "$mongo_name" mongosh --quiet --nodb --eval "$recordings_js" 2>/dev/null) || answer="errore di mongosh"
            printf '%s\n' "$answer" >"$work/relay/rec-esito.parziale"
            mv -f "$work/relay/rec-esito.parziale" "$work/relay/rec-esito"
            rm -f "$work/relay/rec-richiesta"
        fi
        if [ -e "$work/relay/sipp-richiesta" ]; then
            sipp_relay
        fi
        if [ -e "$work/relay/f5f-richiesta" ]; then
            f5f_relay
        fi
        sleep 0.2
    done
}
relay_loop &
relay_pid=$!

echo "==> container con $system_init: $name"
# --privileged è richiesto dall'init come PID 1; vale solo per questo
# container.
case "$system_init" in
systemd)
    # Con cgroup v2 systemd lavora nel cgroup del container stesso.
    init_args=(--cgroupns=host -v /sys/fs/cgroup:/sys/fs/cgroup:rw --tmpfs /run --tmpfs /run/lock)
    ;;
openrc)
    # OpenRC crea il cgroup di ogni servizio (openrc.<nome>) direttamente
    # sotto /sys/fs/cgroup: con il namespace dei cgroup dell'host lo creerebbe
    # nella radice dei cgroup dell'HOST. Con un namespace privato quella
    # radice è il cgroup del container, e l'host non viene toccato.
    init_args=(--cgroupns=private --tmpfs /run)
    ;;
esac
run timeout -k 10 120 docker run -d --name "$name" --privileged "${init_args[@]}" \
    --network "$network" \
    -v "$work/artifacts:/artifacts:ro" -v "$work/relay:/relay" "$test_image" >/dev/null

init_state() {
    case "$system_init" in
    systemd) timeout -k 5 30 docker exec "$name" systemctl is-system-running --wait 2>/dev/null || true ;;
    openrc) timeout -k 5 30 docker exec "$name" rc-status -r 2>/dev/null || true ;;
    esac
}
state=""
deadline=$((SECONDS + 120))
while [ "$SECONDS" -lt "$deadline" ]; do
    state=$(init_state)
    case "$system_init:$state" in
    systemd:running | systemd:degraded | openrc:default) break ;;
    esac
    sleep 2
done
case "$system_init:$state" in
systemd:running | systemd:degraded | openrc:default) echo "==> $system_init avviato (stato: $state)" ;;
*)
    echo "$system_init non si è avviato nel container entro 120 s (stato: '$state')" >&2
    timeout -k 5 30 docker logs "$name" 2>&1 | tail -n 50 >&2 || true
    exit 1
    ;;
esac

pbx_ip=$(container_ip "$name")
if ! [[ "$pbx_ip" =~ ^[0-9.]+$ ]]; then
    echo "indirizzo del container di test non valido: '$pbx_ip'" >&2
    exit 1
fi

status=0
# Al più un'ora e mezza: la sezione 16j (servizi di chiamata, con attese
# reali di timeout e durate massime) aggiunge circa 10 minuti (20 minuti in
# tutto su debian-12 il 2026-11-25), troppo vicino ai 30 minuti di prima; le
# sezioni 16k, 16l e 16m (sicurezza: due riavvii e un blocco che scade dopo
# un minuto) hanno avvicinato anche l'ora.
MONGODB_URI="$mongodb_uri" MONGO_APP_PASSWORD="$mongo_app_password" \
    MONGO_APP_PASSWORD_ENCODED="$mongo_app_password_encoded" F5F_DB_PASSWORD="$f5f_db_password" \
    run timeout -k 10 5400 docker exec \
    -e MONGODB_URI -e MONGO_APP_PASSWORD -e MONGO_APP_PASSWORD_ENCODED \
    -e F5F_DB_PASSWORD -e F5F_READY="$f5f_ready" -e F5F_NET="$f5f_net" \
    -e INIT_SYSTEM="$system_init" \
    -e PKG_FAMILY="$system_family" \
    -e VERIFY_TOOL_SHA256="$verify_tool_sha256" \
    -e PUBLIC_KEY_B64="$public_key_b64" \
    -e ASTERISK_VERSION="$ASTERISK_VERSION" \
    -e YGGDRASIL_VERSION="$version" \
    -e INSTALL_TEST_MODE="$mode" \
    -e PBX_IP="$pbx_ip" -e SIPP_PROVIDER_IP="$sipp_prov_ip" -e SIPP_PHONE_IP="$sipp_tel_ip" \
    -e SIPP_ALT_IP="$sipp_alt_ip" \
    -e E2E_SECTIONS \
    "$name" bash /artifacts/in-container-test.sh || status=$?

# muspell (esecutore isolato degli script, ADR-0008) installato accanto a
# yggdrasil: current/muspell è un file regolare eseguibile di yggdrasil, modo
# 0755, e la sonda eseguita come utente yggdrasil riesce sul kernel dell'host.
# La sonda riceve un messaggio init (cornice u32 big-endian + JSON) con due
# percorsi da aprire dopo Landlock: risponde ready (Landlock ABI >= 1,
# seccomp, no_new_privs, EACCES su /etc/passwd), poi tenta socket() e il
# filtro seccomp la uccide con SIGSYS (codice 159). Lo stdout passa per una
# pipe: con RLIMIT_FSIZE a 0 la scrittura su un file regolare la ucciderebbe
# con SIGXFSZ.
check_muspell() {
    local exe=/var/lib/yggdrasil/current/muspell json frame_len out err rc
    echo "==> muspell installato e sonda come utente yggdrasil"
    if ! timeout -k 5 30 docker exec "$name" sh -c \
        'f=$(realpath "$1") && [ ! -L "$f" ] && [ -f "$f" ] && [ -x "$f" ] &&
         case "$f" in /var/lib/yggdrasil/versions/*) ;; *) exit 1 ;; esac &&
         [ "$(stat -c "%U:%G %a" "$f")" = "yggdrasil:yggdrasil 755" ]' sh "$exe"; then
        echo "FALLITO: $exe non è un file regolare eseguibile di yggdrasil:yggdrasil 755 sotto versions/" >&2
        return 1
    fi
    json='{"t":"init","v":2,"mode":"probe","language":"javascript","code":"/var/lib/yggdrasil/vault/master.key\n/etc/passwd","vars":{},"deadline_ms":2000,"limits":{"heap_mb":64,"stack_kb":512,"max_http":0,"max_exec":0,"max_log_lines":50,"max_db":0},"outputs":[],"destinations":[],"http_grants":[],"exec_grants":[],"db_grants":[]}'
    # Protocollo versione 2 (pezzo 6: max_db e db_grants; la versione 1 si
    # rifiuta con «messaggio iniziale non valido»).
    # Cornice: lunghezza u32 big-endian, poi il JSON. Il JSON è fisso (319
    # byte oggi, ben sotto 1 MiB): i primi due byte dell'intestazione sono NUL
    # e il printf di bash li scrive (\x00); i quattro byte si calcolano
    # comunque dalla lunghezza, che vale per ogni valore. ${#json} conta
    # caratteri, non byte: il JSON è tutto ASCII.
    frame_len=${#json}
    out="$work/muspell-probe.out"
    err="$work/muspell-probe.err"
    {
        printf "$(printf '\\x%02x\\x%02x\\x%02x\\x%02x' \
            $((frame_len >> 24 & 255)) $((frame_len >> 16 & 255)) $((frame_len >> 8 & 255)) $((frame_len & 255)))"
        printf '%s' "$json"
    } >"$work/muspell-probe.in"
    rc=0
    timeout -k 5 30 docker exec -i "$name" sh -c \
        'cd / && { runuser -u yggdrasil -- env -i LANG=C.UTF-8 "$1" probe; echo "codice=$?" >&2; } | cat' sh "$exe" \
        <"$work/muspell-probe.in" >"$out" 2>"$err" || rc=$?
    if [ "$rc" -ne 0 ] || ! grep -qx 'codice=159' "$err" ||
        ! grep -aq '"t":"ready","landlock_abi":[1-9][0-9]*,"seccomp":true,"no_new_privs":true' "$out" ||
        ! grep -aq '{"path":"/etc/passwd","errno":13}' "$out"; then
        echo "FALLITO: la sonda di muspell come utente yggdrasil non riesce (docker exec: $rc)" >&2
        echo "stdout: $(tr -c '[:print:]' '.' <"$out" | head -c 2000)" >&2
        echo "stderr: $(head -c 2000 "$err")" >&2
        return 1
    fi
    echo "ok - muspell presente ed eseguibile, sonda riuscita: $(grep -ao '"landlock_abi":[0-9]*' "$out")"
}
if [ "$status" -eq 0 ]; then
    check_muspell || status=1
fi

if [ "$status" -ne 0 ]; then
    echo "il test nel container è fallito (codice $status): diagnostica" >&2
    # Log del servizio e ultimi log di Asterisk, con i segreti (chiave di
    # sessione, password ARI, password di MongoDB) oscurati dallo script nel
    # container.
    MONGO_APP_PASSWORD="$mongo_app_password" MONGO_APP_PASSWORD_ENCODED="$mongo_app_password_encoded" \
        run timeout -k 10 120 docker exec -e MONGO_APP_PASSWORD -e MONGO_APP_PASSWORD_ENCODED \
        -e INIT_SYSTEM="$system_init" -e PKG_FAMILY="$system_family" "$name" \
        bash /artifacts/in-container-test.sh --diagnostica >&2 || true
fi
exit "$status"
