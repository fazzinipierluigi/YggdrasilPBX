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
cleanup() {
    if [ -n "$http_pid" ]; then
        kill "$http_pid" 2>/dev/null || true
        wait "$http_pid" 2>/dev/null || true
    fi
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

# Le credenziali ARI passano a curl sullo stdin (-K -): mai negli argomenti.
ari_credentials=""
ari_curl() {
    printf 'user = "%s"\n' "$ari_credentials" | curl -s --max-time 5 -K - "$@"
}

ari_info_is_200() {
    [ "$(ari_curl -o /dev/null -w '%{http_code}' "$ari_url/asterisk/info" || true)" = "200" ]
}

owner_mode_is() {
    local actual
    actual=$(stat -c '%U:%G %a' "$1" 2>/dev/null) || return 1
    if [ "$actual" != "$2" ]; then
        echo "   $1: trovato '$actual', atteso '$2'"
        return 1
    fi
}

asterisk_pid() {
    pgrep -x asterisk -u yggdrasil | head -n 1
}

asterisk_binary="$asterisk_data/versions/asterisk/$ASTERISK_VERSION/asterisk"
asterisk_installed_and_running() {
    [ -x "$asterisk_binary" ] && [ -n "$(asterisk_pid)" ]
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

# secrets_absent <file…>: né la chiave di sessione né la password ARI.
secrets_absent() {
    local f
    for f in "$@"; do
        if grep -qF -- "$session_key" "$f" || grep -qF -- "$ari_password" "$f"; then
            echo "   segreto trovato in $f"
            return 1
        fi
    done
}

base_url=http://127.0.0.1:18080
tarball_name="yggdrasil-${YGGDRASIL_VERSION}-linux-x86_64.tar.gz"
asterisk_url="$base_url/asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"

# run_install <chiave pubblica della release> <file di log>
run_install() {
    bash /artifacts/install.sh \
        --tarball "$base_url/$tarball_name" \
        --verify-tool "$base_url/yggdrasil-sign-linux-x86_64" \
        --verify-tool-sha256 "$VERIFY_TOOL_SHA256" \
        --public-key "$1" \
        --asterisk-url "$asterisk_url" \
        --asterisk-version "$ASTERISK_VERSION" \
        --asterisk-public-key "$PUBLIC_KEY_B64" >"$2" 2>&1
}

echo "== 1. server HTTP locale per gli artefatti"
python3 -m http.server 18080 --bind 127.0.0.1 --directory /artifacts >/root/http.log 2>&1 &
http_pid=$!
check "il server degli artefatti risponde" \
    wait_for 20 curl -fs -o /dev/null --max-time 5 "$base_url/install.sh"

echo "== 2. prova negativa: chiave pubblica diversa"
wrong_key=$(head -c 32 /dev/urandom | base64 -w0)
negative_status=0
run_install "$wrong_key" /root/install-negativa.log || negative_status=$?
check "install.sh con una chiave diversa esce con codice diverso da 0 (codice $negative_status)" \
    test "$negative_status" -ne 0
check "il messaggio è 'verifica della firma del tarball fallita'" \
    grep -q 'verifica della firma del tarball fallita' /root/install-negativa.log
check "/var/lib/yggdrasil/current non esiste" test ! -e /var/lib/yggdrasil/current
check "l'utente yggdrasil non esiste" not getent passwd yggdrasil
check "/etc/yggdrasil non esiste" test ! -e /etc/yggdrasil

echo "== 3. installazione (con umask 077, il caso più restrittivo per root)"
install_status=0
(umask 077 && run_install "$PUBLIC_KEY_B64" /root/install-1.log) || install_status=$?
if [ "$install_status" -ne 0 ]; then
    tail -n 40 /root/install-1.log
fi
check "install.sh esce con codice 0 (codice $install_status)" test "$install_status" -eq 0
session_key=$(read_session_key)
check "la chiave di sessione è stata generata" test -n "$session_key"
check "il log di installazione non contiene la chiave di sessione" \
    not grep -qF -- "$session_key" /root/install-1.log
check "il log di installazione non contiene 'mongodb://'" \
    not grep -q 'mongodb://' /root/install-1.log

echo "== 4. proprietari, modi, unit, MongoDB"
check "/var/lib/yggdrasil yggdrasil:yggdrasil 750" owner_mode_is /var/lib/yggdrasil "yggdrasil:yggdrasil 750"
check "binario root:root 755" \
    owner_mode_is "/var/lib/yggdrasil/versions/$YGGDRASIL_VERSION/yggdrasil" "root:root 755"
check "current -> versions/$YGGDRASIL_VERSION" \
    test "$(readlink /var/lib/yggdrasil/current)" = "versions/$YGGDRASIL_VERSION"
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

echo "== 5. primo avvio (setup mode)"
check "systemctl start yggdrasil" systemctl start yggdrasil
check "/healthz risponde 200 entro 60 s" wait_for 60 health_is_200
main_pid=$(systemctl show yggdrasil -p MainPID --value)
check "il processo gira come utente yggdrasil" \
    test "$(ps -o user= -p "$main_pid" | tr -d ' ')" = "yggdrasil"

echo "== 6. wizard di setup"
form=(-H 'Content-Type: application/x-www-form-urlencoded')
check "POST /setup/platform-admin -> 200" test "$(http_status -X POST "${form[@]}" \
    --data 'display_name=Ops+Root&username=root&password=password123' \
    http://127.0.0.1:8080/setup/platform-admin)" = "200"
check "POST /setup/tenant -> 200" test "$(http_status -X POST "${form[@]}" \
    --data 'tenant_slug=acme&tenant_name=Acme&display_name=Mario+Rossi&username=mrossi&password=password123' \
    http://127.0.0.1:8080/setup/tenant)" = "200"
config_status=$(curl -s -o /root/setup-config.body -w '%{http_code}' --max-time 10 \
    -X POST "${form[@]}" --data '' http://127.0.0.1:8080/setup/config || true)
check "POST /setup/config -> 200 (stato $config_status)" test "$config_status" = "200"
check "la risposta non chiede di aggiornare manualmente MongoDB" \
    not grep -q 'aggiorna manualmente' /root/setup-config.body
check "il servizio termina da solo entro 30 s" wait_for 30 service_is_not_active
check "il servizio è terminato con codice 0" \
    test "$(systemctl show yggdrasil -p ExecMainStatus --value)" = "0"
check "il servizio non è in stato failed" not systemctl -q is-failed yggdrasil

echo "== 7. secondo avvio (servizio completo)"
check "systemctl start yggdrasil" systemctl start yggdrasil
check "/healthz risponde 200 entro 60 s" wait_for 60 health_is_200

echo "== 8. Asterisk scaricato e avviato"
check "binario di Asterisk $ASTERISK_VERSION installato e processo dell'utente yggdrasil entro 300 s" \
    wait_for 300 asterisk_installed_and_running

echo "== 9. ARI"
ari_credentials=$(read_ari_credentials)
check "credenziali ARI lette da yggdrasil_control.platform_config" test -n "$ari_credentials"
ari_password=${ari_credentials#*:}
check "platform_config contiene l'URL e la versione passati a install.sh" \
    test "$(mongosh --quiet yggdrasil_control --eval \
        'const d = db.platform_config.findOne({_id: "asterisk"}); print(d.download_url + " " + d.version)')" \
    = "$asterisk_url $ASTERISK_VERSION"
check "GET /ari/asterisk/info -> 200 entro 60 s" wait_for 60 ari_info_is_200

echo "== 10. stabilità"
pid_before=$(asterisk_pid)
sleep 35
check "PID di asterisk invariato dopo 35 s ($pid_before)" test "$(asterisk_pid)" = "$pid_before"
check "NRestarts = 0" test "$(systemctl show yggdrasil -p NRestarts --value)" = "0"

echo "== 11. moduli"
for module in pbx_config.so app_queue.so res_pjsip.so; do
    check "modulo $module in stato Running" module_is_running "$module"
done

echo "== 12. SIP"
check "porta UDP 5060 in ascolto" bash -c "ss -lun | grep -Eq ':5060[[:space:]]'"

echo "== 13. idempotenza"
sums_before=$(sha256sum "$env_file" "$config_file")
second_status=0
run_install "$PUBLIC_KEY_B64" /root/install-2.log || second_status=$?
if [ "$second_status" -ne 0 ]; then
    tail -n 40 /root/install-2.log
fi
check "seconda esecuzione di install.sh: codice 0 (codice $second_status)" test "$second_status" -eq 0
check "yggdrasil.env e config.toml invariati" test "$(sha256sum "$env_file" "$config_file")" = "$sums_before"
check "systemctl restart yggdrasil" systemctl restart yggdrasil
check "/healthz risponde 200 entro 60 s dopo il riavvio" wait_for 60 health_is_200
check "ARI risponde 200 entro 60 s dopo il riavvio" wait_for 60 ari_info_is_200

echo "== 14. stop"
check "systemctl stop yggdrasil" systemctl stop yggdrasil
check "nessun processo asterisk entro 35 s" wait_for 35 no_asterisk_process
check "il servizio si è fermato senza errore" not systemctl -q is-failed yggdrasil

echo "== 15. permessi e segreti"
env_mode=$(stat -c %a "$env_file")
check "yggdrasil.env non leggibile da 'other' (modo $env_mode)" test "${env_mode: -1}" = "0"
journalctl --no-pager >/root/journal.txt 2>&1
sleep 1
check "nessun segreto (chiave di sessione, password ARI) nei log del test, di install.sh, del servizio e nel journal" \
    secrets_absent "$test_log" /root/install-negativa.log /root/install-1.log /root/install-2.log \
    /root/journal.txt /var/log/yggdrasil/yggdrasil.log /root/setup-config.body

echo "test di installazione superato"
