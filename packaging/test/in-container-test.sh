#!/usr/bin/env bash
# Eseguito DENTRO il container di test (Debian 12 con systemd), come root, da
# packaging/install-test.sh. Variabili attese: VERIFY_TOOL_SHA256,
# PUBLIC_KEY_B64, ASTERISK_VERSION, YGGDRASIL_VERSION; INSTALL_TEST_MODE è
# facoltativa (explicit, il default, oppure rendered). Gli artefatti sono in
# /artifacts (sola lettura); in modalità rendered c'è anche
# /artifacts/install-rendered.sh, l'install.sh generato con i default.
#   in-container-test.sh               esegue il test
#   in-container-test.sh --diagnostica stampa journal e log, segreti oscurati
# Gli script passati a `sh -c` tra apici singoli usano $1 e $2 della shell che
# li esegue (come utente di servizio), non di questa.
# shellcheck disable=SC2016
set -euo pipefail

env_file=/etc/yggdrasil/yggdrasil.env
config_file=/etc/yggdrasil/config.toml
asterisk_data=/var/lib/yggdrasil/asterisk
health_url=http://127.0.0.1:8080/healthz
ari_url=http://127.0.0.1:8088/ari

# Chiave di sessione letta dal file env, senza stamparla.
read_session_key() {
    sed -n 's/^YGGDRASIL_SESSION_KEY="\(.*\)"$/\1/p' "$env_file" 2>/dev/null || true
}

# "utente:password" di ARI da platform_config, senza stamparli.
read_ari_credentials() {
    mongosh --quiet yggdrasil_control --eval \
        'const d = db.platform_config.findOne({_id: "asterisk"}); if (d) { print(d.ari_username + ":" + d.ari_password); }' \
        2>/dev/null || true
}

# Sostituisce sullo stdin ogni occorrenza dei segreti passati in SECRET_1..3.
redact() {
    python3 -c '
import os, sys
secrets = [v for k, v in os.environ.items() if k.startswith("SECRET_") and v]
for line in sys.stdin:
    for secret in secrets:
        line = line.replace(secret, "***REDATTO***")
    sys.stdout.write(line)
'
}

diagnostica() {
    local session_key ari_credentials ari_password=""
    session_key=$(read_session_key)
    ari_credentials=$(read_ari_credentials)
    if [ -n "$ari_credentials" ]; then
        ari_password=${ari_credentials#*:}
    fi
    {
        echo "== systemctl status yggdrasil"
        systemctl status yggdrasil --no-pager -l 2>&1 || true
        echo "== journalctl -u yggdrasil -n 200"
        journalctl -u yggdrasil --no-pager -n 200 2>&1 || true
        echo "== /var/log/yggdrasil/yggdrasil.log (ultime 100 righe)"
        tail -n 100 /var/log/yggdrasil/yggdrasil.log 2>&1 || true
        echo "== log di Asterisk (ultime 100 righe per file)"
        find "$asterisk_data/asterisk-var/log" -type f 2>/dev/null | while IFS= read -r f; do
            echo "-- $f"
            tail -n 100 "$f" 2>&1 || true
        done
        echo "== ultime righe dei log di install.sh"
        tail -n 30 /root/install-*.log 2>&1 || true
    } | SECRET_1="$session_key" SECRET_2="$ari_password" SECRET_3="$ari_credentials" redact
}

if [ "${1:-}" = "--diagnostica" ]; then
    diagnostica
    exit 0
fi

: "${VERIFY_TOOL_SHA256:?variabile mancante}"
: "${PUBLIC_KEY_B64:?variabile mancante}"
: "${ASTERISK_VERSION:?variabile mancante}"
: "${YGGDRASIL_VERSION:?variabile mancante}"
install_test_mode="${INSTALL_TEST_MODE:-explicit}"
case "$install_test_mode" in
explicit | rendered) ;;
*)
    echo "INSTALL_TEST_MODE non valida: $install_test_mode" >&2
    exit 1
    ;;
esac

# Tutto l'output finisce anche in un file: l'ultima verifica vi cerca i segreti.
test_log=/root/test.log
exec > >(tee "$test_log") 2>&1
tee_pid=$!

http_pid=""
https_pid=""
cleanup() {
    local pid
    for pid in $http_pid $https_pid; do
        kill "$pid" 2>/dev/null || true
        wait "$pid" 2>/dev/null || true
    done
    # Chiude stdout e aspetta tee: l'ultima riga non deve perdersi.
    exec >&- 2>&-
    wait "$tee_pid" 2>/dev/null || true
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

check() {
    local description="$1"
    shift
    if "$@"; then
        echo "OK $description"
    else
        echo "FALLITO $description"
        exit 1
    fi
}

# wait_for <secondi> <comando…>: riprova ogni secondo fino al successo.
wait_for() {
    local deadline=$((SECONDS + $1))
    shift
    while [ "$SECONDS" -lt "$deadline" ]; do
        if "$@"; then
            return 0
        fi
        sleep 1
    done
    "$@"
}

not() {
    ! "$@"
}

http_status() {
    curl -s -o /dev/null -w '%{http_code}' --max-time 5 "$@" || true
}

health_is_200() {
    [ "$(http_status "$health_url")" = "200" ]
}

# Prima di install.sh nell'immagine non c'è curl: si usa python3.
python_fetch_ok() {
    python3 -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1], timeout=5).read(1)' "$1" 2>/dev/null
}

has_command() {
    command -v "$1" >/dev/null 2>&1
}

package_installed() {
    [ "$(dpkg-query -W -f='${db:Status-Status}' "$1" 2>/dev/null || true)" = "installed" ]
}

# Il server HTTPS accetta connessioni (senza verificare il certificato: serve
# solo a sapere che è in ascolto).
https_listening() {
    python3 -c '
import socket, ssl, sys
context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
context.check_hostname = False
context.verify_mode = ssl.CERT_NONE
with socket.create_connection(("127.0.0.1", 18443), timeout=5) as raw:
    with context.wrap_socket(raw, server_hostname="localhost"):
        pass
' 2>/dev/null
}

# Le credenziali ARI passano a curl sullo stdin (-K -): mai negli argomenti.
ari_credentials=""
ari_curl() {
    printf 'user = "%s"\n' "$ari_credentials" | curl -s --max-time 5 -K - "$@"
}

ari_info_is_200() {
    [ "$(ari_curl -o /dev/null -w '%{http_code}' "$ari_url/asterisk/info" || true)" = "200" ]
}

ari_system_version() {
    ari_curl "$ari_url/asterisk/info" |
        python3 -c 'import json, sys; print(json.load(sys.stdin)["system"]["version"])' 2>/dev/null || true
}

owner_mode_is() {
    local actual
    actual=$(stat -c '%U:%G %a' "$1" 2>/dev/null) || return 1
    if [ "$actual" != "$2" ]; then
        echo "   $1: trovato '$actual', atteso '$2'"
        return 1
    fi
}

# Stampa il PID di asterisk dell'utente yggdrasil, o nulla se non c'è (senza
# far uscire lo script: chi chiama verifica con `check`).
asterisk_pid() {
    pgrep -x asterisk -u yggdrasil 2>/dev/null | head -n 1 || true
}

