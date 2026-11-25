#!/usr/bin/env bash
# Eseguito da run-demo.sh DENTRO il container della demo, come root.
#   demo-provision.sh install   prima volta: HTTPS locale per gli artefatti,
#                               install.sh, wizard di setup, configurazione
#                               dietro proxy, avvio con Asterisk
#   demo-provision.sh seed      dati d'esempio del tenant via API REST (interni,
#                               coda, trunk, rotte, classe di servizio,
#                               postazione condivisa e PIN, orari, regole delle
#                               rotte, listini e limite, audio, IVR, ring group,
#                               operatori dinamici, follow-me, parcheggio,
#                               paging, filtro segretaria); idempotente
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

# api <metodo> <percorso> [dati]: chiamata REST come mrossi; stampa il codice
# HTTP. Il cookie di sessione è Secure ma curl lo riceviamo a mano, senza Origin.
api_session=
api() {
    local method=$1 path=$2
    shift 2
    if [ -z "$api_session" ]; then
        api_session=$(curl -si --max-time 15 -d "username=mrossi&password=$DEMO_PASSWORD" \
            "http://127.0.0.1:$DEMO_PORT/$DEMO_TENANT/login" | tr -d '\r' |
            sed -n 's/^set-cookie: \(ygg_session=[^;]*\).*/\1/Ip' | head -n1)
        [ -n "$api_session" ] || { echo "login di mrossi fallito" >&2; exit 1; }
    fi
    curl -s -o /dev/null -w '%{http_code}' --max-time 20 -X "$method" -H "Cookie: $api_session" \
        "$@" "http://127.0.0.1:$DEMO_PORT/$DEMO_TENANT$path"
}

# seed_one <descrizione> <collezione> <chiave> <dati...>: crea la risorsa se
# GET <collezione>/<chiave> non la trova (404); altrimenti la salta.
seed_one() {
    local label=$1 collection=$2 key=$3 code
    shift 3
    if [ "$(api GET "/$collection/$key")" = "200" ]; then
        say "$label: già presente"
        return 0
    fi
    code=$(api POST "/$collection" "$@")
    [ "$code" = "201" ] || { echo "$label: POST /$collection -> $code" >&2; exit 1; }
    say "$label: creato"
}

# seed_put <descrizione> <percorso> <dati...>: PUT di un modulo (opzioni
# dell'interno, PIN), deve rispondere 200. Le opzioni sono una sostituzione
# completa: ripeterla lascia lo stesso stato.
seed_put() {
    local label=$1 path=$2 code
    shift 2
    code=$(api PUT "$path" "$@")
    [ "$code" = "200" ] || { echo "$label: PUT $path -> $code" >&2; exit 1; }
    say "$label: impostato"
}

