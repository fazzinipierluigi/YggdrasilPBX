#!/usr/bin/env bash
# Eseguito da run-demo.sh DENTRO il container della demo, come root.
#   demo-provision.sh install   prima volta: HTTPS locale per gli artefatti,
#                               install.sh, wizard di setup, configurazione
#                               dietro proxy, avvio con Asterisk
#   demo-provision.sh seed      dati d'esempio del tenant con l'API v1
#                               (/api/v1): interni, code, trunk, rotte, classe
#                               di servizio, postazione condivisa e PIN,
#                               orari, regole delle rotte, listini e limite,
#                               audio, IVR, ring group, operatori dinamici,
#                               follow-me, parcheggio, paging, filtro
#                               segretaria, casella vocale e conferenze;
#                               idempotente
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

# api_login: la sessione di mrossi, aperta una volta sola con la server
# function di login. Il cookie di sessione è Secure ma curl lo riceviamo a
# mano, senza Origin.
api_session=
api_login() {
    if [ -z "$api_session" ]; then
        api_session=$(curl -si --max-time 15 -H 'Accept: application/json' \
            -d "tenant=$DEMO_TENANT&username=mrossi&password=$DEMO_PASSWORD" \
            "http://127.0.0.1:$DEMO_PORT/api/tenant_login" | tr -d '\r' |
            sed -n 's/^set-cookie: \(ygg_session=[^;]*\).*/\1/Ip' | head -n1)
        [ -n "$api_session" ] || { echo "login di mrossi fallito" >&2; exit 1; }
    fi
}