asterisk_binary="$asterisk_data/versions/asterisk/$ASTERISK_VERSION/asterisk"
asterisk_installed_and_running() {
    [ -f "$asterisk_binary" ] && [ -x "$asterisk_binary" ] && [ -n "$(asterisk_pid)" ]
}

module_is_running() {
    ari_curl "$ari_url/asterisk/modules/$1" |
        python3 -c 'import json, sys; sys.exit(0 if json.load(sys.stdin).get("status") == "Running" else 1)'
}

service_is_not_active() {
    [ "$(systemctl is-active yggdrasil 2>/dev/null || true)" != "active" ]
}

no_asterisk_process() {
    ! pgrep -x asterisk >/dev/null
}

# file_lacks_secrets <file>: i segreti arrivano a grep da un descrittore
# (printf è un builtin), mai come argomenti di un comando visibile in `ps`.
# Un file mancante è un fallimento: "non l'ho potuto leggere" non è "assente".
session_key=""
ari_password=""
file_lacks_secrets() {
    if [ ! -f "$1" ]; then
        echo "   file mancante: $1"
        return 1
    fi
    local patterns=() status=0
    [ -z "$session_key" ] || patterns+=("$session_key")
    [ -z "$ari_password" ] || patterns+=("$ari_password")
    if [ ${#patterns[@]} -eq 0 ]; then
        echo "   nessun segreto noto da cercare"
        return 1
    fi
    grep -qFf <(printf '%s\n' "${patterns[@]}") -- "$1" || status=$?
    case "$status" in
    1) return 0 ;;
    0)
        echo "   segreto trovato in $1"
        return 1
        ;;
    *)
        echo "   grep fallito su $1 (codice $status)"
        return 1
        ;;
    esac
}

# secrets_absent <file…>: né la chiave di sessione né la password ARI.
secrets_absent() {
    local f
    for f in "$@"; do
        file_lacks_secrets "$f" || return 1
    done
}

# Stato "sistema non modificato" dopo un rifiuto di install.sh.
tmp_listing() {
    find /tmp /var/tmp -mindepth 1 -maxdepth 1 | sort
}

system_untouched() {
    local description="$1"
    check "$description: /var/lib/yggdrasil non esiste" test ! -e /var/lib/yggdrasil
    check "$description: l'utente yggdrasil non esiste" not getent passwd yggdrasil
    check "$description: /etc/yggdrasil non esiste" test ! -e /etc/yggdrasil
    check "$description: /var/log/yggdrasil non esiste" test ! -e /var/log/yggdrasil
    check "$description: nessuna unit yggdrasil.service" test ! -e /etc/systemd/system/yggdrasil.service
    check "$description: mongod non installato" not has_command mongod
    check "$description: nessun file temporaneo rimasto in /tmp e /var/tmp" \
        test "$(tmp_listing)" = "$tmp_before"
}

# Dentro il mount namespace del servizio, da root: ciò che la unit rende di
# sola lettura lo è anche per root.
main_pid=""
in_service_namespace() {
    nsenter -t "$main_pid" -m -- "$@" 2>/dev/null
}

as_service_user() {
    runuser -u yggdrasil -- "$@" 2>/dev/null
}

# Dentro il mount namespace del servizio E con il suo utente e gruppo: è ciò
# che il processo del servizio può davvero fare.
as_service_in_namespace() {
    nsenter -t "$main_pid" -m -S "$(id -u yggdrasil)" -G "$(id -g yggdrasil)" -- "$@" 2>/dev/null
}

# Tutto ciò che sta sotto /var/lib/yggdrasil (directory compresa) è
# dell'utente di servizio: root lì non crea nulla.
all_owned_by_service() {
    local foreign
    foreign=$(find /var/lib/yggdrasil \( ! -user yggdrasil -o ! -group yggdrasil \) -print | head -n 5)
    if [ -n "$foreign" ]; then
        echo "   non di yggdrasil:yggdrasil: $foreign"
        return 1
    fi
}

# Fotografia della directory bersaglio della prova di sicurezza: proprietario,
# modo e mtime della directory e della sentinella, elenco dei file, contenuto.
target=/opt/bersaglio
target_snapshot() {
    {
        stat -c '%n %U:%G %a %Y' "$target" "$target/sentinella"
        find "$target" -mindepth 1 | sort
        sha256sum "$target/sentinella"
    } 2>&1
}

http_base=http://127.0.0.1:18080
https_base=https://localhost:18443
base_url="$http_base"
tarball_name="yggdrasil-${YGGDRASIL_VERSION}-linux-x86_64.tar.gz"
asterisk_name="asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"
tenant_slug=acme

# run_install <chiave pubblica della release> <file di log> [tarball]
# Usa $base_url corrente; il tarball è l'URL della release se non indicato.
run_install() {
    bash /artifacts/install.sh \
        --tarball "${3:-$base_url/$tarball_name}" \
        --verify-tool "$base_url/yggdrasil-sign-linux-x86_64" \
        --verify-tool-sha256 "$VERIFY_TOOL_SHA256" \
        --public-key "$1" \
        --asterisk-url "$base_url/$asterisk_name" \
        --asterisk-version "$ASTERISK_VERSION" \
        --asterisk-public-key "$PUBLIC_KEY_B64" >"$2" 2>&1
}

# Modalità rendered: lo script generato, eseguito SENZA alcun parametro. Tutto
# ciò che gli serve sta nei suoi default.
rendered_install=/artifacts/install-rendered.sh
run_rendered_install() {
    bash "$rendered_install" >"$1" 2>&1
}

# rendered_default_is <NOME> <valore>: la riga NOME="valore" compare, identica,
# una sola volta nello script generato.
rendered_default_is() {
    [ "$(grep -cxF -- "$1=\"$2\"" "$rendered_install")" = "1" ]
}

echo "== 1. server HTTP locale per gli artefatti (senza curl: l'immagine non lo contiene)"
check "curl non è nell'immagine di test" not has_command curl
check "ca-certificates non è nell'immagine di test" not package_installed ca-certificates
python3 -m http.server 18080 --bind 127.0.0.1 --directory /artifacts >/root/http.log 2>&1 &
http_pid=$!
check "il server degli artefatti risponde" wait_for 20 python_fetch_ok "$http_base/install.sh"
tmp_before=$(tmp_listing)
dpkg-query -W -f='${Package}\n' | sort >/root/pacchetti-prima.txt

echo "== 2. prova negativa: chiave pubblica diversa"
wrong_key=$(head -c 32 /dev/urandom | base64 -w0)
negative_status=0
run_install "$wrong_key" /root/install-negativa.log || negative_status=$?
check "install.sh con una chiave diversa esce con codice 1 (codice $negative_status)" \
    test "$negative_status" -eq 1
check "il messaggio è 'verifica della firma del tarball fallita'" \
    grep -q 'verifica della firma del tarball fallita' /root/install-negativa.log
system_untouched "chiave diversa"
# Unica modifica dichiarata prima della verifica: curl e ca-certificates
# (pacchetti Debian) con le loro dipendenze.
check "install.sh ha annunciato l'installazione di curl e ca-certificates con una riga '==>'" \
    grep -q '^==> installazione di curl ca-certificates (pacchetti Debian): unica modifica al sistema prima della verifica della firma$' \
    /root/install-negativa.log
