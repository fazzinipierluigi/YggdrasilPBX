#!/usr/bin/env bash
# Eseguito DENTRO il container di test (Debian 12 con systemd), come root, da
# packaging/install-test.sh. Variabili attese: VERIFY_TOOL_SHA256,
# PUBLIC_KEY_B64, ASTERISK_VERSION, YGGDRASIL_VERSION. Gli artefatti sono in
# /artifacts (sola lettura).
#   in-container-test.sh               esegue il test
#   in-container-test.sh --diagnostica stampa journal e log, segreti oscurati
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
(umask 077 && run_install "$PUBLIC_KEY_B64" /root/install-1.log) || install_status=$?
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

echo "== 6. proprietari, modi, unit, MongoDB"
check "/var/lib/yggdrasil root:root 755" owner_mode_is /var/lib/yggdrasil "root:root 755"
check "/var/lib/yggdrasil/versions root:root 755" owner_mode_is /var/lib/yggdrasil/versions "root:root 755"
check "versions/$YGGDRASIL_VERSION root:root 755" \
    owner_mode_is "/var/lib/yggdrasil/versions/$YGGDRASIL_VERSION" "root:root 755"
check "binario root:root 755" \
    owner_mode_is "/var/lib/yggdrasil/versions/$YGGDRASIL_VERSION/yggdrasil" "root:root 755"
check "current -> versions/$YGGDRASIL_VERSION" \
    test "$(readlink /var/lib/yggdrasil/current)" = "versions/$YGGDRASIL_VERSION"
check "current è di root" test "$(stat -c '%U:%G' /var/lib/yggdrasil/current)" = "root:root"
check "/var/lib/yggdrasil/asterisk yggdrasil:yggdrasil 750" owner_mode_is "$asterisk_data" "yggdrasil:yggdrasil 750"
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

echo "== 7. l'utente di servizio non controlla /var/lib/yggdrasil"
check "controllo: l'utente yggdrasil scrive in /var/lib/yggdrasil/asterisk" \
    as_service_user touch "$asterisk_data/.prova-scrittura"
rm -f "$asterisk_data/.prova-scrittura"
check "l'utente yggdrasil non crea file in /var/lib/yggdrasil" \
    not as_service_user touch /var/lib/yggdrasil/intruso
check "l'utente yggdrasil non crea symlink in /var/lib/yggdrasil" \
    not as_service_user ln -s /tmp /var/lib/yggdrasil/intruso
check "l'utente yggdrasil non sostituisce current" \
    not as_service_user ln -sfn /tmp /var/lib/yggdrasil/current
check "l'utente yggdrasil non rinomina versions" \
    not as_service_user mv /var/lib/yggdrasil/versions /var/lib/yggdrasil/versions.via
check "l'utente yggdrasil non rinomina asterisk" \
    not as_service_user mv "$asterisk_data" /var/lib/yggdrasil/asterisk.via
check "l'utente yggdrasil non scrive in versions/$YGGDRASIL_VERSION" \
    not as_service_user touch "/var/lib/yggdrasil/versions/$YGGDRASIL_VERSION/intruso"
check "nulla è cambiato: current -> versions/$YGGDRASIL_VERSION, nessun 'intruso'" \
    test "$(readlink /var/lib/yggdrasil/current) $(find /var/lib/yggdrasil -name 'intruso*' -o -name '*.via' | wc -l)" \
    = "versions/$YGGDRASIL_VERSION 0"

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
check "nel namespace del servizio la scrittura in /var/lib/yggdrasil/current fallisce" \
    not in_service_namespace touch /var/lib/yggdrasil/current/.prova-namespace
check "nel namespace del servizio la sostituzione di /var/lib/yggdrasil/current fallisce" \
    not in_service_namespace ln -sfn /tmp /var/lib/yggdrasil/current
check "nel namespace del servizio la scrittura in /var/lib/yggdrasil fallisce" \
    not in_service_namespace touch /var/lib/yggdrasil/.prova-namespace
check "nessun file di prova rimasto, current intatto" \
    test "$(readlink /var/lib/yggdrasil/current) $(find /usr /var/lib/yggdrasil -maxdepth 3 -name '.prova-namespace' | wc -l)" \
    = "versions/$YGGDRASIL_VERSION 0"
check "ProtectSystem=strict e NoNewPrivileges=yes secondo systemctl show" \
    test "$(systemctl show yggdrasil -p ProtectSystem -p NoNewPrivileges | sort | tr '\n' ' ')" \
    = "NoNewPrivileges=yes ProtectSystem=strict "