# v1 <metodo> <percorso> [JSON]: chiamata alla v1 (/api/v1/…) come mrossi,
# il tenant dalla sessione; il corpo in /root/demo-v1.body, stampa il codice
# HTTP.
v1() {
    local method=$1 path=$2
    api_login
    local -a args=(-X "$method" -H "Cookie: $api_session")
    [ $# -lt 3 ] || args+=(-H 'Content-Type: application/json' --data "$3")
    curl -s -o /root/demo-v1.body -w '%{http_code}' --max-time 20 "${args[@]}" \
        "http://127.0.0.1:$DEMO_PORT/api/v1$path"
}

# v1_file <percorso> <Content-Type> <file>: PUT alla v1 con il file come
# corpo grezzo (PUT /api/v1/sounds/{name}/file); il corpo della risposta in
# /root/demo-v1.body, stampa il codice HTTP.
v1_file() {
    api_login
    curl -s -o /root/demo-v1.body -w '%{http_code}' --max-time 60 -X PUT -H "Cookie: $api_session" \
        -H "Content-Type: $2" --data-binary "@$3" "http://127.0.0.1:$DEMO_PORT/api/v1$1"
}

# v1_fail <descrizione> <metodo> <percorso> <codice>: errore con il corpo
# della risposta (codice e messaggio della v1), poi esce.
v1_fail() {
    echo "$1: $2 /api/v1$3 -> $4" >&2
    head -c 600 /root/demo-v1.body >&2 || true
    echo >&2
    exit 1
}

# seed_one_v1 <descrizione> <collezione> <chiave> <JSON>: crea la risorsa
# con POST /api/v1/<collezione> se GET /api/v1/<collezione>/<chiave> non la
# trova (404); altrimenti la salta.
seed_one_v1() {
    local label=$1 collection=$2 key=$3 body=$4 code
    code=$(v1 GET "/$collection/$key")
    if [ "$code" = "200" ]; then
        say "$label: già presente"
        return 0
    fi
    [ "$code" = "404" ] || v1_fail "$label" GET "/$collection/$key" "$code"
    code=$(v1 POST "/$collection" "$body")
    [ "$code" = "201" ] || v1_fail "$label" POST "/$collection" "$code"
    say "$label: creato"
}

# seed_sound_v1 <descrizione> <nome> <JSON> <file WAV>: crea la voce
# dell'audio con POST /api/v1/sounds se GET /api/v1/sounds/<nome> non la
# trova (404), poi carica il file con PUT /api/v1/sounds/<nome>/file; una
# voce già presente ma ancora in attesa del file (origin «pending») riceve
# il file, una completa si salta.
seed_sound_v1() {
    local label=$1 name=$2 body=$3 file=$4 code
    code=$(v1 GET "/sounds/$name")
    if [ "$code" = "200" ] && ! grep -q '"origin":"pending"' /root/demo-v1.body; then
        say "$label: già presente"
        return 0
    fi
    if [ "$code" = "404" ]; then
        code=$(v1 POST /sounds "$body")
        [ "$code" = "201" ] || v1_fail "$label" POST /sounds "$code"
    elif [ "$code" != "200" ]; then
        v1_fail "$label" GET "/sounds/$name" "$code"
    fi
    code=$(v1_file "/sounds/$name/file" audio/wav "$file")
    [ "$code" = "200" ] || v1_fail "$label" PUT "/sounds/$name/file" "$code"
    say "$label: creato"
}

# seed_put_v1 <descrizione> <metodo> <percorso> <JSON>: PUT o PATCH sulla v1,
# deve rispondere 200. I PUT sostituiscono la risorsa intera e i PATCH danno
# tutti i campi che contano: ripeterli lascia lo stesso stato.
seed_put_v1() {
    local label=$1 method=$2 path=$3 body=$4 code
    code=$(v1 "$method" "$path" "$body")
    [ "$code" = "200" ] || v1_fail "$label" "$method" "$path" "$code"
    say "$label: impostato"
}

seed_demo() {
    health || { echo "il servizio non risponde su 127.0.0.1:$DEMO_PORT" >&2; exit 1; }
    seed_one_v1 "interno 101" extensions 101 '{"number":"101","display_name":"Mario Rossi"}'
    seed_one_v1 "interno 102" extensions 102 '{"number":"102","display_name":"Lucia Bianchi"}'
    seed_one_v1 "interno 103" extensions 103 '{"number":"103","display_name":"Reception"}'
    seed_one_v1 "coda supporto" queues 800 \
        '{"number":"800","display_name":"supporto","strategy":"ring_all","members":["101","102","103"]}'
    seed_one_v1 "trunk provider_demo" trunks provider_demo \
        '{"name":"provider_demo","display_name":"Provider demo","host":"sip.provider.example","port":5060,"auth_mode":"registration","username":"demo-trunk","password":"demo-trunk-secret"}'
    # Trunk per IP: resta in attesa di approvazione nella pagina della piattaforma.
    seed_one_v1 "trunk ufficio_ip" trunks ufficio_ip \
        '{"name":"ufficio_ip","display_name":"Ufficio (per IP)","host":"203.0.113.10","port":5060,"auth_mode":"ip"}'
    seed_one_v1 "rotta in uscita" outbound-routes esterne \
        '{"name":"esterne","priority":10,"pattern":"_0X.","strip":0,"trunk":"provider_demo"}'
    seed_one_v1 "rotta in entrata" inbound-routes centralino \
        '{"name":"centralino","trunk":"provider_demo","did":"0212345678","destination":{"kind":"queue","number":"800"}}'
    # Interni avanzati (Fase 2, pezzo 1): classe di servizio, 101 con due
    # telefoni e il cellulare insieme, 104 postazione condivisa, 102 con
    # il PIN 2468 per entrare nella postazione (*11, 102#, 2468#).
    seed_one_v1 "classe italia" classes-of-service italia \
        '{"name":"italia","description":"Solo chiamate in Italia","allowed_routes":["esterne"]}'
    seed_one_v1 "interno 104" extensions 104 '{"number":"104","display_name":"Sala riunioni"}'
    # Una demo già esistente può avere il vecchio «cellulare dopo N secondi»
    # diventato follow-me (migrazione 8): lì il cellulare «insieme» non si
    # rimette, altrimenti lo stesso numero squillerebbe due volte.
    # Il follow-me di 101: 200 con i passi se c'è, 404 se no.
    local mobile='"0331234567"'
    if [ "$(v1 GET /extensions/101/follow-me)" = "200" ] && grep -q '"steps"' /root/demo-v1.body; then
        mobile=null
    fi
    seed_put_v1 "101: classe italia, due telefoni, cellulare" PATCH /extensions/101 \
        '{"class_of_service":"italia","max_devices":2,"mobile_number":'"$mobile"',"hot_desk":false}'
    seed_put_v1 "104: postazione condivisa" PATCH /extensions/104 \
        '{"class_of_service":null,"max_devices":1,"mobile_number":null,"hot_desk":true}'
    seed_put_v1 "PIN di 102" PUT /extensions/102/pin '{"pin":"2468"}'
    # Instradamento (Fase 2, pezzo 2): festività italiane, orario «ufficio»
    # (lun-ven 9-13 e 14-18, festività escluse) e «pranzo» (lun-ven 13-14);
    # centralino: ufficio -> IVR menu, pranzo -> 102, altrimenti 103;
    # esterne: 00 -> secondo provider poi provider_demo, altrimenti i due
    # trunk per costo; listini su entrambi, limite di 4 canali su
    # provider_demo. Importi in decimillesimi al minuto (150 = 0,0150).
    seed_one_v1 "trunk provider_due" trunks provider_due \
        '{"name":"provider_due","display_name":"Secondo provider","host":"sip.secondo.example","port":5060,"auth_mode":"registration","username":"demo-due","password":"demo-due-secret"}'
    local code weekdays
    code=$(v1 GET /schedules/festivita)
    if [ "$code" = "200" ]; then
        say "orario festivita: già presente"
    else
        [ "$code" = "404" ] || v1_fail "orario festivita" GET /schedules/festivita "$code"
        code=$(v1 POST /schedules/italian-holidays '{"name":"festivita"}')
        [ "$code" = "201" ] || v1_fail "festività italiane" POST /schedules/italian-holidays "$code"
        say "orario festivita: creato"
    fi
    weekdays='[{"day":"mon"},{"day":"tue"},{"day":"wed"},{"day":"thu"},{"day":"fri"}]'
    seed_one_v1 "orario ufficio" schedules ufficio \
        '{"name":"ufficio","description":"Lun-ven 9-13 e 14-18, festività escluse","rules":[{"weekdays":'"$weekdays"',"times":[{"start":"09:00","end":"13:00"},{"start":"14:00","end":"18:00"}]},{"exclude":true,"schedule_ref":"festivita"}]}'
    seed_one_v1 "orario pranzo" schedules pranzo \
        '{"name":"pranzo","description":"Pausa pranzo","rules":[{"weekdays":'"$weekdays"',"times":[{"start":"13:00","end":"14:00"}]},{"exclude":true,"schedule_ref":"festivita"}]}'
    # Applicazioni di chiamata (Fase 2, pezzo 3): audio di benvenuto, ring
    # group commerciale, IVR «menu» (700), coda 800 con 105 operatore dinamico
    # (*45800 per entrare, *46 per la pausa), follow-me di 103 verso il
    # cellulare con la conferma «premi 1».
    seed_one_v1 "interno 105" extensions 105 '{"number":"105","display_name":"Anna Verdi"}'
    python3 - <<'PYEOF'
import math, struct, wave
with wave.open("/root/demo-benvenuto.wav", "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000)
    w.writeframes(b"".join(struct.pack("<h", int(8000 * math.sin(i * 0.15))) for i in range(48000)))
PYEOF
    seed_sound_v1 "audio benvenuto" benvenuto \
        '{"name":"benvenuto","description":"Benvenuto del centralino","phone_code":"10"}' /root/demo-benvenuto.wav
    seed_one_v1 "ring group commerciale" ring-groups commerciale \
        '{"name":"commerciale","number":"720","strategy":"ordered","members":[{"extension":"101"},{"extension":"102"}],"ring_s":15,"no_answer":{"kind":"extension","number":"103"},"cid_prefix":"Commerciale: "}'
    seed_put_v1 "coda 800: operatori dinamici e uscite" PATCH /queues/800 \
        '{"display_name":"supporto","strategy":"ring_all","members":["101","102","103"],"moh":{"kind":"system"},"join_sound":null,"announce_every_s":60,"announce_position":true,"announce_holdtime":false,"periodic_sound":null,"max_wait_s":120,"on_timeout":{"kind":"ring_group","number":"commerciale"},"max_len":null,"on_full":null,"on_no_agents":{"kind":"extension","number":"103"},"agent_ring_s":15,"retry_s":5,"wrapup_s":0,"dynamic_agents":["105"]}'
    seed_one_v1 "IVR menu" ivrs menu \
        '{"name":"menu","number":"700","greeting":"benvenuto","options":{"1":{"kind":"queue","number":"800"},"2":{"kind":"ring_group","number":"commerciale"}},"timeout_s":5,"timeout_repeats":2,"no_input":{"kind":"queue","number":"800"},"invalid_attempts":3,"invalid":{"kind":"extension","number":"103"},"direct_dial":true}'
    seed_put_v1 "follow-me di 103" PUT /extensions/103/follow-me \
        '{"initial_ring_s":15,"steps":[{"destination":{"kind":"external","number":"0331234568"},"ring_s":25}],"confirm_external":true}'
    seed_put_v1 "follow-me di 103 attivo" PATCH /extensions/103/follow-me '{"active":true}'
    seed_put_v1 "centralino: altrimenti 103" PATCH /inbound-routes/centralino \
        '{"trunk":"provider_demo","did":"0212345678","destination":{"kind":"extension","number":"103"}}'
    seed_put_v1 "centralino: regole" PUT /inbound-routes/centralino/rules \
        '{"rules":[{"schedule":"ufficio","destination":{"kind":"ivr","number":"menu"}},{"schedule":"pranzo","destination":{"kind":"extension","number":"102"}}]}'
    seed_put_v1 "listino provider_demo" PUT /trunks/provider_demo/tariff \
        '{"tariff":[{"prefix":"0","per_minute":150,"setup":0},{"prefix":"00","per_minute":2500,"setup":0}]}'
    seed_put_v1 "listino provider_due" PUT /trunks/provider_due/tariff \
        '{"tariff":[{"prefix":"0","per_minute":180,"setup":100},{"prefix":"02","per_minute":90,"setup":100},{"prefix":"00","per_minute":900,"setup":100}]}'
    seed_put_v1 "limite provider_demo" PATCH /trunks/provider_demo '{"max_channels":4}'
    seed_put_v1 "esterne: altrimenti per costo" PUT /outbound-routes/esterne/fallback \
        '{"trunks":["provider_demo","provider_due"],"strategy":"cost"}'
    seed_put_v1 "esterne: regole" PUT /outbound-routes/esterne/rules \
        '{"rules":[{"conditions":{"prefixes":["00"]},"group":{"trunks":["provider_due","provider_demo"],"strategy":"ordered"}}]}'
    # Servizi di chiamata (Fase 2, pezzo 4): lotto «principale» (750, slot
    # 751-755, riserva la reception), gruppo di paging «tutti» (790) e filtro
    # segretaria di 101 con 103 segretaria, attivo (*47 dal telefono).
    seed_one_v1 "lotto principale" parking-lots principale \
        '{"name":"principale","number":"750","first_slot":751,"slot_count":5,"timeout_s":90,"fallback":{"kind":"extension","number":"103"}}'
    seed_one_v1 "paging tutti" page-groups tutti \
        '{"name":"tutti","number":"790","members":["101","102","103","105"]}'
    seed_put_v1 "filtro segretaria di 101" PUT /extensions/101/secretary-filter \
        '{"secretaries":["103"],"ring_seconds":20,"pass_numbers":["0698765432","_0331XXXXXX"],"pass_extensions":["102"]}'
    seed_put_v1 "filtro segretaria di 101 attivo" PATCH /extensions/101/secretary-filter '{"active":true}'
    # Voicemail e conferenze (Fase 2, pezzo 5): casella di 101 attiva (PIN
    # 1234, avviso email) con due messaggi nello spool, uno nuovo e uno
    # vecchio; sala «Riunione» (850) con il PIN dei partecipanti.
    seed_put_v1 "casella vocale di 101" PATCH /extensions/101/voicemail \
        '{"enabled":true,"pin":"1234","email":"mario.rossi@example.it","attach":true,"delete_after_email":false,"language":null,"max_seconds":180,"max_messages":100,"skip_pin_on_own_phone":false,"on_no_answer":true,"on_busy":true,"on_unavailable":true,"ring_seconds":20}'
    seed_one_v1 "sala Riunione" conference-rooms 850 \
        '{"name":"Riunione","number":"850","user_pin":"4321","max_members":20}'
    local spool owner folder index caller
    spool=$(find /var/lib/yggdrasil -type d -path '*asterisk-var/spool' 2>/dev/null | head -n1)
    if [ -n "$spool" ]; then
        owner=$(stat -c '%U:%G' "$spool")
        for folder in INBOX Old; do
            mkdir -p "$spool/voicemail/tenant-$DEMO_TENANT/101/$folder"
            index=0000
            if [ "$folder" = INBOX ]; then caller='"Giulia Neri" <3471234567>'; else caller='<102>'; fi
            printf ';\n; Message Information file\n;\n[message]\norigmailbox=101\ncallerid=%s\norigtime=%s\nduration=%s\n' \
                "$caller" "$(date +%s)" 14 >"$spool/voicemail/tenant-$DEMO_TENANT/101/$folder/msg$index.txt"
            cp /root/demo-benvenuto.wav "$spool/voicemail/tenant-$DEMO_TENANT/101/$folder/msg$index.wav"
        done
        chown -R "$owner" "$spool/voicemail"
        say "messaggi nella casella di 101: scritti"
    fi
}

case "${1:-}" in
install) install_demo ;;
seed) seed_demo ;;
serve) serve ;;
*)
    echo "uso: demo-provision.sh install|seed|serve" >&2
    exit 2
    ;;
esac