check "curl è ora installato" has_command curl
check "ca-certificates è ora installato" package_installed ca-certificates
dpkg-query -W -f='${Package}\n' | sort >/root/pacchetti-dopo.txt
new_packages=$(comm -13 /root/pacchetti-prima.txt /root/pacchetti-dopo.txt | tr '\n' ' ')
echo "   pacchetti aggiunti prima della verifica: $new_packages"
# Dipendenze di curl e ca-certificates in Debian 12 (elenco ricavato da
# un'esecuzione reale su questa immagine); nient'altro è ammesso.
allowed_packages=" curl ca-certificates libcurl4 libbrotli1 libldap-2.5-0 libnghttp2-14 libpsl5 librtmp1 libsasl2-2 libsasl2-modules-db libssh2-1 "
unexpected_packages=""
for package in $new_packages; do
    case "$allowed_packages" in
    *" $package "*) ;;
    *) unexpected_packages="$unexpected_packages $package" ;;
    esac
done
check "nessun pacchetto oltre a curl, ca-certificates e alle loro dipendenze (inattesi:${unexpected_packages:- nessuno})" \
    test -z "$unexpected_packages"

echo "== 3. prova negativa: chiave giusta, tarball con un byte alterato"
mkdir /root/manomesso
python3 - /artifacts/"$tarball_name" /root/manomesso/"$tarball_name" <<'PYEOF'
import sys
data = bytearray(open(sys.argv[1], "rb").read())
data[len(data) // 2] ^= 0x01
open(sys.argv[2], "wb").write(data)
PYEOF
check "la copia differisce dall'originale per un solo byte" \
    test "$(cmp -l /artifacts/"$tarball_name" /root/manomesso/"$tarball_name" | wc -l)" -eq 1
tampered_status=0
run_install "$PUBLIC_KEY_B64" /root/install-manomesso.log "/root/manomesso/$tarball_name" || tampered_status=$?
check "install.sh con il tarball manomesso esce con codice 1 (codice $tampered_status)" \
    test "$tampered_status" -eq 1
check "il messaggio è 'verifica della firma del tarball fallita'" \
    grep -q 'verifica della firma del tarball fallita' /root/install-manomesso.log
system_untouched "tarball manomesso"
check "seconda esecuzione: curl e ca-certificates già presenti, nessuna modifica prima della verifica" \
    grep -q '^==> curl e ca-certificates già presenti: nessuna modifica al sistema prima della verifica della firma$' \
    /root/install-manomesso.log

echo "== 4. HTTPS: CA locale nello store di sistema, artefatti serviti su https://localhost"
tls_dir=/root/tls
mkdir "$tls_dir"
cat >"$tls_dir/ca.cnf" <<'CNF'
[req]
distinguished_name = dn
x509_extensions = v3_ca
prompt = no
[dn]
CN = Yggdrasil install-test CA
[v3_ca]
basicConstraints = critical, CA:TRUE
keyUsage = critical, keyCertSign, cRLSign
subjectKeyIdentifier = hash
CNF
cat >"$tls_dir/server.ext" <<'CNF'
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = serverAuth
subjectAltName = DNS:localhost
CNF
check "CA locale generata" openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -days 2 -config "$tls_dir/ca.cnf" -keyout "$tls_dir/ca.key" -out "$tls_dir/ca.crt"
check "richiesta di certificato per localhost" openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -subj "/CN=localhost" -keyout "$tls_dir/server.key" -out "$tls_dir/server.csr"
check "certificato per localhost firmato dalla CA locale" openssl x509 -req -in "$tls_dir/server.csr" \
    -CA "$tls_dir/ca.crt" -CAkey "$tls_dir/ca.key" -CAcreateserial -days 2 \
    -extfile "$tls_dir/server.ext" -out "$tls_dir/server.crt"
cat >"$tls_dir/server.py" <<'PYEOF'
import functools, http.server, ssl, sys
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory="/artifacts")
server = http.server.ThreadingHTTPServer(("127.0.0.1", 18443), handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(sys.argv[1], sys.argv[2])
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
PYEOF
python3 "$tls_dir/server.py" "$tls_dir/server.crt" "$tls_dir/server.key" >/root/https.log 2>&1 &
https_pid=$!
check "il server HTTPS è in ascolto" wait_for 20 https_listening
# Codice 60 di curl: certificato del server non verificabile con le CA note.
untrusted_status=0
curl -fs -o /dev/null --max-time 5 "$https_base/install.sh" || untrusted_status=$?
check "senza la CA nello store curl rifiuta il certificato con il codice 60 (codice $untrusted_status)" \
    test "$untrusted_status" -eq 60
install -m 0644 "$tls_dir/ca.crt" /usr/local/share/ca-certificates/yggdrasil-install-test.crt
check "update-ca-certificates" update-ca-certificates
check "con la CA nello store curl accetta https://localhost senza opzioni" \
    wait_for 20 curl -fs -o /dev/null --max-time 5 "$https_base/install.sh"
base_url="$https_base"
asterisk_url="$base_url/$asterisk_name"

echo "== 5. installazione, tutti gli URL in HTTPS (con umask 077, il caso più restrittivo per root)"
install_status=0
if [ "$install_test_mode" = "rendered" ]; then
    echo "   modalità rendered: $rendered_install senza parametri"
    (umask 077 && run_rendered_install /root/install-1.log) || install_status=$?
else
    (umask 077 && run_install "$PUBLIC_KEY_B64" /root/install-1.log) || install_status=$?
fi
if [ "$install_status" -ne 0 ]; then
    tail -n 40 /root/install-1.log
fi
check "install.sh esce con codice 0 (codice $install_status)" test "$install_status" -eq 0
session_key=$(read_session_key)
check "la chiave di sessione è stata generata" test -n "$session_key"
check "il log di installazione non contiene la chiave di sessione" file_lacks_secrets /root/install-1.log
check "il log di installazione non contiene 'mongodb://'" \
    not grep -q 'mongodb://' /root/install-1.log
check "messaggio finale: prima installazione, con wizard e tunnel SSH" \
    grep -q 'ssh -L 8080:127.0.0.1:8080 utente@server' /root/install-1.log
check "messaggio finale: avviso su bind_addr" grep -q 'non cambiare bind_addr' /root/install-1.log
# Dopo l'installazione /tmp contiene anche file di altri (socket di mongod):
# si cercano solo le directory di mktemp.
check "nessuna directory temporanea di install.sh rimasta in /tmp" \
    test -z "$(find /tmp -mindepth 1 -maxdepth 1 -name 'tmp.*' -print)"

if [ "$install_test_mode" = "rendered" ]; then
    echo "== 5b. modalità rendered: default dello script generato e config.toml"
    check "lo script generato contiene i sette DEFAULT_* non vuoti, nessuno vuoto" \
        test "$(grep -Ec '^DEFAULT_[A-Z0-9_]+="[^"]+"$' "$rendered_install") $(grep -Ec '^DEFAULT_[A-Z0-9_]+=""$' "$rendered_install")" \
        = "7 0"
    check "lo script generato differisce dal sorgente install.sh solo nelle righe DEFAULT_*" \
        cmp -s <(grep -v '^DEFAULT_' /artifacts/install.sh) <(grep -v '^DEFAULT_' "$rendered_install")
    # La versione installata viene dal file VERSION del tarball: è quella che
    # install.sh ha usato per versions/ e current.
    installed_version=$(basename "$(readlink /var/lib/yggdrasil/current)")
    check "DEFAULT_TARBALL: URL HTTPS del tarball con la versione del suo file VERSION ($installed_version)" \
        rendered_default_is DEFAULT_TARBALL "$https_base/yggdrasil-$installed_version-linux-x86_64.tar.gz"
    check "DEFAULT_VERIFY_TOOL e DEFAULT_VERIFY_TOOL_SHA256: strumento di verifica in HTTPS e il suo SHA-256" \
        test "$(rendered_default_is DEFAULT_VERIFY_TOOL "$https_base/yggdrasil-sign-linux-x86_64" &&
            rendered_default_is DEFAULT_VERIFY_TOOL_SHA256 "$VERIFY_TOOL_SHA256" && echo ok)" = "ok"
    check "DEFAULT_PUBLIC_KEY e DEFAULT_ASTERISK_PUBLIC_KEY: la chiave pubblica di firma" \
        test "$(rendered_default_is DEFAULT_PUBLIC_KEY "$PUBLIC_KEY_B64" &&
            rendered_default_is DEFAULT_ASTERISK_PUBLIC_KEY "$PUBLIC_KEY_B64" && echo ok)" = "ok"
    check "DEFAULT_ASTERISK_VERSION e DEFAULT_ASTERISK_URL: Asterisk $ASTERISK_VERSION in HTTPS" \
        test "$(rendered_default_is DEFAULT_ASTERISK_VERSION "$ASTERISK_VERSION" &&
            rendered_default_is DEFAULT_ASTERISK_URL "$asterisk_url" && echo ok)" = "ok"
    check "config.toml: version = \"$ASTERISK_VERSION\" (dal default dello script generato)" \
        grep -qxF "version = \"$ASTERISK_VERSION\"" "$config_file"
    check "config.toml: download_url = \"$asterisk_url\"" \
        grep -qxF "download_url = \"$asterisk_url\"" "$config_file"
    check "config.toml: public_keys con la chiave pubblica di firma" \
        grep -qxF "public_keys = [\"$PUBLIC_KEY_B64\"]" "$config_file"
