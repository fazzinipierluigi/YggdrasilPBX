#!/usr/bin/env bash
# Eseguito da run-demo.sh DENTRO il container della demo, come root.
#   demo-provision.sh install   prima volta: HTTPS locale per gli artefatti,
#                               install.sh, wizard di setup, configurazione
#                               dietro proxy, avvio con Asterisk
#   demo-provision.sh serve     solo il server HTTPS degli artefatti (a ogni
#                               riavvio del container: lo usa yggdrasil se deve
#                               riscaricare Asterisk)
# Variabili dall'host: YGGDRASIL_VERSION, ASTERISK_VERSION, VERIFY_TOOL_SHA256,
# PUBLIC_KEY_B64, DEMO_PORT, DEMO_TENANT, DEMO_PASSWORD.
# Solo per sviluppo: credenziali note, MongoDB senza autenticazione.
set -euo pipefail
export LC_ALL=C

https_base=https://localhost:18443
tls_dir=/root/demo-tls
config_file=/etc/yggdrasil/config.toml

say() { printf '   %s\n' "$*"; }

# wait_for <secondi> <comando...>: riprova ogni secondo finché il comando
# riesce.
wait_for() {
    local limit=$1 i
    shift
    for ((i = 0; i < limit; i++)); do
        if "$@" >/dev/null 2>&1; then
            return 0
        fi
        sleep 1
    done
    return 1
}

serve() {
    if [ ! -f "$tls_dir/server.crt" ]; then
        mkdir -p "$tls_dir"
        openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 3650 \
            -subj "/CN=Yggdrasil demo CA" -addext "basicConstraints=critical,CA:TRUE" \
            -addext "keyUsage=critical,keyCertSign,cRLSign" \
            -keyout "$tls_dir/ca.key" -out "$tls_dir/ca.crt" 2>/dev/null
        openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -subj "/CN=localhost" \
            -keyout "$tls_dir/server.key" -out "$tls_dir/server.csr" 2>/dev/null
        printf '%s\n' "basicConstraints = critical, CA:FALSE" "keyUsage = critical, digitalSignature" \
            "extendedKeyUsage = serverAuth" "subjectAltName = DNS:localhost" >"$tls_dir/server.ext"
        openssl x509 -req -in "$tls_dir/server.csr" -CA "$tls_dir/ca.crt" -CAkey "$tls_dir/ca.key" \
            -CAcreateserial -days 3650 -extfile "$tls_dir/server.ext" -out "$tls_dir/server.crt" 2>/dev/null
        install -m 0644 "$tls_dir/ca.crt" /usr/local/share/ca-certificates/yggdrasil-demo.crt
        update-ca-certificates >/dev/null 2>&1
        cat >"$tls_dir/server.py" <<'PYEOF'
import functools, http.server, ssl, sys
handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory="/artifacts")
server = http.server.ThreadingHTTPServer(("127.0.0.1", 18443), handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(sys.argv[1], sys.argv[2])
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
PYEOF
    fi
    if ! curl -fs -o /dev/null --max-time 3 "$https_base/install.sh"; then
        setsid python3 "$tls_dir/server.py" "$tls_dir/server.crt" "$tls_dir/server.key" \
            >/root/demo-https.log 2>&1 </dev/null &
        wait_for 20 curl -fs -o /dev/null --max-time 3 "$https_base/install.sh" ||
            { echo "il server HTTPS degli artefatti non risponde" >&2; exit 1; }
    fi
    say "artefatti serviti su $https_base"
}

health() { curl -fs -o /dev/null --max-time 3 "http://127.0.0.1:$DEMO_PORT/healthz"; }

# post <percorso> <dati>: POST di un modulo al wizard, deve rispondere 200.
post() {
    local status
    status=$(curl -s -o /root/demo-setup.body -w '%{http_code}' --max-time 15 \
        -H 'Content-Type: application/x-www-form-urlencoded' --data "$2" \
        "http://127.0.0.1:$DEMO_PORT$1" || true)
    if [ "$status" != "200" ]; then
        echo "POST $1 -> $status" >&2
        tail -c 600 /root/demo-setup.body >&2 || true
        exit 1
    fi
}

install_demo() {
    serve
    say "install.sh"
    if ! MONGODB_URI="mongodb://mongodb:27017/" bash /artifacts/install.sh \
        --tarball "$https_base/yggdrasil-$YGGDRASIL_VERSION-linux-x86_64.tar.gz" \
        --verify-tool "$https_base/yggdrasil-sign-linux-x86_64" \
        --verify-tool-sha256 "$VERIFY_TOOL_SHA256" \
        --public-key "$PUBLIC_KEY_B64" \
        --asterisk-url "$https_base/asterisk-$ASTERISK_VERSION-linux-x86_64.tar.gz" \
        --asterisk-version "$ASTERISK_VERSION" \
        --asterisk-public-key "$PUBLIC_KEY_B64" >/root/demo-install.log 2>&1; then
        tail -n 30 /root/demo-install.log >&2
        exit 1
    fi

    # Porta della demo (la 8080 sull'host è spesso occupata). Il wizard va
    # fatto con bind su 127.0.0.1: accetta solo Host IP o localhost.
    sed -i "s/^http_port = .*/http_port = $DEMO_PORT/" "$config_file"
    say "primo avvio (setup mode) e wizard"
    systemctl start yggdrasil
    wait_for 60 health || { journalctl -u yggdrasil -n 40 --no-pager >&2; exit 1; }
    post /setup/platform-admin "display_name=Amministratore&username=admin&password=$DEMO_PASSWORD"
    post /setup/tenant "tenant_slug=$DEMO_TENANT&tenant_name=Demo&display_name=Mario+Rossi&username=mrossi&password=$DEMO_PASSWORD"
    post /setup/config ""
    # Dopo l'ultimo passo il servizio esce da solo con codice 0.
    wait_for 30 bash -c '! systemctl is-active --quiet yggdrasil' || true

    # Dietro il reverse proxy dell'host: bind su tutte le interfacce del
    # container (la porta è pubblicata solo su 127.0.0.1 dell'host) e fiducia
    # in X-Forwarded-For / X-Forwarded-Proto.
    sed -i 's/^mode = .*/mode = "behind_proxy"/; s/^bind_addr = .*/bind_addr = "0.0.0.0"/' "$config_file"
    say "secondo avvio: scarica e avvia Asterisk"
    systemctl start yggdrasil
    wait_for 60 health || { journalctl -u yggdrasil -n 40 --no-pager >&2; exit 1; }
    wait_for 180 pgrep -f asterisk.bin ||
        say "Asterisk non è ancora partito (vedi 'run-demo.sh logs')"
    say "pronto"
}

case "${1:-}" in
install) install_demo ;;
serve) serve ;;
*)
    echo "uso: demo-provision.sh install|serve" >&2
    exit 2
    ;;
esac