check "ReadWritePaths secondo systemctl show" \
    test "$(systemctl show yggdrasil -p ReadWritePaths --value)" \
    = "/var/lib/yggdrasil/asterisk /etc/yggdrasil/asterisk /var/log/yggdrasil"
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
# Stato lasciato dalle versioni precedenti di install.sh: la seconda
# esecuzione deve correggerlo.
chown yggdrasil:yggdrasil /var/lib/yggdrasil
chmod 0750 /var/lib/yggdrasil
sums_before=$(sha256sum "$env_file" "$config_file")
second_status=0
run_install "$PUBLIC_KEY_B64" /root/install-2.log || second_status=$?
if [ "$second_status" -ne 0 ]; then
    tail -n 40 /root/install-2.log
fi
check "seconda esecuzione di install.sh: codice 0 (codice $second_status)" test "$second_status" -eq 0
check "yggdrasil.env e config.toml invariati" test "$(sha256sum "$env_file" "$config_file")" = "$sums_before"
check "/var/lib/yggdrasil riportato a root:root 755" owner_mode_is /var/lib/yggdrasil "root:root 755"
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

echo "== 19. symlink al posto delle directory di installazione: install.sh rifiuta"
# Ultima fase che tocca l'installazione: lo stato viene ripristinato dopo
# ogni caso e ricontrollato alla fine.
target=/root/bersaglio
mkdir "$target"
mv /var/lib/yggdrasil/versions /var/lib/yggdrasil/versions.vero
ln -s "$target" /var/lib/yggdrasil/versions
symlink_status=0
run_install "$PUBLIC_KEY_B64" /root/install-symlink-versions.log || symlink_status=$?
check "versions come symlink: install.sh esce con codice 1 (codice $symlink_status)" test "$symlink_status" -eq 1
check "versions come symlink: il messaggio nomina il percorso e il motivo" \
    grep -q '^errore: /var/lib/yggdrasil/versions è un symlink dove è attesa una directory' \
    /root/install-symlink-versions.log
check "versions come symlink: il bersaglio del symlink è rimasto vuoto" \
    test -z "$(find "$target" -mindepth 1 -print -quit)"
rm /var/lib/yggdrasil/versions
mv /var/lib/yggdrasil/versions.vero /var/lib/yggdrasil/versions

ln -sfn "$target" /var/lib/yggdrasil/current
symlink_status=0
run_install "$PUBLIC_KEY_B64" /root/install-symlink-current.log || symlink_status=$?
check "current fuori da versions/: install.sh esce con codice 1 (codice $symlink_status)" test "$symlink_status" -eq 1
check "current fuori da versions/: il messaggio nomina il percorso e il motivo" \
    grep -q '^errore: /var/lib/yggdrasil/current è un symlink che non punta dentro versions/' \
    /root/install-symlink-current.log
check "current fuori da versions/: il bersaglio è rimasto vuoto e current non è stato toccato" \
    test "$(readlink /var/lib/yggdrasil/current) $(find "$target" -mindepth 1 | wc -l)" = "$target 0"
ln -sfn "versions/$YGGDRASIL_VERSION" /var/lib/yggdrasil/current

mv /etc/yggdrasil/asterisk /etc/yggdrasil/asterisk.vero
ln -s "$target" /etc/yggdrasil/asterisk
symlink_status=0
run_install "$PUBLIC_KEY_B64" /root/install-symlink-etc.log || symlink_status=$?
check "/etc/yggdrasil/asterisk come symlink: install.sh esce con codice 1 (codice $symlink_status)" \
    test "$symlink_status" -eq 1
check "/etc/yggdrasil/asterisk come symlink: bersaglio vuoto, proprietario invariato" \
    test "$(stat -c '%U:%G' "$target") $(find "$target" -mindepth 1 | wc -l)" = "root:root 0"
rm /etc/yggdrasil/asterisk
mv /etc/yggdrasil/asterisk.vero /etc/yggdrasil/asterisk

check "stato ripristinato: systemctl start yggdrasil" systemctl start yggdrasil
check "/healthz risponde 200 entro 60 s dopo il ripristino" wait_for 60 health_is_200
check "ARI risponde 200 entro 60 s dopo il ripristino" wait_for 60 ari_info_is_200
check "systemctl stop yggdrasil" systemctl stop yggdrasil
check "nessun processo asterisk entro 35 s" wait_for 35 no_asterisk_process

echo "== 20. permessi e segreti"
env_mode=$(stat -c %a "$env_file")
check "yggdrasil.env non leggibile da 'other' (modo $env_mode)" test "${env_mode: -1}" = "0"
journalctl --no-pager >/root/journal.txt 2>&1
sleep 1
check "nessun segreto (chiave di sessione, password ARI) nei log del test, di install.sh, del servizio e nel journal" \
    secrets_absent "$test_log" /root/install-negativa.log /root/install-manomesso.log /root/install-1.log \
    /root/install-2.log /root/install-symlink-versions.log /root/install-symlink-current.log \
    /root/install-symlink-etc.log /root/journal.txt /var/log/yggdrasil/yggdrasil.log /root/setup-config.body

echo "test di installazione superato"