fi

echo "== 6. proprietari, modi, unit, MongoDB"
check "/var/lib/yggdrasil yggdrasil:yggdrasil 750" owner_mode_is /var/lib/yggdrasil "yggdrasil:yggdrasil 750"
check "/var/lib/yggdrasil/versions yggdrasil:yggdrasil 755" \
    owner_mode_is /var/lib/yggdrasil/versions "yggdrasil:yggdrasil 755"
check "versions/$YGGDRASIL_VERSION yggdrasil:yggdrasil 755" \
    owner_mode_is "/var/lib/yggdrasil/versions/$YGGDRASIL_VERSION" "yggdrasil:yggdrasil 755"
check "binario yggdrasil:yggdrasil 755" \
    owner_mode_is "/var/lib/yggdrasil/versions/$YGGDRASIL_VERSION/yggdrasil" "yggdrasil:yggdrasil 755"
check "il binario installato è identico a quello del tarball firmato" \
    test "$(sha256sum <"/var/lib/yggdrasil/versions/$YGGDRASIL_VERSION/yggdrasil")" \
    = "$(tar -xzOf "/artifacts/$tarball_name" yggdrasil 2>/dev/null | sha256sum)"
check "current -> versions/$YGGDRASIL_VERSION" \
    test "$(readlink /var/lib/yggdrasil/current)" = "versions/$YGGDRASIL_VERSION"
check "current è di yggdrasil" test "$(stat -c '%U:%G' /var/lib/yggdrasil/current)" = "yggdrasil:yggdrasil"
check "nessun residuo di installazione (current.new, .yggdrasil.new)" \
    test -z "$(find /var/lib/yggdrasil -name 'current.new' -o -name '.yggdrasil.new')"
check "/var/lib/yggdrasil/asterisk yggdrasil:yggdrasil 750" owner_mode_is "$asterisk_data" "yggdrasil:yggdrasil 750"
check "tutto sotto /var/lib/yggdrasil è yggdrasil:yggdrasil (root lì non crea nulla)" all_owned_by_service
# I genitori delle directory su cui root agisce ancora sono di root e non
# scrivibili da altri: l'utente di servizio non può sostituirne le voci.
check "/var/lib root:root 755" owner_mode_is /var/lib "root:root 755"
check "/etc root:root 755" owner_mode_is /etc "root:root 755"
check "/var/log root:root 755" owner_mode_is /var/log "root:root 755"
check "/etc/yggdrasil root:yggdrasil 750" owner_mode_is /etc/yggdrasil "root:yggdrasil 750"
check "/etc/yggdrasil/asterisk yggdrasil:yggdrasil 700" owner_mode_is /etc/yggdrasil/asterisk "yggdrasil:yggdrasil 700"
check "yggdrasil.env root:yggdrasil 640" owner_mode_is "$env_file" "root:yggdrasil 640"
check "config.toml root:yggdrasil 640" owner_mode_is "$config_file" "root:yggdrasil 640"
check "/var/log/yggdrasil yggdrasil:yggdrasil 750" owner_mode_is /var/log/yggdrasil "yggdrasil:yggdrasil 750"
check "yggdrasil.service root:root 644" owner_mode_is /etc/systemd/system/yggdrasil.service "root:root 644"
check "nessun file parziale in /etc/yggdrasil" \
    test -z "$(find /etc/yggdrasil -maxdepth 1 -name '.*' ! -name . -print)"
check "keyring di MongoDB leggibile da tutti nonostante umask 077" \
    owner_mode_is "$(find /usr/share/keyrings -name 'mongodb-server-*.gpg' | head -n 1)" "root:root 644"
check "sorgente apt di MongoDB leggibile da tutti nonostante umask 077" \
    owner_mode_is "$(find /etc/apt/sources.list.d -name 'mongodb-org-*.list' | head -n 1)" "root:root 644"
check "systemctl is-enabled yggdrasil" systemctl -q is-enabled yggdrasil
check "systemctl is-active mongod" systemctl -q is-active mongod

echo "== 7. l'utente di servizio controlla /var/lib/yggdrasil (self-update di ADR-0004), non ciò che è di root"
check "l'utente yggdrasil scrive in /var/lib/yggdrasil/asterisk" \
    as_service_user touch "$asterisk_data/.prova-scrittura"
rm -f "$asterisk_data/.prova-scrittura"
check "l'utente yggdrasil crea e rimuove un file in versions/" \
    as_service_user sh -c 'touch /var/lib/yggdrasil/versions/.prova && rm /var/lib/yggdrasil/versions/.prova'
# La sequenza di ADR-0004: staging in versions/, rename, current ripuntato
# con un secondo rename.
check "l'utente yggdrasil esegue la sequenza del self-update (staging, rename, current ripuntato con rename)" \
    as_service_user sh -euc '