seed_demo() {
    health || { echo "il servizio non risponde su 127.0.0.1:$DEMO_PORT" >&2; exit 1; }
    seed_one "interno 101" extensions 101 -d number=101 --data-urlencode "display_name=Mario Rossi"
    seed_one "interno 102" extensions 102 -d number=102 --data-urlencode "display_name=Lucia Bianchi"
    seed_one "interno 103" extensions 103 -d number=103 --data-urlencode "display_name=Reception"
    seed_one "coda supporto" queues 800 -d number=800 -d display_name=supporto \
        -d strategy=ring_all --data-urlencode "members=101,102,103"
    seed_one "trunk provider_demo" trunks provider_demo -d name=provider_demo \
        --data-urlencode "display_name=Provider demo" -d host=sip.provider.example -d port=5060 \
        -d username=demo-trunk -d password=demo-trunk-secret
    # Trunk per IP: resta in attesa di approvazione nella pagina della piattaforma.
    seed_one "trunk ufficio_ip" trunks ufficio_ip -d name=ufficio_ip \
        --data-urlencode "display_name=Ufficio (per IP)" -d host=203.0.113.10 -d port=5060 \
        -d auth_mode=ip
    seed_one "rotta in uscita" outbound-routes esterne -d name=esterne -d priority=10 \
        --data-urlencode "pattern=_0X." -d strip=0 -d trunk=provider_demo
    seed_one "rotta in entrata" inbound-routes centralino -d name=centralino -d trunk=provider_demo \
        -d did=0212345678 -d destination_kind=queue -d destination_number=800
    # Interni avanzati (Fase 2, pezzo 1): classe di servizio, 101 con due
    # telefoni e il cellulare insieme, 104 postazione condivisa, 102 con
    # il PIN 2468 per entrare nella postazione (*11, 102#, 2468#).
    seed_one "classe italia" classes-of-service italia -d name=italia \
        --data-urlencode "description=Solo chiamate in Italia" -d allowed_routes=esterne
    seed_one "interno 104" extensions 104 -d number=104 --data-urlencode "display_name=Sala riunioni"
    # Una demo già esistente può avere il vecchio «cellulare dopo N secondi»
    # diventato follow-me (migrazione 8): lì il cellulare «insieme» non si
    # rimette, altrimenti lo stesso numero squillerebbe due volte.
    local mobile_args=(-d mobile_number=0331234567)
    api GET /extensions/101 >/dev/null
    if curl -s --max-time 20 -H "Cookie: $api_session" \
        "http://127.0.0.1:$DEMO_PORT/$DEMO_TENANT/extensions/101/follow-me" | grep -q '"steps"'; then
        mobile_args=()
    fi
    seed_put "101: classe italia, due telefoni, cellulare" /extensions/101/options \
        -d class_of_service=italia -d max_devices=2 "${mobile_args[@]}"
    seed_put "104: postazione condivisa" /extensions/104/options -d hot_desk=true
    seed_put "PIN di 102" /extensions/102/pin -d pin=2468
    # Instradamento (Fase 2, pezzo 2): festività italiane, orario «ufficio»
    # (lun-ven 9-13 e 14-18, festività escluse) e «pranzo» (lun-ven 13-14);
    # centralino: ufficio -> IVR menu, pranzo -> 102, altrimenti 103;
    # esterne: 00 -> secondo provider poi provider_demo, altrimenti i due
    # trunk per costo; listini su entrambi, limite di 4 canali su
    # provider_demo. Importi in decimillesimi al minuto (150 = 0,0150).
    seed_one "trunk provider_due" trunks provider_due -d name=provider_due \
        --data-urlencode "display_name=Secondo provider" -d host=sip.secondo.example -d port=5060 \
        -d username=demo-due -d password=demo-due-secret
    local code weekdays
    if [ "$(api GET /schedules/festivita)" = "200" ]; then
        say "orario festivita: già presente"
    else
        code=$(api POST /schedules/italian-holidays -d name=festivita)
        [ "$code" = "201" ] || { echo "festività italiane: POST /schedules/italian-holidays -> $code" >&2; exit 1; }
        say "orario festivita: creato"
    fi
    weekdays='[{"day":"mon"},{"day":"tue"},{"day":"wed"},{"day":"thu"},{"day":"fri"}]'
    seed_one "orario ufficio" schedules ufficio -H 'Content-Type: application/json' --data \
        '{"name":"ufficio","description":"Lun-ven 9-13 e 14-18, festività escluse","rules":[{"weekdays":'"$weekdays"',"times":[{"start":"09:00","end":"13:00"},{"start":"14:00","end":"18:00"}]},{"exclude":true,"schedule_ref":"festivita"}]}'
    seed_one "orario pranzo" schedules pranzo -H 'Content-Type: application/json' --data \
        '{"name":"pranzo","description":"Pausa pranzo","rules":[{"weekdays":'"$weekdays"',"times":[{"start":"13:00","end":"14:00"}]},{"exclude":true,"schedule_ref":"festivita"}]}'
    # Applicazioni di chiamata (Fase 2, pezzo 3): audio di benvenuto, ring
    # group commerciale, IVR «menu» (700), coda 800 con 105 operatore dinamico
    # (*45800 per entrare, *46 per la pausa), follow-me di 103 verso il
    # cellulare con la conferma «premi 1».
    seed_one "interno 105" extensions 105 -d number=105 --data-urlencode "display_name=Anna Verdi"
    python3 - <<'PYEOF'
import math, struct, wave
with wave.open("/root/demo-benvenuto.wav", "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000)
    w.writeframes(b"".join(struct.pack("<h", int(8000 * math.sin(i * 0.15))) for i in range(48000)))
PYEOF
    seed_one "audio benvenuto" sounds benvenuto -F name=benvenuto \
        -F "description=Benvenuto del centralino" -F phone_code=10 -F file=@/root/demo-benvenuto.wav
    seed_one "ring group commerciale" ring-groups commerciale -H 'Content-Type: application/json' --data \
        '{"name":"commerciale","number":"720","strategy":"ordered","members":[{"extension":"101"},{"extension":"102"}],"ring_s":15,"no_answer":{"kind":"extension","number":"103"},"cid_prefix":"Commerciale: "}'
    seed_put "coda 800: operatori dinamici e uscite" /queues/800/settings -H 'Content-Type: application/json' --data \
        '{"display_name":"supporto","strategy":"ring_all","members":["101","102","103"],"announce_every_s":60,"announce_position":true,"max_wait_s":120,"on_timeout":{"kind":"ring_group","number":"commerciale"},"on_no_agents":{"kind":"extension","number":"103"},"agent_ring_s":15,"retry_s":5,"wrapup_s":0,"dynamic_agents":["105"]}'
    seed_one "IVR menu" ivrs menu -H 'Content-Type: application/json' --data \
        '{"name":"menu","number":"700","greeting":"benvenuto","options":{"1":{"kind":"queue","number":"800"},"2":{"kind":"ring_group","number":"commerciale"}},"timeout_s":5,"timeout_repeats":2,"no_input":{"kind":"queue","number":"800"},"invalid_attempts":3,"invalid":{"kind":"extension","number":"103"},"direct_dial":true}'
    seed_put "follow-me di 103" /extensions/103/follow-me -H 'Content-Type: application/json' --data \
        '{"initial_ring_s":15,"steps":[{"destination":{"kind":"external","number":"0331234568"},"ring_s":25}],"confirm_external":true}'
    seed_put "follow-me di 103 attivo" /extensions/103/follow-me/active -d active=true
    seed_put "centralino: altrimenti 103" /inbound-routes/centralino -d trunk=provider_demo \
        -d did=0212345678 -d destination_kind=extension -d destination_number=103
    seed_put "centralino: regole" /inbound-routes/centralino/rules -H 'Content-Type: application/json' --data \
        '{"rules":[{"schedule":"ufficio","destination":{"kind":"ivr","number":"menu"}},{"schedule":"pranzo","destination":{"kind":"extension","number":"102"}}]}'
    seed_put "listino provider_demo" /trunks/provider_demo/tariff -H 'Content-Type: application/json' --data \
        '{"tariff":[{"prefix":"0","per_minute":150,"setup":0},{"prefix":"00","per_minute":2500,"setup":0}]}'
    seed_put "listino provider_due" /trunks/provider_due/tariff -H 'Content-Type: application/json' --data \
        '{"tariff":[{"prefix":"0","per_minute":180,"setup":100},{"prefix":"02","per_minute":90,"setup":100},{"prefix":"00","per_minute":900,"setup":100}]}'
    seed_put "limite provider_demo" /trunks/provider_demo/limit -d max_channels=4
    seed_put "esterne: altrimenti per costo" /outbound-routes/esterne/fallback -H 'Content-Type: application/json' --data \
        '{"trunks":["provider_demo","provider_due"],"strategy":"cost"}'
    seed_put "esterne: regole" /outbound-routes/esterne/rules -H 'Content-Type: application/json' --data \
        '{"rules":[{"conditions":{"prefixes":["00"]},"group":{"trunks":["provider_due","provider_demo"],"strategy":"ordered"}}]}'
    # Servizi di chiamata (Fase 2, pezzo 4): lotto «principale» (750, slot
    # 751-755, riserva la reception), gruppo di paging «tutti» (790) e filtro
    # segretaria di 101 con 103 segretaria, attivo (*47 dal telefono).
    seed_one "lotto principale" parking-lots principale -H 'Content-Type: application/json' --data \
        '{"name":"principale","number":"750","first_slot":751,"slot_count":5,"timeout_s":90,"fallback":{"kind":"extension","number":"103"}}'
    seed_one "paging tutti" page-groups tutti -H 'Content-Type: application/json' --data \
        '{"name":"tutti","number":"790","members":["101","102","103","105"]}'
    seed_put "filtro segretaria di 101" /extensions/101/secretary-filter -H 'Content-Type: application/json' --data \
        '{"secretaries":["103"],"ring_seconds":20,"pass_numbers":["0698765432","_0331XXXXXX"],"pass_extensions":["102"]}'
    seed_put "filtro segretaria di 101 attivo" /extensions/101/secretary-filter/active -d active=true
    # Voicemail e conferenze (Fase 2, pezzo 5): casella di 101 attiva (PIN
    # 1234, avviso email) con due messaggi nello spool, uno nuovo e uno
    # vecchio; sala «Riunione» (850) con il PIN dei partecipanti.
    seed_put "casella vocale di 101" /extensions/101/voicemail -H 'Content-Type: application/json' --data \
        '{"enabled":true,"pin":{"set":"1234"},"email":"mario.rossi@example.it"}'
    seed_one "sala Riunione" conference-rooms 850 -H 'Content-Type: application/json' --data \
        '{"name":"Riunione","number":"850","user_pin":{"set":"4321"},"max_members":20}'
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