cd /var/lib/yggdrasil
mkdir versions/.staging-prova
cp "versions/$1/yggdrasil" versions/.staging-prova/yggdrasil
mv -T versions/.staging-prova versions/prova-self-update
ln -sfnT versions/prova-self-update current.new
mv -fT current.new current
' sh "$YGGDRASIL_VERSION"
check "dopo la sequenza current -> versions/prova-self-update, con il binario eseguibile" \
    test "$(readlink /var/lib/yggdrasil/current) $(realpath -e /var/lib/yggdrasil/current/yggdrasil)" \
    = "versions/prova-self-update /var/lib/yggdrasil/versions/prova-self-update/yggdrasil"
check "l'utente yggdrasil torna alla versione precedente (rollback: current ripuntato, versione di prova rimossa)" \
    as_service_user sh -euc '
cd /var/lib/yggdrasil
ln -sfnT "versions/$1" current.new
mv -fT current.new current
rm -r versions/prova-self-update
' sh "$YGGDRASIL_VERSION"
check "stato ripristinato: current -> versions/$YGGDRASIL_VERSION, in versions/ solo $YGGDRASIL_VERSION" \
    test "$(readlink /var/lib/yggdrasil/current) $(find /var/lib/yggdrasil/versions -mindepth 1 -maxdepth 1 -printf '%f ')" \
    = "versions/$YGGDRASIL_VERSION $YGGDRASIL_VERSION "
check "l'utente yggdrasil non crea file in /etc/yggdrasil" \
    not as_service_user touch /etc/yggdrasil/intruso
check "l'utente yggdrasil non modifica config.toml" \
    not as_service_user sh -c 'echo "# prova" >> /etc/yggdrasil/config.toml'
check "l'utente yggdrasil non modifica yggdrasil.env" \
    not as_service_user sh -c 'echo "# prova" >> /etc/yggdrasil/yggdrasil.env'
check "l'utente yggdrasil non rinomina /etc/yggdrasil/asterisk (il genitore è di root)" \
    not as_service_user mv /etc/yggdrasil/asterisk /etc/yggdrasil/asterisk.via
check "l'utente yggdrasil non rinomina /var/lib/yggdrasil (il genitore è di root)" \
    not as_service_user mv /var/lib/yggdrasil /var/lib/yggdrasil.via
check "l'utente yggdrasil non rinomina /var/log/yggdrasil (il genitore è di root)" \
    not as_service_user mv /var/log/yggdrasil /var/log/yggdrasil.via
check "l'utente yggdrasil non sostituisce la unit" \
    not as_service_user sh -c 'echo "# prova" >> /etc/systemd/system/yggdrasil.service'
check "nulla è cambiato: nessun 'intruso', nessun '*.via', config.toml e yggdrasil.env senza la riga di prova" \
    test "$(find /etc/yggdrasil /var/lib /var/log -maxdepth 2 \( -name 'intruso*' -o -name '*.via' \) | wc -l) $(grep -c '^# prova$' "$config_file" "$env_file" /etc/systemd/system/yggdrasil.service | tr '\n' ' ')" \
    = "0 $config_file:0 $env_file:0 /etc/systemd/system/yggdrasil.service:0 "

echo "== 8. primo avvio (setup mode)"
check "systemctl start yggdrasil" systemctl start yggdrasil
check "/healthz risponde 200 entro 60 s" wait_for 60 health_is_200
main_pid=$(systemctl show yggdrasil -p MainPID --value)
check "il servizio ha un MainPID (valore: $main_pid)" test "${main_pid:-0}" -gt 0
check "il processo gira come utente yggdrasil" \
    test "$(ps -o user= -p "$main_pid" | tr -d ' ')" = "yggdrasil"

echo "== 9. hardening effettivo (dentro il mount namespace del servizio, da root)"
check "controllo: nel namespace del servizio la scrittura in /var/lib/yggdrasil/asterisk riesce" \
    in_service_namespace touch "$asterisk_data/.prova-namespace"
check "controllo: il file creato nel namespace è visibile da fuori" test -f "$asterisk_data/.prova-namespace"
rm -f "$asterisk_data/.prova-namespace"
check "nel namespace del servizio la scrittura in /usr fallisce" \
    not in_service_namespace touch /usr/.prova-namespace
check "nel namespace del servizio la scrittura in /etc/yggdrasil/config.toml fallisce" \
    not in_service_namespace sh -c 'echo "# prova" >> /etc/yggdrasil/config.toml'
check "nel namespace del servizio la scrittura in /etc/yggdrasil fallisce" \
    not in_service_namespace touch /etc/yggdrasil/.prova-namespace
check "nel namespace del servizio la scrittura in /etc/yggdrasil/yggdrasil.env fallisce" \
    not in_service_namespace sh -c 'echo "# prova" >> /etc/yggdrasil/yggdrasil.env'
check "nel namespace del servizio la scrittura in /var/lib (genitore di /var/lib/yggdrasil) fallisce" \
    not in_service_namespace touch /var/lib/.prova-namespace
# Scelta dell'utente per il self-update di ADR-0004: /var/lib/yggdrasil è
# scrivibile dal servizio.
check "nel namespace del servizio, come utente yggdrasil, si crea un file in versions/" \
    as_service_in_namespace touch /var/lib/yggdrasil/versions/.prova-namespace
check "il file creato dal servizio in versions/ è visibile da fuori, di yggdrasil" \
    owner_mode_is /var/lib/yggdrasil/versions/.prova-namespace "yggdrasil:yggdrasil 644"
check "nel namespace del servizio, come utente yggdrasil, si rimuove il file da versions/" \
    as_service_in_namespace rm /var/lib/yggdrasil/versions/.prova-namespace
check "nel namespace del servizio, come utente yggdrasil, current si ripunta con un rename" \
    as_service_in_namespace sh -euc 'cd /var/lib/yggdrasil && ln -sfnT "versions/$1" current.new && mv -fT current.new current' \
    sh "$YGGDRASIL_VERSION"
check "nel namespace del servizio, come utente yggdrasil, la scrittura in /usr e in config.toml fallisce" \
    not as_service_in_namespace sh -c 'touch /usr/.prova-namespace || echo "# prova" >> /etc/yggdrasil/config.toml'
check "nessun file di prova rimasto, current intatto, config.toml e yggdrasil.env senza la riga di prova" \
    test "$(readlink /var/lib/yggdrasil/current) $(find /usr /etc/yggdrasil /var/lib -maxdepth 3 -name '.prova-namespace' | wc -l) $(grep -c '^# prova$' "$config_file" "$env_file" | tr '\n' ' ')" \
    = "versions/$YGGDRASIL_VERSION 0 $config_file:0 $env_file:0 "
check "ProtectSystem=strict e NoNewPrivileges=yes secondo systemctl show" \
    test "$(systemctl show yggdrasil -p ProtectSystem -p NoNewPrivileges | sort | tr '\n' ' ')" \
    = "NoNewPrivileges=yes ProtectSystem=strict "
check "ReadWritePaths secondo systemctl show" \
    test "$(systemctl show yggdrasil -p ReadWritePaths --value)" \
    = "/var/lib/yggdrasil /etc/yggdrasil/asterisk /var/log/yggdrasil"
check "NoNewPrivs: 1 nel processo del servizio" grep -q '^NoNewPrivs:[[:space:]]*1$' "/proc/$main_pid/status"

echo "== 10. wizard di setup"
form=(-H 'Content-Type: application/x-www-form-urlencoded')
check "POST /setup/platform-admin -> 200" test "$(http_status -X POST "${form[@]}" \
    --data 'display_name=Ops+Root&username=root&password=password123' \
    http://127.0.0.1:8080/setup/platform-admin)" = "200"
check "POST /setup/tenant -> 200" test "$(http_status -X POST "${form[@]}" \
    --data "tenant_slug=$tenant_slug&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123" \
    http://127.0.0.1:8080/setup/tenant)" = "200"
config_status=$(curl -s -o /root/setup-config.body -w '%{http_code}' --max-time 10 \
    -X POST "${form[@]}" --data '' http://127.0.0.1:8080/setup/config || true)
check "POST /setup/config -> 200 (stato $config_status)" test "$config_status" = "200"
check "la risposta dell'ultimo step dice 'Riavvia il servizio'" \
    grep -q 'Riavvia il servizio' /root/setup-config.body
check "la risposta non chiede di aggiornare manualmente MongoDB" \
    not grep -q 'aggiorna manualmente' /root/setup-config.body
check "il servizio termina da solo entro 30 s" wait_for 30 service_is_not_active
check "il servizio è terminato con codice 0" \
    test "$(systemctl show yggdrasil -p ExecMainStatus --value)" = "0"
check "il servizio non è in stato failed" not systemctl -q is-failed yggdrasil

echo "== 11. secondo avvio (servizio completo)"
check "systemctl start yggdrasil" systemctl start yggdrasil
check "/healthz risponde 200 entro 60 s" wait_for 60 health_is_200

echo "== 12. Asterisk scaricato in HTTPS e avviato"
check "platform_config contiene l'URL HTTPS e la versione passati a install.sh" \
    test "$(mongosh --quiet yggdrasil_control --eval \
        'const d = db.platform_config.findOne({_id: "asterisk"}); print(d.download_url + " " + d.version)')" \
    = "$asterisk_url $ASTERISK_VERSION"
check "l'URL di download è https://localhost" test "${asterisk_url#https://localhost:}" != "$asterisk_url"
check "binario di Asterisk $ASTERISK_VERSION installato e processo dell'utente yggdrasil entro 300 s" \
    wait_for 300 asterisk_installed_and_running
check "il server HTTPS ha servito il tarball di Asterisk (GET 200 nel suo log)" \
    grep -q "\"GET /$asterisk_name HTTP/1.1\" 200" /root/https.log
check "il server HTTP in chiaro non ha servito il tarball di Asterisk" \
    not grep -q "GET /$asterisk_name" /root/http.log
running_pid=$(asterisk_pid)
check "il processo asterisk esiste (PID: ${running_pid:-nessuno})" test -n "$running_pid"
check "il processo asterisk esegue il binario scaricato ($asterisk_binary)" \
    test "$(readlink "/proc/$running_pid/exe")" = "$asterisk_binary"

echo "== 13. ARI"
ari_credentials=$(read_ari_credentials)
check "credenziali ARI lette da yggdrasil_control.platform_config" test -n "$ari_credentials"
ari_password=${ari_credentials#*:}
check "GET /ari/asterisk/info -> 200 entro 60 s" wait_for 60 ari_info_is_200
reported_version=$(ari_system_version)
check "system.version di /ari/asterisk/info è $ASTERISK_VERSION (riportata: ${reported_version:-nessuna})" \
    test "$reported_version" = "$ASTERISK_VERSION"

echo "== 14. stabilità"
pid_before=$(asterisk_pid)
check "il processo asterisk esiste prima dell'attesa (PID: ${pid_before:-nessuno})" test -n "$pid_before"
sleep 35
check "PID di asterisk invariato dopo 35 s ($pid_before)" test "$(asterisk_pid)" = "$pid_before"
check "NRestarts = 0" test "$(systemctl show yggdrasil -p NRestarts --value)" = "0"

echo "== 15. moduli e file generati da telephony"
for module in pbx_config.so app_queue.so res_pjsip.so; do
    check "modulo $module in stato Running" module_is_running "$module"
done
for conf in pjsip.conf extensions.conf queues.conf; do
    check "/etc/yggdrasil/asterisk/$conf esiste" test -f "/etc/yggdrasil/asterisk/$conf"
done
check "extensions.conf contiene il contesto [tenant-$tenant_slug] del tenant creato dal wizard" \
    grep -qxF "[tenant-$tenant_slug]" /etc/yggdrasil/asterisk/extensions.conf

echo "== 16. SIP"
ss -lunp >/root/ss.txt 2>&1 || true
check "porta UDP 5060 in ascolto, del processo asterisk" \
    grep -Eq ':5060[[:space:]].*users:\(\("asterisk",' /root/ss.txt

echo "== 17. idempotenza e aggiornamento (seconda esecuzione, su permessi di una vecchia installazione)"
# Proprietario e modo di /var/lib/yggdrasil lasciati da una versione
# precedente di install.sh: la seconda esecuzione deve correggerli.
chown root:root /var/lib/yggdrasil
chmod 0755 /var/lib/yggdrasil
sums_before=$(sha256sum "$env_file" "$config_file")
second_status=0
run_install "$PUBLIC_KEY_B64" /root/install-2.log || second_status=$?
if [ "$second_status" -ne 0 ]; then
    tail -n 40 /root/install-2.log
fi
check "seconda esecuzione di install.sh: codice 0 (codice $second_status)" test "$second_status" -eq 0
check "yggdrasil.env e config.toml invariati" test "$(sha256sum "$env_file" "$config_file")" = "$sums_before"
check "/var/lib/yggdrasil riportato a yggdrasil:yggdrasil 750" \
    owner_mode_is /var/lib/yggdrasil "yggdrasil:yggdrasil 750"
check "dopo la seconda esecuzione tutto sotto /var/lib/yggdrasil è ancora yggdrasil:yggdrasil" all_owned_by_service
check "dopo la seconda esecuzione il binario è 755 e current -> versions/$YGGDRASIL_VERSION" \
    test "$(stat -c %a "/var/lib/yggdrasil/versions/$YGGDRASIL_VERSION/yggdrasil") $(readlink /var/lib/yggdrasil/current)" \
    = "755 versions/$YGGDRASIL_VERSION"
check "messaggio della seconda esecuzione: binario aggiornato" \
    grep -q 'il binario è stato aggiornato alla versione' /root/install-2.log
check "messaggio della seconda esecuzione: serve 'systemctl restart yggdrasil'" \
    grep -q '^  systemctl restart yggdrasil$' /root/install-2.log
check "messaggio della seconda esecuzione: non ripete start, wizard e tunnel" \
    not grep -Eq 'systemctl start yggdrasil|wizard|ssh -L' /root/install-2.log
check "messaggio della seconda esecuzione: avviso che --asterisk-* sono ignorati" \
    grep -q 'i parametri --asterisk-\* sono stati ignorati' /root/install-2.log
check "install.sh non ha riavviato il servizio (PID di asterisk invariato: $pid_before)" \
    test "$(asterisk_pid)" = "$pid_before"
check "systemctl restart yggdrasil" systemctl restart yggdrasil
check "/healthz risponde 200 entro 60 s dopo il riavvio" wait_for 60 health_is_200
check "ARI risponde 200 entro 60 s dopo il riavvio" wait_for 60 ari_info_is_200

echo "== 18. stop"
check "systemctl stop yggdrasil" systemctl stop yggdrasil
check "nessun processo asterisk entro 35 s" wait_for 35 no_asterisk_process
check "il servizio si è fermato senza errore" not systemctl -q is-failed yggdrasil

echo "== 19. prova di sicurezza: l'utente di servizio piazza symlink, root esegue install.sh, il bersaglio di root resta intatto"
# Ultima fase che tocca l'installazione: lo stato viene ripristinato dopo
# ogni caso e ricontrollato alla fine. Il bersaglio è una directory di root
# raggiungibile dall'utente yggdrasil (/opt è attraversabile) ma non sua: a
# proteggerla non è un percorso irraggiungibile, sono i privilegi con cui
# install.sh opera sotto /var/lib/yggdrasil.
mkdir -m 0700 "$target"
echo "contenuto di root" >"$target/sentinella"
chmod 0600 "$target/sentinella"
# mtime nel passato: una modifica della directory si vede anche entro lo
# stesso secondo.
touch -d '2020-01-01 00:00:00' "$target/sentinella" "$target"
target_before=$(target_snapshot)
check "controllo: il bersaglio è root:root 700 con la sola sentinella" \
    test "$(stat -c '%U:%G %a' "$target") $(find "$target" -mindepth 1 -printf '%f ')" = "root:root 700 sentinella "
check "controllo: l'utente yggdrasil non scrive nel bersaglio" not as_service_user touch "$target/intruso"

# security_case <nome> <file di log> <codice atteso>: esegue install.sh da
# root e verifica PRIMA DI TUTTO che il bersaglio sia intatto, qualunque sia
# l'esito; poi che l'esito sia quello atteso.
security_case() {
    local status=0
    run_install "$PUBLIC_KEY_B64" "$2" || status=$?
    check "$1: il bersaglio di root è intatto (proprietario, modo, mtime, elenco dei file, sentinella)" \
        test "$(target_snapshot)" = "$target_before"
    check "$1: install.sh esce con codice $3 (codice $status)" test "$status" -eq "$3"
}

check "caso 1: l'utente yggdrasil sostituisce versions con un symlink al bersaglio" \
    as_service_user sh -euc 'cd /var/lib/yggdrasil && mv -T versions versions.vero && ln -s "$1" versions' sh "$target"
security_case "versions come symlink" /root/install-sicurezza-versions.log 1
check "versions come symlink: l'errore del comando dell'utente yggdrasil è ristampato da root nel log" \
    grep -q "^install: cannot change permissions of 'versions': Operation not permitted$" \
    /root/install-sicurezza-versions.log
check "versions come symlink: il messaggio nomina il percorso" \
    grep -q '/var/lib/yggdrasil/versions è un symlink dove è attesa una directory' /root/install-sicurezza-versions.log
check "versions come symlink: ripristino come utente yggdrasil" \
    as_service_user sh -euc 'cd /var/lib/yggdrasil && rm versions && mv -T versions.vero versions'

check "caso 2: l'utente yggdrasil sostituisce versions/$YGGDRASIL_VERSION con un symlink al bersaglio" \
    as_service_user sh -euc 'cd /var/lib/yggdrasil/versions && mv -T "$2" "$2.vero" && ln -s "$1" "$2"' \
    sh "$target" "$YGGDRASIL_VERSION"
security_case "versions/$YGGDRASIL_VERSION come symlink" /root/install-sicurezza-versione.log 1
check "versions/$YGGDRASIL_VERSION come symlink: il messaggio nomina il percorso" \
    grep -q "/var/lib/yggdrasil/versions/$YGGDRASIL_VERSION è un symlink dove è attesa una directory" \
    /root/install-sicurezza-versione.log
check "versions/$YGGDRASIL_VERSION come symlink: ripristino come utente yggdrasil" \
    as_service_user sh -euc 'cd /var/lib/yggdrasil/versions && rm "$1" && mv -T "$1.vero" "$1"' sh "$YGGDRASIL_VERSION"

check "caso 3: l'utente yggdrasil sostituisce asterisk con un symlink al bersaglio" \
    as_service_user sh -euc 'cd /var/lib/yggdrasil && mv -T asterisk asterisk.vero && ln -s "$1" asterisk' sh "$target"
security_case "asterisk come symlink" /root/install-sicurezza-asterisk.log 1
check "asterisk come symlink: il messaggio nomina il percorso" \
    grep -q '/var/lib/yggdrasil/asterisk è un symlink dove è attesa una directory' /root/install-sicurezza-asterisk.log
check "asterisk come symlink: ripristino come utente yggdrasil" \
    as_service_user sh -euc 'cd /var/lib/yggdrasil && rm asterisk && mv -T asterisk.vero asterisk'

# current e current.new verso il bersaglio: il symlink viene sostituito, mai
# seguito, quindi install.sh riesce e ripunta current. Questo caso prova le
# opzioni -n e -T di ln e mv, non il modello dei privilegi: passerebbe anche
# se le stesse operazioni fossero eseguite da root.
check "caso 4: l'utente yggdrasil punta current e current.new al bersaglio" \
    as_service_user sh -euc 'cd /var/lib/yggdrasil && ln -sfnT "$1" current && ln -sfnT "$1" current.new' sh "$target"
security_case "current e current.new verso il bersaglio" /root/install-sicurezza-current.log 0
check "current e current.new verso il bersaglio: current ripuntato a versions/$YGGDRASIL_VERSION, current.new sparito" \
    test "$(readlink /var/lib/yggdrasil/current) $(find /var/lib/yggdrasil -maxdepth 1 -name current.new | wc -l)" \
    = "versions/$YGGDRASIL_VERSION 0"
check "dopo i quattro casi tutto sotto /var/lib/yggdrasil è yggdrasil:yggdrasil e nulla è rimasto (*.vero)" \
    test "$(all_owned_by_service && find /var/lib/yggdrasil -maxdepth 2 -name '*.vero' | wc -l)" = "0"

# Dove root scrive ancora (/etc/yggdrasil è di root, il servizio non può
# piazzarvi nulla: lo fa il test da root) il symlink è rifiutato.
mv /etc/yggdrasil/asterisk /etc/yggdrasil/asterisk.vero
ln -s "$target" /etc/yggdrasil/asterisk
symlink_status=0
run_install "$PUBLIC_KEY_B64" /root/install-symlink-etc.log || symlink_status=$?
check "/etc/yggdrasil/asterisk come symlink: install.sh esce con codice 1 (codice $symlink_status)" \
    test "$symlink_status" -eq 1
check "/etc/yggdrasil/asterisk come symlink: il messaggio nomina il percorso e il motivo" \
    grep -q '^errore: /etc/yggdrasil/asterisk è un symlink dove è attesa una directory' \
    /root/install-symlink-etc.log
check "/etc/yggdrasil/asterisk come symlink: il bersaglio di root è intatto" \
    test "$(target_snapshot)" = "$target_before"
rm /etc/yggdrasil/asterisk
mv /etc/yggdrasil/asterisk.vero /etc/yggdrasil/asterisk

check "stato ripristinato: systemctl start yggdrasil" systemctl start yggdrasil
check "/healthz risponde 200 entro 60 s dopo il ripristino" wait_for 60 health_is_200
check "ARI risponde 200 entro 60 s dopo il ripristino" wait_for 60 ari_info_is_200
check "systemctl stop yggdrasil" systemctl stop yggdrasil
check "nessun processo asterisk entro 35 s" wait_for 35 no_asterisk_process
check "a fine test tutto sotto /var/lib/yggdrasil è yggdrasil:yggdrasil" all_owned_by_service

echo "== 20. nessun descrittore di root passato ai processi dell'utente di servizio"
# Il servizio è fermo: l'unico figlio di runuser dell'utente yggdrasil è lo
# script che install.sh esegue. Una sonda (root) ne legge /proc/PID/fd
# appena compare, senza fermarlo (uno SIGSTOP al figlio ferma anche runuser,
# che poi non riparte da solo). Una fotografia dei descrittori è una sola
# lettura: viene accettata solo se due letture consecutive coincidono, se no
# la sonda riprova. install.sh gira con stdout e stderr su un file di root e
# con un descrittore in più (7) aperto in scrittura su un altro file di root:
# nessuno dei due deve arrivare al processo dell'utente di servizio.
check "controllo: nessun processo dell'utente yggdrasil prima della prova" \
    test -z "$(pgrep -u yggdrasil || true)"
install -m 0600 /dev/null /root/descrittore-di-root
probe=/root/descrittori.txt
: >"$probe"
# fd_snapshot <PID>: "numero destinazione" per ogni descrittore, una riga
# ciascuno. Una fotografia è un solo processo (find), con l'elenco e la
# lettura dei link ravvicinati: un ciclo con un readlink per descrittore
# elencava i nomi prima di una redirezione e li leggeva dopo, perdendo il
# descrittore nato nel frattempo. `|| true`: se il PID sparisce, pipefail non
# deve fermare la sonda.
fd_snapshot() {
    find "/proc/$1/fd" -mindepth 1 -maxdepth 1 -printf '%f %l\n' 2>/dev/null | sort || true
}
(
    while [ ! -e /root/sonda-ferma ]; do
        # Solo il figlio diretto di runuser: i figli di quello sh (per
        # esempio prima dell'exec di cat) hanno le redirezioni dello script.
        pid=""
        parents=$(pgrep -x runuser -d, || true)
        if [ -n "$parents" ]; then
            pid=$(pgrep -u yggdrasil -x sh -P "$parents" | head -n 1 || true)
        fi
        if [ -n "$pid" ]; then
            # Accettata solo se due letture consecutive coincidono: lo script
            # osservato cambia i propri descrittori mentre gira (dash, quando
            # applica una redirezione, ne salva una copia da 10 in su).
            first=$(fd_snapshot "$pid")
            second=$(fd_snapshot "$pid")
            if [ -z "$first" ] || [ "$first" != "$second" ]; then
                continue
            fi
            printf '%s\n' "$first" >"$probe.parziale"
            # Il descrittore 2 della stessa fotografia, non una nuova lettura.
            out_dir=$(dirname "$(sed -n 's/^2 //p' "$probe.parziale" | grep . || echo /nessuno)")
            printf 'directory-di-stderr %s\n' "$(stat -c '%U:%G %a' "$out_dir" 2>/dev/null || echo sconosciuta)" \
                >>"$probe.parziale"
            if grep -q '^0 ' "$probe.parziale" && grep -q '^directory-di-stderr [a-z]*:' "$probe.parziale"; then
                mv "$probe.parziale" "$probe"
                break
            fi
        fi
    done
) &
probe_pid=$!
fd_status=0
run_install "$PUBLIC_KEY_B64" /root/install-descrittori.log "" 7>>/root/descrittore-di-root || fd_status=$?
touch /root/sonda-ferma
wait "$probe_pid" 2>/dev/null || true
sed 's/^/   sonda: /' "$probe"
check "la sonda ha osservato il processo sh dell'utente yggdrasil durante install.sh" \
    grep -q '^0 ' "$probe"
# Ammessi: i due file della directory temporanea di root che il wrapper passa
# (binario sullo stdin, file di output) e il file che lo script stesso apre,
# come utente yggdrasil, sotto /var/lib/yggdrasil. dash applica le redirezioni
# di un comando nel processo dello script e tiene una copia dello stdout
# originale su un descrittore da 10 in su: per questo si controlla dove punta
# ogni descrittore, non solo il suo numero.
tmp_re='/tmp/tmp\.[A-Za-z0-9]+'
own_re="/var/lib/yggdrasil/versions/${YGGDRASIL_VERSION//./\\.}/\\.yggdrasil\\.new"
check "ogni descrittore punta a un file della directory temporanea di root o al file che lo script apre sotto /var/lib/yggdrasil" \
    test "$(grep -E '^[0-9]+ ' "$probe" | grep -Evc "^[0-9]+ ($tmp_re/extract/yggdrasil|$tmp_re/service-output|$own_re)\$")" = "0"
check "i descrittori 0, 1 e 2 sono aperti" \
    test "$(grep -Ec '^[012] ' "$probe")" = "3"
check "descrittore 0: il binario estratto, nella directory temporanea di root" \
    grep -Eq "^0 $tmp_re/extract/yggdrasil\$" "$probe"
check "descrittore 2: il file di output nella directory temporanea di root" \
    grep -Eq "^2 $tmp_re/service-output\$" "$probe"
check "lo stdout ricevuto dal wrapper (descrittore 1, o la copia che dash ne tiene) è lo stesso file di output" \
    test "$(grep -Ec "^[0-9]+ $tmp_re/service-output\$" "$probe")" = "2"
check "la directory temporanea è root:root 700 (l'utente di servizio non la attraversa)" \
    grep -qx 'directory-di-stderr root:root 700' "$probe"
check "nessun descrittore verso il log di root, il file di root, un terminale, una pipe o un socket" \
    not grep -Eq 'install-descrittori|descrittore-di-root|/dev/(pts|tty|console)|pipe:|socket:' "$probe"
check "install.sh esce con codice 0 (codice $fd_status)" test "$fd_status" -eq 0
check "il file di root del descrittore 7 è rimasto vuoto" test ! -s /root/descrittore-di-root
check "dopo la prova current -> versions/$YGGDRASIL_VERSION e tutto è di yggdrasil" \
    test "$(all_owned_by_service && readlink /var/lib/yggdrasil/current)" = "versions/$YGGDRASIL_VERSION"

echo "== 21. permessi e segreti"
env_mode=$(stat -c %a "$env_file")
check "yggdrasil.env non leggibile da 'other' (modo $env_mode)" test "${env_mode: -1}" = "0"
journalctl --no-pager >/root/journal.txt 2>&1
sleep 1
check "nessun segreto (chiave di sessione, password ARI) nei log del test, di install.sh, del servizio e nel journal" \
    secrets_absent "$test_log" /root/install-negativa.log /root/install-manomesso.log /root/install-1.log \
    /root/install-2.log /root/install-sicurezza-versions.log /root/install-sicurezza-versione.log \
    /root/install-sicurezza-asterisk.log /root/install-sicurezza-current.log /root/install-descrittori.log \
    /root/install-symlink-etc.log /root/journal.txt /var/log/yggdrasil/yggdrasil.log /root/setup-config.body

echo "test di installazione superato"
