#!/usr/bin/env bash
# Eseguito DENTRO il container di test (il sistema scelto, con il suo init),
# come root, da packaging/install-test.sh. Variabili attese:
# VERIFY_TOOL_SHA256, PUBLIC_KEY_B64, ASTERISK_VERSION, YGGDRASIL_VERSION,
# INIT_SYSTEM (systemd oppure openrc), PKG_FAMILY (deb, rpm, apk oppure pacman),
# MONGODB_URI (l'URI che install.sh riceve), MONGO_APP_PASSWORD e
# MONGO_APP_PASSWORD_ENCODED (la password di MongoDB, in chiaro e come compare
# nell'URI: servono solo a cercarla nei log); INSTALL_TEST_MODE è facoltativa
# (explicit, il default, oppure rendered). Gli artefatti sono in /artifacts
# (sola lettura); in modalità rendered c'è anche
# /artifacts/install-rendered.sh, l'install.sh generato con i default.
# /relay è il canale verso MongoDB (vedi mongo_platform_config) e verso i
# container SIPp (vedi sipp_relay): PBX_IP è l'indirizzo di questo container
# sulla rete del test, SIPP_PROVIDER_IP, SIPP_PHONE_IP e SIPP_ALT_IP quelli
# dei container SIPp del provider finto, dei telefoni e del secondo provider.
#   in-container-test.sh               esegue il test
#   in-container-test.sh --diagnostica stampa i log, segreti oscurati
# E2E_SECTIONS (facoltativa): elenco di id di sezione separati da virgola
# (16c..16v, f4a, 17, 18, 19, 19b, 20, 21; "post" = 17,18,19,19b,20,21). Assente o
# "all": gira tutto, come sempre. Con un elenco girano sempre le sezioni 1-16b
# (installazione, controlli di base, UI) e solo le sezioni scelte, più quelle
# da cui dipendono; le altre stampano «SALTATA <id> (E2E_SECTIONS)». Una
# sezione saltata non esegue i suoi controlli, ma le sue funzioni e le sue
# costanti letterali restano definite (vedi skip_section), perché le usano le
# sezioni successive. Dipendenze di stato (sezione: sezioni richieste):
#   16d..16o: 16c (tenant acme e beta, utenti, trunk, telefoni SIPp, sessioni)
#   16p: 16o (provisioning HTTPS, HTTPS su 8443)   16r: 16o
#   16q: 16p (telefoni e modello dei tasti) e quindi 16o
#   16s: 16o (HTTPS su 8443, CA, ruoli e utenti della 16o; non usa lo stato
#        della 16p, 16q e 16r, e gira dopo la 16r)
#   16t: 16c (tenant acme e beta, trunk prov, sessioni, telefoni SIPp); non
#        usa lo stato delle altre 16x ma gli aiuti delle sezioni 16f, 16i,
#        16k, 16l e 16n, che skip_section lascia definiti
#   16u: 16c, come la 16t; usa anche gli aiuti della 16t (ct_call, ct_json,
#        ct_tui…), che skip_section lascia definiti
#   16v: 16c, come la 16t; rifà da sé direct_tls e il provisioning di
#        piattaforma (la 16o (fine) li toglie) e usa gli aiuti delle 16m,
#        16n, 16o, 16p, 16q, 16s, 16t e 16u, che skip_section lascia definiti
#   f4a: 16c (tenant acme e beta, amministratore della piattaforma); gira
#        dopo la 16v con login propri e usa gli aiuti delle 16b, 16c, 16e e
#        16h (ui_request, reload_ok_since, tui_*, api_json…), che
#        skip_section lascia definiti
#   19b: 17 (sums_before)
# Stato che una sezione saltata lascerebbe e che altre danno per scontato:
# skip_prepare (oggi: la 16m toglie il trunk "reg" della 16c, che la 16r
# vuole assente).
# «16p (seguito)» gira con la 16p (dopo la 16r, perché la 16q ne usa i
# telefoni) e «16o (fine)», che riporta la configurazione, con la 16o.
# Le sezioni 17-21 sono verifiche dell'installazione, indipendenti dalle 16x:
# con un elenco girano solo se scelte (o con "post").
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

init_system="${INIT_SYSTEM:?variabile mancante}"
pkg_family="${PKG_FAMILY:?variabile mancante}"
case "$init_system" in
systemd | openrc) ;;
*)
    echo "INIT_SYSTEM non valida: $init_system" >&2
    exit 1
    ;;
esac
case "$pkg_family" in
deb | rpm | apk | pacman) ;;
*)
    echo "PKG_FAMILY non valida: $pkg_family" >&2
    exit 1
    ;;
esac
mongo_password="${MONGO_APP_PASSWORD:-}"
mongo_password_encoded="${MONGO_APP_PASSWORD_ENCODED:-}"

# Il servizio, qualunque sia l'init: ogni verifica comune passa da qui.
svc_start() {
    case "$init_system" in
    systemd) systemctl start yggdrasil ;;
    openrc) rc-service yggdrasil start ;;
    esac
}

svc_stop() {
    case "$init_system" in
    systemd) systemctl stop yggdrasil ;;
    openrc) rc-service yggdrasil stop ;;
    esac
}

svc_restart() {
    case "$init_system" in
    systemd) systemctl restart yggdrasil ;;
    openrc) rc-service yggdrasil restart ;;
    esac
}

svc_is_active() {
    case "$init_system" in
    systemd) [ "$(systemctl is-active yggdrasil 2>/dev/null || true)" = "active" ] ;;
    openrc) rc-service yggdrasil status >/dev/null 2>&1 ;;
    esac
}

# Fallito: "failed" per systemd; per OpenRC lo stato "crashed" (codice 32 di
# `rc-service status`).
svc_is_failed() {
    local status=0
    case "$init_system" in
    systemd) systemctl -q is-failed yggdrasil ;;
    openrc)
        rc-service yggdrasil status >/dev/null 2>&1 || status=$?
        [ "$status" -eq 32 ]
        ;;
    esac
}

svc_is_enabled() {
    case "$init_system" in
    systemd) systemctl -q is-enabled yggdrasil ;;
    openrc) rc-update show default 2>/dev/null | grep -Eq '^[[:space:]]*yggdrasil[[:space:]]*\|' ;;
    esac
}

# PID del processo principale del servizio (yggdrasil), o nulla.
svc_pid() {
    local pid=""
    case "$init_system" in
    systemd) pid=$(systemctl show yggdrasil -p MainPID --value 2>/dev/null || true) ;;
    openrc) pid=$(cat /run/openrc/options/yggdrasil/child_pid 2>/dev/null || true) ;;
    esac
    if [[ "$pid" =~ ^[0-9]+$ ]] && [ "$pid" -gt 0 ] && [ -d "/proc/$pid" ]; then
        echo "$pid"
    fi
}

# svc_logs [righe]: stdout e stderr del servizio raccolti dall'init.
svc_logs() {
    case "$init_system" in
    systemd)
        if [ -n "${1:-}" ]; then
            journalctl -u yggdrasil --no-pager -n "$1" 2>&1 || true
        else
            journalctl --no-pager 2>&1 || true
        fi
        ;;
    openrc)
        local f
        for f in /var/log/yggdrasil/openrc.out.log /var/log/yggdrasil/openrc.err.log; do
            echo "-- $f"
            if [ -n "${1:-}" ]; then
                tail -n "$1" "$f" 2>&1 || true
            else
                cat "$f" 2>&1 || true
            fi
        done
        ;;
    esac
}

# Il file che l'init esegue: la unit, oppure lo script di /etc/init.d.
case "$init_system" in
systemd)
    svc_file=/etc/systemd/system/yggdrasil.service
    svc_file_mode="root:root 644"
    ;;
openrc)
    svc_file=/etc/init.d/yggdrasil
    svc_file_mode="root:root 755"
    ;;
esac

# Il test non ha un client MongoDB: chiede a install-test.sh (sull'host) il
# documento "asterisk" di yggdrasil_control.platform_config, che lo legge
# con mongosh collegandosi con lo stesso URI dato a install.sh. Risposta in
# $platform_config_file: URL, versione, "utente:password" di ARI, una riga
# ciascuno (file vuoto se il documento non c'è).
platform_config_file=/root/platform-config.txt
mongo_platform_config() {
    local deadline=$((SECONDS + 90))
    rm -f /relay/risposta
    : >/relay/richiesta
    while [ "$SECONDS" -lt "$deadline" ]; do
        if [ -f /relay/risposta ] && [ ! -e /relay/richiesta ]; then
            (umask 077 && cat /relay/risposta >"$platform_config_file")
            rm -f /relay/risposta
            return 0
        fi
        sleep 0.5
    done
    return 1
}

# Chiede a install-test.sh (sull'host) di creare in MongoDB, nel tenant
# "acme" del wizard, il ruolo "senza-stato" (le grant di tenant-admin tranne
# quella del modulo Stato) e l'utente "senzastato" che ha solo quel ruolo
# (stesso hash di password di mrossi). L'esito, una riga, finisce in
# $no_stato_file.
no_stato_file=/root/utente-senza-stato.txt
mongo_create_no_stato_user() {
    local deadline=$((SECONDS + 90))
    rm -f /relay/esito-utente-senza-stato
    : >/relay/crea-utente-senza-stato
    while [ "$SECONDS" -lt "$deadline" ]; do
        if [ -f /relay/esito-utente-senza-stato ] && [ ! -e /relay/crea-utente-senza-stato ]; then
            cat /relay/esito-utente-senza-stato >"$no_stato_file"
            rm -f /relay/esito-utente-senza-stato
            return 0
        fi
        sleep 0.5
    done
    return 1
}

# Chiede a install-test.sh (sull'host) di creare in MongoDB, nel tenant
# "acme", il ruolo "solo-stato" (le sole grant di tenant-admin del modulo
# Stato) e l'utente "solostato" con solo quel ruolo (stesso hash di password
# di mrossi). L'esito, una riga, finisce in $solo_stato_file.
solo_stato_file=/root/utente-solo-stato.txt
mongo_create_solo_stato_user() {
    local deadline=$((SECONDS + 90))
    rm -f /relay/esito-utente-solo-stato
    : >/relay/crea-utente-solo-stato
    while [ "$SECONDS" -lt "$deadline" ]; do
        if [ -f /relay/esito-utente-solo-stato ] && [ ! -e /relay/crea-utente-solo-stato ]; then
            cat /relay/esito-utente-solo-stato >"$solo_stato_file"
            rm -f /relay/esito-utente-solo-stato
            return 0
        fi
        sleep 0.5
    done
    return 1
}

# Chiede a install-test.sh (sull'host) di creare in MongoDB il tenant "beta"
# (attivo) con l'utente "mrossi" (stessa password di quello di acme, ruolo
# tenant-admin). L'esito, una riga, finisce in $beta_file.
beta_file=/root/tenant-beta.txt
mongo_create_beta_tenant() {
    local deadline=$((SECONDS + 90))
    rm -f /relay/esito-tenant-beta
    : >/relay/crea-tenant-beta
    while [ "$SECONDS" -lt "$deadline" ]; do
        if [ -f /relay/esito-tenant-beta ] && [ ! -e /relay/crea-tenant-beta ]; then
            cat /relay/esito-tenant-beta >"$beta_file"
            rm -f /relay/esito-tenant-beta
            return 0
        fi
        sleep 0.5
    done
    return 1
}

# Chiede a install-test.sh (sull'host) di creare in MongoDB, nel tenant
# "acme", il ruolo "registro-completo" (Cdr: Lettura e PersonalData:
# Lettura) e l'utente "registro" con solo quel ruolo (stesso hash di
# password di mrossi). L'esito, una riga, finisce in $cdr_user_file.
cdr_user_file=/root/utente-registro.txt
mongo_create_cdr_user() {
    local deadline=$((SECONDS + 90))
    rm -f /relay/esito-utente-registro
    : >/relay/crea-utente-registro
    while [ "$SECONDS" -lt "$deadline" ]; do
        if [ -f /relay/esito-utente-registro ] && [ ! -e /relay/crea-utente-registro ]; then
            cat /relay/esito-utente-registro >"$cdr_user_file"
            rm -f /relay/esito-utente-registro
            return 0
        fi
        sleep 0.5
    done
    return 1
}

# mongo_rec <operazione> [argomento]: chiede a install-test.sh (sull'host)
# un'operazione sulle registrazioni in MongoDB (utenti, audit, invecchia; vedi
# recordings_js in install-test.sh). L'esito finisce in $rec_relay_file.
rec_relay_file=/root/registrazioni-esito.txt
mongo_rec() {
    local deadline=$((SECONDS + 90))
    rm -f /relay/rec-esito
    printf '%s\n%s\n' "$1" "${2:-}" >/relay/rec-richiesta.parziale
    mv -f /relay/rec-richiesta.parziale /relay/rec-richiesta
    while [ "$SECONDS" -lt "$deadline" ]; do
        if [ -f /relay/rec-esito ] && [ ! -e /relay/rec-richiesta ]; then
            cat /relay/rec-esito >"$rec_relay_file"
            rm -f /relay/rec-esito
            return 0
        fi
        sleep 0.5
    done
    return 1
}

# sipp_relay <prov|tel|alt> <argomenti di run.sh…>: install-test.sh esegue
# /sipp/run.sh con quegli argomenti nel container SIPp indicato (provider
# finto, telefoni o secondo provider) e restituisce il codice d'uscita; l'output (indentato)
# finisce nel log del test. Vedi packaging/test/sipp/run.sh.
sipp_relay() {
    local deadline=$((SECONDS + 200)) status
    rm -f /relay/sipp-risposta
    printf '%s\n' "$@" >/relay/sipp-richiesta.parziale
    mv -f /relay/sipp-richiesta.parziale /relay/sipp-richiesta
    while [ "$SECONDS" -lt "$deadline" ]; do
        if [ -f /relay/sipp-risposta ] && [ ! -e /relay/sipp-richiesta ]; then
            status=$(head -n 1 /relay/sipp-risposta)
            tail -n +2 /relay/sipp-risposta | sed 's/^/   | /'
            rm -f /relay/sipp-risposta
            return "$status"
        fi
        sleep 0.2
    done
    echo "   nessuna risposta dal canale SIPp entro 200 s"
    return 1
}

# "utente:password" di ARI da platform_config, senza stamparli.
read_ari_credentials() {
    mongo_platform_config 2>/dev/null || return 0
    sed -n 3p "$platform_config_file" 2>/dev/null || true
}

# Sostituisce sullo stdin ogni occorrenza dei segreti passati in SECRET_*.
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
        echo "== stato del servizio ($init_system)"
        case "$init_system" in
        systemd) systemctl status yggdrasil --no-pager -l 2>&1 || true ;;
        openrc) rc-service yggdrasil status 2>&1 || true ;;
        esac
        echo "== log del servizio raccolti dall'init (ultime 200 righe)"
        svc_logs 200
        echo "== /var/log/yggdrasil/yggdrasil.log (ultime 100 righe)"
        tail -n 100 /var/log/yggdrasil/yggdrasil.log 2>&1 || true
        echo "== log di Asterisk (ultime 100 righe per file)"
        find "$asterisk_data/asterisk-var/log" -type f 2>/dev/null | while IFS= read -r f; do
            echo "-- $f"
            tail -n 100 "$f" 2>&1 || true
        done
        echo "== /var/log/yggdrasil/asterisk.log e security.log (ultime 60 righe)"
        tail -n 60 /var/log/yggdrasil/asterisk.log /var/log/yggdrasil/security.log 2>&1 || true
        echo "== ultime righe dei log di install.sh"
        tail -n 30 /root/install-*.log 2>&1 || true
    } | SECRET_1="$session_key" SECRET_2="$ari_password" SECRET_3="$ari_credentials" \
        SECRET_4="$mongo_password" SECRET_5="$mongo_password_encoded" redact
}

if [ "${1:-}" = "--diagnostica" ]; then
    diagnostica
    exit 0
fi

: "${VERIFY_TOOL_SHA256:?variabile mancante}"
: "${PUBLIC_KEY_B64:?variabile mancante}"
: "${ASTERISK_VERSION:?variabile mancante}"
: "${YGGDRASIL_VERSION:?variabile mancante}"
: "${MONGODB_URI:?variabile mancante}"
: "${MONGO_APP_PASSWORD:?variabile mancante}"
: "${MONGO_APP_PASSWORD_ENCODED:?variabile mancante}"
: "${PBX_IP:?variabile mancante}"
: "${SIPP_PROVIDER_IP:?variabile mancante}"
: "${SIPP_PHONE_IP:?variabile mancante}"
: "${SIPP_ALT_IP:?variabile mancante}"
# L'URI resta in una variabile di shell non esportata: lo ricevono solo le
# esecuzioni di install.sh che lo devono avere, dall'ambiente.
mongodb_uri="$MONGODB_URI"
unset MONGODB_URI MONGO_APP_PASSWORD MONGO_APP_PASSWORD_ENCODED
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
# Ripristino da fare anche se un controllo fallisce (exit 1): una funzione
# registrata in restore_on_exit gira in cleanup (sezione 16m, caso 6).
restore_on_exit=""
cleanup() {
    local pid
    if [ -n "$restore_on_exit" ]; then
        "$restore_on_exit" || true
    fi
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

checks=0
check() {
    local description="$1"
    shift
    if "$@"; then
        checks=$((checks + 1))
        echo "OK $description"
    else
        echo "FALLITO $description"
        exit 1
    fi
}

# Sezioni scelte con E2E_SECTIONS (vedi l'intestazione): e2e_on[<id>]=1 per
# ogni sezione scelta o richiesta da una scelta; e2e_filtered=0 se gira tutto.
declare -A e2e_on=()
e2e_filtered=0
e2e_select() {
    local list="${E2E_SECTIONS:-all}" id dep
    local -A deps=([16p]=16o [16q]=16p [16r]=16o [16s]=16o [16t]=16c [16u]=16c [16v]=16c [f4a]=16c [19b]=17)
    local known=" 16c 16d 16e 16f 16g 16h 16i 16j 16k 16l 16m 16n 16o 16p 16q 16r 16s 16t 16u 16v f4a 17 18 19 19b 20 21 "
    list="${list// /}"
    case "$list" in "" | all) return 0 ;; esac
    e2e_filtered=1
    local -a ids=()
    IFS=, read -r -a ids <<<"${list/post/17,18,19,19b,20,21}"
    for id in "${ids[@]}"; do
        case "$known" in
        *" $id "*) ;;
        *)
            echo "E2E_SECTIONS: sezione sconosciuta: $id" >&2
            exit 1
            ;;
        esac
        while [ -n "$id" ]; do
            e2e_on[$id]=1
            case "$id" in
            16[d-o]) dep=16c ;;
            *) dep="${deps[$id]:-}" ;;
            esac
            id=$dep
        done
    done
    # La 16c prepara i dati di ogni sezione 16x.
    local k
    for k in "${!e2e_on[@]}"; do
        case "$k" in 16*) e2e_on[16c]=1 ;; esac
    done
}
e2e_select

# want <id>: vero se la sezione deve girare.
want() {
    [ "$e2e_filtered" = 0 ] || [ -n "${e2e_on[$1]:-}" ]
}

# skip_section <id>: stampa la riga di salto ed esegue solo le definizioni
# della sezione saltata, quelle a inizio riga: funzioni (da «nome() {» a «}»)
# e assegnazioni letterali (nessuna sostituzione di comando), tranne lo
# stato che la sezione cambierebbe nel sistema.
skip_section() {
    local id="$1" line inside=0 infn=0 defs="" name
    local sq="'"
    local re='^([a-z_][a-z0-9_]*)=("([^"$`\\]|\$[A-Za-z_][A-Za-z0-9_]*)*"|'"$sq"'[^'"$sq"']*'"$sq"'|([^"'"$sq"'$`\\ ()!]|\$[A-Za-z_][A-Za-z0-9_]*)*)$'
    local fre='^[A-Za-z_][A-Za-z0-9_]*\(\) \{$'
    echo "SALTATA $id (E2E_SECTIONS)"
    while IFS= read -r line; do
        if [ "$infn" = 1 ]; then
            defs+="$line"$'\n'
            [ "$line" = "}" ] && infn=0
            continue
        fi
        case "$line" in
        'echo "== '*)
            case "$line" in
            "echo \"== $id. "*) inside=1 ;;
            *) inside=0 ;;
            esac
            continue
            ;;
        esac
        [ "$inside" = 1 ] || continue
        if [[ $line =~ $fre ]]; then
            infn=1
            defs+="$line"$'\n'
        elif [[ $line =~ $re ]]; then
            name="${BASH_REMATCH[1]}"
            case "$name" in
            restore_on_exit | ui_base | health_url | pid_before | main_pid | check_status | pv_check_status | *_pid) ;;
            *) defs+="$line"$'\n' ;;
            esac
        fi
    done <"$0"
    set +u
    eval "$defs"
    set -u
    skip_prepare "$id"
}

# skip_prepare <id>: lo stato che una sezione saltata lascia e che le sezioni
# successive danno per scontato (pochi passi, quelli necessari).
#   16m: toglie il trunk "reg" della 16c (host $SIPP_PHONE_IP): finché c'è,
#        l'IP dei telefoni è un host di trunk, fidato e mai bloccabile (la
#        16r blocca a mano quell'IP).
skip_prepare() {
    [ "$e2e_filtered" = 1 ] && [ -n "${e2e_on[16c]:-}" ] || return 0
    case "$1" in
    16m)
        local t
        t=$(date +%s)
        api skip-x DELETE "/$tenant_slug/inbound-routes/registrato" "$acme_cookie" >/dev/null || true
        api skip-x DELETE "/$tenant_slug/trunks/reg" "$acme_cookie" >/dev/null || true
        wait_for 30 reload_ok_since "$t" || true
        ;;
    esac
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

# absent_from_logs <testo>: il testo manca dal log del servizio
# (/var/log/yggdrasil/yggdrasil.log, che deve esistere e non essere vuoto) e
# da quelli raccolti dall'init. Un errore di grep (codice 2, per esempio un
# file illeggibile) è un fallimento, non un'assenza.
absent_from_logs() {
    local status=0
    [ -s /var/log/yggdrasil/yggdrasil.log ] || return 1
    svc_logs >/root/log-init-raccolto.txt 2>&1
    grep -qF -- "$1" /var/log/yggdrasil/yggdrasil.log /root/log-init-raccolto.txt || status=$?
    [ "$status" -eq 1 ]
}

http_status() {
    curl -s -o /dev/null -w '%{http_code}' --max-time 5 "$@" || true
}

health_is_200() {
    [ "$(http_status "$health_url")" = "200" ]
}

has_command() {
    command -v "$1" >/dev/null 2>&1
}

# Elenco dei pacchetti installati, con le versioni, nel formato del gestore
# della famiglia: install.sh non deve cambiarlo.
list_packages() {
    case "$pkg_family" in
    deb) dpkg-query -W -f='${Package} ${Version} ${db:Status-Status}\n' | sort ;;
    apk) apk info -v 2>/dev/null | sort ;;
    rpm) rpm -qa --qf '%{NAME} %{EPOCHNUM}:%{VERSION}-%{RELEASE}.%{ARCH}\n' | sort ;;
    pacman) pacman -Q | sort ;;
    esac
}

packages_unchanged() {
    list_packages >/root/pacchetti-ora.txt
    if ! cmp -s /root/pacchetti-prima.txt /root/pacchetti-ora.txt; then
        echo "   differenze nell'elenco dei pacchetti:"
        diff /root/pacchetti-prima.txt /root/pacchetti-ora.txt | head -n 20 || true
        return 1
    fi
}

# Trappola per i gestori di pacchetti: una directory, messa in testa al PATH
# di ogni esecuzione di install.sh, in cui ogni nome di gestore è uno script
# che registra la chiamata e fallisce. Il registro deve restare vuoto.
tripwire_dir=/root/trappola
tripwire_log=/root/trappola.log
mkdir "$tripwire_dir"
: >"$tripwire_log"
for manager in apt apt-get apt-cache aptitude dpkg dpkg-query apk dnf yum rpm pacman zypper; do
    printf '#!/bin/sh\necho "%s $*" >>%s\nexit 1\n' "$manager" "$tripwire_log" >"$tripwire_dir/$manager"
    chmod 0755 "$tripwire_dir/$manager"
done
no_package_manager_run() {
    if [ -s "$tripwire_log" ]; then
        echo "   gestori di pacchetti avviati:"
        head -n 10 "$tripwire_log"
        return 1
    fi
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

# L'Asterisk installato da yggdrasil: il tarball (asterisk-build) sta in
# $asterisk_dir, con il wrapper `asterisk`, il binario vero `asterisk.bin` e
# le librerie in lib/, loader compreso. Il wrapper fa exec del loader, quindi
# del processo in esecuzione /proc/PID/exe è il loader incluso, il nome
# (comm) è "ld-linux-x86-64" e il binario compare fra gli argomenti.
asterisk_dir="$asterisk_data/versions/asterisk/$ASTERISK_VERSION"
asterisk_binary="$asterisk_dir/asterisk"
asterisk_loader="$asterisk_dir/lib/ld-linux-x86-64.so.2"

# proc_args <PID>: gli argomenti del processo, uno per riga.
proc_args() {
    tr '\0' '\n' <"/proc/$1/cmdline" 2>/dev/null || true
}

# is_installed_asterisk <PID>: il processo esegue il loader di $asterisk_dir
# e ha fra gli argomenti, per intero, il binario $asterisk_dir/asterisk.bin.
is_installed_asterisk() {
    local args
    [ "$(readlink "/proc/$1/exe" 2>/dev/null || true)" = "$asterisk_loader" ] || return 1
    args=$(proc_args "$1")
    grep -qxF -- "$asterisk_dir/asterisk.bin" <<<"$args"
}

# Stampa il PID dell'Asterisk installato, dell'utente yggdrasil, o nulla se
# non c'è (senza far uscire lo script: chi chiama verifica con `check`).
# Solo quel processo: non un altro Asterisk, non un altro utente.
asterisk_pid() {
    local pid
    for pid in $(pgrep -u yggdrasil 2>/dev/null || true); do
        if is_installed_asterisk "$pid"; then
            echo "$pid"
            return 0
        fi
    done
}

asterisk_installed_and_running() {
    [ -f "$asterisk_binary" ] && [ -x "$asterisk_binary" ] && [ -n "$(asterisk_pid)" ]
}

# asterisk_cmdline_is_expected <PID>: gli argomenti sono quelli del wrapper
# installato: loader, librerie da lib/ del tarball, argv0 del wrapper,
# binario vero.
asterisk_cmdline_is_expected() {
    local args expected
    args=$(proc_args "$1" | head -n 7)
    expected=$(printf '%s\n' "$asterisk_loader" --inhibit-cache --library-path "$asterisk_dir/lib" \
        --argv0 "$asterisk_binary" "$asterisk_dir/asterisk.bin")
    if [ "$args" != "$expected" ]; then
        echo "   argomenti trovati: $(tr '\n' ' ' <<<"$args")"
        return 1
    fi
}

# Librerie condivise mappate dal processo che NON vengono dal tarball
# installato (una per riga; nulla se tutte vengono da lì).
foreign_libraries() {
    local maps
    maps=$(cat "/proc/$1/maps" 2>/dev/null || true)
    awk '{ print $6 }' <<<"$maps" | grep -E '\.so(\.[0-9]+)*$' | sort -u |
        grep -vF -- "$asterisk_dir/" || true
}

module_is_running() {
    ari_curl "$ari_url/asterisk/modules/$1" |
        python3 -c 'import json, sys; sys.exit(0 if json.load(sys.stdin).get("status") == "Running" else 1)'
}

service_is_not_active() {
    ! svc_is_active
}

# PID di QUALUNQUE processo Asterisk, di qualunque utente e da qualunque
# percorso: un argomento che è `asterisk` o `asterisk.bin`, o che finisce con
# `/asterisk` o `/asterisk.bin`. Volutamente più largo di asterisk_pid: serve
# a dire "non ne è rimasto nessuno".
any_asterisk_pids() {
    local dir args
    for dir in /proc/[0-9]*; do
        args=$(proc_args "${dir#/proc/}")
        if grep -Eq '(^|/)asterisk(\.bin)?$' <<<"$args"; then
            echo "${dir#/proc/}"
        fi
    done
}

no_asterisk_process() {
    [ -z "$(any_asterisk_pids)" ]
}

no_service_user_process() {
    [ -z "$(pgrep -u yggdrasil 2>/dev/null || true)" ]
}

# Un Asterisk installato è in esecuzione ed è diverso da $1 (il precedente).
new_asterisk_running() {
    local pid
    pid=$(asterisk_pid)
    [ -n "$pid" ] && [ "$pid" != "$1" ]
}

process_is_gone() {
    [ ! -d "/proc/$1" ]
}

# Il servizio ha un processo principale diverso da $1 e /healthz risponde.
restarted_and_healthy() {
    local pid
    pid=$(svc_pid)
    [ -n "$pid" ] && [ "$pid" != "$1" ] && health_is_200
}

# file_lacks_secrets <file>: i segreti arrivano a grep da un descrittore
# (printf è un builtin), mai come argomenti di un comando visibile in `ps`.
# Un file mancante è un fallimento: "non l'ho potuto leggere" non è "assente".
# Anche la password di MongoDB, in chiaro e come compare nell'URI.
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
    [ -z "$mongo_password" ] || patterns+=("$mongo_password")
    [ -z "$mongo_password_encoded" ] || patterns+=("$mongo_password_encoded")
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

# secrets_absent <file…>: né la chiave di sessione, né la password ARI, né
# quella di MongoDB.
secrets_absent() {
    local f
    for f in "$@"; do
        file_lacks_secrets "$f" || return 1
    done
}

# pam_session_modules <servizio>: i moduli "session" della pila PAM del
# servizio (/etc/pam.d/<servizio>), con include, substack e @include risolti;
# uno per riga, solo il nome del file.
pam_session_modules() {
    local file="/etc/pam.d/$1" line kind control module
    [ -f "$file" ] || return 0
    while IFS= read -r line || [ -n "$line" ]; do
        line=${line%%#*}
        # Un controllo tra parentesi quadre ([success=1 default=ignore])
        # contiene spazi: diventa una parola sola.
        while [[ "$line" == *\[*\]* ]]; do
            line="${line%%\[*}complesso${line#*\]}"
        done
        read -r kind control module _ <<<"$line" || true
        case "$kind" in
        @include)
            pam_session_modules "$control"
            continue
            ;;
        esac
        [ "${kind#-}" = "session" ] || continue
        case "$control" in
        include | substack) pam_session_modules "$module" ;;
        *) [ -z "$module" ] || basename "$module" ;;
        esac
    done <"$file"
}

# Nomi delle variabili che pam_env imposta (righe non commentate di
# /etc/environment e di /etc/security/pam_env.conf).
pam_env_names() {
    local f
    for f in /etc/environment /etc/security/pam_env.conf; do
        [ -f "$f" ] || continue
        sed -n 's/^[[:space:]]*\(export[[:space:]]\{1,\}\)\{0,1\}\([A-Za-z_][A-Za-z0-9_]*\).*/\2/p' "$f"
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
    check "$description: il gruppo yggdrasil non esiste" not getent group yggdrasil
    check "$description: nessun file del servizio ($svc_file)" test ! -e "$svc_file"
    check "$description: nessun gestore di pacchetti avviato" no_package_manager_run
    check "$description: elenco dei pacchetti installati identico" packages_unchanged
    check "$description: nessun file temporaneo rimasto in /tmp e /var/tmp" \
        test "$(tmp_listing)" = "$tmp_before"
}

# env_file_uri: il valore di MONGODB_URI in yggdrasil.env, tolte le virgolette
# e gli escape di EnvironmentFile ('\\' e '\"').
env_file_uri() {
    local line
    line=$(grep '^MONGODB_URI=' "$env_file" || true)
    line=${line#MONGODB_URI=\"}
    line=${line%\"}
    line=${line//\\\"/\"}
    line=${line//\\\\/\\}
    printf '%s' "$line"
}

# process_env_uri <PID>: il valore di MONGODB_URI nell'ambiente del processo.
process_env_uri() {
    local line
    while IFS= read -r -d '' line; do
        case "$line" in
        MONGODB_URI=*)
            printf '%s' "${line#MONGODB_URI=}"
            return 0
            ;;
        esac
    done <"/proc/$1/environ"
}

# Gli argomenti di tutti i processi (ciò che `ps` mostra a chiunque), in un
# file: lì la password di MongoDB non deve comparire.
snapshot_cmdlines() {
    local dir
    : >"$1"
    for dir in /proc/[0-9]*; do
        proc_args "${dir#/proc/}" >>"$1"
    done
}

# ids_are <PID> <utente>: UID e GID reali, effettivi, salvati e di
# filesystem del processo sono tutti quelli dell'utente.
ids_are() {
    local uid gid
    uid=$(id -u "$2")
    gid=$(id -g "$2")
    [ "$(sed -n 's/^Uid:[[:space:]]*//p' "/proc/$1/status" | tr -s '[:space:]' ' ')" = "$uid $uid $uid $uid " ] &&
        [ "$(sed -n 's/^Gid:[[:space:]]*//p' "/proc/$1/status" | tr -s '[:space:]' ' ')" = "$gid $gid $gid $gid " ]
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
# L'URI di MongoDB arriva dall'ambiente, mai da un argomento. In testa al
# PATH la trappola per i gestori di pacchetti.
run_install() {
    MONGODB_URI="$mongodb_uri" PATH="$tripwire_dir:$PATH" bash /artifacts/install.sh \
        --tarball "${3:-$base_url/$tarball_name}" \
        --verify-tool "$base_url/yggdrasil-sign-linux-x86_64" \
        --verify-tool-sha256 "$VERIFY_TOOL_SHA256" \
        --public-key "$1" \
        --asterisk-url "$base_url/$asterisk_name" \
        --asterisk-version "$ASTERISK_VERSION" \
        --asterisk-public-key "$PUBLIC_KEY_B64" >"$2" 2>&1
}

# run_install_in_env <file di log> <assegnazioni per env…>: come run_install
# con la chiave giusta, ma con l'ambiente indicato (per le prove sui
# requisiti: senza MONGODB_URI, con un PATH ridotto).
bash_path=$(command -v bash)
run_install_in_env() {
    local log="$1"
    shift
    env "$@" "$bash_path" /artifacts/install.sh \
        --tarball "$base_url/$tarball_name" \
        --verify-tool "$base_url/yggdrasil-sign-linux-x86_64" \
        --verify-tool-sha256 "$VERIFY_TOOL_SHA256" \
        --public-key "$PUBLIC_KEY_B64" \
        --asterisk-url "$base_url/$asterisk_name" \
        --asterisk-version "$ASTERISK_VERSION" \
        --asterisk-public-key "$PUBLIC_KEY_B64" >"$log" 2>&1
}

# Modalità rendered: lo script generato, eseguito SENZA alcun parametro. Tutto
# ciò che gli serve sta nei suoi default (l'URI di MongoDB nell'ambiente).
# $1: file di log; $2: PATH da usare.
rendered_install=/artifacts/install-rendered.sh
run_rendered_install() {
    MONGODB_URI="$mongodb_uri" PATH="$2" "$bash_path" "$rendered_install" >"$1" 2>&1
}

# I comandi che install.sh dichiara di usare: i due elenchi del suo testo, più
# quelli dell'init e quelli per creare l'utente (che lo script sceglie fra
# due coppie: qui la stessa scelta).
declared_commands() {
    sed -n 's/^ROOT_COMMANDS="\(.*\)"$/\1/p; s/^SERVICE_COMMANDS="\(.*\)"$/\1/p' /artifacts/install.sh | tr '\n' ' '
    case "$init_system" in
    systemd) printf 'systemctl ' ;;
    openrc) printf 'rc-service rc-update ' ;;
    esac
    if has_command groupadd && has_command useradd; then
        printf 'groupadd useradd '
    else
        printf 'addgroup adduser delgroup '
    fi
}

# make_path_dir <directory> <comandi esclusi, separati da spazi>: una
# directory con un symlink per ogni comando dichiarato, tranne gli esclusi.
# Usata come unico PATH, dà a install.sh SOLO quei comandi.
make_path_dir() {
    local dir="$1" excluded=" $2 " command target
    mkdir "$dir"
    for command in $(declared_commands); do
        case "$excluded" in
        *" $command "*) continue ;;
        esac
        target=$(command -v "$command") || {
            echo "   comando dichiarato da install.sh ma assente nel sistema di test: $command"
            return 1
        }
        ln -sf "$target" "$dir/$command"
    done
}

# requirement_lines <file di log>: le righe "  - ..." dell'elenco dei
# requisiti mancanti.
requirement_lines() {
    grep -c '^  - ' "$1" || true
}

# rendered_default_is <NOME> <valore>: la riga NOME="valore" compare, identica,
# una sola volta nello script generato.
rendered_default_is() {
    [ "$(grep -cxF -- "$1=\"$2\"" "$rendered_install")" = "1" ]
}

echo "== 1. server HTTP locale per gli artefatti, stato iniziale del sistema"
python3 -m http.server 18080 --bind 127.0.0.1 --directory /artifacts >/root/http.log 2>&1 &
http_pid=$!
check "il server degli artefatti risponde" wait_for 20 curl -fs -o /dev/null --max-time 5 "$http_base/install.sh"
tmp_before=$(tmp_listing)
list_packages >/root/pacchetti-prima.txt
check "l'elenco dei pacchetti installati non è vuoto ($(wc -l </root/pacchetti-prima.txt) righe)" \
    test -s /root/pacchetti-prima.txt
check "controllo: la trappola registra un gestore di pacchetti avviato dal PATH di install.sh" \
    test "$(PATH="$tripwire_dir:$PATH" sh -c 'apt-get update; dnf install x; apk add x; pacman -S x' >/dev/null 2>&1; wc -l <"$tripwire_log")" = "4"
: >"$tripwire_log"
check "init del sistema di test: $init_system" test -n "$init_system"
# Informazioni per chi legge il log (e per la tabella della matrice): il
# sistema e la versione dell'init.
echo "   sistema: $(sed -n 's/^PRETTY_NAME=//p' /etc/os-release 2>/dev/null | tr -d '"' || true)"
case "$init_system" in
systemd) echo "   versione dell'init: $(systemctl --version 2>/dev/null | head -n 1 || true)" ;;
openrc) echo "   versione dell'init: $(openrc --version 2>/dev/null | head -n 1 || true)" ;;
esac
echo "   coreutils: $(install --version 2>&1 | head -n 1 || true)"
# Informazione per chi legge il log: i moduli NSS che il sistema nomina (la
# glibc inclusa nel tarball di Asterisk li cercherebbe).
echo "   nsswitch.conf: $(grep -E '^(passwd|group|hosts):' /etc/nsswitch.conf 2>/dev/null | tr -s '[:space:]' ' ' || true)"

echo "== 2. prova negativa: chiave pubblica diversa"
wrong_key=$(head -c 32 /dev/urandom | base64 -w0)
negative_status=0
run_install "$wrong_key" /root/install-negativa.log || negative_status=$?
check "install.sh con una chiave diversa esce con codice 1 (codice $negative_status)" \
    test "$negative_status" -eq 1
check "il messaggio è 'verifica della firma del tarball fallita'" \
    grep -q 'verifica della firma del tarball fallita' /root/install-negativa.log
check "prima della verifica install.sh ha controllato i requisiti (riga '==>')" \
    grep -qx '==> controllo dei requisiti' /root/install-negativa.log
system_untouched "chiave diversa"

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

echo "== 3b. prove negative sui requisiti: MongoDB obbligatorio, comandi mancanti, init non riconosciuto"
# Tutte con la chiave giusta e il tarball buono: a fermare install.sh è solo
# il requisito mancante, prima di qualunque modifica.
no_uri_status=0
run_install_in_env /root/install-senza-uri.log -u MONGODB_URI PATH="$tripwire_dir:$PATH" || no_uri_status=$?
check "senza URI di MongoDB (né variabile né argomento) install.sh esce con codice 2 (codice $no_uri_status)" \
    test "$no_uri_status" -eq 2
check "senza URI: il messaggio dice come indicarlo e rimanda a docs/mongodb.md" \
    grep -qxF "errore: manca l'URI di MongoDB: indicarlo con la variabile d'ambiente MONGODB_URI oppure con --mongodb-uri. MongoDB va installato e configurato a parte: vedi docs/mongodb.md" \
    /root/install-senza-uri.log
system_untouched "URI assente"

empty_uri_status=0
run_install_in_env /root/install-uri-vuoto.log MONGODB_URI= PATH="$tripwire_dir:$PATH" || empty_uri_status=$?
check "con MONGODB_URI vuota install.sh esce con codice 2 (codice $empty_uri_status)" \
    test "$empty_uri_status" -eq 2
check "MONGODB_URI vuota: il messaggio lo dice" \
    grep -qxF "errore: la variabile d'ambiente MONGODB_URI non può essere vuota" /root/install-uri-vuoto.log
system_untouched "MONGODB_URI vuota"

# PATH ridotto a una directory con i soli comandi che install.sh dichiara,
# meno curl e sha256sum: il messaggio deve nominarli entrambi, e solo loro.
check "PATH ridotto ai comandi dichiarati da install.sh, senza curl e sha256sum" \
    make_path_dir /root/path-senza-due "curl sha256sum"
missing_status=0
run_install_in_env /root/install-comandi-mancanti.log MONGODB_URI="$mongodb_uri" PATH=/root/path-senza-due ||
    missing_status=$?
check "senza curl e sha256sum install.sh esce con codice 1 (codice $missing_status)" \
    test "$missing_status" -eq 1
check "comandi mancanti: il messaggio nomina curl" \
    grep -qxF '  - comando non trovato: curl' /root/install-comandi-mancanti.log
check "comandi mancanti: il messaggio nomina sha256sum" \
    grep -qxF '  - comando non trovato: sha256sum' /root/install-comandi-mancanti.log
check "comandi mancanti: un solo messaggio, con quelle due mancanze e nessun'altra" \
    test "$(grep -c '^errore: requisiti mancanti, nessuna modifica è stata fatta al sistema:$' /root/install-comandi-mancanti.log) $(requirement_lines /root/install-comandi-mancanti.log)" \
    = "1 2"
system_untouched "comandi mancanti"

# Init non riconosciuto: stesso PATH ridotto, completo ma senza i comandi
# dell'init (systemctl; rc-service e rc-update). Il container non viene
# toccato: è install.sh a non trovarli.
check "PATH ridotto ai comandi dichiarati da install.sh, senza quelli dell'init" \
    make_path_dir /root/path-senza-init "systemctl rc-service rc-update"
no_init_status=0
run_install_in_env /root/install-senza-init.log MONGODB_URI="$mongodb_uri" PATH=/root/path-senza-init ||
    no_init_status=$?
check "senza i comandi dell'init install.sh esce con codice 1 (codice $no_init_status)" \
    test "$no_init_status" -eq 1
check "init non riconosciuto: il messaggio lo dice, ed è l'unica mancanza" \
    test "$(grep -cxF '  - init non supportato: servono systemd oppure OpenRC' /root/install-senza-init.log) $(requirement_lines /root/install-senza-init.log)" \
    = "1 1"
# La nota sul PATH compare solo se un comando cercato esiste in una directory
# di sistema di root fuori dal PATH, e nomina solo quei comandi. Quali siano
# dipende dal sistema: rc-service e rc-update stanno in /sbin (Alpine);
# systemctl sta in /usr/bin, che su Debian, Ubuntu e AlmaLinux è distinta da
# /usr/sbin (nessuna nota), mentre su Fedora e Arch /usr/sbin è un symlink a
# /usr/bin e quindi systemctl "esiste in /usr/sbin". L'attesa è ricavata da
# dove stanno davvero i comandi nel sistema di test, guardando il filesystem
# (non il PATH, e non con il codice di install.sh).
misplaced_expected=""
for init_command in systemctl rc-service rc-update; do
    for sbin_dir in /usr/local/sbin /usr/sbin /sbin; do
        if [ -f "$sbin_dir/$init_command" ] && [ -x "$sbin_dir/$init_command" ]; then
            misplaced_expected+="$init_command "
            break
        fi
    done
done
echo "   comandi dell'init presenti in una directory sbin: ${misplaced_expected:-nessuno}"
if [ -n "$misplaced_expected" ]; then
    check "init non riconosciuto: la nota dice che ${misplaced_expected% } (e solo quelli) esistono fuori dal PATH e di controllare il PATH di root" \
        grep -qxF "Nota: comandi presenti in /usr/local/sbin, /usr/sbin o /sbin ma non nel PATH: ${misplaced_expected% }. Controllare il PATH di root (succede con \`su\` senza \`-\`) e rieseguire lo script da una shell di login di root." \
        /root/install-senza-init.log
else
    check "init non riconosciuto: nessuna nota sul PATH (nessun comando dell'init sta in una directory sbin)" \
        not grep -q '^Nota:' /root/install-senza-init.log
fi
system_untouched "init non riconosciuto"

# Il caso che la nota NON deve coprire: systemctl è nel PATH, ma install.sh non
# riconosce systemd come init in esecuzione (manca /run/systemd/system, il
# segno che sd_booted() guarda). La nota direbbe che systemctl "non è nel
# PATH": falso, e su Fedora e Arch (/usr/sbin = /usr/bin) succederebbe. Solo
# con systemd: è l'unico init di cui il test può nascondere il segno senza
# fermare il sistema (la directory è spostata per la sola durata di
# install.sh e rimessa a posto); per OpenRC install.sh guarda /run/openrc e
# /sbin/openrc, che servono a rc-service stesso.
# Log di install.sh prodotti solo su alcuni sistemi: entrano nelle verifiche
# finali sui segreti.
optional_logs=()
if [ "$init_system" = "systemd" ]; then
    optional_logs+=(/root/install-init-nascosto.log)
    mv /run/systemd/system /run/systemd/system.spostato
    hidden_init_status=0
    run_install_in_env /root/install-init-nascosto.log MONGODB_URI="$mongodb_uri" PATH="$tripwire_dir:$PATH" ||
        hidden_init_status=$?
    mv /run/systemd/system.spostato /run/systemd/system
    check "/run/systemd/system rimessa a posto" test -d /run/systemd/system
    check "systemctl nel PATH ma systemd non in esecuzione: install.sh esce con codice 1 (codice $hidden_init_status)" \
        test "$hidden_init_status" -eq 1
    check "systemctl nel PATH ma systemd non in esecuzione: init non supportato, unica mancanza" \
        test "$(grep -cxF '  - init non supportato: servono systemd oppure OpenRC' /root/install-init-nascosto.log) $(requirement_lines /root/install-init-nascosto.log)" \
        = "1 1"
    check "systemctl nel PATH ma systemd non in esecuzione: la nota non dice che systemctl manca dal PATH" \
        not grep -Eq '^Nota: .*systemctl' /root/install-init-nascosto.log
    system_untouched "systemd non in esecuzione"
fi

# Le tre prove che seguono spostano per un momento un file del sistema di
# test (il container è a perdere) e lo rimettono subito a posto, prima di
# qualunque altra verifica: i comandi dell'utente di servizio sono cercati in
# un PATH fisso (/usr/sbin:/usr/bin:/sbin:/bin), che un PATH ridotto non può
# nascondere. L'elenco dei pacchetti non cambia.
service_path=/usr/sbin:/usr/bin:/sbin:/bin

runuser_path=$(PATH="$service_path" command -v runuser)
mv "$runuser_path" /root/runuser.spostato
service_command_status=0
run_install "$PUBLIC_KEY_B64" /root/install-senza-runuser.log || service_command_status=$?
mv /root/runuser.spostato "$runuser_path"
check "runuser rimesso a posto ($runuser_path)" test -x "$runuser_path"
check "senza runuser nel PATH dell'utente di servizio install.sh esce con codice 1 (codice $service_command_status)" \
    test "$service_command_status" -eq 1
check "comando dell'utente di servizio mancante: il messaggio nomina runuser e il PATH in cui è cercato, ed è l'unica mancanza" \
    test "$(grep -cxF "  - comando non trovato in $service_path: runuser" /root/install-senza-runuser.log) $(requirement_lines /root/install-senza-runuser.log)" \
    = "1 1"
system_untouched "comando dell'utente di servizio mancante"

# setsid senza -w: dove c'è BusyBox (Alpine) al posto del setsid di util-linux
# va il suo, che è il caso reale; altrove uno script che rifiuta -w come lui.
setsid_path=$(PATH="$service_path" command -v setsid)
mv "$setsid_path" /root/setsid.spostato
if [ -x /bin/busybox ] && /bin/busybox --list 2>/dev/null | grep -qx setsid; then
    ln -s /bin/busybox "$setsid_path"
    setsid_kind="quello di BusyBox"
else
    printf '#!/bin/sh\nif [ "$1" = "-w" ]; then echo "setsid: unrecognized option: w" >&2; exit 1; fi\nexec /root/setsid.spostato "$@"\n' >"$setsid_path"
    chmod 0755 "$setsid_path"
    setsid_kind="uno script che rifiuta -w"
fi
setsid_status=0
run_install "$PUBLIC_KEY_B64" /root/install-setsid-senza-w.log || setsid_status=$?
rm -f "$setsid_path"
mv /root/setsid.spostato "$setsid_path"
check "setsid rimesso a posto ($setsid_path), e accetta -w" setsid -w true
check "con un setsid che non accetta -w ($setsid_kind) install.sh esce con codice 1 (codice $setsid_status)" \
    test "$setsid_status" -eq 1
check "setsid senza -w: il messaggio lo dice, ed è l'unica mancanza" \
    test "$(grep -cxF "  - setsid non accetta l'opzione -w: serve il setsid di util-linux, quello di BusyBox non basta" /root/install-setsid-senza-w.log) $(requirement_lines /root/install-setsid-senza-w.log)" \
    = "1 1"
system_untouched "setsid senza -w"

# Archivio dei certificati CA assente: i percorsi che install.sh conosce
# vengono spostati e rimessi a posto. Si sposta la voce così com'è, file o
# symlink: su Fedora, AlmaLinux e Arch quelli presenti sono symlink verso un
# file che sta altrove (/etc/pki/ca-trust/extracted, /etc/ca-certificates/
# extracted) e che non viene toccato. Si spostano solo i percorsi che esistono:
# su AlmaLinux 8, 9 e 10 /etc/ssl/certs/ca-certificates.crt manca fin
# dall'inizio (/etc/ssl/certs è un symlink a /etc/pki/tls/certs, dove c'è solo
# ca-bundle.crt) e viene saltato; su Fedora e Arch c'è, come symlink, e viene
# spostato insieme agli altri (lo mostrano le righe "archivio CA:" stampate
# più avanti nel log, dopo l'aggiunta della CA di prova).
moved_bundles=()
for bundle in /etc/ssl/certs/ca-certificates.crt /etc/pki/tls/certs/ca-bundle.crt /etc/ssl/cert.pem /etc/ssl/ca-bundle.pem; do
    if [ -e "$bundle" ] || [ -L "$bundle" ]; then
        mv "$bundle" "$bundle.spostato"
        moved_bundles+=("$bundle")
    fi
done
check "controllo: almeno un archivio di certificati CA era presente (spostati: ${moved_bundles[*]:-nessuno})" \
    test "${#moved_bundles[@]}" -ge 1
ca_status=0
run_install "$PUBLIC_KEY_B64" /root/install-senza-ca.log || ca_status=$?
for bundle in "${moved_bundles[@]}"; do
    mv "$bundle.spostato" "$bundle"
done
check "archivio dei certificati CA rimesso a posto (${#moved_bundles[@]} percorsi, nessuno vuoto)" \
    test "$(for bundle in "${moved_bundles[@]}"; do [ -s "$bundle" ] && echo ok; done | wc -l)" = "${#moved_bundles[@]}"
check "senza archivio dei certificati CA install.sh esce con codice 1 (codice $ca_status)" test "$ca_status" -eq 1
check "certificati CA assenti: il messaggio dice di installarli, ed è l'unica mancanza" \
    test "$(grep -c '^  - archivio dei certificati CA non trovato (cercato in: .*): installare i certificati CA del sistema$' /root/install-senza-ca.log) $(requirement_lines /root/install-senza-ca.log)" \
    = "1 1"
system_untouched "certificati CA assenti"

# Fusi orari assenti: /usr/share/zoneinfo viene spostata per la sola durata
# di install.sh e rimessa a posto (senza, Asterisk valuterebbe gli orari
# delle rotte in UTC; la sezione 16h lo prova con le chiamate).
mv /usr/share/zoneinfo /root/zoneinfo.spostato
zoneinfo_status=0
run_install "$PUBLIC_KEY_B64" /root/install-senza-zoneinfo.log || zoneinfo_status=$?
mv /root/zoneinfo.spostato /usr/share/zoneinfo
check "/usr/share/zoneinfo rimessa a posto (c'è Europe/Rome)" test -f /usr/share/zoneinfo/Europe/Rome
check "senza fusi orari install.sh esce con codice 1 (codice $zoneinfo_status)" test "$zoneinfo_status" -eq 1
check "fusi orari assenti: il messaggio dice di installare tzdata, ed è l'unica mancanza" \
    test "$(grep -cxF '  - fusi orari non trovati (/usr/share/zoneinfo/Europe/Rome): installare il pacchetto tzdata' /root/install-senza-zoneinfo.log) $(requirement_lines /root/install-senza-zoneinfo.log)" \
    = "1 1"
system_untouched "fusi orari assenti"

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
# Il comando della famiglia per aggiungere una CA allo store di sistema.
case "$pkg_family" in
deb | apk)
    mkdir -p /usr/local/share/ca-certificates
    install -m 0644 "$tls_dir/ca.crt" /usr/local/share/ca-certificates/yggdrasil-install-test.crt
    check "update-ca-certificates" update-ca-certificates
    ;;
rpm)
    install -m 0644 "$tls_dir/ca.crt" /etc/pki/ca-trust/source/anchors/yggdrasil-install-test.crt
    check "update-ca-trust" update-ca-trust
    ;;
pacman)
    install -m 0644 "$tls_dir/ca.crt" /etc/ca-certificates/trust-source/anchors/yggdrasil-install-test.crt
    check "update-ca-trust" update-ca-trust
    ;;
esac
# Informazione per chi legge il log: dove sta, in questo sistema, l'archivio
# che install.sh accetta (il binario statico di yggdrasil deve trovarlo da sé).
for bundle in /etc/ssl/certs/ca-certificates.crt /etc/pki/tls/certs/ca-bundle.crt /etc/ssl/cert.pem /etc/ssl/ca-bundle.pem; do
    if [ -e "$bundle" ]; then
        echo "   archivio CA: $bundle -> $(realpath "$bundle")"
    fi
done
check "con la CA nello store curl accetta https://localhost senza opzioni" \
    wait_for 20 curl -fs -o /dev/null --max-time 5 "$https_base/install.sh"
base_url="$https_base"
asterisk_url="$base_url/$asterisk_name"

echo "== 5. installazione, tutti gli URL in HTTPS (umask 077; PATH ridotto ai soli comandi dichiarati da install.sh)"
# Il PATH è una directory con i soli comandi che install.sh dichiara in
# check_requirements: se lo script ne usasse uno non dichiarato,
# l'installazione fallirebbe qui. Nessun gestore di pacchetti è raggiungibile.
check "PATH ridotto ai comandi dichiarati da install.sh" make_path_dir /root/path-dichiarato ""
echo "   comandi: $(find /root/path-dichiarato -mindepth 1 -printf '%f\n' | sort | tr '\n' ' ')"
install_status=0
if [ "$install_test_mode" = "rendered" ]; then
    echo "   modalità rendered: $rendered_install senza parametri"
    (umask 077 && run_rendered_install /root/install-1.log /root/path-dichiarato) || install_status=$?
else
    (umask 077 && run_install_in_env /root/install-1.log MONGODB_URI="$mongodb_uri" PATH=/root/path-dichiarato) ||
        install_status=$?
fi
if [ "$install_status" -ne 0 ]; then
    tail -n 40 /root/install-1.log
fi
check "install.sh esce con codice 0 (codice $install_status)" test "$install_status" -eq 0
session_key=$(read_session_key)
check "la chiave di sessione è stata generata" test -n "$session_key"
check "il log di installazione non contiene la chiave di sessione né la password di MongoDB" \
    file_lacks_secrets /root/install-1.log
check "il log di installazione non contiene 'mongodb://'" \
    not grep -q 'mongodb://' /root/install-1.log
check "messaggio finale: prima installazione, con wizard e tunnel SSH" \
    grep -q 'ssh -L 8080:127.0.0.1:8080 utente@server' /root/install-1.log
check "messaggio finale: avviso su bind_addr" grep -q 'non cambiare bind_addr' /root/install-1.log
case "$init_system" in
systemd)
    check "messaggio finale: comandi di systemd per avvio, stato e log" \
        test "$(grep -cxE '  1\. systemctl start yggdrasil|Stato del servizio: systemctl status yggdrasil|Log del servizio:   journalctl -u yggdrasil' /root/install-1.log)" = "3"
    check "messaggio finale: nessuna riga su OpenRC" not grep -q 'OpenRC' /root/install-1.log
    ;;
openrc)
    check "messaggio finale: comandi di OpenRC per avvio, stato e log" \
        test "$(grep -cxE '  1\. rc-service yggdrasil start|Stato del servizio: rc-service yggdrasil status|Log del servizio:   /var/log/yggdrasil/openrc\.err\.log e openrc\.out\.log' /root/install-1.log)" = "3"
    check "messaggio finale: dichiara l'assenza dell'isolamento di systemd" \
        grep -q '^OpenRC: il servizio gira senza l.isolamento che la unit systemd applica$' /root/install-1.log
    check "messaggio finale: NoNewPrivileges solo dove supervise-daemon conosce no_new_privs" \
        grep -q "NoNewPrivileges c'è solo dove" /root/install-1.log
    ;;
esac
check "install.sh non ha avviato alcun gestore di pacchetti" no_package_manager_run
check "elenco dei pacchetti installati identico a prima di install.sh" packages_unchanged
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

echo "== 6. utente, proprietari, modi, file del servizio, URI di MongoDB"
passwd_entry=$(getent passwd yggdrasil)
IFS=: read -r _ _ service_uid service_gid _ service_home service_shell <<<"$passwd_entry"
check "utente yggdrasil di sistema (UID $service_uid < 1000), home /var/lib/yggdrasil" \
    test "$([ "$service_uid" -gt 0 ] && [ "$service_uid" -lt 1000 ] && echo sistema) $service_home" = "sistema /var/lib/yggdrasil"
check "utente yggdrasil senza shell di login ($service_shell)" \
    test "$(basename "$service_shell") $([ -x "$service_shell" ] && echo esiste)" = "nologin esiste"
# useradd lascia vuoto l'elenco dei membri del gruppo primario; adduser di
# BusyBox vi scrive l'utente stesso. In entrambi i casi nessun ALTRO membro.
group_members=$(getent group "$service_gid" | cut -d: -f4)
check "gruppo primario omonimo, unico gruppo dell'utente" \
    test "$(getent group "$service_gid" | cut -d: -f1) $(id -Gn yggdrasil)" = "yggdrasil yggdrasil"
check "il gruppo yggdrasil non ha altri membri (elenco: '${group_members}')" \
    test "$group_members" = "" -o "$group_members" = "yggdrasil"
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
check "$svc_file $svc_file_mode" owner_mode_is "$svc_file" "$svc_file_mode"
check "nessun file parziale in /etc/yggdrasil" \
    test -z "$(find /etc/yggdrasil -maxdepth 1 -name '.*' ! -name . -print)"
launcher=/etc/yggdrasil/yggdrasil-openrc-launcher.sh
case "$init_system" in
openrc)
    check "lanciatore di OpenRC root:root 755, fuori da /var/lib/yggdrasil" owner_mode_is "$launcher" "root:root 755"
    check "il lanciatore installato è identico a quello del tarball firmato" \
        test "$(sha256sum <"$launcher")" \
        = "$(tar -xzOf "/artifacts/$tarball_name" yggdrasil-openrc-launcher.sh 2>/dev/null | sha256sum)"
    check "lo script di init esegue il lanciatore" grep -qxF "command=$launcher" "$svc_file"
    # Il lanciatore con un PATH in cui manca readlink (ci sono solo id e
    # sleep): senza readlink non riconoscerebbe alcun Asterisk rimasto. Deve
    # dirlo e uscire con errore, senza avviare yggdrasil. Eseguito come utente
    # yggdrasil, come fa supervise-daemon; il servizio non è ancora avviato.
    mkdir /opt/path-senza-readlink
    ln -s "$(command -v id)" /opt/path-senza-readlink/id
    ln -s "$(command -v sleep)" /opt/path-senza-readlink/sleep
    launcher_status=0
    timeout -k 5 30 runuser -u yggdrasil -- env -i PATH=/opt/path-senza-readlink /bin/sh "$launcher" \
        --config "$config_file" >/root/lanciatore-senza-readlink.log 2>&1 || launcher_status=$?
    check "lanciatore con un PATH senza readlink: esce con codice 1 (codice $launcher_status)" \
        test "$launcher_status" -eq 1
    check "lanciatore con un PATH senza readlink: il messaggio nomina readlink, e solo quello" \
        test "$(cat /root/lanciatore-senza-readlink.log)" \
        = "yggdrasil-openrc-launcher: comandi non trovati nel PATH del servizio: readlink: yggdrasil non viene avviato"
    check "lanciatore con un PATH senza readlink: nessun processo dell'utente yggdrasil avviato" no_service_user_process
    rm -r /opt/path-senza-readlink
    # Nomi rifiutati in yggdrasil.env: lo script di init lo legge da root
    # dentro openrc-run, e variabili della glibc come GLIBC_TUNABLES o
    # MALLOC_* cambierebbero il comportamento dei processi di root avviati da
    # lì. Una riga in più nel file: l'avvio è bloccato con il messaggio, il
    # valore non viene stampato, nessun processo dell'utente yggdrasil parte.
    # Il servizio non è ancora avviato; il file torna poi identico.
    env_sum_before=$(sha256sum <"$env_file")
    cp -p "$env_file" /root/yggdrasil.env.prima-dei-nomi
    for rejected in GLIBC_TUNABLES=glibc.malloc.check=3 MALLOC_ARENA_MAX=valore-di-prova-2; do
        rejected_name=${rejected%%=*}
        rejected_value=${rejected#*=}
        cp -p /root/yggdrasil.env.prima-dei-nomi "$env_file"
        printf '%s="%s"\n' "$rejected_name" "$rejected_value" >>"$env_file"
        rejected_status=0
        rc-service yggdrasil start >"/root/avvio-$rejected_name.log" 2>&1 || rejected_status=$?
        sed "s/^/   avvio con $rejected_name: /" "/root/avvio-$rejected_name.log"
        check "$rejected_name in yggdrasil.env: l'avvio del servizio fallisce (codice $rejected_status)" \
            test "$rejected_status" -ne 0
        check "$rejected_name in yggdrasil.env: il messaggio dice che la variabile non è ammessa" \
            grep -qF "$env_file: la variabile $rejected_name non è ammessa" "/root/avvio-$rejected_name.log"
        check "$rejected_name in yggdrasil.env: il valore non compare nel messaggio" \
            not grep -qF "$rejected_value" "/root/avvio-$rejected_name.log"
        check "$rejected_name in yggdrasil.env: nessun processo dell'utente yggdrasil avviato" no_service_user_process
        check "$rejected_name in yggdrasil.env: il servizio non è attivo" not svc_is_active
    done
    mv -f /root/yggdrasil.env.prima-dei-nomi "$env_file"
    check "dopo le prove dei nomi rifiutati yggdrasil.env è identico a prima, root:yggdrasil 640" \
        test "$(sha256sum <"$env_file") $(stat -c '%U:%G %a' "$env_file")" = "$env_sum_before root:yggdrasil 640"
    ;;
systemd)
    check "con systemd il lanciatore di OpenRC e lo script di init non sono installati" \
        test "$(find "$launcher" /etc/init.d/yggdrasil 2>/dev/null | wc -l)" = "0"
    ;;
esac
check "il servizio è abilitato all'avvio ($init_system)" svc_is_enabled
check "install.sh non ha avviato il servizio" not svc_is_active
check "yggdrasil.env contiene l'URI di MongoDB passato, byte per byte" test "$(env_file_uri)" = "$mongodb_uri"
check "yggdrasil.env ha due sole righe: YGGDRASIL_SESSION_KEY e MONGODB_URI" \
    test "$(sed 's/=.*//' "$env_file" | tr '\n' ' ')" = "YGGDRASIL_SESSION_KEY MONGODB_URI "
check "nessun mongod nel sistema di test: MongoDB è solo quello esterno" not has_command mongod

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
check "l'utente yggdrasil non modifica il file del servizio ($svc_file)" \
    not as_service_user sh -c 'echo "# prova" >> "$1"' sh "$svc_file"
check "nulla è cambiato: nessun 'intruso', nessun '*.via', config.toml e yggdrasil.env senza la riga di prova" \
    test "$(find /etc/yggdrasil /var/lib /var/log -maxdepth 2 \( -name 'intruso*' -o -name '*.via' \) | wc -l) $(grep -c '^# prova$' "$config_file" "$env_file" "$svc_file" | tr '\n' ' ')" \
    = "0 $config_file:0 $env_file:0 $svc_file:0 "

echo "== 8. primo avvio (setup mode)"
check "avvio del servizio ($init_system)" svc_start
check "/healthz risponde 200 entro 60 s" wait_for 60 health_is_200
main_pid=$(svc_pid)
check "il servizio ha un processo principale (PID: ${main_pid:-nessuno})" test -n "$main_pid"
check "il processo gira come utente e gruppo yggdrasil (UID e GID reali, effettivi, salvati, di filesystem)" \
    ids_are "$main_pid" yggdrasil
check "il processo esegue il binario installato" \
    test "$(readlink "/proc/$main_pid/exe")" = "/var/lib/yggdrasil/versions/$YGGDRASIL_VERSION/yggdrasil"
check "l'ambiente del processo contiene MONGODB_URI identico a quello passato a install.sh" \
    test "$(process_env_uri "$main_pid")" = "$mongodb_uri"
snapshot_cmdlines /root/argomenti-dei-processi.txt
check "controllo: l'elenco degli argomenti dei processi contiene il servizio" \
    grep -qxF -- '/var/lib/yggdrasil/current/yggdrasil' /root/argomenti-dei-processi.txt
check "la password di MongoDB non compare negli argomenti di alcun processo (ciò che mostra ps)" \
    file_lacks_secrets /root/argomenti-dei-processi.txt
check "'mongodb://' non compare negli argomenti di alcun processo" \
    not grep -q 'mongodb://' /root/argomenti-dei-processi.txt

if [ "$init_system" = "systemd" ]; then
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
else
echo "== 9. OpenRC: nessun mount namespace, restano utente, permessi e supervise-daemon"
# La sezione 9 di systemd verifica ProtectSystem, ReadWritePaths e il mount
# namespace del servizio: OpenRC non ha nulla di equivalente (lo dichiarano
# lo script di init e il messaggio finale di install.sh), quindi lì quelle
# verifiche non hanno un oggetto. Al loro posto: ciò che su OpenRC protegge
# davvero il sistema.
# L'elenco può ripetere il GID (adduser di BusyBox scrive l'utente fra i
# membri del suo gruppo primario, e initgroups lo aggiunge una seconda volta):
# conta l'insieme, che deve essere il solo gruppo yggdrasil. Nessuno dei
# gruppi di root (disk, wheel, ...) deve arrivare al servizio.
check "il processo non ha gruppi supplementari oltre a yggdrasil" \
    test "$(sed -n 's/^Groups:[[:space:]]*//p' "/proc/$main_pid/status" | tr -s '[:space:]' '\n' | sort -u | tr '\n' ' ')" \
    = "$(id -g yggdrasil) "
check "NoNewPrivs: 1 nel processo del servizio (no_new_privs di supervise-daemon)" \
    grep -q '^NoNewPrivs:[[:space:]]*1$' "/proc/$main_pid/status"
check "con utente e gruppo del servizio la scrittura in config.toml fallisce" \
    not as_service_user sh -c 'echo "# prova" >> /etc/yggdrasil/config.toml'
check "con utente e gruppo del servizio la scrittura in yggdrasil.env fallisce" \
    not as_service_user sh -c 'echo "# prova" >> /etc/yggdrasil/yggdrasil.env'
check "con utente e gruppo del servizio la scrittura in /etc/init.d/yggdrasil fallisce" \
    not as_service_user sh -c 'echo "# prova" >> /etc/init.d/yggdrasil'
check "con utente e gruppo del servizio la scrittura nel lanciatore fallisce, e non lo si può sostituire" \
    not as_service_user sh -c 'echo "# prova" >> "$1" || mv "$1" "$1.via" || rm "$1"' sh "$launcher"
check "il lanciatore è intatto (identico a quello del tarball firmato)" \
    test "$(sha256sum <"$launcher")" \
    = "$(tar -xzOf "/artifacts/$tarball_name" yggdrasil-openrc-launcher.sh 2>/dev/null | sha256sum)"
check "con utente e gruppo del servizio non si crea né si sostituisce nulla in /etc/init.d e in /etc/yggdrasil" \
    not as_service_user sh -c 'touch /etc/init.d/.prova || mv /etc/init.d/yggdrasil /etc/init.d/yggdrasil.via || touch /etc/yggdrasil/.prova'
check "nulla è cambiato: nessun file di prova, config.toml, yggdrasil.env e /etc/init.d/yggdrasil senza la riga di prova" \
    test "$(find /etc/init.d /etc/yggdrasil -maxdepth 1 \( -name '.prova' -o -name '*.via' \) | wc -l) $(grep -c '^# prova$' "$config_file" "$env_file" /etc/init.d/yggdrasil | tr '\n' ' ')" \
    = "0 $config_file:0 $env_file:0 /etc/init.d/yggdrasil:0 "
check "i log di stdout e stderr del servizio sono stati aperti come utente yggdrasil (root non scrive in /var/log/yggdrasil)" \
    test "$(stat -c '%U:%G' /var/log/yggdrasil/openrc.out.log /var/log/yggdrasil/openrc.err.log | tr '\n' ' ')" \
    = "yggdrasil:yggdrasil yggdrasil:yggdrasil "
check "il servizio è sorvegliato da supervise-daemon (padre del processo principale, di root)" \
    test "$(supervisor_pid=$(ps -o ppid= -p "$main_pid" | tr -d ' ') && stat -c '%u' "/proc/$supervisor_pid" && readlink "/proc/$supervisor_pid/exe")" \
    = "0
$(command -v supervise-daemon)"
check "gli argomenti di supervise-daemon non contengono variabili d'ambiente del servizio" \
    not grep -Eq 'YGGDRASIL_SESSION_KEY|MONGODB_URI' /root/argomenti-dei-processi.txt
killed_pid="$main_pid"
check "SIGKILL al processo principale (PID $killed_pid)" kill -KILL "$killed_pid"
check "supervise-daemon lo riavvia: nuovo PID e /healthz a 200 entro 60 s" \
    wait_for 60 restarted_and_healthy "$killed_pid"
main_pid=$(svc_pid)
check "il processo riavviato (PID: ${main_pid:-nessuno}) gira ancora come yggdrasil, con NoNewPrivs" \
    test "$(ids_are "$main_pid" yggdrasil && grep -c '^NoNewPrivs:[[:space:]]*1$' "/proc/$main_pid/status")" = "1"
check "il servizio non è in stato 'crashed'" not svc_is_failed
# Che `rc-service yggdrasil stop` termini anche Asterisk si verifica nella
# sezione 18, quando Asterisk è in esecuzione (qui, in setup mode, non c'è).
fi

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
check "il processo del servizio (PID $main_pid) termina da solo entro 30 s" wait_for 30 process_is_gone "$main_pid"
case "$init_system" in
systemd)
    check "il servizio non è più attivo" wait_for 30 service_is_not_active
    check "il servizio è terminato con codice 0" \
        test "$(systemctl show yggdrasil -p ExecMainStatus --value)" = "0"
    check "il servizio non è in stato failed" not svc_is_failed
    ;;
openrc)
    # supervise-daemon riavvia il servizio dopo ogni uscita, anche con codice
    # 0 (systemd, con Restart=on-failure, no): qui il servizio riparte da
    # solo. Il codice d'uscita non è leggibile da OpenRC: supervise-daemon lo
    # scrive solo su syslog, che nel container non c'è.
    check "supervise-daemon riavvia il servizio da solo: nuovo PID e /healthz a 200 entro 60 s" \
        wait_for 60 restarted_and_healthy "$main_pid"
    check "il servizio non è in stato 'crashed'" not svc_is_failed
    ;;
esac

echo "== 11. secondo avvio (servizio completo)"
# Con OpenRC il servizio è già ripartito: l'avvio è un comando senza effetto
# che deve comunque riuscire.
check "avvio del servizio ($init_system)" svc_start
check "/healthz risponde 200 entro 60 s" wait_for 60 health_is_200
main_pid=$(svc_pid)
check "il servizio ha un processo principale (PID: ${main_pid:-nessuno})" test -n "$main_pid"

echo "== 12. Asterisk scaricato in HTTPS e avviato"
check "platform_config letto da MongoDB con l'URI dell'utente applicativo" mongo_platform_config
check "platform_config contiene l'URL HTTPS e la versione passati a install.sh" \
    test "$(sed -n 1p "$platform_config_file") $(sed -n 2p "$platform_config_file")" \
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
# Il wrapper fa exec del loader incluso: l'eseguibile del processo è quel
# loader, e il binario vero è fra gli argomenti. Entrambi devono essere
# quelli della versione installata sotto /var/lib/yggdrasil, per intero.
check "il processo asterisk esegue il loader del tarball scaricato ($asterisk_loader)" \
    test "$(readlink "/proc/$running_pid/exe")" = "$asterisk_loader"
check "gli argomenti del processo sono quelli del wrapper installato: librerie da lib/ e binario $asterisk_dir/asterisk.bin" \
    asterisk_cmdline_is_expected "$running_pid"
check "wrapper, binario e loader installati sono file regolari dell'utente yggdrasil" \
    test "$(stat -c '%F %U' "$asterisk_binary" "$asterisk_dir/asterisk.bin" "$asterisk_loader" | sort -u)" \
    = "regular file yggdrasil"
check "il processo asterisk è figlio del processo principale del servizio (PID $main_pid), utente yggdrasil" \
    test "$(ps -o ppid=,user= -p "$running_pid" | tr -s ' ' | sed 's/^ //; s/ $//')" = "$main_pid yggdrasil"
check "è l'unico processo Asterisk del sistema" test "$(any_asterisk_pids | tr '\n' ' ')" = "$running_pid "
foreign=$(foreign_libraries "$running_pid" | tr '\n' ' ')
check "controllo: il processo mappa la libc del tarball" \
    grep -qF -- "$asterisk_dir/lib/libc.so.6" "/proc/$running_pid/maps"
check "Asterisk non ha caricato librerie del sistema, solo quelle del proprio tarball (estranee: ${foreign:-nessuna})" \
    test -z "$foreign"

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
check "PID del processo principale del servizio invariato ($main_pid)" test "$(svc_pid)" = "$main_pid"
if [ "$init_system" = "systemd" ]; then
    check "NRestarts = 0" test "$(systemctl show yggdrasil -p NRestarts --value)" = "0"
fi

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
# Il nome del processo (comm) è quello del loader: lo si riconosce dal PID.
check "porta UDP 5060 in ascolto, del processo asterisk (PID $pid_before)" \
    grep -Eq ":5060[[:space:]].*users:\(\(\"[^\"]+\",pid=$pid_before," /root/ss.txt

echo "== 16b. UI web servita dal binario: asset, guardia, login, dashboard, 403"
ui_base=http://127.0.0.1:8080
# ui_request <nome> <curl args…>: corpo in /root/ui-<nome>.body, intestazioni
# in /root/ui-<nome>.headers, stampa il codice HTTP.
ui_request() {
    local name="$1"
    shift
    curl -s -o "/root/ui-$name.body" -D "/root/ui-$name.headers" -w '%{http_code}' --max-time 10 "$@" || true
}
# header_values <nome> <intestazione in minuscolo>: i valori, uno per riga.
header_values() {
    awk -v name="$2" '{ sub(/\r$/, "") } tolower(substr($0, 1, length(name) + 1)) == name ":" {
        value = substr($0, length(name) + 2); sub(/^[ \t]+/, "", value); print value }' "/root/ui-$1.headers"
}
# session_cookie <nome>: "ygg_session=…" dal Set-Cookie della risposta, senza
# attributi (non viene stampato).
session_cookie() {
    header_values "$1" set-cookie | sed -n 's/^\(ygg_session=[^;]*\).*/\1/p' | head -n 1
}
login_form=(-X POST -H 'Content-Type: application/x-www-form-urlencoded'
    -H 'Accept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8')

ui_status=$(ui_request login-page "$ui_base/$tenant_slug/login")
check "GET /$tenant_slug/login -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "la pagina di login collega /pkg/yggdrasil.css" grep -qF '/pkg/yggdrasil.css' /root/ui-login-page.body
ui_status=$(ui_request css "$ui_base/pkg/yggdrasil.css")
check "GET /pkg/yggdrasil.css -> 200 (stato $ui_status)" test "$ui_status" = "200"
# CSS minificato da lightningcss (cargo-leptos): oklch(0.508 0.118 165.612)
# del tema compare come oklch(50.8% .118 165.612), stesso valore.
check "il CSS contiene il colore primario del tema (oklch(50.8% .118 165.612))" \
    grep -qF 'oklch(50.8% .118 165.612)' /root/ui-css.body
ui_status=$(ui_request wasm "$ui_base/pkg/yggdrasil.wasm")
check "GET /pkg/yggdrasil.wasm -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "/pkg/yggdrasil.wasm ha Content-Type application/wasm ($(header_values wasm content-type))" \
    test "$(header_values wasm content-type)" = "application/wasm"
ui_status=$(ui_request dashboard-anonima "$ui_base/$tenant_slug/")
check "GET /$tenant_slug/ senza cookie -> 303 (stato $ui_status)" test "$ui_status" = "303"
check "senza cookie il redirect porta a /$tenant_slug/login ($(header_values dashboard-anonima location))" \
    test "$(header_values dashboard-anonima location)" = "/$tenant_slug/login"
# Controllo d'origine: un form da un altro sito non entra, nessun cookie.
ui_status=$(ui_request login-cross-site "${login_form[@]}" -H 'Origin: https://evil.example' \
    --data "tenant=$tenant_slug&username=mrossi&password=password123" "$ui_base/api/tenant_login")
check "login con Origin: https://evil.example -> 403 senza Set-Cookie (stato $ui_status)" \
    test "$ui_status $(header_values login-cross-site set-cookie | wc -l)" = "403 0"
# Come il browser: form della pagina di login, stessa origine.
ui_status=$(ui_request login-admin "${login_form[@]}" -H "Origin: $ui_base" -H 'Sec-Fetch-Site: same-origin' \
    --data "tenant=$tenant_slug&username=mrossi&password=password123" "$ui_base/api/tenant_login")
check "login dell'amministratore del tenant (POST /api/tenant_login, stessa origine) -> 303 (stato $ui_status)" \
    test "$ui_status" = "303"
check "dopo il login il redirect porta a /$tenant_slug/ ($(header_values login-admin location))" \
    test "$(header_values login-admin location)" = "/$tenant_slug/"
admin_cookie=$(session_cookie login-admin)
check "il login imposta il cookie ygg_session" test -n "$admin_cookie"
ui_status=$(ui_request dashboard-admin -H "Cookie: $admin_cookie" "$ui_base/$tenant_slug/")
check "GET /$tenant_slug/ con la sessione dell'amministratore -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "la dashboard mostra Asterisk" grep -qF 'Asterisk' /root/ui-dashboard-admin.body
check "la dashboard mostra 'In esecuzione'" grep -qF 'In esecuzione' /root/ui-dashboard-admin.body
# La pagina arriva in streaming (lo stato è un frammento finale): ripetuta,
# deve arrivare sempre intera. Un panic nella pulizia del componente su un
# altro thread del runtime interrompeva circa tre risposte su quattro (curl
# con codice 18) prima del frammento con lo stato.
dashboard_always_complete() {
    local i rc
    for i in $(seq 1 30); do
        rc=0
        curl -s -o /root/ui-dashboard-ripetuta.body --max-time 10 -H "Cookie: $admin_cookie" \
            "$ui_base/$tenant_slug/" || rc=$?
        if [ "$rc" -ne 0 ] || ! grep -qF 'In esecuzione' /root/ui-dashboard-ripetuta.body; then
            echo "   richiesta $i: codice di curl $rc, 'In esecuzione' $(grep -cF 'In esecuzione' /root/ui-dashboard-ripetuta.body) volte"
            return 1
        fi
    done
}
check "30 GET /$tenant_slug/ di fila: risposta sempre intera (curl 0) e con 'In esecuzione'" \
    dashboard_always_complete
check "utente senza grant Stato creato in MongoDB (ruolo senza-stato)" mongo_create_no_stato_user
check "esito della creazione: $(cat "$no_stato_file" 2>/dev/null)" \
    grep -qx 'utente-senza-stato-creato grant-stato=0' "$no_stato_file"
# Senza Origin né Sec-Fetch-Site (client non browser): ammesso.
ui_status=$(ui_request login-senza-stato "${login_form[@]}" \
    --data "tenant=$tenant_slug&username=senzastato&password=password123" "$ui_base/api/tenant_login")
check "login dell'utente senza Stato -> 303 (stato $ui_status)" test "$ui_status" = "303"
no_stato_cookie=$(session_cookie login-senza-stato)
check "il login dell'utente senza Stato imposta il cookie ygg_session" test -n "$no_stato_cookie"
ui_status=$(ui_request dashboard-senza-stato -H "Cookie: $no_stato_cookie" "$ui_base/$tenant_slug/")
check "GET /$tenant_slug/ con l'utente senza Stato -> 403 (stato $ui_status)" test "$ui_status" = "403"
check "la risposta 403 è la pagina 'Accesso negato'" grep -qF 'Accesso negato' /root/ui-dashboard-senza-stato.body
check "la risposta 403 non mostra lo stato di Asterisk" not grep -qF 'In esecuzione' /root/ui-dashboard-senza-stato.body

if want 16c; then
echo "== 16c. chiamate end-to-end con SIPp: interni, trunk per IP e con registrazione, rotte, reload senza riavvio, isolamento, frode"
# Dati creati con le API REST (form urlencoded, sessione ygg_session):
#   acme: interni 100 (CallerID in uscita 0612345600) e 101, trunk "prov" per
#         IP verso il provider finto (nasce in attesa: lo approva la
#         piattaforma, passo 1b, prima delle chiamate che lo usano), rotta in
#         uscita _0X. (strip 1, prepend 39), rotta in entrata DID
#         0612345678 -> 100;
#   beta: interno 100.
# I telefoni (container "tel") registrano il Contact sulle porte 5071 (100),
# 5072 (101) e 5073 (beta-100), dove poi risponde un UAS di SIPp; il
# REGISTER parte dalla stessa porta (-p), perché gli interni hanno
# rewrite_contact = yes e Asterisk registra l'indirizzo da cui arriva. Il
# provider finto (container "prov") ascolta sulla 5060. Asterisk è
# $PBX_IP:5060.
# sipp_count <prov|tel|alt> <nome> <testo>: righe dei messaggi del sipp <nome>
# che contengono <testo>; un messaggio d'errore (non un numero) se il file
# dei messaggi manca.
pbx="$PBX_IP:5060"
sipp_count() {
    sipp_relay "$1" count "$2" "$3" | sed -n 's/^   | //p' | tail -n 1
}

# sip_ports_of <PID>: UDP e TCP 5060 in ascolto, entrambi del processo <PID>.
sip_ports_of() {
    ss -lunp >/root/ss-udp.txt 2>&1 || true
    ss -ltnp >/root/ss-tcp.txt 2>&1 || true
    grep -Eq ":5060[[:space:]].*users:\(\(\"[^\"]+\",pid=$1," /root/ss-udp.txt &&
        grep -Eq ":5060[[:space:]].*users:\(\(\"[^\"]+\",pid=$1," /root/ss-tcp.txt
}
# body_has <nome> <testo>…: il corpo /root/ui-<nome>.body contiene tutti i
# testi.
body_has() {
    local name="$1" text
    shift
    for text in "$@"; do
        grep -qF -- "$text" "/root/ui-$name.body" || return 1
    done
}
# json_get <file> <espressione Python su d>: valore dal JSON del file, o nulla.
json_get() {
    python3 -c 'import json, sys; d = json.load(open(sys.argv[1])); print(eval(sys.argv[2]))' "$1" "$2" 2>/dev/null || true
}
# api <nome> <metodo> <percorso> <cookie> [dati form]: stampa il codice HTTP;
# corpo e intestazioni come ui_request.
api() {
    local name="$1" method="$2" path="$3" cookie="$4"
    shift 4
    if [ $# -gt 0 ]; then
        ui_request "$name" -X "$method" -H "Cookie: $cookie" \
            -H 'Content-Type: application/x-www-form-urlencoded' --data "$1" "$ui_base$path"
    else
        ui_request "$name" -X "$method" -H "Cookie: $cookie" "$ui_base$path"
    fi
}
# v1 <nome> <metodo> <percorso> <cookie|-> [JSON]: una richiesta all'API v1
# con il cookie della sessione (di tenant o di piattaforma; «-» senza) e il
# corpo JSON facoltativo; con v1_tenant_header non vuoto manda anche
# Yggdrasil-Tenant. Stampa il codice HTTP; corpo e intestazioni come
# ui_request (/root/ui-<nome>.body).
v1_tenant_header=
v1() {
    local name=$1 method=$2 path=$3 cookie=$4
    local -a args=(-X "$method")
    [ "$cookie" = - ] || args+=(-H "Cookie: $cookie")
    [ -z "$v1_tenant_header" ] || args+=(-H "Yggdrasil-Tenant: $v1_tenant_header")
    [ $# -lt 5 ] || args+=(-H 'Content-Type: application/json' --data "$5")
    ui_request "$name" "${args[@]}" "$ui_base$path"
}
# Stato di Asterisk della dashboard di piattaforma, in /root/ui-stato-piattaforma.body.
platform_status() {
    ui_request stato-piattaforma -X POST -H "Cookie: $platform_cookie" \
        -H 'Content-Type: application/x-www-form-urlencoded' --data '' \
        "$ui_base/api/platform_system_status" >/dev/null
}
status_field() {
    platform_status
    json_get /root/ui-stato-piattaforma.body "$1"
}
# Reload riuscito finito non prima del secondo Unix $1.
reload_ok_since() {
    [ "$(status_field 'd["asterisk"]["last_reload"]["ok"] and d["asterisk"]["last_reload"]["at_unix"] >= '"$1")" = "True" ]
}
reloads_above() {
    local reloads
    reloads=$(status_field 'd["asterisk"]["reloads"]')
    [ -n "$reloads" ] && [ "$reloads" -gt "$1" ]
}
# calls_count <percorso> <cookie>: canali delle chiamate attive (items di
# GET /api/v1/calls/active, tenant dal cookie, o di
# GET /api/v1/platform/calls/active), oppure "non-disponibile"
# (available: false) o nulla (errore).
calls_count() {
    v1 chiamate GET "$1" "$2" >/dev/null
    json_get /root/ui-chiamate.body 'len(d["items"]) if d["available"] else "non-disponibile"'
}
calls_count_is() {
    [ "$(calls_count "$1" "$2")" = "$3" ]
}
ari_endpoint_exists() {
    [ "$(ari_curl -o /dev/null -w '%{http_code}' "$ari_url/endpoints/PJSIP/$1" || true)" = "200" ]
}
ari_channel_count() {
    ari_curl "$ari_url/channels" | python3 -c 'import json, sys; print(len(json.load(sys.stdin)))' 2>/dev/null || true
}

for module in res_pjsip_endpoint_identifier_ip codec_alaw codec_ulaw res_pjsip_outbound_registration; do
    check "$module.so è nel tarball installato" test -f "$asterisk_dir/modules/$module.so"
    check "modulo $module.so in stato Running" module_is_running "$module.so"
done

check "tenant beta creato in MongoDB (con l'utente mrossi, ruolo tenant-admin)" mongo_create_beta_tenant
check "esito della creazione: $(cat "$beta_file" 2>/dev/null)" grep -qx 'tenant-beta-creato' "$beta_file"
# Le migrazioni dei tenant (ruoli, collezioni della telefonia) si applicano
# all'avvio: si riavvia il servizio, come dopo un aggiornamento.
old_main_pid=$(svc_pid)
old_asterisk_pid=$(asterisk_pid)
check "riavvio del servizio ($init_system) per le migrazioni del tenant beta" svc_restart
check "nuovo processo principale e /healthz a 200 entro 60 s" wait_for 60 restarted_and_healthy "$old_main_pid"
main_pid=$(svc_pid)
check "nuovo Asterisk in esecuzione entro 120 s (precedente: $old_asterisk_pid)" \
    wait_for 120 new_asterisk_running "$old_asterisk_pid"
check "GET /ari/asterisk/info -> 200 entro 60 s" wait_for 60 ari_info_is_200
ast_pid=$(asterisk_pid)
check "dopo l'installazione: UDP e TCP 5060 in ascolto, del processo asterisk (PID $ast_pid)" \
    sip_ports_of "$ast_pid"

ui_status=$(ui_request login-piattaforma -X POST -H 'Content-Type: application/x-www-form-urlencoded' \
    --data 'username=root&password=password123' "$ui_base/platform/login")
check "login di piattaforma (POST /platform/login) -> 200 (stato $ui_status)" test "$ui_status" = "200"
platform_cookie=$(header_values login-piattaforma set-cookie | sed -n 's/^\(ygg_platform_session=[^;]*\).*/\1/p' | head -n 1)
check "il login di piattaforma imposta il cookie ygg_platform_session" test -n "$platform_cookie"
ui_status=$(ui_request login-beta -X POST -H 'Content-Type: application/x-www-form-urlencoded' \
    --data 'username=mrossi&password=password123' "$ui_base/beta/login")
check "login nel tenant beta (POST /beta/login) -> 200 (stato $ui_status)" test "$ui_status" = "200"
beta_cookie=$(session_cookie login-beta)
check "il login nel tenant beta imposta il cookie ygg_session" test -n "$beta_cookie"
acme_cookie="$admin_cookie"
check "chiamate attive di acme disponibili (client degli eventi ARI collegato) e 0 entro 60 s" \
    wait_for 60 calls_count_is /api/v1/calls/active "$acme_cookie" 0
restarts_before=$(status_field 'd["asterisk"]["restarts"]')
check "la dashboard di piattaforma riporta i riavvii di Asterisk (restarts: ${restarts_before:-nessuno})" \
    test -n "$restarts_before"

# Creazione dei dati. Ogni CRUD rigenera la configurazione e chiede il reload.
ui_status=$(api interno-100 POST "/$tenant_slug/extensions" "$acme_cookie" \
    'number=100&display_name=Reception&outbound_caller_id=0612345600')
check "POST /$tenant_slug/extensions 100 -> 201 (stato $ui_status)" test "$ui_status" = "201"
user_100=$(json_get /root/ui-interno-100.body 'd["sip_username"]')
password_100=$(json_get /root/ui-interno-100.body 'd["sip_password"]')
check "la creazione di 100 restituisce l'utente SIP $user_100" test "$user_100" = "$tenant_slug-100"
check "la creazione di 100 restituisce la password SIP" test -n "$password_100"
ui_status=$(api interno-101 POST "/$tenant_slug/extensions" "$acme_cookie" 'number=101&display_name=Ufficio')
check "POST /$tenant_slug/extensions 101 -> 201 (stato $ui_status)" test "$ui_status" = "201"
user_101=$(json_get /root/ui-interno-101.body 'd["sip_username"]')
password_101=$(json_get /root/ui-interno-101.body 'd["sip_password"]')
check "la creazione di 101 restituisce l'utente SIP $user_101" test "$user_101" = "$tenant_slug-101"
check "la creazione di 101 restituisce la password SIP" test -n "$password_101"
ui_status=$(api trunk-prov POST "/$tenant_slug/trunks" "$acme_cookie" \
    "name=prov&display_name=Provider&host=$SIPP_PROVIDER_IP&port=5060&auth_mode=ip")
check "POST /$tenant_slug/trunks prov (auth_mode=ip, host $SIPP_PROVIDER_IP) -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
ui_status=$(api rotta-uscita POST "/$tenant_slug/outbound-routes" "$acme_cookie" \
    'name=nazionali&priority=1&pattern=_0X.&strip=1&prepend=39&trunk=prov')
check "POST /$tenant_slug/outbound-routes _0X. strip 1 prepend 39 -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
ui_status=$(api rotta-entrata POST "/$tenant_slug/inbound-routes" "$acme_cookie" \
    'name=reception&trunk=prov&did=0612345678&destination_kind=extension&destination_number=100')
check "POST /$tenant_slug/inbound-routes DID 0612345678 -> 100 -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
crud_time=$(date +%s)
ui_status=$(api beta-100 POST /beta/extensions "$beta_cookie" 'number=100&display_name=Beta')
check "POST /beta/extensions 100 -> 201 (stato $ui_status)" test "$ui_status" = "201"
user_beta=$(json_get /root/ui-beta-100.body 'd["sip_username"]')
password_beta=$(json_get /root/ui-beta-100.body 'd["sip_password"]')
check "la creazione di beta 100 restituisce l'utente SIP $user_beta" test "$user_beta" = "beta-100"
check "la creazione di beta 100 restituisce la password SIP" test -n "$password_beta"
check "l'endpoint beta-100 è caricato in Asterisk entro 30 s (reload via ARI)" \
    wait_for 30 ari_endpoint_exists beta-100
check "ultimo reload via ARI riuscito e successivo ai CRUD, entro 30 s" wait_for 30 reload_ok_since "$crud_time"
# Il trunk per IP nasce in attesa dell'approvazione della piattaforma: finché
# non è approvato non è nella configurazione (né endpoint né identify).
api trunk-prov-letto GET "/$tenant_slug/trunks/prov" "$acme_cookie" >/dev/null
prov_approval=$(json_get /root/ui-trunk-prov-letto.body 'd["approval"]')
check "GET /$tenant_slug/trunks/prov: approval = pending (approval: ${prov_approval:-?})" \
    test "$prov_approval" = "pending"
check "prima dell'approvazione pjsip.conf non ha l'identify del trunk prov (match = $SIPP_PROVIDER_IP)" \
    not grep -qxF "match = $SIPP_PROVIDER_IP" /etc/yggdrasil/asterisk/pjsip.conf
check "prima dell'approvazione l'endpoint $tenant_slug-prov non è caricato in Asterisk" \
    not ari_endpoint_exists "$tenant_slug-prov"
check "dopo i reload il PID di asterisk è invariato ($ast_pid)" test "$(asterisk_pid)" = "$ast_pid"
check "dopo i reload restarts è invariato ($restarts_before)" \
    test "$(status_field 'd["asterisk"]["restarts"]')" = "$restarts_before"
check "dopo i reload UDP e TCP 5060 sono ancora in ascolto, del processo asterisk (PID $ast_pid)" \
    sip_ports_of "$ast_pid"

echo "-- 1. registrazione di 100 e 101"
check "REGISTER di $user_100 (Contact sulla porta 5071) -> 200" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$user_100" -au "$user_100" -ap "$password_100" \
    -key contact_port 5071 -p 5071 -m 1 "$pbx"
check "REGISTER di $user_101 (Contact sulla porta 5072) -> 200" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$user_101" -au "$user_101" -ap "$password_101" \
    -key contact_port 5072 -p 5072 -m 1 "$pbx"

echo "-- 1b. trunk prov in attesa: il provider non è riconosciuto; la piattaforma lo approva"
# Con il trunk in attesa il provider è un indirizzo qualunque: un INVITE
# senza credenziali al DID deve avere 401 o 403 (lo scenario fallisce con
# qualunque altra risposta finale, per esempio la risposta di 100 se la
# chiamata entrasse dal trunk) e 100, registrato, non deve ricevere nulla.
check "UAS di 100 in ascolto (non deve ricevere INVITE)" sipp_relay tel start uas-100 -sf /sipp/uas.xml -p 5071 -m 1
check "trunk in attesa: il provider chiama il DID 0612345678 senza credenziali -> 401 o 403 (SIPp: codice 0)" \
    sipp_relay prov run 30 -sf /sipp/invite-noauth.xml -s 0612345678 -key caller provider -m 1 "$pbx"
sleep 2
invites_100=$(sipp_count tel uas-100 'INVITE sip:')
check "trunk in attesa: 100 non ha ricevuto nessun INVITE (ricevuti: ${invites_100:-?})" test "$invites_100" = "0"
check "UAS di 100 fermato" sipp_relay tel stop uas-100
# La pagina della piattaforma elenca la richiesta con "Approva".
ui_status=$(ui_request piattaforma-trunk-attesa -H "Cookie: $platform_cookie" "$ui_base/platform/admin/trunks")
check "GET /platform/admin/trunks (sessione di piattaforma) -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "la pagina dei trunk IP della piattaforma mostra $SIPP_PROVIDER_IP e la conferma 'Approvare il trunk prov di $tenant_slug?'" \
    body_has piattaforma-trunk-attesa "$SIPP_PROVIDER_IP" "Approvare il trunk prov di $tenant_slug?"
check "prima dell'approvazione la pagina non offre 'Revoca approvazione'" \
    not body_has piattaforma-trunk-attesa 'Revoca approvazione'
# Approvazione come dal form della pagina: server function di piattaforma
# con host e porta che la pagina ha mostrato, stessa origine.
approval_time=$(date +%s)
ui_status=$(ui_request approva-prov -X POST -H "Cookie: $platform_cookie" \
    -H 'Content-Type: application/x-www-form-urlencoded' -H "Origin: $ui_base" -H 'Sec-Fetch-Site: same-origin' \
    --data "tenant=$tenant_slug&name=prov&host=$SIPP_PROVIDER_IP&port=5060" "$ui_base/api/platform_trunk_approve")
check "POST /api/platform_trunk_approve $tenant_slug/prov (sessione di piattaforma, stessa origine) -> 200 (stato $ui_status)" \
    test "$ui_status" = "200"
api trunk-prov-approvato GET "/$tenant_slug/trunks/prov" "$acme_cookie" >/dev/null
prov_approval=$(json_get /root/ui-trunk-prov-approvato.body 'd["approval"]')
check "GET /$tenant_slug/trunks/prov: approval = approved (approval: ${prov_approval:-?})" \
    test "$prov_approval" = "approved"
check "ultimo reload via ARI riuscito e successivo all'approvazione, entro 30 s" \
    wait_for 30 reload_ok_since "$approval_time"
check "pjsip.conf: identify del trunk prov con match = $SIPP_PROVIDER_IP" \
    grep -qxF "match = $SIPP_PROVIDER_IP" /etc/yggdrasil/asterisk/pjsip.conf
check "l'endpoint $tenant_slug-prov è caricato in Asterisk entro 30 s" \
    wait_for 30 ari_endpoint_exists "$tenant_slug-prov"
ui_status=$(ui_request piattaforma-trunk-approvato -H "Cookie: $platform_cookie" "$ui_base/platform/admin/trunks")
check "GET /platform/admin/trunks dopo l'approvazione -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "dopo l'approvazione la pagina offre 'Revoca approvazione' e non chiede più 'Approvare il trunk prov di $tenant_slug?'" \
    test "$(body_has piattaforma-trunk-approvato 'Revoca approvazione' && echo revoca) $(body_has piattaforma-trunk-approvato "Approvare il trunk prov di $tenant_slug?" && echo approva)" = "revoca "
check "dopo l'approvazione il PID di asterisk è invariato ($ast_pid)" test "$(asterisk_pid)" = "$ast_pid"

echo "-- 2. 100 chiama 101: la chiamata compare fra le chiamate attive e poi sparisce"
check "UAS di 101 in ascolto" sipp_relay tel start uas-101 -sf /sipp/uas.xml -p 5072 -m 1
check "100 chiama 101 (10 s)" sipp_relay tel start chiamata-1 -sf /sipp/call-auth.xml -s 101 \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -d 10000 -m 1 "$pbx"
check "GET /api/v1/calls/active: 2 canali (available: true) entro 8 s" \
    wait_for 8 calls_count_is /api/v1/calls/active "$acme_cookie" 2
v1 chiamate-piattaforma GET /api/v1/platform/calls/active "$platform_cookie" >/dev/null
platform_tenants=$(json_get /root/ui-chiamate-piattaforma.body '" ".join(sorted(str(c["tenant"]) for c in d["items"]))')
check "GET /api/v1/platform/calls/active: 2 canali, entrambi del tenant acme ($platform_tenants)" \
    test "$platform_tenants" = "acme acme"
check "GET /api/v1/calls/active con il cookie di beta: 0 canali" calls_count_is /api/v1/calls/active "$beta_cookie" 0
check "la chiamata finisce con il BYE dello scenario (SIPp di 100: codice 0)" \
    sipp_relay tel wait chiamata-1 40
check "101 ha risposto e ha ricevuto il BYE (SIPp di 101: codice 0)" sipp_relay tel wait uas-101 15
# Prova positiva del conteggio usato per gli "0 INVITE" più avanti.
invites_101=$(sipp_count tel uas-101 'INVITE sip:')
check "il conteggio dei messaggi vede l'INVITE ricevuto da 101 (ricevuti: ${invites_101:-?})" \
    test "$invites_101" -gt 0
check "dopo il BYE: 0 canali in /api/v1/calls/active entro 10 s" \
    wait_for 10 calls_count_is /api/v1/calls/active "$acme_cookie" 0

echo "-- 3. modifica CRUD durante una chiamata di 20 s: reload, non riavvio"
reloads_before=$(status_field 'd["asterisk"]["reloads"]')
check "UAS di 101 in ascolto" sipp_relay tel start uas-101 -sf /sipp/uas.xml -p 5072 -m 1
check "100 chiama 101 (20 s)" sipp_relay tel start chiamata-2 -sf /sipp/call-auth.xml -s 101 \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -d 20000 -m 1 "$pbx"
check "chiamata in corso: 2 canali entro 8 s" \
    wait_for 8 calls_count_is /api/v1/calls/active "$acme_cookie" 2
ui_status=$(api modifica-101 PUT "/$tenant_slug/extensions/101" "$acme_cookie" 'display_name=Ufficio+vendite')
check "PUT /$tenant_slug/extensions/101 durante la chiamata -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload via ARI eseguito durante la chiamata entro 15 s (reloads oltre $reloads_before)" \
    wait_for 15 reloads_above "$reloads_before"
check "il reload è riuscito" test "$(status_field 'd["asterisk"]["last_reload"]["ok"]')" = "True"
check "durante la chiamata, dopo il reload: ancora 2 canali" \
    calls_count_is /api/v1/calls/active "$acme_cookie" 2
check "la chiamata finisce con il BYE previsto dopo 20 s (SIPp di 100: codice 0)" \
    sipp_relay tel wait chiamata-2 60
check "101 ha ricevuto il BYE (SIPp di 101: codice 0)" sipp_relay tel wait uas-101 15
check "PID di asterisk invariato ($ast_pid)" test "$(asterisk_pid)" = "$ast_pid"
check "restarts della dashboard di piattaforma invariato ($restarts_before)" \
    test "$(status_field 'd["asterisk"]["restarts"]')" = "$restarts_before"
check "dopo il reload UDP e TCP 5060 in ascolto, del processo asterisk (PID $ast_pid)" \
    sip_ports_of "$ast_pid"
check "dopo il BYE: 0 canali entro 10 s" \
    wait_for 10 calls_count_is /api/v1/calls/active "$acme_cookie" 0

echo "-- 4. 100 chiama 0123456: il provider riceve 39123456 con il CallerID 0612345600"
check "provider finto in ascolto (verifica Request-URI e From)" \
    sipp_relay prov start provider -sf /sipp/uas-provider.xml -p 5060 -m 1
check "100 chiama 0123456 (SIPp di 100: codice 0)" sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 0123456 \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -d 2000 -m 1 "$pbx"
check "il provider ha ricevuto INVITE sip:39123456@… dal CallerID 0612345600 (SIPp del provider: codice 0)" \
    sipp_relay prov wait provider 15

echo "-- 5. il provider chiama il DID 0612345678: risponde 100"
check "UAS di 100 in ascolto" sipp_relay tel start uas-100 -sf /sipp/uas.xml -p 5071 -m 1
check "il provider chiama 0612345678 senza autenticazione (trunk per IP; SIPp del provider: codice 0)" \
    sipp_relay prov run 40 -sf /sipp/call-noauth.xml -s 0612345678 -d 2000 -m 1 "$pbx"
check "100 ha risposto (SIPp di 100: codice 0)" sipp_relay tel wait uas-100 15

echo "-- 6. beta-100 chiama 101: nessun interno di acme squilla"
check "UAS di acme 101 in ascolto" sipp_relay tel start uas-101 -sf /sipp/uas.xml -p 5072 -m 1
check "beta-100 chiama 101: 404, il context di beta non ha 101 (SIPp: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-rejected.xml -s 101 \
    -key caller "$user_beta" -au "$user_beta" -ap "$password_beta" -m 1 "$pbx"
sleep 2
invites_101=$(sipp_count tel uas-101 'INVITE sip:')
check "101 di acme non ha ricevuto nessun INVITE (ricevuti: ${invites_101:-?})" test "$invites_101" = "0"
check "UAS di 101 fermato" sipp_relay tel stop uas-101

echo "-- 7. INVITE senza autenticazione da un indirizzo che non è di un trunk ($SIPP_PHONE_IP)"
check "INVITE a 101 con il From di $user_100, senza credenziali -> 401 o 403" \
    sipp_relay tel run 30 -sf /sipp/invite-noauth.xml -s 101 -key caller "$user_100" -m 1 "$pbx"
check "INVITE a 0123456 con un From sconosciuto, senza credenziali -> 401 o 403" \
    sipp_relay tel run 30 -sf /sipp/invite-noauth.xml -s 0123456 -key caller intruso -m 1 "$pbx"

echo "-- 8. il provider (trunk per IP, senza autenticazione) chiama un numero esterno e un interno senza DID"
# Il trunk per IP non autentica: il provider (o chi ne falsifica l'IP) non
# deve poter uscire da un trunk né raggiungere un interno senza una rotta
# in entrata. Il chiamante usa la porta 5062: il provider è riconosciuto
# solo dall'IP, e sulla 5060 ascolta un UAS che non deve ricevere nulla.
check "UAS del provider in ascolto sulla 5060 (non deve ricevere INVITE)" \
    sipp_relay prov start uas-prov -sf /sipp/uas.xml -p 5060 -m 1
check "UAS di 100 in ascolto" sipp_relay tel start uas-100 -sf /sipp/uas.xml -p 5071 -m 1
check "il provider chiama 0123456 (numero esterno): 404 dal ramo finale (SIPp: codice 0)" \
    sipp_relay prov run 30 -sf /sipp/call-noauth-rejected.xml -s 0123456 -p 5062 -m 1 "$pbx"
check "il provider chiama 100 (interno senza DID): 404 dal ramo finale (SIPp: codice 0)" \
    sipp_relay prov run 30 -sf /sipp/call-noauth-rejected.xml -s 100 -p 5062 -m 1 "$pbx"
sleep 2
invites_prov=$(sipp_count prov uas-prov 'INVITE sip:')
check "il provider non ha ricevuto nessun INVITE da Asterisk (ricevuti: ${invites_prov:-?})" \
    test "$invites_prov" = "0"
invites_100=$(sipp_count tel uas-100 'INVITE sip:')
check "100 non ha ricevuto nessun INVITE (ricevuti: ${invites_100:-?})" test "$invites_100" = "0"
check "UAS del provider fermato" sipp_relay prov stop uas-prov
check "UAS di 100 fermato" sipp_relay tel stop uas-100

echo "-- 9. 100 compone 01&PJSIP/beta-100&PJSIP/x: esce solo dal trunk di acme, beta-100 non squilla"
# Senza filtro il numero composto entrava nell'argomento di Dial e '&'
# aggiungeva destinazioni: con la rotta _0X. (strip 1, prepend 39) Asterisk
# avrebbe chiamato anche PJSIP/beta-100. FILTER tiene solo cifre, '*', '#'
# e '+': restano "01100", che con strip 1 e prepend 39 diventa 391100. Il
# provider deve ricevere solo INVITE sip:391100@… e beta-100 nessun INVITE.
# Beta non ha trunk: l'unico trunk raggiungibile è quello di acme.
check "REGISTER di $user_beta (Contact sulla porta 5073) -> 200" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$user_beta" -au "$user_beta" -ap "$password_beta" \
    -key contact_port 5073 -p 5073 -m 1 "$pbx"
check "UAS di beta-100 in ascolto" sipp_relay tel start uas-beta -sf /sipp/uas.xml -p 5073 -m 1
check "provider finto in ascolto (risponde a qualunque numero)" \
    sipp_relay prov start uas-prov -sf /sipp/uas.xml -p 5060 -m 1
check "100 compone 01&PJSIP/beta-100&PJSIP/x: risponde il provider (SIPp di 100: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-auth.xml -s '01&PJSIP/beta-100&PJSIP/x' \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -d 2000 -m 1 "$pbx"
check "il provider ha risposto e ha ricevuto il BYE (SIPp del provider: codice 0)" \
    sipp_relay prov wait uas-prov 15
invites_391=$(sipp_count prov uas-prov 'INVITE sip:391100@')
check "il provider ha ricevuto INVITE sip:391100@… (ricevuti: ${invites_391:-?})" test "$invites_391" -gt 0
invites_prov=$(sipp_count prov uas-prov 'INVITE sip:')
check "il provider non ha ricevuto INVITE per altri numeri (tutti: ${invites_prov:-?})" \
    test "$invites_prov" = "$invites_391"
sleep 2
invites_beta=$(sipp_count tel uas-beta 'INVITE sip:')
check "beta-100 non ha ricevuto nessun INVITE (ricevuti: ${invites_beta:-?})" test "$invites_beta" = "0"
check "UAS di beta-100 fermato" sipp_relay tel stop uas-beta

echo "-- 10. trunk con registrazione: il provider chiama il Contact registrato (parametro line)"
# Il provider finto è il container dei telefoni sulla porta 5080: il suo
# indirizzo non è l'host di nessun altro trunk, e un trunk con registrazione
# non ha identify per IP: Asterisk lo deve riconoscere dal parametro line.
check "UAS di 101 in ascolto" sipp_relay tel start uas-101 -sf /sipp/uas.xml -p 5072 -m 1
check "registrar finto in ascolto su $SIPP_PHONE_IP:5080" \
    sipp_relay tel start registrar -sf /sipp/registrar.xml -p 5080 -m 1 -d 3000
ui_status=$(api trunk-reg POST "/$tenant_slug/trunks" "$acme_cookie" \
    "name=reg&display_name=Registrato&host=$SIPP_PHONE_IP&port=5080&auth_mode=registration&username=u1&password=s1")
check "POST /$tenant_slug/trunks reg (auth_mode=registration, host $SIPP_PHONE_IP:5080) -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
ui_status=$(api rotta-entrata-reg POST "/$tenant_slug/inbound-routes" "$acme_cookie" \
    'name=registrato&trunk=reg&did=any&destination_kind=extension&destination_number=101')
check "POST /$tenant_slug/inbound-routes trunk reg, DID any -> 101 -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
check "Asterisk si registra, il provider chiama il Contact con line e 101 risponde (SIPp del provider: codice 0)" \
    sipp_relay tel wait registrar 60
check "101 ha risposto e ha ricevuto il BYE (SIPp di 101: codice 0)" sipp_relay tel wait uas-101 15
check "PID di asterisk invariato ($ast_pid)" test "$(asterisk_pid)" = "$ast_pid"

check "nessun canale rimasto: 0 in /api/v1/calls/active" \
    wait_for 10 calls_count_is /api/v1/calls/active "$acme_cookie" 0
check "nessun canale rimasto: 0 in /api/v1/platform/calls/active" \
    calls_count_is /api/v1/platform/calls/active "$platform_cookie" 0
check "nessun canale rimasto in Asterisk (GET /ari/channels)" test "$(ari_channel_count)" = "0"
check "a fine sezione il PID di asterisk è ancora $ast_pid" test "$(asterisk_pid)" = "$ast_pid"
check "a fine sezione restarts è ancora $restarts_before" \
    test "$(status_field 'd["asterisk"]["restarts"]')" = "$restarts_before"
# Le sezioni successive confrontano con questi PID (il servizio è stato
# riavviato qui sopra).
pid_before="$ast_pid"

else
    skip_section 16c
fi
if want 16d; then
echo "== 16d. pagine di gestione: 200 con il tema per l'amministratore, 403 senza il modulo, creazione con una server function"
# Le pagine sono renderizzate dal server (anche il contenuto, con i dati
# creati nella sezione 16c): titolo nell'<h1> e foglio di stile del tema.
# L'utente "solostato" ha solo il modulo Stato: vede la dashboard, non le
# pagine di gestione.
check "utente con il solo modulo Stato creato in MongoDB (ruolo solo-stato)" mongo_create_solo_stato_user
check "esito della creazione: $(cat "$solo_stato_file" 2>/dev/null)" \
    grep -qx 'utente-solo-stato-creato moduli=Stato' "$solo_stato_file"
ui_status=$(ui_request login-solo-stato "${login_form[@]}" \
    --data "tenant=$tenant_slug&username=solostato&password=password123" "$ui_base/api/tenant_login")
check "login dell'utente solostato -> 303 (stato $ui_status)" test "$ui_status" = "303"
solo_stato_cookie=$(session_cookie login-solo-stato)
check "il login dell'utente solostato imposta il cookie ygg_session" test -n "$solo_stato_cookie"
ui_status=$(ui_request dashboard-solo-stato -H "Cookie: $solo_stato_cookie" "$ui_base/$tenant_slug/")
check "GET /$tenant_slug/ con l'utente solostato -> 200 (ha il modulo Stato; stato $ui_status)" \
    test "$ui_status" = "200"
check "la dashboard dell'utente solostato non collega le pagine di gestione" \
    not body_has dashboard-solo-stato "href=\"/$tenant_slug/admin/extensions\""
# page_case <percorso> <titolo>: 200 con titolo e tema per mrossi, 403
# "Accesso negato" senza titolo per solostato. Le pagine di un elemento
# esistente, con `Scrittura`, si intitolano "Modifica <oggetto>".
page_case() {
    local path="$1" title="$2" name status
    name="pagina-${path//\//-}"
    status=$(ui_request "$name" -H "Cookie: $acme_cookie" "$ui_base$path")
    check "GET $path (amministratore) -> 200 (stato $status)" test "$status" = "200"
    check "GET $path (amministratore): titolo '$title' e foglio di stile del tema" \
        body_has "$name" ">$title</h1>" '/pkg/yggdrasil.css'
    status=$(ui_request "$name-negata" -H "Cookie: $solo_stato_cookie" "$ui_base$path")
    check "GET $path (solostato, senza il modulo) -> 403 (stato $status)" test "$status" = "403"
    check "GET $path (solostato): 'Accesso negato', senza il titolo '$title'" \
        test "$(body_has "$name-negata" 'Accesso negato' && echo negato) $(body_has "$name-negata" ">$title</h1>" && echo titolo)" = "negato "
}
page_case "/$tenant_slug/admin/extensions" "Interni"
page_case "/$tenant_slug/admin/extensions/new" "Nuovo interno"
page_case "/$tenant_slug/admin/extensions/100" "Modifica interno 100"
page_case "/$tenant_slug/admin/queues" "Code"
page_case "/$tenant_slug/admin/queues/new" "Nuova coda"
page_case "/$tenant_slug/admin/trunks" "Trunk"
page_case "/$tenant_slug/admin/trunks/new" "Nuovo trunk"
page_case "/$tenant_slug/admin/trunks/prov" "Modifica trunk prov"
page_case "/$tenant_slug/admin/outbound-routes" "Rotte in uscita"
page_case "/$tenant_slug/admin/outbound-routes/new" "Nuova rotta in uscita"
page_case "/$tenant_slug/admin/outbound-routes/nazionali" "Modifica rotta in uscita nazionali"
page_case "/$tenant_slug/admin/inbound-routes" "Rotte in entrata"
page_case "/$tenant_slug/admin/inbound-routes/new" "Nuova rotta in entrata"
page_case "/$tenant_slug/admin/inbound-routes/reception" "Modifica rotta in entrata reception"
page_case "/$tenant_slug/admin/calls" "Chiamate attive"
check "l'elenco degli interni mostra 100 Reception e 101 Ufficio vendite" \
    body_has "pagina--$tenant_slug-admin-extensions" 'Reception' 'Ufficio vendite'
check "il dettaglio del trunk prov dice che è approvato" \
    body_has "pagina--$tenant_slug-admin-trunks-prov" 'Il trunk è approvato'
for path in /platform/admin/trunks /platform/admin/calls; do
    name="pagina-${path//\//-}"
    ui_status=$(ui_request "$name" -H "Cookie: $platform_cookie" "$ui_base$path")
    check "GET $path (sessione di piattaforma) -> 200 (stato $ui_status)" test "$ui_status" = "200"
    check "GET $path: foglio di stile del tema e navigazione della piattaforma" \
        body_has "$name" '/pkg/yggdrasil.css' 'href="/platform/admin/trunks"' 'href="/platform/admin/calls"'
    ui_status=$(ui_request "$name-tenant" -H "Cookie: $acme_cookie" "$ui_base$path")
    check "GET $path con la sessione di un tenant -> 303 verso /platform/login (stato $ui_status, $(header_values "$name-tenant" location))" \
        test "$ui_status $(header_values "$name-tenant" location)" = "303 /platform/login"
done

# Creazione di un interno con la server function della pagina "Nuovo
# interno" (come il client WASM: POST form urlencoded, stessa origine).
# fn_call <nome> <cookie> <origine> <funzione> <dati>: stampa il codice HTTP.
fn_call() {
    ui_request "$1" -X POST -H "Cookie: $2" -H 'Content-Type: application/x-www-form-urlencoded' \
        -H "Origin: $3" --data "$5" "$ui_base/api/$4"
}
ui_status=$(fn_call crea-102-cross "$acme_cookie" https://evil.example extension_create \
    "tenant=$tenant_slug&number=102&display_name=Magazzino&outbound_caller_id=")
check "POST /api/extension_create con Origin: https://evil.example -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(fn_call crea-102-negata "$solo_stato_cookie" "$ui_base" extension_create \
    "tenant=$tenant_slug&number=102&display_name=Magazzino&outbound_caller_id=")
check "POST /api/extension_create dell'utente solostato (senza il modulo) -> 403 (stato $ui_status)" \
    test "$ui_status" = "403"
ui_status=$(api interno-102-assente GET "/$tenant_slug/extensions/102" "$acme_cookie")
check "dopo i due rifiuti l'interno 102 non esiste (GET /$tenant_slug/extensions/102 -> 404, stato $ui_status)" \
    test "$ui_status" = "404"
ui_status=$(fn_call crea-102 "$acme_cookie" "$ui_base" extension_create \
    "tenant=$tenant_slug&number=102&display_name=Magazzino&outbound_caller_id=")
check "POST /api/extension_create 102 (amministratore, stessa origine) -> 200 (stato $ui_status)" \
    test "$ui_status" = "200"
check "la server function restituisce l'utente SIP $tenant_slug-102 e una password" \
    test "$(json_get /root/ui-crea-102.body 'd["sip_username"]') $(json_get /root/ui-crea-102.body 'len(d["sip_password"]) > 0')" \
    = "$tenant_slug-102 True"
ui_status=$(api interno-102 GET "/$tenant_slug/extensions/102" "$acme_cookie")
check "riletto con GET /$tenant_slug/extensions/102 -> 200, nome Magazzino (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-interno-102.body 'd["display_name"]')" = "200 Magazzino"
ui_status=$(ui_request pagina-102 -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/extensions/102")
check "la pagina /$tenant_slug/admin/extensions/102 -> 200 con 'Modifica interno 102' e Magazzino (stato $ui_status)" \
    test "$ui_status $(body_has pagina-102 '>Modifica interno 102</h1>' Magazzino && echo trovato)" = "200 trovato"
check "l'endpoint $tenant_slug-102 è caricato in Asterisk entro 30 s (reload dopo la server function)" \
    wait_for 30 ari_endpoint_exists "$tenant_slug-102"

else
    skip_section 16d
fi
if want 16e; then
echo "== 16e. TUI: canale locale (socket), yggdrasil tui --raw e --logs, Asterisk fermato e riavviato dall'operatore"
# Il canale locale è un socket Unix in /run/yggdrasil, directory creata
# dall'init (RuntimeDirectory= con systemd, checkpath in start_pre con
# OpenRC). `yggdrasil tui --raw` fa l'handshake, stampa la riga Hello del
# servizio e poi copia righe JSON del protocollo da stdin al socket e dal
# socket a stdout; codici: 2 servizio non raggiungibile, 3 permesso negato.
# Le password di login viaggiano solo su stdin (file /root/tui-<nome>.in),
# mai negli argomenti.
tui_bin=/var/lib/yggdrasil/current/yggdrasil
tui_socket=/run/yggdrasil/tui.sock
platform_login='{"Login":{"tenant":null,"username":"root","password":"password123"}}'
# tui_input <nome> <riga…>: le righe JSON da mandare, in /root/tui-<nome>.in.
tui_input() {
    local name="$1"
    shift
    printf '%s\n' "$@" >"/root/tui-$name.in"
}
# tui_raw <nome> <comando…>: esegue il comando con stdin da
# /root/tui-<nome>.in, stdout in /root/tui-<nome>.out e stderr in
# /root/tui-<nome>.err (aperti da root, anche quando il comando gira come un
# altro utente); stampa il codice d'uscita.
tui_raw() {
    local name="$1" status=0
    shift
    timeout 60 "$@" <"/root/tui-$name.in" >"/root/tui-$name.out" 2>"/root/tui-$name.err" || status=$?
    echo "$status"
}
# tui_reply <nome> <id> <espressione Python su r>: r è il campo result della
# risposta {"Reply":{"id":<id>,...}} in /root/tui-<nome>.out ({"Ok": valore}
# oppure {"Err": errore}); stampa il valore dell'espressione, o nulla.
tui_reply() {
    python3 -c '
import json, sys
name, wanted, expr = sys.argv[1], int(sys.argv[2]), sys.argv[3]
for line in open("/root/tui-%s.out" % name):
    reply = json.loads(line).get("Reply")
    if reply is not None and reply.get("id") == wanted:
        r = reply["result"]
        print(eval(expr))
        break
' "$1" "$2" "$3" 2>/dev/null || true
}
# tui_first_line_is_hello <nome>: la prima riga di stdout è l'Hello del
# servizio, in modo Normal.
tui_first_line_is_hello() {
    [ "$(head -n 1 "/root/tui-$1.out" | python3 -c 'import json, sys; print(json.load(sys.stdin)["Hello"]["mode"])' 2>/dev/null || true)" = "Normal" ]
}
tui_login_ok() {
    grep -q '^{"LoginOk":' "/root/tui-$1.out"
}
# Stato di Asterisk letto dalla TUI: login di piattaforma e
# PlatformSystemStatus in una sola esecuzione di --raw.
tui_platform_state() {
    tui_input stato "$platform_login" '{"Call":{"id":1,"op":{"op":"platform_system_status"}}}'
    [ "$(tui_raw stato "$tui_bin" tui --raw)" = "0" ] || return 0
    tui_reply stato 1 'r["Ok"]["asterisk"]["state"]'
}
tui_state_is() {
    [ "$(tui_platform_state)" = "$1" ]
}

# /run/yggdrasil yggdrasil:yggdrasil 750 e, dentro, il socket yggdrasil:yggdrasil 660.
tui_socket_ready() {
    owner_mode_is /run/yggdrasil "yggdrasil:yggdrasil 750" && test -S "$tui_socket" &&
        [ "$(stat -c '%U:%G %a' "$tui_socket")" = "yggdrasil:yggdrasil 660" ]
}

check "/run/yggdrasil è yggdrasil:yggdrasil 750" owner_mode_is /run/yggdrasil "yggdrasil:yggdrasil 750"
check "$tui_socket è un socket, yggdrasil:yggdrasil 660" tui_socket_ready

tui_input piattaforma "$platform_login" '{"Call":{"id":1,"op":{"op":"platform_system_status"}}}'
tui_status=$(tui_raw piattaforma "$tui_bin" tui --raw)
check "yggdrasil tui --raw da root: login di piattaforma e PlatformSystemStatus, codice 0 (codice $tui_status)" \
    test "$tui_status" = "0"
check "--raw stampa per prima la riga Hello del servizio (modo Normal)" tui_first_line_is_hello piattaforma
check "il login di piattaforma sul canale riesce (LoginOk)" tui_login_ok piattaforma
check "PlatformSystemStatus: Asterisk Running e MongoDB raggiungibile" \
    test "$(tui_reply piattaforma 1 'r["Ok"]["asterisk"]["state"]') $(tui_reply piattaforma 1 'r["Ok"]["mongo_ok"]')" = "Running True"

tui_ast_before=$(asterisk_pid)
tui_input ferma "$platform_login" '{"Call":{"id":1,"op":{"op":"asterisk_stop"}}}'
tui_status=$(tui_raw ferma "$tui_bin" tui --raw)
check "AsteriskStop dalla TUI: codice 0 e risposta Ok (codice $tui_status)" \
    test "$tui_status $(tui_reply ferma 1 '"Ok" in r')" = "0 True"
check "nessun processo Asterisk entro 35 s (era il PID ${tui_ast_before:-nessuno})" \
    wait_for 35 no_asterisk_process
check "la TUI mostra Asterisk StoppedByOperator entro 30 s" wait_for 30 tui_state_is StoppedByOperator
check "anche la dashboard web (POST /api/platform_system_status) dice StoppedByOperator" \
    test "$(status_field 'd["asterisk"]["state"]')" = "StoppedByOperator"
check "il servizio resta attivo e /healthz risponde 200 con Asterisk fermo" \
    test "$(svc_is_active && health_is_200 && echo attivo)" = "attivo"
sleep 10
check "dopo 10 s Asterisk non è stato rilanciato (fermo per scelta dell'operatore)" no_asterisk_process

tui_input avvia "$platform_login" '{"Call":{"id":1,"op":{"op":"asterisk_start"}}}'
tui_status=$(tui_raw avvia "$tui_bin" tui --raw)
check "AsteriskStart dalla TUI: codice 0 e risposta Ok (codice $tui_status)" \
    test "$tui_status $(tui_reply avvia 1 '"Ok" in r')" = "0 True"
check "la TUI mostra Asterisk Running entro 120 s" wait_for 120 tui_state_is Running
check "un nuovo Asterisk è in esecuzione (precedente: ${tui_ast_before:-nessuno})" \
    new_asterisk_running "$tui_ast_before"
check "ARI risponde 200 entro 60 s dopo il riavvio dalla TUI" wait_for 60 ari_info_is_200
# La sezione 17 verifica che install.sh non riavvii Asterisk: il PID di
# riferimento è quello del processo avviato qui.
pid_before=$(asterisk_pid)

tui_input interno "{\"Login\":{\"tenant\":\"$tenant_slug\",\"username\":\"mrossi\",\"password\":\"password123\"}}" \
    '{"Call":{"id":1,"op":{"op":"extension_create","input":{"number":"103","display_name":"Reception TUI","outbound_caller_id":""}}}}'
tui_status=$(tui_raw interno "$tui_bin" tui --raw)
check "login nel tenant $tenant_slug ed ExtensionCreate 103 dalla TUI: codice 0 (codice $tui_status)" \
    test "$tui_status" = "0"
check "il login di tenant sul canale riesce (LoginOk)" tui_login_ok interno
check "ExtensionCreate restituisce l'utente SIP $tenant_slug-103 e una password" \
    test "$(tui_reply interno 1 'r["Ok"]["sip_username"]') $(tui_reply interno 1 'len(r["Ok"]["sip_password"]) > 0')" \
    = "$tenant_slug-103 True"
ui_status=$(api interno-103 GET "/$tenant_slug/extensions/103" "$acme_cookie")
check "l'interno creato dalla TUI si legge con la REST (GET /$tenant_slug/extensions/103 -> 200, nome 'Reception TUI', stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-interno-103.body 'd["display_name"]')" = "200 Reception TUI"
check "l'endpoint $tenant_slug-103 è caricato in Asterisk entro 30 s" \
    wait_for 30 ari_endpoint_exists "$tenant_slug-103"

# Un utente qualunque: non legge config.toml (/etc/yggdrasil è 0750) e, con
# una copia leggibile della configurazione, non attraversa /run/yggdrasil
# (0750). In entrambi i casi codice 3 e l'invito a usare sudo o i permessi.
# Il binario installato non è eseguibile da altri (/var/lib/yggdrasil è
# 0750): se ne usa una copia.
rm -rf /tmp/tui-nobody
install -d -m 0755 /tmp/tui-nobody
install -m 0755 "$tui_bin" /tmp/tui-nobody/yggdrasil
install -m 0644 "$config_file" /tmp/tui-nobody/config.toml
tui_input nobody "$platform_login"
tui_status=$(tui_raw nobody runuser -u nobody -- /tmp/tui-nobody/yggdrasil tui --raw)
# Il comando suggerito ripete quello lanciato, percorso del binario compreso
# (non è nel PATH).
check "come nobody, config.toml non leggibile: --raw esce con 3 e suggerisce 'sudo /tmp/tui-nobody/yggdrasil tui --raw' (codice $tui_status)" \
    test "$tui_status $(grep -cxF "Serve root o l'utente yggdrasil: sudo /tmp/tui-nobody/yggdrasil tui --raw" /root/tui-nobody.err)" = "3 1"
tui_status=$(tui_raw nobody runuser -u nobody -- /tmp/tui-nobody/yggdrasil tui --config /tmp/tui-nobody/config.toml --raw)
check "come nobody, con una configurazione leggibile: --raw esce con 3 (permesso negato sul socket, con il comando lanciato dopo sudo, codice $tui_status)" \
    test "$tui_status $(grep -cxF "Permesso negato sul socket $tui_socket: serve root o l'utente yggdrasil: sudo /tmp/tui-nobody/yggdrasil tui --config /tmp/tui-nobody/config.toml --raw" /root/tui-nobody.err)" = "3 1"
check "come nobody nessuna riga dal servizio su stdout" test ! -s /root/tui-nobody.out
rm -rf /tmp/tui-nobody

# Un membro del gruppo yggdrasil che non è l'utente yggdrasil legge
# config.toml, attraversa /run/yggdrasil e apre il socket (0660), ma il
# servizio controlla l'UID del peer: risponde Bye "Serve root o l'utente
# yggdrasil" e --raw esce con 3 e l'invito a sudo, non con "servizio non
# raggiungibile". L'utente si rimuove subito dopo.
if has_command groupadd && has_command useradd; then
    useradd -M -G yggdrasil tuigrp
else
    adduser -D -H tuigrp && addgroup tuigrp yggdrasil
fi
tui_input gruppo "$platform_login"
tui_status=$(tui_raw gruppo runuser -u tuigrp -- "$tui_bin" tui --raw)
check "un membro del gruppo yggdrasil (utente tuigrp) apre il socket ma il servizio lo rifiuta: --raw esce con 3 e suggerisce 'sudo $tui_bin tui --raw' (codice $tui_status)" \
    test "$tui_status $(grep -cxF "Permesso negato sul socket $tui_socket: serve root o l'utente yggdrasil: sudo $tui_bin tui --raw" /root/tui-gruppo.err)" = "3 1"
check "per il membro del gruppo nessuna riga dal servizio su stdout" test ! -s /root/tui-gruppo.out
if has_command userdel; then
    userdel tuigrp
else
    deluser tuigrp
    delgroup tuigrp 2>/dev/null || true
fi

check "/var/log/yggdrasil/asterisk.log esiste e non è vuoto (logger.conf con percorso assoluto)" \
    test -s /var/log/yggdrasil/asterisk.log
tui_input log-asterisk
tui_status=$(tui_raw log-asterisk "$tui_bin" tui --logs asterisk --lines 5)
check "yggdrasil tui --logs asterisk --lines 5 da root: codice 0 e 5 righe (codice $tui_status)" \
    test "$tui_status $(wc -l </root/tui-log-asterisk.out)" = "0 5"
check "la password di login usata sul canale non compare nel log del servizio né in quelli raccolti dall'init" \
    absent_from_logs 'password123'

else
    skip_section 16e
fi
if want 16f; then
echo "== 16f. registro chiamate: coda, trasferimento cieco, chiamata annullata; record dalla web e dalla TUI, censurati e completi"
# Le chiamate di 16c (interna, uscita, entrata dal DID) e quelle di questa
# sezione devono avere un record nel registro di acme, letto con la server
# function /api/cdr_search (censurato per l'amministratore del seed,
# completo per un ruolo con PersonalData: Lettura) e con `yggdrasil tui
# --raw` (CdrSearch). Numeri esterni dei provider finti: 0699887766
# (chiamante in entrata), 0123456 e 39123456 (in uscita), 391100 (in uscita
# filtrato, 16c punto 9). In caso di fallimento si stampa il JSON ricevuto
# (ambiente di test, numeri finti).
check "ari.conf chiede il linkedid nei canali degli eventi (channelvars = CHANNEL(linkedid))" \
    grep -qxF 'channelvars = CHANNEL(linkedid)' /etc/yggdrasil/asterisk/ari.conf

# cdr_check <file> <prova>: verifica sul JSON di una pagina del registro
# (CdrPage); su un fallimento stampa il motivo e le righe ricevute.
cat >/root/cdr-check.py <<'EOF'
import json, sys

path, name = sys.argv[1], sys.argv[2]
raw = open(path).read()
d = json.loads(raw)
rows = d["rows"]
# Numeri esterni completi che non devono mai comparire per chi non ha
# PersonalData. 0123456 manca: in 16c (punto 8) il provider lo chiama come
# DID senza rotta, e un DID è un numero del tenant, in chiaro; come numero
# esterno chiamato (in uscita) è coperto dal controllo del simbolo •.
FORBIDDEN = ["0699887766", "99887766", "39123456", "391100"]


def kinds(r):
    return [s["kind"] for s in r["steps"]]


def ordered(r, *wanted):
    it = iter(kinds(r))
    return all(k in it for k in wanted)


def steps(r, kind):
    return [s for s in r["steps"] if s["kind"] == kind]


def internal_100_101(r):
    return (r["direction"] == "Interna" and r["caller"]["number"] == "100"
            and r["callee"]["number"] == "101")


def involves_102(r):
    return (r["caller"]["number"] == "102" or r["callee"]["number"] == "102"
            or any(s["subject"] == "102" for s in r["steps"]))


def check_internal():
    return any(internal_100_101(r) and r["outcome"] == "Risposta"
               and r["answered_by"] == "101" and ordered(r, "ring", "hangup")
               for r in rows)


def check_inbound():
    for r in rows:
        if r["direction"] != "Entrata" or r["callee"]["number"] != "0612345678":
            continue
        trunk, route = steps(r, "inbound_trunk"), steps(r, "inbound_route")
        if (r["outcome"] == "Risposta" and r["answered_by"] == "100"
                and ordered(r, "inbound_trunk", "inbound_route", "ring")
                and trunk[0]["subject"] == "prov" and trunk[0]["detail"] == "0612345678"
                and route[0]["subject"] == "reception"
                and [h["detail"] for h in steps(r, "hangup")] == ["16 Normal Clearing"]):
            return True
    return False


def check_outbound():
    return any(r["direction"] == "Uscita" and r["caller"]["number"] == "100"
               and r["callee"]["external"] and r["outcome"] == "Risposta"
               and [s["subject"] for s in steps(r, "outbound_route")] == ["nazionali"]
               for r in rows)


def check_queue():
    for r in rows:
        enter = steps(r, "queue_enter")
        if not enter or enter[0]["subject"] != "200":
            continue
        rings, leave = steps(r, "ring"), steps(r, "queue_leave")
        if (ordered(r, "queue_enter", "ring", "queue_leave")
                and r["outcome"] == "Risposta" and r["answered_by"] == "101"
                and [(s["subject"], s["outcome"]) for s in rings] == [("101", "risposto")]
                and leave[0]["outcome"] == "risposta"):
            return True
    return False


def check_lost():
    for r in rows:
        enter = steps(r, "queue_enter")
        if not enter or enter[0]["subject"] != "200" or r["outcome"] != "Persa in coda":
            continue
        leave = steps(r, "queue_leave")
        if (ordered(r, "queue_enter", "ring", "queue_leave", "hangup")
                and r["answered_by"] is None
                and [(s["subject"], s["outcome"]) for s in steps(r, "ring")]
                == [("101", "nessuna risposta")]
                and leave[0]["outcome"] == "persa"
                and steps(r, "hangup")[0]["subject"] == "chiamante"):
            return True
    return False


def check_transfer():
    with_transfer = [r for r in rows if steps(r, "transfer")]
    if len(with_transfer) != 1:
        return False
    r = with_transfer[0]
    t = steps(r, "transfer")
    rings = [s["subject"] for s in steps(r, "ring")]
    others = [x for x in rows if x is not r and involves_102(x)]
    return (internal_100_101(r) and r["outcome"] == "Risposta"
            and len(t) == 1 and t[0]["subject"] == "102" and t[0]["from"] == "101"
            and t[0]["detail"] == "cieco" and not t[0]["external"]
            and rings == ["101", "102"] and ordered(r, "ring", "transfer", "ring", "hangup")
            and not others)


def check_cancel():
    return any(internal_100_101(r) and r["outcome"] == "Non risposta"
               and [(s["subject"], s["outcome"]) for s in steps(r, "ring")]
               == [("101", "nessuna risposta")]
               and steps(r, "hangup") and steps(r, "hangup")[0]["subject"] == "chiamante"
               for r in rows)


def check_ready():
    return (any(steps(r, "transfer") for r in rows)
            and any(steps(r, "queue_enter") for r in rows)
            and any(internal_100_101(r) and r["outcome"] == "Non risposta" for r in rows)
            and any(r["outcome"] == "Persa in coda" for r in rows))


def external_numbers():
    numbers = []
    for r in rows:
        for party in (r["caller"], r["callee"]):
            if party["external"]:
                numbers.append(party["number"])
        for s in r["steps"]:
            if s["external"]:
                numbers.append(s["subject"])
    return numbers


def check_masked():
    numbers = external_numbers()
    return (d["numbers_visible"] is False and numbers
            and all("•" in n for n in numbers)
            and not any(f in raw for f in FORBIDDEN))


def check_full():
    numbers = external_numbers()
    return (d["numbers_visible"] is True and numbers
            and not any("•" in n for n in numbers)
            and any(r["direction"] == "Entrata" and r["caller"]["number"] == "+39 0699887766"
                    for r in rows))


def check_desk():
    # 16g: 100 chiama 102 mentre 102 è nella postazione 300; risponde la
    # postazione, e il record dice che ha risposto 102 (l'occupante).
    return any(r["direction"] == "Interna" and r["caller"]["number"] == "100"
               and r["callee"]["number"] == "102" and r["outcome"] == "Risposta"
               and r["answered_by"] == "102"
               and ("300", "risposto") in [(s["subject"], s["outcome"]) for s in steps(r, "ring")]
               for r in rows)


# 16h: instradamento. Le chiamate in entrata arrivano al DID 0612345678
# della rotta reception (altrimenti 100, regola "finestra" -> 102); quelle in
# uscita passano dalla rotta instradamento, riconosciute dal numero chiamato
# (vista completa dell'utente registro: sole cifre in coda al numero).
def digits(n):
    return "".join(c for c in n if c.isdigit())


def inbound_did(r):
    return r["direction"] == "Entrata" and r["callee"]["number"] == "0612345678"


def schedule_path(r):
    return [(s["subject"], s["outcome"], s["detail"]) for s in steps(r, "schedule")]


def check_schedule_in():
    return any(inbound_did(r) and r["outcome"] == "Risposta" and r["answered_by"] == "102"
               and schedule_path(r) == [("finestra", "sì", "interno 102")]
               and ordered(r, "inbound_trunk", "inbound_route", "schedule", "ring")
               for r in rows)


def check_schedule_out():
    return any(inbound_did(r) and r["outcome"] == "Risposta" and r["answered_by"] == "100"
               and schedule_path(r) == [("finestra", "no", "interno 102"), ("", "sì", "interno 100")]
               for r in rows)


def check_inbound_full():
    return any(inbound_did(r) and r["outcome"] == "Occupato" and r["answered_by"] is None
               and [s["subject"] for s in steps(r, "trunk_full")] == ["prov"]
               and not steps(r, "inbound_route") and not steps(r, "ring")
               for r in rows)


def outbound_to(number):
    return [r for r in rows if r["direction"] == "Uscita"
            and digits(r["callee"]["number"]).endswith(number)
            and [s["subject"] for s in steps(r, "outbound_route")] == ["instradamento"]]


def trunk_path(r):
    return ([(s["subject"], s["outcome"], s["detail"]) for s in steps(r, "trunk_try")],
            [s["subject"] for s in steps(r, "outbound_trunk")])


def answered_via(number, *paths):
    return any(r["outcome"] == "Risposta" and trunk_path(r) in paths for r in outbound_to(number))


def check_failover():
    # Esito registrato del tentativo su alt (il 503 di uas-congested.xml):
    # stampato anche quando la prova passa, per sapere quale dei due è.
    for r in outbound_to("711111"):
        for s in steps(r, "trunk_try"):
            print("   tentativo su %s registrato come «%s»" % (s["subject"], s["outcome"]))
    return answered_via("711111", ([("alt", "congestionato", "prov")], ["prov"]),
                        ([("alt", "non disponibile", "prov")], ["prov"]))


def check_cost_cheap():
    return answered_via("721234", ([], ["alt"]))


def check_cost_longest():
    return answered_via("729123", ([], ["prov"]))


def check_limit_first():
    return answered_via("741111", ([], ["prov"]))


def check_limit_next():
    return answered_via("742222", ([("prov", "pieno", "alt")], ["alt"]))


ok = bool(globals()["check_" + name]())
if not ok and name != "ready":
    print("   prova %s fallita su %d righe ricevute:" % (name, len(rows)))
    for r in rows:
        print("   | " + json.dumps(r, ensure_ascii=False))
sys.exit(0 if ok else 1)
EOF
cdr_check() {
    python3 /root/cdr-check.py "$1" "$2"
}
# cdr_fetch <nome> <cookie>: prima pagina del registro di acme senza filtri,
# corpo in /root/ui-<nome>.body; stampa il codice HTTP.
cdr_fetch() {
    fn_call "$1" "$2" "$ui_base" cdr_search \
        "tenant=$tenant_slug&number=&from=&to=&direction=&outcome=&page=0"
}
cdr_ready() {
    [ "$(cdr_fetch cdr-admin "$acme_cookie")" = "200" ] && cdr_check /root/ui-cdr-admin.body ready
}
ari_channels_are_zero() {
    [ "$(ari_channel_count)" = "0" ]
}

# Asterisk è stato riavviato in 16e: i telefoni si registrano di nuovo.
user_102=$(json_get /root/ui-crea-102.body 'd["sip_username"]')
password_102=$(json_get /root/ui-crea-102.body 'd["sip_password"]')
check "REGISTER di $user_100 (Contact sulla porta 5071) -> 200" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$user_100" -au "$user_100" -ap "$password_100" \
    -key contact_port 5071 -p 5071 -m 1 "$pbx"
check "REGISTER di $user_101 (Contact sulla porta 5072) -> 200" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$user_101" -au "$user_101" -ap "$password_101" \
    -key contact_port 5072 -p 5072 -m 1 "$pbx"
check "REGISTER di $user_102 (Contact sulla porta 5074) -> 200" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$user_102" -au "$user_102" -ap "$password_102" \
    -key contact_port 5074 -p 5074 -m 1 "$pbx"

echo "-- 1. coda 200 con il membro 101: 100 chiama 200, risponde 101"
queue_time=$(date +%s)
ui_status=$(api coda-200 POST "/$tenant_slug/queues" "$acme_cookie" \
    'number=200&display_name=Supporto&strategy=ring_all&members=101')
check "POST /$tenant_slug/queues 200 (membro 101) -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "ultimo reload via ARI riuscito e successivo alla coda, entro 30 s" wait_for 30 reload_ok_since "$queue_time"
check "UAS di 101 in ascolto" sipp_relay tel start uas-101 -sf /sipp/uas.xml -p 5072 -m 1
check "100 chiama la coda 200 e 101 risponde (SIPp di 100: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 200 \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -d 3000 -m 1 "$pbx"
check "101 ha risposto alla coda e ha ricevuto il BYE (SIPp di 101: codice 0)" sipp_relay tel wait uas-101 15

echo "-- 2. trasferimento cieco: 100 chiama 101, 101 risponde e manda REFER verso 102, risponde 102"
check "UAS di 102 in ascolto" sipp_relay tel start uas-102 -sf /sipp/uas.xml -p 5074 -m 1
check "UAS di 101 in ascolto (risponde, poi REFER verso 102)" \
    sipp_relay tel start uas-101 -sf /sipp/uas-refer.xml -s 102 -p 5072 -m 1
check "100 chiama 101 e resta in linea durante il trasferimento (SIPp di 100: codice 0)" \
    sipp_relay tel run 60 -sf /sipp/call-reinvite.xml -s 101 -aa \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -m 1 "$pbx"
check "101 ha trasferito (202 alla REFER) e Asterisk ha chiuso la sua gamba (SIPp di 101: codice 0)" \
    sipp_relay tel wait uas-101 20
check "102 ha risposto e ha ricevuto il BYE di 100 (SIPp di 102: codice 0)" sipp_relay tel wait uas-102 20

echo "-- 3. 100 chiama 101 e rinuncia mentre squilla (CANCEL)"
check "UAS di 101 in ascolto (squilla senza rispondere)" sipp_relay tel start uas-101 -sf /sipp/uas-ring.xml -p 5072 -m 1
check "100 chiama 101 e annulla dopo 3 s: 487 (SIPp di 100: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-cancel.xml -s 101 \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -d 3000 -m 1 "$pbx"
check "101 ha ricevuto il CANCEL (SIPp di 101: codice 0)" sipp_relay tel wait uas-101 15

echo "-- 4. 100 chiama la coda 200 e rinuncia mentre 101 squilla: persa in coda"
check "UAS di 101 in ascolto (squilla senza rispondere)" sipp_relay tel start uas-101 -sf /sipp/uas-ring.xml -p 5072 -m 1
check "100 chiama la coda 200 e annulla dopo 3 s: 487 (SIPp di 100: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-cancel.xml -s 200 \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -d 3000 -m 1 "$pbx"
check "101 ha ricevuto il CANCEL dalla coda (SIPp di 101: codice 0)" sipp_relay tel wait uas-101 15
check "nessun canale rimasto in Asterisk (GET /ari/channels) entro 10 s" \
    wait_for 10 ari_channels_are_zero

echo "-- 5. record nel registro: amministratore del seed (numeri censurati)"
check "i record della coda, del trasferimento e della chiamata annullata compaiono entro 10 s" \
    wait_for 10 cdr_ready
ui_status=$(cdr_fetch cdr-admin "$acme_cookie")
check "POST /api/cdr_search (amministratore del seed) -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "chiamata interna 100 -> 101: Risposta (101), squillo e chiusura" cdr_check /root/ui-cdr-admin.body internal
check "chiamata in entrata dal DID 0612345678: trunk prov e rotta reception prima dello squillo, risponde 100, causa 16" \
    cdr_check /root/ui-cdr-admin.body inbound
check "chiamata in uscita di 100: rotta nazionali, chiamato esterno, Risposta" cdr_check /root/ui-cdr-admin.body outbound
check "coda 200: queue_enter, squillo di 101 risposto, queue_leave 'risposta'" cdr_check /root/ui-cdr-admin.body queue
check "trasferimento cieco: un solo record 100 -> 101 con 'transfer' da 101 a 102 e lo squillo di 102" \
    cdr_check /root/ui-cdr-admin.body transfer
check "chiamata annullata dal chiamante: Non risposta, squillo di 101 'nessuna risposta', chiusa dal chiamante" \
    cdr_check /root/ui-cdr-admin.body cancel
check "coda 200 abbandonata dal chiamante: Persa in coda, squillo di 101 'nessuna risposta', queue_leave 'persa'" \
    cdr_check /root/ui-cdr-admin.body lost
check "numeri esterni censurati (•) e assenti dal corpo della risposta (numbers_visible: false)" \
    cdr_check /root/ui-cdr-admin.body masked

echo "-- 6. ruolo con Cdr: Lettura e PersonalData: Lettura: stessi record, numeri completi"
check "utente registro creato in MongoDB (ruolo registro-completo)" mongo_create_cdr_user
check "esito della creazione: $(cat "$cdr_user_file" 2>/dev/null)" \
    grep -qx 'utente-registro-creato grant=Cdr:Lettura,PersonalData:Lettura' "$cdr_user_file"
ui_status=$(ui_request login-registro "${login_form[@]}" \
    --data "tenant=$tenant_slug&username=registro&password=password123" "$ui_base/api/tenant_login")
check "login dell'utente registro -> 303 (stato $ui_status)" test "$ui_status" = "303"
registro_cookie=$(session_cookie login-registro)
check "il login dell'utente registro imposta il cookie ygg_session" test -n "$registro_cookie"
ui_status=$(cdr_fetch cdr-registro "$registro_cookie")
check "POST /api/cdr_search (utente registro) -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "stessi record dell'amministratore (id e passaggi)" test \
    "$(json_get /root/ui-cdr-registro.body '[(r["id"], [s["kind"] for s in r["steps"]]) for r in d["rows"]]')" = \
    "$(json_get /root/ui-cdr-admin.body '[(r["id"], [s["kind"] for s in r["steps"]]) for r in d["rows"]]')"
check "numeri esterni completi (numbers_visible: true; chiamante in entrata +39 0699887766)" \
    cdr_check /root/ui-cdr-registro.body full
for name in internal inbound outbound queue transfer cancel lost; do
    check "utente registro: prova $name" cdr_check /root/ui-cdr-registro.body "$name"
done

echo "-- 7. yggdrasil tui --raw: CdrSearch con l'amministratore del seed"
tui_input cdr "{\"Login\":{\"tenant\":\"$tenant_slug\",\"username\":\"mrossi\",\"password\":\"password123\"}}" \
    '{"Call":{"id":1,"op":{"op":"cdr_search","query":{"number":"","from":"","to":"","direction":"","outcome":"","page":0}}}}'
tui_status=$(tui_raw cdr "$tui_bin" tui --raw)
check "login nel tenant $tenant_slug e CdrSearch dalla TUI: codice 0 (codice $tui_status)" test "$tui_status" = "0"
tui_reply cdr 1 'json.dumps(r["Ok"])' >/root/tui-cdr.json
check "CdrSearch risponde Ok con una pagina del registro" test -s /root/tui-cdr.json
check "la TUI riceve le stesse righe della web per lo stesso utente" test \
    "$(json_get /root/tui-cdr.json 'json.dumps(d["rows"], sort_keys=True)')" = \
    "$(json_get /root/ui-cdr-admin.body 'json.dumps(d["rows"], sort_keys=True)')"
for name in masked internal inbound outbound queue transfer cancel lost; do
    check "TUI: prova $name" cdr_check /root/tui-cdr.json "$name"
done

echo "-- 8. nessun numero esterno completo nel log del servizio"
check "il log del servizio esiste e non è vuoto (il controllo seguente non passa a vuoto)" \
    test -s /var/log/yggdrasil/yggdrasil.log
# Anche le forme normalizzate (E.164) dei numeri esterni, ricavate dalla
# vista completa dell'utente registro ("+39 0699887766" -> "+390699887766").
cdr_e164=$(json_get /root/ui-cdr-registro.body \
    '" ".join(sorted({p["number"].replace(" ", "") for r in d["rows"] for p in (r["caller"], r["callee"]) if p["external"] and p["number"].startswith("+")}))')
check "forme E.164 dei numeri esterni ricavate dal registro (+390699887766 compresa): $cdr_e164" \
    grep -qw -- '+390699887766' <<<"$cdr_e164"
for number in 0699887766 0123456 39123456 391100 $cdr_e164; do
    check "$number assente dal log del servizio e da quelli raccolti dall'init" \
        absent_from_logs "$number"
done

else
    skip_section 16f
fi
if want 16g; then
echo "== 16g. interni avanzati con SIPp: classe di servizio, due telefoni sullo stesso interno, postazione condivisa (*11/*12, blocco dopo 5 PIN sbagliati)"
# Dati nuovi (REST): rotta "cellulari" _3XXXXXXXXX (prepend 39) sul trunk
# prov; classe "base" con la sola rotta nazionali, assegnata a 100; 101 con
# due telefoni (max_devices 2: il secondo registra il Contact sulla 5075,
# con i parametri ;transport=udp;ob come i telefoni veri);
# 300 postazione condivisa (Contact sulla 5076); 102 con un PIN. Il PIN è
# di 8 cifre perché il controllo finale lo cerca nei log. Le cifre dopo *11
# arrivano in DTMF RFC 2833 (play_dtmf di SIPp, call-desk-login.xml).
desk_pin=73915846
# desk_occupant <postazione>: occupante nello specchio (GET /hot-desks),
# "libera" se nessuno, nulla se la postazione manca o la richiesta fallisce.
desk_occupant() {
    api postazioni GET "/$tenant_slug/hot-desks" "$acme_cookie" >/dev/null
    json_get /root/ui-postazioni.body \
        '[x["occupant"] or "libera" for x in d if x["desk"] == "'"$1"'"][0]'
}
desk_occupant_is() {
    [ "$(desk_occupant "$1")" = "$2" ]
}
# asterisk_log_has <testo>: riga del log di Asterisk (verbosità 0: solo
# avvisi ed errori) che contiene il testo.
asterisk_log_has() {
    grep -qF -- "$1" /var/log/yggdrasil/asterisk.log
}

advanced_time=$(date +%s)
ui_status=$(api rotta-cellulari POST "/$tenant_slug/outbound-routes" "$acme_cookie" \
    'name=cellulari&priority=2&pattern=_3XXXXXXXXX&strip=0&prepend=39&trunk=prov')
check "POST /$tenant_slug/outbound-routes cellulari _3XXXXXXXXX prepend 39 -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
ui_status=$(api classe-base POST "/$tenant_slug/classes-of-service" "$acme_cookie" \
    'name=base&description=Solo+nazionali&allowed_routes=nazionali')
check "POST /$tenant_slug/classes-of-service base (solo la rotta nazionali) -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
ui_status=$(api opzioni-100 PUT "/$tenant_slug/extensions/100/options" "$acme_cookie" 'class_of_service=base')
check "PUT /$tenant_slug/extensions/100/options class_of_service=base -> 200 (stato $ui_status)" \
    test "$ui_status" = "200"
ui_status=$(api opzioni-101 PUT "/$tenant_slug/extensions/101/options" "$acme_cookie" 'max_devices=2')
check "PUT /$tenant_slug/extensions/101/options max_devices=2 -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api interno-300 POST "/$tenant_slug/extensions" "$acme_cookie" 'number=300&display_name=Postazione')
check "POST /$tenant_slug/extensions 300 -> 201 (stato $ui_status)" test "$ui_status" = "201"
user_300=$(json_get /root/ui-interno-300.body 'd["sip_username"]')
password_300=$(json_get /root/ui-interno-300.body 'd["sip_password"]')
check "la creazione di 300 restituisce l'utente SIP $user_300 e una password" \
    test "$user_300 $([ -n "$password_300" ] && echo password)" = "$tenant_slug-300 password"
ui_status=$(api opzioni-300 PUT "/$tenant_slug/extensions/300/options" "$acme_cookie" 'hot_desk=true')
check "PUT /$tenant_slug/extensions/300/options hot_desk=true -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api pin-102 PUT "/$tenant_slug/extensions/102/pin" "$acme_cookie" "pin=$desk_pin")
check "PUT /$tenant_slug/extensions/102/pin -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "la risposta del PIN non contiene il PIN" not grep -qF -- "$desk_pin" /root/ui-pin-102.body
check "ultimo reload via ARI riuscito e successivo alle modifiche, entro 30 s" \
    wait_for 30 reload_ok_since "$advanced_time"
check "pjsip.conf: l'endpoint $tenant_slug-100 usa il context della classe base" \
    grep -qxF "context = tenant-$tenant_slug-cos_base" /etc/yggdrasil/asterisk/pjsip.conf
check "pjsip.conf: l'aor di $tenant_slug-101 accetta 2 contatti" \
    grep -qx 'max_contacts = 2' /etc/yggdrasil/asterisk/pjsip.conf
check "extensions.conf non contiene il PIN in chiaro" \
    not grep -qF -- "$desk_pin" /etc/yggdrasil/asterisk/extensions.conf
check "l'endpoint $tenant_slug-300 è caricato in Asterisk entro 30 s" \
    wait_for 30 ari_endpoint_exists "$tenant_slug-300"
check "GET /$tenant_slug/hot-desks: la postazione 300 è libera" desk_occupant_is 300 libera

echo "-- 1. classe di servizio: 100 (classe base) chiama 3331234567, rifiutato; 101 (senza classe) esce"
check "UAS del provider in ascolto sulla 5060 (per 100 non deve ricevere INVITE)" \
    sipp_relay prov start uas-prov -sf /sipp/uas.xml -p 5060 -m 1
check "100 chiama 3331234567: 404, la rotta cellulari non è nella classe base (SIPp: codice 0)" \
    sipp_relay tel run 30 -sf /sipp/call-rejected.xml -s 3331234567 \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -m 1 "$pbx"
sleep 2
invites_prov=$(sipp_count prov uas-prov 'INVITE sip:')
check "il provider non ha ricevuto nessun INVITE (ricevuti: ${invites_prov:-?})" test "$invites_prov" = "0"
check "101 chiama 3331234567 e risponde il provider (SIPp di 101: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 3331234567 \
    -key caller "$user_101" -au "$user_101" -ap "$password_101" -d 2000 -m 1 "$pbx"
check "il provider ha risposto e ha ricevuto il BYE (SIPp del provider: codice 0)" \
    sipp_relay prov wait uas-prov 15
invites_mobile=$(sipp_count prov uas-prov 'INVITE sip:393331234567@')
check "il provider ha ricevuto INVITE sip:393331234567@… (ricevuti: ${invites_mobile:-?})" \
    test "$invites_mobile" -gt 0
check "provider finto in ascolto (risponde a qualunque numero)" \
    sipp_relay prov start uas-prov -sf /sipp/uas.xml -p 5060 -m 1
check "100 chiama 0123456, permesso dalla classe base: risponde il provider (SIPp di 100: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 0123456 \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -d 2000 -m 1 "$pbx"
check "il provider ha risposto e ha ricevuto il BYE (SIPp del provider: codice 0)" \
    sipp_relay prov wait uas-prov 15

echo "-- 2. due telefoni sullo stesso interno: 100 chiama 101, squillano entrambi"
check "REGISTER del secondo telefono di $user_101 (Contact sulla porta 5075 con ;transport=udp;ob) -> 200" \
    sipp_relay tel run 30 -sf /sipp/register-params.xml -s "$user_101" -au "$user_101" -ap "$password_101" \
    -key contact_port 5075 -p 5075 -m 1 "$pbx"
check "primo telefono di 101 in ascolto sulla 5072 (risponde)" \
    sipp_relay tel start uas-101 -sf /sipp/uas.xml -p 5072 -m 1
check "secondo telefono di 101 in ascolto sulla 5075 (squilla senza rispondere)" \
    sipp_relay tel start uas-101b -sf /sipp/uas-ring.xml -p 5075 -m 1
check "100 chiama 101 (SIPp di 100: codice 0)" sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 101 \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -d 2000 -m 1 "$pbx"
check "il primo telefono ha risposto e ha ricevuto il BYE (SIPp: codice 0)" sipp_relay tel wait uas-101 15
check "il secondo telefono ha squillato e ha ricevuto il CANCEL (SIPp: codice 0)" \
    sipp_relay tel wait uas-101b 15
invites_101b=$(sipp_count tel uas-101b 'INVITE sip:')
check "il secondo telefono di 101 ha ricevuto l'INVITE (ricevuti: ${invites_101b:-?})" test "$invites_101b" -gt 0

echo "-- 3. postazione 300: *11, interno 102 e PIN in DTMF; la chiamata a 102 squilla anche sulla postazione"
check "REGISTER di $user_300 (Contact sulla porta 5076) -> 200" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$user_300" -au "$user_300" -ap "$password_300" \
    -key contact_port 5076 -p 5076 -m 1 "$pbx"
check "la postazione 300 compone *11, poi 102# e il PIN# (SIPp: codice 0, chiude Asterisk)" \
    sipp_relay tel run 40 -sf /sipp/call-desk-login.xml -s '*11' -key user 102 -key pin "$desk_pin" \
    -key caller "$user_300" -au "$user_300" -ap "$password_300" -m 1 "$pbx"
check "GET /$tenant_slug/hot-desks: la postazione 300 è occupata da 102 entro 10 s" \
    wait_for 10 desk_occupant_is 300 102
check "telefono di 102 in ascolto sulla 5074 (squilla senza rispondere)" \
    sipp_relay tel start uas-102 -sf /sipp/uas-ring.xml -p 5074 -m 1
check "postazione 300 in ascolto sulla 5076 (risponde)" \
    sipp_relay tel start uas-300 -sf /sipp/uas.xml -p 5076 -m 1
check "100 chiama 102 (SIPp di 100: codice 0)" sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 102 \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -d 2000 -m 1 "$pbx"
check "la postazione ha risposto e ha ricevuto il BYE (SIPp della postazione: codice 0)" \
    sipp_relay tel wait uas-300 15
check "il telefono di 102 ha squillato e ha ricevuto il CANCEL (SIPp di 102: codice 0)" \
    sipp_relay tel wait uas-102 15

echo "-- 4. *12: la postazione esce, la chiamata a 102 non squilla più sulla postazione"
check "la postazione 300 compone *12 (SIPp: codice 0, chiude Asterisk)" \
    sipp_relay tel run 20 -sf /sipp/call-closed-by-pbx.xml -s '*12' \
    -key caller "$user_300" -au "$user_300" -ap "$password_300" -m 1 "$pbx"
check "GET /$tenant_slug/hot-desks: la postazione 300 è libera entro 10 s" \
    wait_for 10 desk_occupant_is 300 libera
check "postazione 300 in ascolto sulla 5076 (non deve ricevere INVITE)" \
    sipp_relay tel start uas-300 -sf /sipp/uas.xml -p 5076 -m 1
check "telefono di 102 in ascolto sulla 5074 (risponde)" sipp_relay tel start uas-102 -sf /sipp/uas.xml -p 5074 -m 1
check "100 chiama 102 (SIPp di 100: codice 0)" sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 102 \
    -key caller "$user_100" -au "$user_100" -ap "$password_100" -d 2000 -m 1 "$pbx"
check "102 ha risposto e ha ricevuto il BYE (SIPp di 102: codice 0)" sipp_relay tel wait uas-102 15
sleep 2
invites_300=$(sipp_count tel uas-300 'INVITE sip:')
check "la postazione non ha ricevuto nessun INVITE (ricevuti: ${invites_300:-?})" test "$invites_300" = "0"
check "postazione 300 fermata" sipp_relay tel stop uas-300

echo "-- 5. cinque PIN sbagliati: postazione e interno bloccati, *11 rifiutato prima delle cifre"
for attempt in 1 2 3 4 5; do
    check "tentativo $attempt: *11, 102# e un PIN sbagliato (SIPp: codice 0, chiude Asterisk)" \
        sipp_relay tel run 40 -sf /sipp/call-desk-login.xml -s '*11' -key user 102 -key pin 11112222 \
        -key caller "$user_300" -au "$user_300" -ap "$password_300" -m 1 "$pbx"
done
check "il log di Asterisk riporta il blocco della postazione 300" \
    asterisk_log_has "tenant $tenant_slug: postazione 300 bloccata per 15 minuti dopo 5 PIN sbagliati"
check "il log di Asterisk riporta il blocco dell'interno 102" \
    asterisk_log_has "tenant $tenant_slug: interno 102 bloccato per 15 minuti dopo 5 PIN sbagliati"
# Bloccata, la postazione rifiuta subito, prima di leggere le cifre: il
# BYE arriva in circa 3 s. Senza blocco *11 aspetterebbe le cifre (due
# Read da 10 s) e SIPp non finirebbe entro i 10 s.
check "*11 dalla postazione bloccata: Asterisk chiude entro 10 s senza leggere le cifre (SIPp: codice 0)" \
    sipp_relay tel run 10 -sf /sipp/call-closed-by-pbx.xml -s '*11' \
    -key caller "$user_300" -au "$user_300" -ap "$password_300" -m 1 "$pbx"
check "GET /$tenant_slug/hot-desks: la postazione 300 è ancora libera" desk_occupant_is 300 libera
check "nessun canale rimasto in Asterisk (GET /ari/channels) entro 10 s" wait_for 10 ari_channels_are_zero

echo "-- 6. registro chiamate e log"
# cdr_desk_ready: il record della chiamata di 16g, punto 3, è nella prima
# pagina del registro (senza stampare le righe a ogni tentativo).
cdr_desk_ready() {
    [ "$(cdr_fetch cdr-postazione "$acme_cookie")" = "200" ] &&
        cdr_check /root/ui-cdr-postazione.body desk >/dev/null
}
wait_for 10 cdr_desk_ready || true
check "registro: 100 -> 102 risposta dalla postazione 300 (squillo 'risposto'), answered_by 102" \
    cdr_check /root/ui-cdr-postazione.body desk
check "il PIN non compare nel log di Asterisk" not grep -qF -- "$desk_pin" /var/log/yggdrasil/asterisk.log
check "il PIN non compare nel log del servizio né in quelli raccolti dall'init" absent_from_logs "$desk_pin"

else
    skip_section 16g
fi
if want 16h; then
echo "== 16h. instradamento con SIPp: orario della rotta in entrata nel fuso del tenant, failover, trunk più economico per prefisso, limite di canali"
# Dati nuovi (REST, JSON per orari, regole e listini):
#   orario "finestra": una fascia di 3 ore (4 se finirebbe a mezzanotte)
#     che comincia all'ora intera corrente di Tokyo, tutti i giorni;
#   rotta in entrata reception (DID 0612345678, altrimenti 100): regola
#     finestra -> 102;
#   trunk "alt" per IP verso il secondo provider ($SIPP_ALT_IP), approvato
#     dalla piattaforma; listini: prov 72 a 500 e 729 a 50, alt 72 a 100
#     (decimillesimi al minuto);
#   rotta in uscita instradamento _7XXXXX (altrimenti prov) con le regole
#     71 -> [alt, prov] ordered, 72 -> [prov, alt] cost, 74 -> [prov, alt]
#     ordered;
#   limite di 1 canale su prov (punti 3 e 6).
# Il fuso del tenant fa cadere l'istante dentro (Asia/Tokyo, UTC+9) o fuori
# (Pacific/Honolulu, UTC-10) dalla fascia; nessuno dei due ha l'ora legale,
# così l'ora di Tokyo si calcola da quella UTC senza tzdata. In UTC l'istante
# è fuori dalla fascia: se ad Asterisk mancasse il file del fuso
# (/usr/share/zoneinfo, pacchetto tzdata) il punto 1 fallirebbe.
# Il provider congestionato risponde 503 (uas-congested.xml): un trunk UDP
# irraggiungibile farebbe aspettare circa 32 s prima del failover.
# I record del registro si leggono con l'utente registro di 16f (numeri
# completi): le chiamate in uscita si riconoscono dal numero chiamato.
# api_json <nome> <metodo> <percorso> <cookie> <JSON>: come api, corpo JSON.
api_json() {
    ui_request "$1" -X "$2" -H "Cookie: $4" -H 'Content-Type: application/json' --data "$5" "$ui_base$3"
}
# cdr_seen <nome> <prova>: il record della prova è nella prima pagina del
# registro letta dall'utente registro (senza stampare le righe).
cdr_seen() {
    [ "$(cdr_fetch "$1" "$registro_cookie")" = "200" ] && cdr_check "/root/ui-$1.body" "$2" >/dev/null
}
# cdr_wait <nome> <prova>: aspetta il record (al massimo 15 s), poi lo
# verifica stampando le righe se manca.
cdr_wait() {
    wait_for 15 cdr_seen "$1" "$2" || true
    cdr_check "/root/ui-$1.body" "$2"
}
ari_channels_are() {
    [ "$(ari_channel_count)" = "$1" ]
}
# set_timezone <fuso>: PUT /{tenant}/settings/timezone, poi reload riuscito.
set_timezone() {
    local since status
    since=$(date +%s)
    status=$(api fuso PUT "/$tenant_slug/settings/timezone" "$acme_cookie" "timezone=$1")
    if [ "$status" != "200" ]; then
        echo "   PUT /$tenant_slug/settings/timezone -> $status: $(head -c 300 /root/ui-fuso.body)"
        return 1
    fi
    wait_for 30 reload_ok_since "$since"
}

check "fusi orari del sistema presenti (/usr/share/zoneinfo/Asia/Tokyo e Pacific/Honolulu)" \
    test -f /usr/share/zoneinfo/Asia/Tokyo -a -f /usr/share/zoneinfo/Pacific/Honolulu
# PID di Asterisk a inizio sezione: le modifiche si applicano con un reload.
routing_ast_pid=$(asterisk_pid)
tokyo_hour=$(((10#$(date -u +%H) + 9) % 24))
window_end=$(((tokyo_hour + 3) % 24))
[ "$window_end" -eq 0 ] && window_end=1
window=$(printf '%02d:00-%02d:00' "$tokyo_hour" "$window_end")
echo "   fascia dell'orario finestra (ora di Tokyo): $window"
ui_status=$(api_json orario-finestra POST "/$tenant_slug/schedules" "$acme_cookie" \
    "{\"name\":\"finestra\",\"rules\":[{\"times\":[{\"start\":\"${window%-*}\",\"end\":\"${window#*-}\"}]}]}")
check "POST /$tenant_slug/schedules finestra ($window, tutti i giorni) -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
ui_status=$(api_json regole-reception PUT "/$tenant_slug/inbound-routes/reception/rules" "$acme_cookie" \
    '{"rules":[{"schedule":"finestra","destination":{"kind":"extension","number":"102"}}]}')
check "PUT /$tenant_slug/inbound-routes/reception/rules: finestra -> 102 -> 200 (stato $ui_status)" \
    test "$ui_status" = "200"
check "PUT /$tenant_slug/settings/timezone Asia/Tokyo -> 200, poi reload riuscito entro 30 s" \
    set_timezone Asia/Tokyo
check "extensions.conf: GotoIfTime nel fuso Asia/Tokyo presente" \
    grep -qF ',*,*,*,Asia/Tokyo?' /etc/yggdrasil/asterisk/extensions.conf
check "extensions.conf: context tenant-$tenant_slug-sch_finestra presente" \
    grep -qxF "[tenant-$tenant_slug-sch_finestra]" /etc/yggdrasil/asterisk/extensions.conf

echo "-- 1. dentro la fascia (Asia/Tokyo): il provider chiama 0612345678, risponde 102"
check "telefono di 102 in ascolto sulla 5074 (risponde)" sipp_relay tel start uas-102 -sf /sipp/uas.xml -p 5074 -m 1
check "UAS di 100 in ascolto sulla 5071 (non deve ricevere INVITE)" \
    sipp_relay tel start uas-100 -sf /sipp/uas.xml -p 5071 -m 1
check "il provider chiama 0612345678 (SIPp del provider: codice 0)" \
    sipp_relay prov run 40 -sf /sipp/call-noauth.xml -s 0612345678 -d 2000 -m 1 "$pbx"
check "102 ha risposto e ha ricevuto il BYE (SIPp di 102: codice 0)" sipp_relay tel wait uas-102 15
sleep 2
invites_100=$(sipp_count tel uas-100 'INVITE sip:')
check "100 non ha ricevuto nessun INVITE (ricevuti: ${invites_100:-?})" test "$invites_100" = "0"
check "UAS di 100 fermato" sipp_relay tel stop uas-100
check "registro: entrata dal DID, orario finestra sì -> interno 102, risponde 102" \
    cdr_wait cdr-orario-dentro schedule_in

echo "-- 2. fuori dalla fascia (Pacific/Honolulu): la stessa chiamata va ad «altrimenti», risponde 100"
check "PUT /$tenant_slug/settings/timezone Pacific/Honolulu -> 200, poi reload riuscito entro 30 s" \
    set_timezone Pacific/Honolulu
check "extensions.conf: GotoIfTime nel fuso Pacific/Honolulu" \
    grep -qF ',*,*,*,Pacific/Honolulu?' /etc/yggdrasil/asterisk/extensions.conf
check "UAS di 100 in ascolto sulla 5071 (risponde)" sipp_relay tel start uas-100 -sf /sipp/uas.xml -p 5071 -m 1
check "telefono di 102 in ascolto sulla 5074 (non deve ricevere INVITE)" \
    sipp_relay tel start uas-102 -sf /sipp/uas.xml -p 5074 -m 1
check "il provider chiama 0612345678 (SIPp del provider: codice 0)" \
    sipp_relay prov run 40 -sf /sipp/call-noauth.xml -s 0612345678 -d 2000 -m 1 "$pbx"
check "100 ha risposto e ha ricevuto il BYE (SIPp di 100: codice 0)" sipp_relay tel wait uas-100 15
sleep 2
invites_102=$(sipp_count tel uas-102 'INVITE sip:')
check "102 non ha ricevuto nessun INVITE (ricevuti: ${invites_102:-?})" test "$invites_102" = "0"
check "telefono di 102 fermato" sipp_relay tel stop uas-102
check "registro: orario finestra no -> interno 102, poi «altrimenti» sì -> interno 100, risponde 100" \
    cdr_wait cdr-orario-fuori schedule_out

echo "-- 3. limite di 1 canale su prov: con una chiamata in corso la seconda in entrata è rifiutata come occupato"
limit_time=$(date +%s)
ui_status=$(api limite-prov PUT "/$tenant_slug/trunks/prov/limit" "$acme_cookie" 'max_channels=1')
check "PUT /$tenant_slug/trunks/prov/limit max_channels=1 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "ultimo reload via ARI riuscito e successivo al limite, entro 30 s" wait_for 30 reload_ok_since "$limit_time"
check "UAS di 100 in ascolto sulla 5071 (risponde alla prima chiamata)" \
    sipp_relay tel start uas-100 -sf /sipp/uas.xml -p 5071 -m 1
check "prima chiamata del provider a 0612345678, 15 s, dalla porta 5062" \
    sipp_relay prov start entrata-lunga -sf /sipp/call-noauth.xml -s 0612345678 -d 15000 -p 5062 -m 1 "$pbx"
check "la prima chiamata è in corso: 2 canali in Asterisk entro 10 s" \
    wait_for 10 ari_channels_are 2
check "seconda chiamata del provider a 0612345678 dalla porta 5063: 486 Occupato (SIPp: codice 0)" \
    sipp_relay prov run 30 -sf /sipp/call-noauth-busy.xml -s 0612345678 -p 5063 -m 1 "$pbx"
check "la prima chiamata finisce normalmente (SIPp del provider: codice 0)" sipp_relay prov wait entrata-lunga 30
check "100 ha risposto alla prima e ha ricevuto il BYE (SIPp di 100: codice 0)" sipp_relay tel wait uas-100 15
check "registro: entrata dal DID rifiutata come occupato, passaggio trunk_full di prov, nessuna rotta" \
    cdr_wait cdr-entrata-piena inbound_full

echo "-- 4. secondo provider: trunk alt per IP approvato, listini, rotta instradamento con tre regole"
ui_status=$(api trunk-alt POST "/$tenant_slug/trunks" "$acme_cookie" \
    "name=alt&display_name=Secondo+provider&host=$SIPP_ALT_IP&port=5060&auth_mode=ip")
check "POST /$tenant_slug/trunks alt (auth_mode=ip, host $SIPP_ALT_IP) -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
ui_status=$(ui_request approva-alt -X POST -H "Cookie: $platform_cookie" \
    -H 'Content-Type: application/x-www-form-urlencoded' -H "Origin: $ui_base" -H 'Sec-Fetch-Site: same-origin' \
    --data "tenant=$tenant_slug&name=alt&host=$SIPP_ALT_IP&port=5060" "$ui_base/api/platform_trunk_approve")
check "POST /api/platform_trunk_approve $tenant_slug/alt -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api_json listino-prov PUT "/$tenant_slug/trunks/prov/tariff" "$acme_cookie" \
    '{"tariff":[{"prefix":"72","per_minute":500,"setup":0},{"prefix":"729","per_minute":50,"setup":0}]}')
check "PUT /$tenant_slug/trunks/prov/tariff (72 a 500, 729 a 50) -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api_json listino-alt PUT "/$tenant_slug/trunks/alt/tariff" "$acme_cookie" \
    '{"tariff":[{"prefix":"72","per_minute":100,"setup":0}]}')
check "PUT /$tenant_slug/trunks/alt/tariff (72 a 100) -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api rotta-instradamento POST "/$tenant_slug/outbound-routes" "$acme_cookie" \
    'name=instradamento&priority=3&pattern=_7XXXXX&strip=0&prepend=&trunk=prov')
check "POST /$tenant_slug/outbound-routes instradamento _7XXXXX (altrimenti prov) -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
outbound_time=$(date +%s)
ui_status=$(api_json regole-instradamento PUT "/$tenant_slug/outbound-routes/instradamento/rules" "$acme_cookie" \
    '{"rules":[{"conditions":{"prefixes":["71"]},"group":{"trunks":["alt","prov"],"strategy":"ordered"}},{"conditions":{"prefixes":["72"]},"group":{"trunks":["prov","alt"],"strategy":"cost"}},{"conditions":{"prefixes":["74"]},"group":{"trunks":["prov","alt"],"strategy":"ordered"}}]}')
check "PUT /$tenant_slug/outbound-routes/instradamento/rules (71 failover, 72 costo, 74 limite) -> 200 (stato $ui_status)" \
    test "$ui_status" = "200"
check "ultimo reload via ARI riuscito e successivo alle regole, entro 30 s" \
    wait_for 30 reload_ok_since "$outbound_time"
check "pjsip.conf: identify del trunk alt con match = $SIPP_ALT_IP" \
    grep -qxF "match = $SIPP_ALT_IP" /etc/yggdrasil/asterisk/pjsip.conf
check "pjsip.conf: identify del trunk prov ancora presente (match = $SIPP_PROVIDER_IP)" \
    grep -qxF "match = $SIPP_PROVIDER_IP" /etc/yggdrasil/asterisk/pjsip.conf
check "l'endpoint $tenant_slug-alt è caricato in Asterisk entro 30 s" \
    wait_for 30 ari_endpoint_exists "$tenant_slug-alt"

echo "-- 5. failover: 101 chiama 711111, alt risponde 503, la chiamata passa a prov"
check "secondo provider congestionato sulla 5060 (503)" \
    sipp_relay alt start uas-alt -sf /sipp/uas-congested.xml -p 5060 -m 1
check "provider in ascolto sulla 5060 (risponde)" sipp_relay prov start uas-prov -sf /sipp/uas.xml -p 5060 -m 1
check "101 chiama 711111 e risponde prov (SIPp di 101: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 711111 \
    -key caller "$user_101" -au "$user_101" -ap "$password_101" -d 2000 -m 1 "$pbx"
check "il secondo provider ha ricevuto l'INVITE e ha risposto 503 (SIPp di alt: codice 0)" \
    sipp_relay alt wait uas-alt 15
check "prov ha risposto e ha ricevuto il BYE (SIPp del provider: codice 0)" sipp_relay prov wait uas-prov 15
invites_alt=$(sipp_count alt uas-alt 'INVITE sip:711111@')
invites_prov=$(sipp_count prov uas-prov 'INVITE sip:711111@')
check "alt e prov hanno ricevuto INVITE sip:711111@… (alt: ${invites_alt:-?}, prov: ${invites_prov:-?})" \
    test "${invites_alt:-0}" -gt 0 -a "${invites_prov:-0}" -gt 0
check "registro: trunk alt congestionato (o non disponibile) -> trunk prov, risposta" \
    cdr_wait cdr-failover failover

echo "-- 6. costo: 72 sceglie il trunk più economico, 729 il prefisso più lungo del listino di prov"
check "secondo provider in ascolto sulla 5060 (risponde)" sipp_relay alt start uas-alt -sf /sipp/uas.xml -p 5060 -m 1
check "provider in ascolto sulla 5060 (non deve ricevere INVITE)" \
    sipp_relay prov start uas-prov -sf /sipp/uas.xml -p 5060 -m 1
check "101 chiama 721234 e risponde alt, 100 contro 500 (SIPp di 101: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 721234 \
    -key caller "$user_101" -au "$user_101" -ap "$password_101" -d 2000 -m 1 "$pbx"
check "alt ha risposto e ha ricevuto il BYE (SIPp di alt: codice 0)" sipp_relay alt wait uas-alt 15
sleep 2
invites_prov=$(sipp_count prov uas-prov 'INVITE sip:')
check "prov non ha ricevuto nessun INVITE per 721234 (ricevuti: ${invites_prov:-?})" test "$invites_prov" = "0"
check "provider fermato" sipp_relay prov stop uas-prov
check "provider in ascolto sulla 5060 (risponde)" sipp_relay prov start uas-prov -sf /sipp/uas.xml -p 5060 -m 1
check "secondo provider in ascolto sulla 5060 (non deve ricevere INVITE)" \
    sipp_relay alt start uas-alt -sf /sipp/uas.xml -p 5060 -m 1
check "101 chiama 729123 e risponde prov, 50 (prefisso 729) contro 100 (SIPp di 101: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 729123 \
    -key caller "$user_101" -au "$user_101" -ap "$password_101" -d 2000 -m 1 "$pbx"
check "prov ha risposto e ha ricevuto il BYE (SIPp del provider: codice 0)" sipp_relay prov wait uas-prov 15
sleep 2
invites_alt=$(sipp_count alt uas-alt 'INVITE sip:')
check "alt non ha ricevuto nessun INVITE per 729123 (ricevuti: ${invites_alt:-?})" test "$invites_alt" = "0"
check "secondo provider fermato" sipp_relay alt stop uas-alt
check "registro: 721234 uscita da alt, senza tentativi falliti" cdr_wait cdr-costo-alt cost_cheap
check "registro: 729123 uscita da prov, senza tentativi falliti" cdr_wait cdr-costo-prov cost_longest

echo "-- 7. limite in uscita: con prov occupato da una chiamata, la seconda passa ad alt"
check "provider in ascolto sulla 5060 (risponde alla prima chiamata)" \
    sipp_relay prov start uas-prov -sf /sipp/uas.xml -p 5060 -m 1
check "secondo provider in ascolto sulla 5060 (risponde alla seconda)" \
    sipp_relay alt start uas-alt -sf /sipp/uas.xml -p 5060 -m 1
check "102 chiama 741111 per 15 s, dalla porta 5090" \
    sipp_relay tel start uscita-lunga -sf /sipp/call-auth.xml -s 741111 \
    -key caller "$user_102" -au "$user_102" -ap "$password_102" -d 15000 -p 5090 -m 1 "$pbx"
check "la prima chiamata è in corso: 2 canali in Asterisk entro 10 s" \
    wait_for 10 ari_channels_are 2
check "101 chiama 742222 e risponde alt (SIPp di 101: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 742222 \
    -key caller "$user_101" -au "$user_101" -ap "$password_101" -d 2000 -m 1 "$pbx"
check "alt ha risposto e ha ricevuto il BYE (SIPp di alt: codice 0)" sipp_relay alt wait uas-alt 15
check "la prima chiamata finisce normalmente (SIPp di 102: codice 0)" sipp_relay tel wait uscita-lunga 30
check "prov ha risposto alla prima e ha ricevuto il BYE (SIPp del provider: codice 0)" \
    sipp_relay prov wait uas-prov 15
invites_alt=$(sipp_count alt uas-alt 'INVITE sip:742222@')
invites_prov=$(sipp_count prov uas-prov 'INVITE sip:742222@')
check "742222 è uscito da alt e non da prov (alt: ${invites_alt:-?}, prov: ${invites_prov:-?})" \
    test "${invites_alt:-0}" -gt 0 -a "$invites_prov" = "0"
check "registro: 741111 uscita da prov" cdr_wait cdr-limite-prima limit_first
check "registro: 742222 trunk prov pieno -> trunk alt, risposta" cdr_wait cdr-limite-seconda limit_next

echo "-- 8. pulizia: limite tolto, rotta instradamento e trunk alt cancellati, fuso Europe/Rome"
cleanup_time=$(date +%s)
ui_status=$(api limite-prov-tolto PUT "/$tenant_slug/trunks/prov/limit" "$acme_cookie" 'max_channels=')
check "PUT /$tenant_slug/trunks/prov/limit vuoto (nessun limite) -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api rotta-instradamento-cancellata DELETE "/$tenant_slug/outbound-routes/instradamento" "$acme_cookie")
check "DELETE /$tenant_slug/outbound-routes/instradamento -> 204 (stato $ui_status)" test "$ui_status" = "204"
ui_status=$(api trunk-alt-cancellato DELETE "/$tenant_slug/trunks/alt" "$acme_cookie")
check "DELETE /$tenant_slug/trunks/alt -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "PUT /$tenant_slug/settings/timezone Europe/Rome -> 200, poi reload riuscito entro 30 s" \
    set_timezone Europe/Rome
check "ultimo reload via ARI riuscito e successivo alla pulizia, entro 30 s" wait_for 30 reload_ok_since "$cleanup_time"
check "pjsip.conf non ha più il trunk alt" not grep -qxF "[$tenant_slug-alt]" /etc/yggdrasil/asterisk/pjsip.conf
check "nessun canale rimasto in Asterisk (GET /ari/channels) entro 10 s" wait_for 10 ari_channels_are_zero
check "a fine sezione il PID di asterisk è ancora $routing_ast_pid (solo reload)" \
    test "$(asterisk_pid)" = "$routing_ast_pid"

else
    skip_section 16h
fi
if want 16i; then
echo "== 16i. applicazioni di chiamata con SIPp: audio, IVR, ring group, code, follow-me, uscite esterne, codici di servizio"
# Dati nuovi (REST): interni 110-113 (telefoni sulle porte 5081-5084), audio
# benvenuto (WAV 16 kHz) e avviso (MP3), coda 610 con 110 operatore dinamico,
# ring group «vendite» ordered 110 -> 111, IVR «menu», classe «solo_it» con
# la sola rotta nazionali, un DID per ogni prova. Per vedere davvero che cosa
# esegue il dialplan, per questa sezione un canale di log a parte con
# verbosità 3 e con avvisi ed errori (`logger add channel`), tolto a fine
# sezione.
ast_cli() {
    as_service_user "$asterisk_dir/asterisk" -C /etc/yggdrasil/asterisk/asterisk.conf -rx "$1"
}
# ca_mark: da qui in poi ca_log_has guarda solo le righe nuove del log.
ca_log=/var/log/yggdrasil/asterisk-16i.log
ca_mark() {
    ca_log_start=$(($(wc -l <"$ca_log") + 1))
}
# grep senza -q legge tutto: con pipefail, un grep -q che esce al primo
# riscontro lascia tail ucciso da SIGPIPE (141) e la pipeline fallisce anche
# se il testo c'è, tanto più spesso quanto più il log è cresciuto dopo.
ca_log_has() {
    tail -n "+$ca_log_start" "$ca_log" | grep -F -- "$1" >/dev/null
}
ca_log_lacks() {
    ! ca_log_has "$1"
}
# ca_played <audio>: Asterisk ha davvero aperto il file dell'audio del tenant
# dopo ca_mark, e nessun errore riguarda quel file.
ca_played() {
    local file="/var/lib/yggdrasil/asterisk/sounds/$tenant_slug/$1"
    ca_log_has "Playing '$file." || return 1
    ! tail -n "+$ca_log_start" "$ca_log" | grep -F -- "$file" |
        grep -Eq 'Unable to open|not found|does not exist'
}
# Endpoint davvero caricato da res_pjsip (l'elenco di ARI può restare indietro).
ca_endpoint_loaded() {
    ast_cli "pjsip show endpoint $1" 2>/dev/null | grep -q "Endpoint:  *$1"
}
# ca_phone <interno> <porta>: crea l'interno e registra il telefono.
ca_phone() {
    local status user password
    status=$(api "interno-$1" POST "/$tenant_slug/extensions" "$acme_cookie" "number=$1&display_name=Prova+$1")
    [ "$status" = "201" ] || { echo "   POST interno $1 -> $status"; return 1; }
    user=$(json_get "/root/ui-interno-$1.body" 'd["sip_username"]')
    password=$(json_get "/root/ui-interno-$1.body" 'd["sip_password"]')
    printf -v "ca_user_$1" '%s' "$user"
    printf -v "ca_pass_$1" '%s' "$password"
    # Prima del reload l'endpoint non esiste e la REGISTER prende sempre 401.
    wait_for 30 ca_endpoint_loaded "$user" || return 1
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$user" -au "$user" -ap "$password" \
        -key contact_port "$2" -p "$2" -m 1 "$pbx"
}
# ca_code <interno> <codice>: l'interno compone un codice che il PBX chiude.
ca_code() {
    local user="ca_user_$1" pass="ca_pass_$1"
    sipp_relay tel run 40 -sf /sipp/call-closed-by-pbx.xml -s "$2" \
        -key caller "${!user}" -au "${!user}" -ap "${!pass}" -m 1 "$pbx"
}
# ca_did <nome> <did> <tipo> <numero>: rotta in entrata sul trunk prov.
ca_did() {
    local status
    status=$(api "rotta-$1" POST "/$tenant_slug/inbound-routes" "$acme_cookie" \
        "name=$1&trunk=prov&did=$2&destination_kind=$3&destination_number=$4")
    [ "$status" = "201" ] || { echo "   POST rotta $1 -> $status: $(head -c 300 "/root/ui-rotta-$1.body")"; return 1; }
}
# ca_upload <nome> <file>: POST /sounds multipart; stampa il codice HTTP.
ca_upload() {
    ui_request "suono-$1" -X POST -H "Cookie: $acme_cookie" -F "name=$1" -F "description=Prova" \
        -F "file=@$2" "$ui_base/$tenant_slug/sounds"
}
# ca_cdr <chiamato> <espressione Python su r>: il record più recente verso
# quel numero soddisfa l'espressione (k = tipi dei passaggi, s(tipo) = quei
# passaggi); se no stampa il record.
cat >/root/ca-cdr.py <<'PYEOF'
import json, sys

rows = json.load(open(sys.argv[1]))["rows"]
called, expr = sys.argv[2], sys.argv[3]
found = [r for r in rows if r["callee"]["number"] == called]
if not found:
    print("   nessun record verso", called)
    sys.exit(1)
r = found[0]
k = [x["kind"] for x in r["steps"]]
def s(kind):
    return [x for x in r["steps"] if x["kind"] == kind]
def subj(kind):
    return [x["subject"] for x in s(kind)]
if not eval(expr):
    print("   record:", r["direction"], r["outcome"], r["answered_by"],
          [(x["kind"], x["subject"], x.get("outcome"), x.get("detail")) for x in r["steps"]])
    sys.exit(1)
PYEOF
ca_cdr_once() {
    [ "$(cdr_fetch cdr-app "$acme_cookie")" = "200" ] && python3 /root/ca-cdr.py /root/ui-cdr-app.body "$1" "$2" >/dev/null
}
ca_cdr() {
    wait_for 15 ca_cdr_once "$1" "$2" || true
    python3 /root/ca-cdr.py /root/ui-cdr-app.body "$1" "$2"
}

ast_cli "logger add channel $ca_log notice,warning,error,verbose(3)" >/dev/null || true
check "canale di log verboso $ca_log attivo" wait_for 5 test -f "$ca_log"
ca_mark
apps_ast_pid=$(asterisk_pid)
for pair in 110:5081 111:5082 112:5083 113:5084; do
    check "interno ${pair%:*} creato e registrato dalla porta ${pair#*:}" ca_phone "${pair%:*}" "${pair#*:}"
done

echo "-- 1. suoni di sistema e audio caricati"
for lang in it en; do
    for prompt in to-rerecord-it vm-savemessage vm-press vm-msgsaved ss-noservice; do
        check "suono di sistema $lang/$prompt presente" \
            test -n "$(find "$asterisk_dir/data/sounds/$lang" -maxdepth 1 -name "$prompt.*" -print -quit)"
    done
done
python3 - <<'PYEOF'
import math, struct, wave
with wave.open("/root/benvenuto.wav", "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000)
    w.writeframes(b"".join(struct.pack("<h", int(9000 * math.sin(i * 0.2))) for i in range(32000)))
PYEOF
ui_status=$(ca_upload benvenuto /root/benvenuto.wav)
check "POST /sounds benvenuto (WAV 16 kHz) -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(ca_upload avviso /artifacts/audio-prova.mp3)
check "POST /sounds avviso (MP3 44,1 kHz stereo) -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "durata di benvenuto 2000 ms" test "$(json_get /root/ui-suono-benvenuto.body 'd["duration_ms"]')" = "2000"
check "avviso convertito: durata fra 900 e 1200 ms" \
    test "$(json_get /root/ui-suono-avviso.body '900 <= d["duration_ms"] <= 1200')" = "True"
for sound in benvenuto avviso; do
    for extension in wav sln16; do
        check "file $sound.$extension nella cartella del tenant" \
            test -s "/var/lib/yggdrasil/asterisk/sounds/$tenant_slug/$sound.$extension"
    done
done

echo "-- 2. dati: coda, ring group, IVR, rotte"
ui_status=$(api coda-610 POST "/$tenant_slug/queues" "$acme_cookie" 'number=610&display_name=Vendite&strategy=ring_all&members=')
check "POST /queues 610 -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api_json coda-610-imp PUT "/$tenant_slug/queues/610/settings" "$acme_cookie" \
    '{"display_name":"Vendite","strategy":"ring_all","members":[],"announce_every_s":0,"agent_ring_s":5,"retry_s":1,"wrapup_s":0,"dynamic_agents":["110"],"max_wait_s":10,"on_timeout":{"kind":"extension","number":"113"},"on_no_agents":{"kind":"extension","number":"112"}}')
check "PUT /queues/610/settings -> 200 (stato $ui_status: $(head -c 200 /root/ui-coda-610-imp.body))" test "$ui_status" = "200"
ui_status=$(api_json rg-vendite POST "/$tenant_slug/ring-groups" "$acme_cookie" \
    '{"name":"vendite","strategy":"ordered","members":[{"extension":"110"},{"extension":"111"}],"ring_s":5,"no_answer":{"kind":"hangup","number":""}}')
check "POST /ring-groups vendite (ordered) -> 201 (stato $ui_status: $(head -c 200 /root/ui-rg-vendite.body))" test "$ui_status" = "201"
ui_status=$(api_json ivr-menu POST "/$tenant_slug/ivrs" "$acme_cookie" \
    '{"name":"menu","number":"700","greeting":"benvenuto","options":{"1":{"kind":"queue","number":"610"},"2":{"kind":"ring_group","number":"vendite"}},"timeout_s":3,"timeout_repeats":1,"no_input":{"kind":"extension","number":"112"},"invalid_sound":"avviso","invalid_attempts":1,"invalid":{"kind":"sound","number":"avviso"},"direct_dial":true}')
check "POST /ivrs menu -> 201 (stato $ui_status: $(head -c 200 /root/ui-ivr-menu.body))" test "$ui_status" = "201"
apps_time=$(date +%s)
check "rotta DID 0612000001 -> IVR menu" ca_did dimenu 0612000001 ivr menu
check "rotta DID 0612000002 -> IVR menu (nessuna scelta)" ca_did dimenu2 0612000002 ivr menu
check "rotta DID 0612000003 -> IVR menu (composizione diretta)" ca_did dimenu3 0612000003 ivr menu
check "rotta DID 0612000004 -> IVR menu (tasto non valido)" ca_did dimenu4 0612000004 ivr menu
check "rotta DID 0612000005 -> ring group vendite" ca_did dirg 0612000005 ring_group vendite
check "rotta DID 0612000006 -> coda 610" ca_did diq 0612000006 queue 610
check "rotta DID 0612000007 -> coda 610 (tempo massimo)" ca_did diq2 0612000007 queue 610
check "ultimo reload riuscito dopo le modifiche, entro 30 s" wait_for 30 reload_ok_since "$apps_time"

echo "-- 3. operatore con *45, IVR: tasto 1 -> coda, risponde 110"
check "110 entra nella coda con *45610" ca_code 110 '*45610'
check "UAS di 110 in ascolto" sipp_relay tel start ua-110 -sf /sipp/uas.xml -p 5081 -m 1
check "il provider chiama il menu e preme 1" sipp_relay prov run 60 -sf /sipp/call-dtmf-noauth.xml \
    -s 0612000001 -key digits 1 -d 5000 -m 1 "$pbx"
check "110 ha risposto (SIPp di 110: codice 0)" sipp_relay tel wait ua-110 15
check "log: Asterisk ha riprodotto il file di benvenuto (WAV), senza errori" ca_played benvenuto
check "registro: IVR -> coda 610, risposta di 110" ca_cdr 0612000001 \
    '"ivr" in k and subj("queue_enter") == ["610"] and r["outcome"] == "Risposta" and r["answered_by"] == "110"'

echo "-- 4. IVR: nessuna scelta -> 112; composizione diretta -> 112; tasto non valido -> audio MP3 e riaggancio"
check "UAS di 112 in ascolto" sipp_relay tel start ua-112 -sf /sipp/uas.xml -p 5083 -m 1
check "il provider chiama il menu e non preme nulla" sipp_relay prov run 60 -sf /sipp/call-noauth.xml \
    -s 0612000002 -d 14000 -m 1 "$pbx"
check "112 ha risposto (nessuna scelta)" sipp_relay tel wait ua-112 15
check "registro: IVR senza scelta -> 112" ca_cdr 0612000002 \
    '"ivr" in k and r["outcome"] == "Risposta" and r["answered_by"] == "112"'
check "UAS di 112 in ascolto" sipp_relay tel start ua-112 -sf /sipp/uas.xml -p 5083 -m 1
check "il provider chiama il menu e compone 112" sipp_relay prov run 60 -sf /sipp/call-dtmf-noauth.xml \
    -s 0612000003 -key digits 112 -d 7000 -m 1 "$pbx"
check "112 ha risposto (composizione diretta)" sipp_relay tel wait ua-112 15
check "registro: composizione diretta -> 112" ca_cdr 0612000003 \
    '"ivr" in k and r["outcome"] == "Risposta" and r["answered_by"] == "112"'
ca_mark
check "il provider preme 9 (non valido): audio e riaggancio dal PBX" sipp_relay prov run 60 \
    -sf /sipp/call-dtmf-closed.xml -s 0612000004 -key digits 9 -m 1 "$pbx"
check "log: Asterisk ha riprodotto il file dell'avviso (MP3 convertito), senza errori" ca_played avviso
check "registro: tasto non valido -> audio avviso" ca_cdr 0612000004 \
    '"ivr" in k and subj("sound") == ["avviso"] and r["answered_by"] is None'

echo "-- 5. ring group ordered: 110 non risponde, risponde 111"
check "110 squilla senza rispondere" sipp_relay tel start ua-110 -sf /sipp/uas-ring.xml -p 5081 -m 1
check "111 risponde" sipp_relay tel start ua-111 -sf /sipp/uas.xml -p 5082 -m 1
check "il provider chiama il ring group" sipp_relay prov run 60 -sf /sipp/call-noauth.xml \
    -s 0612000005 -d 9000 -m 1 "$pbx"
check "110 ha ricevuto il CANCEL" sipp_relay tel wait ua-110 15
check "111 ha risposto" sipp_relay tel wait ua-111 15
check "registro: ring group, risponde 111 dopo 110" ca_cdr 0612000005 \
    '"ring_group" in k and r["answered_by"] == "111" and subj("ring")[:2] == ["110", "111"]'

echo "-- 6. coda: in pausa con *46 -> nessun operatore -> 112; ripresa; tempo massimo -> 113"
check "110 va in pausa con *46" ca_code 110 '*46'
check "UAS di 112 in ascolto" sipp_relay tel start ua-112 -sf /sipp/uas.xml -p 5083 -m 1
check "UAS di 110 in ascolto (in pausa non deve ricevere INVITE)" sipp_relay tel start ua-110 -sf /sipp/uas.xml -p 5081 -m 1
check "il provider chiama la coda: nessun operatore disponibile" sipp_relay prov run 60 \
    -sf /sipp/call-noauth.xml -s 0612000006 -d 4000 -m 1 "$pbx"
check "112 ha risposto (on_no_agents)" sipp_relay tel wait ua-112 15
invites_110=$(sipp_count tel ua-110 'INVITE sip:')
check "110 in pausa non ha ricevuto INVITE (ricevuti: ${invites_110:-?})" test "$invites_110" = "0"
check "UAS di 110 fermato" sipp_relay tel stop ua-110
check "registro: coda senza operatori -> 112" ca_cdr 0612000006 \
    'subj("queue_enter") == ["610"] and r["answered_by"] == "112"'
check "110 riprende con *46" ca_code 110 '*46'
check "110 squilla senza rispondere (anche due giri)" sipp_relay tel start ua-110 -sf /sipp/uas-ring.xml -p 5081 -m 3
check "UAS di 113 in ascolto" sipp_relay tel start ua-113 -sf /sipp/uas.xml -p 5084 -m 1
check "il provider chiama la coda: tempo massimo 10 s" sipp_relay prov run 60 -sf /sipp/call-noauth.xml \
    -s 0612000007 -d 15000 -m 1 "$pbx"
check "113 ha risposto (on_timeout)" sipp_relay tel wait ua-113 15
sipp_relay tel stop ua-110 >/dev/null || true
check "registro: tempo massimo -> 113" ca_cdr 0612000007 \
    'subj("queue_enter") == ["610"] and r["answered_by"] == "113" and s("queue_leave")[0]["outcome"] == "tempo massimo" and s("queue_leave")[0]["detail"] == "interno 113"'

echo "-- 7. follow-me: 113 non risponde, risponde il passo esterno con la conferma «1» (DTMF RFC 2833 vero)"
ui_status=$(api_json fm-113 PUT "/$tenant_slug/extensions/113/follow-me" "$acme_cookie" \
    '{"initial_ring_s":5,"steps":[{"destination":{"kind":"external","number":"0222334455"},"ring_s":20}],"confirm_external":true}')
check "PUT follow-me di 113 -> 200 (stato $ui_status: $(head -c 200 /root/ui-fm-113.body))" test "$ui_status" = "200"
ui_status=$(api fm-113-on PUT "/$tenant_slug/extensions/113/follow-me/active" "$acme_cookie" 'active=true')
check "PUT follow-me/active -> 200 (stato $ui_status)" test "$ui_status" = "200"
fm_time=$(date +%s)
check "rotta DID 0612000008 -> interno 113" ca_did difm 0612000008 extension 113
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$fm_time"
sleep 2
ca_mark
check "113 squilla senza rispondere" sipp_relay tel start ua-113 -sf /sipp/uas-ring.xml -p 5084 -m 1
check "il cellulare (provider) risponde e preme 1" sipp_relay prov start ua-fm -sf /sipp/uas-confirm.xml -p 5060 -m 1
check "il provider chiama 113 e resta in linea" sipp_relay prov run 60 -sf /sipp/call-noauth.xml \
    -s 0612000008 -p 5090 -d 16000 -m 1 "$pbx"
check "il passo esterno ha ricevuto il BYE" sipp_relay prov wait ua-fm 20
check "113 ha ricevuto il CANCEL" sipp_relay tel wait ua-113 20
check "log: Asterisk ha riconosciuto il tasto 1 della conferma" ca_log_has "User entered '1'"
check "il passo esterno è uscito col numero 39222334455" \
    test "$(sipp_count prov ua-fm 'INVITE sip:39222334455@')" -gt 0
check "registro: follow-me, risposta sul passo esterno confermato" ca_cdr 0612000008 \
    '"follow_me" in k and r["outcome"] == "Risposta" and r["answered_by"] == "113"'

echo "-- 8. identità su un trunk con registrazione (send_pai, trust_id_outbound, send_connected_line predefinito): accepts_foreign_cli = false"
check "registrar del trunk regpai in ascolto su $SIPP_ALT_IP:5070" \
    sipp_relay alt start reg-pai -sf /sipp/registrar-only.xml -p 5070 -m 1
pai_time=$(date +%s)
ui_status=$(api trunk-regpai POST "/$tenant_slug/trunks" "$acme_cookie" \
    "name=regpai&display_name=Con+registrazione&host=$SIPP_ALT_IP&port=5070&auth_mode=registration&username=u9&password=s9")
check "POST /trunks regpai (registrazione) -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api rotta-regpai POST "/$tenant_slug/outbound-routes" "$acme_cookie" \
    'name=regpai&priority=5&pattern=_88XXXX&strip=0&trunk=regpai')
check "POST /outbound-routes regpai _88XXXX -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api_json fm-113-pai PUT "/$tenant_slug/extensions/113/follow-me" "$acme_cookie" \
    '{"initial_ring_s":5,"steps":[{"destination":{"kind":"external","number":"881234"},"ring_s":20}],"confirm_external":true}')
check "follow-me di 113 verso 881234 (trunk regpai) -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$pai_time"
check "Asterisk si registra sul trunk regpai" sipp_relay alt wait reg-pai 40
test_endpoint_option() {
    [ "$(ca_endpoint_option "$1")" = "$2" ]
}
ca_regpai_endpoint() {
    awk 'BEGIN { RS = ""; ORS = "\n\n" } /^\[acme-regpai\]/ && /type = endpoint/' /etc/yggdrasil/asterisk/pjsip.conf
}
for line in 'send_pai = yes' 'trust_id_outbound = yes' 'send_connected_line = no'; do
    check "pjsip.conf: l'endpoint del trunk regpai ha $line" grep -qx "$line" <(ca_regpai_endpoint)
done
ca_endpoint_option() {
    ast_cli "pjsip show endpoint $tenant_slug-regpai" 2>/dev/null | grep -E "^ *$1 *:" | awk '{print $NF}'
}
check "Asterisk ha caricato send_connected_line = no sull'endpoint" \
    wait_for 15 test_endpoint_option send_connected_line no
sleep 2
ca_mark
check "113 squilla senza rispondere" sipp_relay tel start ua-113 -sf /sipp/uas-ring.xml -p 5084 -m 1
check "il numero esterno risponde sul trunk regpai e preme 1" \
    sipp_relay alt start ua-pai -sf /sipp/uas-confirm.xml -p 5070 -m 1
check "il provider (0699887766) chiama 113 e resta in linea" sipp_relay prov run 60 -sf /sipp/call-noauth.xml \
    -s 0612000008 -p 5090 -d 16000 -m 1 "$pbx"
check "il passo esterno ha ricevuto il BYE" sipp_relay alt wait ua-pai 20
check "113 ha ricevuto il CANCEL" sipp_relay tel wait ua-113 20
check "log: conferma con 1 sul trunk con registrazione" ca_log_has "User entered '1'"
pai_lines=$(sipp_count alt ua-pai 'P-Asserted-Identity')
echo "   righe P-Asserted-Identity viste dal trunk: ${pai_lines:-?}"
check "il PAI dell'INVITE è il numero dell'interno 113" \
    test "$(sipp_count alt ua-pai 'P-Asserted-Identity: <sip:113@')" -gt 0
foreign=$(sipp_count alt ua-pai '0699887766')
check "nessun messaggio ricevuto dal trunk porta il numero del chiamante (righe: ${foreign:-?})" \
    test "$foreign" = "0"
echo "-- 8b. stessa uscita senza conferma: dopo la risposta il numero del chiamante resta fuori"
pai_time=$(date +%s)
ui_status=$(api_json fm-113-pai2 PUT "/$tenant_slug/extensions/113/follow-me" "$acme_cookie" \
    '{"initial_ring_s":5,"steps":[{"destination":{"kind":"external","number":"881234"},"ring_s":20}],"confirm_external":false}')
check "follow-me di 113 senza conferma -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$pai_time"
sleep 2
check "113 squilla senza rispondere" sipp_relay tel start ua-113 -sf /sipp/uas-ring.xml -p 5084 -m 1
check "il numero esterno risponde sul trunk regpai" sipp_relay alt start ua-pai2 -sf /sipp/uas-confirm.xml -p 5070 -m 1
check "il provider (0699887766) chiama 113" sipp_relay prov run 60 -sf /sipp/call-noauth.xml \
    -s 0612000008 -p 5090 -d 14000 -m 1 "$pbx"
check "il passo esterno ha ricevuto il BYE" sipp_relay alt wait ua-pai2 20
check "113 ha ricevuto il CANCEL" sipp_relay tel wait ua-113 20
foreign=$(sipp_count alt ua-pai2 '0699887766')
check "senza conferma: nessun messaggio ricevuto dal trunk porta il numero del chiamante (righe: ${foreign:-?})" \
    test "$foreign" = "0"

echo "-- 8c. membro esterno di un ring group sullo stesso trunk: identità della rotta; prova di controllo con il consenso"
rg_pai_time=$(date +%s)
ui_status=$(api rotta-regcid POST "/$tenant_slug/outbound-routes" "$acme_cookie" \
    'name=regcid&priority=6&pattern=_89XXXX&strip=0&trunk=regpai&caller_id=0612000099')
check "POST /outbound-routes regcid _89XXXX con CallerID -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api classe-solo-reg POST "/$tenant_slug/classes-of-service" "$acme_cookie" \
    'name=solo_reg&description=Solo+regcid&allowed_routes=regcid')
check "POST /classes-of-service solo_reg -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api_json rg-fuoripai POST "/$tenant_slug/ring-groups" "$acme_cookie" \
    '{"name":"fuoripai","strategy":"all","members":[{"external":"891234"}],"ring_s":10,"no_answer":{"kind":"hangup","number":""},"external_class":"solo_reg"}')
check "POST /ring-groups fuoripai (membro esterno 891234) -> 201 (stato $ui_status: $(head -c 200 /root/ui-rg-fuoripai.body))" \
    test "$ui_status" = "201"
check "rotta DID 0612000011 -> ring group fuoripai" ca_did direg 0612000011 ring_group fuoripai
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$rg_pai_time"
sleep 2
check "il membro esterno risponde sul trunk regpai" sipp_relay alt start ua-rg -sf /sipp/uas-confirm.xml -p 5070 -m 1
check "il provider (0699887766) chiama il ring group" sipp_relay prov run 60 -sf /sipp/call-noauth.xml \
    -s 0612000011 -p 5090 -d 7000 -m 1 "$pbx"
check "il membro esterno ha ricevuto il BYE" sipp_relay alt wait ua-rg 20
check "ring group: il PAI è il CallerID della rotta" \
    test "$(sipp_count alt ua-rg 'P-Asserted-Identity: <sip:0612000099@')" -gt 0
foreign=$(sipp_count alt ua-rg '0699887766')
check "ring group: nessun messaggio ricevuto dal trunk porta il numero del chiamante (righe: ${foreign:-?})" \
    test "$foreign" = "0"
# Controllo: con il consenso il numero del chiamante deve uscire e il
# conteggio deve vederlo, altrimenti gli 0 qui sopra non proverebbero nulla.
consent_time=$(date +%s)
ui_status=$(api consenso-si PUT "/$tenant_slug/trunks/regpai/foreign-cli" "$acme_cookie" 'accepts_foreign_cli=true')
check "PUT /trunks/regpai/foreign-cli true -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$consent_time"
check "con il consenso send_connected_line torna al predefinito (yes)" \
    wait_for 15 test_endpoint_option send_connected_line yes
check "il membro esterno risponde (controllo con il consenso)" sipp_relay alt start ua-rg2 -sf /sipp/uas-confirm.xml -p 5070 -m 1
check "il provider chiama il ring group (controllo)" sipp_relay prov run 60 -sf /sipp/call-noauth.xml \
    -s 0612000011 -p 5090 -d 7000 -m 1 "$pbx"
check "il membro esterno ha ricevuto il BYE (controllo)" sipp_relay alt wait ua-rg2 20
foreign=$(sipp_count alt ua-rg2 '0699887766')
check "controllo: con il consenso il numero del chiamante arriva al trunk (righe: ${foreign:-?})" test "${foreign:-0}" -gt 0
consent_time=$(date +%s)
ui_status=$(api consenso-no PUT "/$tenant_slug/trunks/regpai/foreign-cli" "$acme_cookie" 'accepts_foreign_cli=false')
check "PUT /trunks/regpai/foreign-cli false -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$consent_time"
check "senza consenso send_connected_line è di nuovo no" \
    wait_for 15 test_endpoint_option send_connected_line no

echo "-- 9. uscita esterna verso un numero che la classe non permette: chiusa, nessun INVITE al trunk"
class_time=$(date +%s)
ui_status=$(api classe-solo-it POST "/$tenant_slug/classes-of-service" "$acme_cookie" \
    'name=solo_it&description=Solo+nazionali&allowed_routes=nazionali')
check "POST /classes-of-service solo_it -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api_json rg-fuori POST "/$tenant_slug/ring-groups" "$acme_cookie" \
    '{"name":"fuori","strategy":"all","members":[{"external":"3331234567"}],"ring_s":5,"no_answer":{"kind":"hangup","number":""},"external_class":"solo_it"}')
check "POST /ring-groups fuori (membro 3331234567, classe solo_it) -> 201 (stato $ui_status: $(head -c 200 /root/ui-rg-fuori.body))" \
    test "$ui_status" = "201"
check "rotta DID 0612000010 -> ring group fuori" ca_did dibad 0612000010 ring_group fuori
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$class_time"
sleep 2
check "UAS del provider in ascolto (non deve ricevere INVITE)" sipp_relay prov start ua-no -sf /sipp/uas.xml -p 5060 -m 1
check "il provider chiama il ring group: la chiamata è chiusa senza risposta" sipp_relay prov run 40 \
    -sf /sipp/call-noauth-closed.xml -s 0612000010 -p 5090 -m 1 "$pbx"
sleep 2
invites_ext=$(sipp_count prov ua-no 'INVITE sip:')
check "nessun INVITE verso il trunk per il numero non permesso (ricevuti: ${invites_ext:-?})" test "$invites_ext" = "0"
check "UAS del provider fermato" sipp_relay prov stop ua-no
check "registro: uscita rifiutata dalla classe" ca_cdr 0612000010 \
    '"ring_group" in k and r["answered_by"] is None and r["outcome"] == "Non risposta" and s("external_refused")[0]["detail"] == "solo_it"'

echo "-- 10. *21 e stato del follow-me in AstDB"
ca_astdb() {
    ast_cli "database get $1 $2" 2>/dev/null | sed -n 's/^Value: //p'
}
ca_astdb_is() {
    [ "$(ca_astdb "$1" "$2")" = "$3" ]
}
check "prima di *21: follow-me di 113 attivo in AstDB" ca_astdb_is "ygg/$tenant_slug/followme" 113 1
check "*21 da 113" ca_code 113 '*21'
check "dopo *21: 0 in AstDB" ca_astdb_is "ygg/$tenant_slug/followme" 113 0
check "*21 da 113 (di nuovo)" ca_code 113 '*21'
check "di nuovo *21: 1 in AstDB" ca_astdb_is "ygg/$tenant_slug/followme" 113 1

echo "-- 11. Custom: aggiornato da *11/*12 e da ygg-astdb"
ca_devstate() {
    ast_cli 'devstate list' 2>/dev/null | grep -F "Custom:yggat-$tenant_slug-$1'" | sed -n "s/.*State: '\([A-Z_]*\)'.*/\1/p"
}
ca_devstate_is() {
    [ "$(ca_devstate "$1")" = "$2" ]
}
desk_pin_ca=58203164
check "interno 114 (postazione) creato e registrato" ca_phone 114 5085
ui_status=$(api opz-114 PUT "/$tenant_slug/extensions/114/options" "$acme_cookie" 'hot_desk=true')
check "114 postazione condivisa -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api pin-111 PUT "/$tenant_slug/extensions/111/pin" "$acme_cookie" "pin=$desk_pin_ca")
check "PIN di 111 -> 200 (stato $ui_status)" test "$ui_status" = "200"
desk_time=$(date +%s)
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$desk_time"
sleep 3
check "*11 da 114 con utente 111 e PIN" sipp_relay tel run 40 -sf /sipp/call-desk-login.xml -s '*11' \
    -key caller "$ca_user_114" -au "$ca_user_114" -ap "$ca_pass_114" -key user 111 -key pin "$desk_pin_ca" -m 1 "$pbx"
check "dopo *11: Custom di 111 = NOT_INUSE (stato: $(ca_devstate 111))" wait_for 5 ca_devstate_is 111 NOT_INUSE
check "*12 da 114" ca_code 114 '*12'
check "dopo *12: Custom di 111 = UNAVAILABLE" wait_for 5 ca_devstate_is 111 UNAVAILABLE
ui_status=$(api desk-in PUT "/$tenant_slug/hot-desks/114" "$acme_cookie" 'user=111')
check "PUT /hot-desks/114 (via ygg-astdb) -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "dopo ygg-astdb put: Custom di 111 = NOT_INUSE" wait_for 5 ca_devstate_is 111 NOT_INUSE
ui_status=$(api desk-out DELETE "/$tenant_slug/hot-desks/114" "$acme_cookie")
check "DELETE /hot-desks/114 (via ygg-astdb) -> 200 o 204 (stato $ui_status)" test "$ui_status" = "200" -o "$ui_status" = "204"
check "dopo ygg-astdb del: Custom di 111 = UNAVAILABLE" wait_for 5 ca_devstate_is 111 UNAVAILABLE

echo "-- 12. riavvio di Asterisk: operatori entrati e pausa conservati"
ca_reg() {
    local user="ca_user_$1" pass="ca_pass_$1"
    sipp_relay tel run 30 -sf /sipp/register.xml -s "${!user}" -au "${!user}" -ap "${!pass}" \
        -key contact_port "$2" -p "$2" -m 1 "$pbx"
}
ca_queue_has() {
    ast_cli "queue show $tenant_slug-$1" 2>/dev/null | grep -qF -- "$2"
}
ca_live_paused() {
    [ "$(api coda-live GET "/$tenant_slug/queues/$1/live" "$acme_cookie")" = "200" ] &&
        [ "$(json_get /root/ui-coda-live.body '[a["paused"] for a in d["agents"] if a["extension"] == "'"$2"'"][0]')" = "$3" ]
}
queue_time=$(date +%s)
ui_status=$(api coda-611 POST "/$tenant_slug/queues" "$acme_cookie" 'number=611&display_name=Fissa&strategy=ring_all&members=111')
check "POST /queues 611 con 111 fisso -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$queue_time"
check "coda 611 caricata con 111" wait_for 20 ca_queue_has 611 '111'
check "111 (fisso) va in pausa con *46" ca_code 111 '*46'
check "pausa di 111 in AstDB" ca_astdb_is "ygg/$tenant_slug/qpause/611" 111 1
restart_old=$(asterisk_pid)
tui_input ca-ferma "$platform_login" '{"Call":{"id":1,"op":{"op":"asterisk_stop"}}}'
check "Asterisk fermato dalla TUI" test "$(tui_raw ca-ferma "$tui_bin" tui --raw)" = "0"
check "nessun processo Asterisk entro 35 s" wait_for 35 no_asterisk_process
tui_input ca-avvia "$platform_login" '{"Call":{"id":1,"op":{"op":"asterisk_start"}}}'
check "Asterisk riavviato dalla TUI" test "$(tui_raw ca-avvia "$tui_bin" tui --raw)" = "0"
check "nuovo Asterisk in esecuzione" wait_for 120 new_asterisk_running "$restart_old"
check "ARI risponde dopo il riavvio" wait_for 60 ari_info_is_200
# Il canale di log aggiunto dalla CLI non sopravvive al riavvio.
ast_cli "logger add channel $ca_log notice,warning,error,verbose(3)" >/dev/null || true
check "la coda 610 è caricata dopo il riavvio" wait_for 30 ca_queue_has 610 'strategy'
check "110 è ancora operatore della coda 610 dopo il riavvio" wait_for 30 ca_queue_has 610 "Local/110@tenant-$tenant_slug-sys_agent"
check "la lettura della coda 611 riporta 111 in pausa" wait_for 40 ca_live_paused 611 111 True
check "la pausa è tornata anche in app_queue (queue show)" ca_queue_has 611 '(paused'
for pair in 110:5081 111:5082 112:5083 113:5084 114:5085; do
    check "telefono ${pair%:*} registrato di nuovo" ca_reg "${pair%:*}" "${pair#*:}"
done
check "UAS di 110 in ascolto" sipp_relay tel start ua-110 -sf /sipp/uas.xml -p 5081 -m 1
check "dopo il riavvio la chiamata in coda arriva a 110" sipp_relay prov run 60 -sf /sipp/call-noauth.xml \
    -s 0612000006 -p 5090 -d 4000 -m 1 "$pbx"
check "110 ha risposto" sipp_relay tel wait ua-110 15
check "registro: coda 610 dopo il riavvio, risponde 110" ca_cdr 0612000006 'r["answered_by"] == "110"'
check "111 riprende con *46" ca_code 111 '*46'
check "ripresa di 111 in AstDB" ca_astdb_is "ygg/$tenant_slug/qpause/611" 111 0

echo "-- 13. *77 da un endpoint PJSIP vero: rifiuto senza permesso, salvataggio con 1 e con 9"
ca_sound_field() {
    api suono-letto GET "/$tenant_slug/sounds/benvenuto" "$acme_cookie" >/dev/null
    json_get /root/ui-suono-letto.body "d[\"$1\"]"
}
ca_sound_sum() {
    sha256sum "/var/lib/yggdrasil/asterisk/sounds/$tenant_slug/benvenuto.wav" | cut -d' ' -f1
}
rec_time=$(date +%s)
ui_status=$(api opz-110 PUT "/$tenant_slug/extensions/110/options" "$acme_cookie" \
    'class_of_service=&max_devices=1&hot_desk=false&can_record_sounds=true')
check "PUT /extensions/110/options can_record_sounds=true -> 200 (stato $ui_status)" test "$ui_status" = "200"
api int-110 GET "/$tenant_slug/extensions/110" "$acme_cookie" >/dev/null
check "GET /extensions/110: può registrare audio" \
    test "$(json_get /root/ui-int-110.body 'd["can_record_sounds"]')" = "True"
ui_status=$(api suono-codice PUT "/$tenant_slug/sounds/benvenuto" "$acme_cookie" 'description=Prova&phone_code=42')
check "PUT /sounds/benvenuto phone_code=42 -> 200 (stato $ui_status: $(head -c 160 /root/ui-suono-codice.body))" test "$ui_status" = "200"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$rec_time"
sleep 2
check "extensions.conf: *77 solo per 110" grep -qxF "[tenant-$tenant_slug-sys_rec]" /etc/yggdrasil/asterisk/extensions.conf
sum_before=$(ca_sound_sum)
check "111 (senza permesso) compone *7742: rifiutato" ca_code 111 '*7742'
check "dopo il rifiuto l'audio non è cambiato" test "$(ca_sound_sum)" = "$sum_before"
check "origine dopo il rifiuto: uploaded" test "$(ca_sound_field origin)" = "uploaded"
ca_mark
check "110 registra con *7742 e salva con 1" sipp_relay tel run 60 -sf /sipp/call-record.xml -s '*7742' \
    -key caller "$ca_user_110" -au "$ca_user_110" -ap "$ca_pass_110" -key choice 1 -d 500 -m 1 "$pbx"
check "log: conferma «messaggio salvato» riprodotta" wait_for 5 ca_log_has "vm-msgsaved"
check "origine dopo il salvataggio con 1: recorded" wait_for 10 test "$(ca_sound_field origin)" = "recorded"
check "con 1 il file audio è cambiato" test "$(ca_sound_sum)" != "$sum_before"
saved_one=$(ca_sound_field updated_at_ms)
check "durata registrata fra 5 e 12 s ($(ca_sound_field duration_ms) ms)" \
    test "$(json_get /root/ui-suono-letto.body '5000 <= d["duration_ms"] <= 12000')" = "True"
ca_mark
check "110 registra di nuovo e salva con 9 (R11)" sipp_relay tel run 60 -sf /sipp/call-record.xml -s '*7742' \
    -key caller "$ca_user_110" -au "$ca_user_110" -ap "$ca_pass_110" -key choice 9 -d 900 -m 1 "$pbx"
# Lo stesso pcap dà gli stessi byte: prova del salvataggio è l'aggiornamento
# della voce, insieme al messaggio di conferma di questa chiamata.
ca_saved_again() { [ "$(ca_sound_field updated_at_ms)" -gt "$saved_one" ]; }
check "con 9 l'audio è stato salvato di nuovo (updated_at_ms aumenta)" wait_for 10 ca_saved_again
check "log: «messaggio salvato» anche dopo il tasto 9" ca_log_has "vm-msgsaved"
check "nessuna registrazione temporanea rimasta" \
    test -z "$(find /var/lib/yggdrasil/asterisk -name 'ygg-rec-*' -print -quit)"

echo "-- 14. allineamento completo (sync_tenant): AstDB decide, la copia segue, le chiavi mancanti tornano"
ca_fm_copy() {
    api fm-letto GET "/$tenant_slug/extensions/113/follow-me" "$acme_cookie" >/dev/null
    [ "$(json_get /root/ui-fm-letto.body 'd["active_copy"]')" = "$1" ]
}
check "prima: copia del follow-me attiva" ca_fm_copy True
ast_cli "database put ygg/$tenant_slug/followme 113 0" >/dev/null
check "AstDB a 0: la copia in MongoDB segue entro 40 s" wait_for 40 ca_fm_copy False
ui_status=$(api fm-on-2 PUT "/$tenant_slug/extensions/113/follow-me/active" "$acme_cookie" 'active=true')
check "follow-me riattivato -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "copia di nuovo attiva" wait_for 10 ca_fm_copy True
ast_cli "database del ygg/$tenant_slug/followme 113" >/dev/null
check "chiave cancellata e copia attiva: la chiave torna a 1 entro 40 s" \
    wait_for 40 ca_astdb_is "ygg/$tenant_slug/followme" 113 1
ast_cli "queue remove member Local/110@tenant-$tenant_slug-sys_agent/n from $tenant_slug-610" >/dev/null
ast_cli "database del ygg/$tenant_slug/qpause/610 110" >/dev/null
check "operatore sparito da Asterisk e da AstDB: la copia lo rimette in coda entro 40 s" \
    wait_for 40 ca_queue_has 610 "Local/110@tenant-$tenant_slug-sys_agent"

echo "-- 15. limite di salti: un canale arrivato a 20 salti entra nell'IVR e viene chiuso col passaggio"
ca_mark
hop_status=$(ari_curl -o /root/ca-hop.json -w '%{http_code}' -X POST -H 'Content-Type: application/json' \
    --data '{"variables":{"YGG_HOPS":"20"}}' \
    "$ari_url/channels?endpoint=Local/answer@ygg-astdb&context=tenant-$tenant_slug-ivr_menu&extension=s&priority=1" || true)
check "originate verso l'IVR con YGG_HOPS=20 -> 200 (stato $hop_status)" test "$hop_status" = "200"
check "log: passaggio hop_limit e chiusura" wait_for 10 ca_log_has 'kind: hop_limit,element: ivr,name: menu'
check "log: il benvenuto non è stato riprodotto oltre il limite" ca_log_lacks "benvenuto"
check "nessun canale rimasto entro 15 s" wait_for 15 ari_channels_are_zero

echo "-- 16. TUI: importazione da /srv/yggdrasil-import/<tenant>/ e salvataggi veri nel canale"
ca_tenant_login='{"Login":{"tenant":"acme","username":"mrossi","password":"password123"}}'
# ca_tui <nome> <JSON dell'operazione>: una chiamata nel canale come mrossi;
# stampa Ok oppure il testo dell'errore.
ca_tui() {
    tui_input "$1" "$ca_tenant_login" "{\"Call\":{\"id\":1,\"op\":$2}}"
    [ "$(tui_raw "$1" "$tui_bin" tui --raw)" = "0" ] || { echo "canale non riuscito"; return 0; }
    tui_reply "$1" 1 '"Ok" if "Ok" in r else json.dumps(r["Err"], ensure_ascii=False)'
}
# ca_op <op> <chiave=valore…>: JSON dell'operazione; il valore di payload è
# esso stesso un JSON, passato come stringa.
ca_op() {
    python3 -c '
import json, sys
op = {"op": sys.argv[1]}
for item in sys.argv[2:]:
    key, value = item.split("=", 1)
    op[key] = True if value == "true" else value
print(json.dumps(op))' "$@"
}
import_dir=/srv/yggdrasil-import/$tenant_slug
check "cartella base di importazione root:yggdrasil 750" owner_mode_is /srv/yggdrasil-import "root:yggdrasil 750"
check "un tenant nuovo non ha ancora la sua cartella" test ! -e "$import_dir"
reply=$(ca_tui imp-assente "$(ca_op sound_upload_path name=avviso file=benvenuto.wav)")
echo "   prima della cartella: $reply"
check "senza cartella: errore uniforme «File non disponibile»" grep -qF 'File non disponibile' <<<"$reply"
install -d -o root -g yggdrasil -m 0750 "$import_dir"
install -o root -g yggdrasil -m 0640 /root/benvenuto.wav "$import_dir/nuovo.wav"
ln -s /etc/passwd "$import_dir/collegamento.wav"
reply=$(ca_tui imp-link "$(ca_op sound_upload_path name=avviso file=collegamento.wav)")
check "un collegamento simbolico è rifiutato con lo stesso errore" grep -qF 'File non disponibile' <<<"$reply"
reply=$(ca_tui imp-fuori "$(ca_op sound_upload_path name=avviso file=../nuovo.wav)")
check "un nome con percorso è rifiutato con lo stesso errore" grep -qF 'File non disponibile' <<<"$reply"
reply=$(ca_tui imp-ok "$(ca_op sound_upload_path name=avviso file=nuovo.wav)")
check "importazione di nuovo.wav dalla cartella del tenant: Ok ($reply)" test "$reply" = "Ok"
api suono-imp GET "/$tenant_slug/sounds/avviso" "$acme_cookie" >/dev/null
check "dopo l'importazione avviso dura 2000 ms" test "$(json_get /root/ui-suono-imp.body 'd["duration_ms"]')" = "2000"
rm -f "$import_dir/collegamento.wav"

payload='{"name":"tui","number":"","strategy":"ordered","members":[{"external":false,"number":"110"},{"external":false,"number":"111"}],"ring_s":7,"no_answer":{"kind":"hangup","number":""},"cid_prefix":"","confirm_external":false,"external_class":""}'
reply=$(ca_tui rg-save "$(ca_op ring_group_save creating=true "payload=$payload")")
check "ring_group_save nel canale: Ok ($reply)" test "$reply" = "Ok"
ui_status=$(api rg-tui GET "/$tenant_slug/ring-groups/tui" "$acme_cookie")
check "il ring group salvato dalla TUI esiste, ordered, 7 s (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-rg-tui.body 'd["strategy"]') $(json_get /root/ui-rg-tui.body 'd["ring_s"]')" = "200 ordered 7"
payload='{"moh_sounds":[],"moh_random":false,"join_sound":"","announce_every_s":0,"announce_position":false,"announce_holdtime":false,"periodic_sound":"","max_wait_s":"30","on_timeout":{"kind":"extension","number":"112"},"max_len":"","on_full":null,"on_no_agents":{"kind":"extension","number":"112"},"agent_ring_s":9,"retry_s":2,"wrapup_s":0,"dynamic_agents":["110"]}'
reply=$(ca_tui q-save "$(ca_op queue_app_save number=611 "payload=$payload")")
check "queue_app_save nel canale: Ok ($reply)" test "$reply" = "Ok"
# La GET della REST dà solo i dati base: le impostazioni si leggono nella
# configurazione generata, che è ciò che Asterisk esegue.
ca_queue_conf() {
    sed -n "/^\[$tenant_slug-611\]/,/^\[/p" /etc/yggdrasil/asterisk/queues.conf
}
ca_queue_saved() {
    ca_queue_conf | grep -qx 'timeout = 9' && ca_queue_conf | grep -qx 'retry = 2' && ca_queue_conf | grep -q '111'
}
check "la coda 611 salvata dalla TUI: squillo 9 s, retry 2 s, 111 ancora fisso in queues.conf" wait_for 15 ca_queue_saved
payload='{"initial_ring_s":8,"steps":[{"destination":{"kind":"external","number":"0222334455"},"ring_s":12}],"confirm_external":true}'
reply=$(ca_tui fm-save "$(ca_op follow_me_save number=112 "payload=$payload")")
check "follow_me_save nel canale: Ok ($reply)" test "$reply" = "Ok"
ui_status=$(api fm-tui GET "/$tenant_slug/extensions/112/follow-me" "$acme_cookie")
check "il follow-me salvato dalla TUI ha squillo iniziale 8 s (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fm-tui.body 'd["initial_ring_s"]')" = "200 8"
reply=$(ca_tui ag-pausa "$(ca_op queue_agent_action number=610 extension=110 action=pause)")
check "queue_agent_action pause nel canale: Ok ($reply)" test "$reply" = "Ok"
check "110 in pausa in AstDB" wait_for 5 ca_astdb_is "ygg/$tenant_slug/qpause/610" 110 1
reply=$(ca_tui ag-ripresa "$(ca_op queue_agent_action number=610 extension=110 action=resume)")
check "queue_agent_action resume nel canale: Ok ($reply)" test "$reply" = "Ok"
check "110 ripreso in AstDB" wait_for 5 ca_astdb_is "ygg/$tenant_slug/qpause/610" 110 0
reply=$(ca_tui ag-esce "$(ca_op queue_agent_action number=610 extension=110 action=logout)")
check "queue_agent_action logout nel canale: Ok ($reply)" test "$reply" = "Ok"
ca_queue_lacks_110() { ! ca_queue_has 610 "Local/110@tenant-$tenant_slug-sys_agent"; }
check "110 uscito dalla coda" wait_for 5 ca_queue_lacks_110
reply=$(ca_tui ag-entra "$(ca_op queue_agent_action number=610 extension=110 action=login)")
check "queue_agent_action login nel canale: Ok ($reply)" test "$reply" = "Ok"
check "110 di nuovo in coda" wait_for 5 ca_queue_has 610 "Local/110@tenant-$tenant_slug-sys_agent"

echo "-- 17. pulizia"
cleanup_apps_time=$(date +%s)
for x in dimenu dimenu2 dimenu3 dimenu4 dirg diq diq2 difm dibad direg; do
    ui_status=$(api x-rotta DELETE "/$tenant_slug/inbound-routes/$x" "$acme_cookie")
    check "DELETE rotta $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
for path in ivrs/menu ring-groups/vendite ring-groups/fuori ring-groups/fuoripai ring-groups/tui; do
    ui_status=$(api x-app DELETE "/$tenant_slug/$path" "$acme_cookie")
    check "DELETE $path (stato $ui_status)" test "$ui_status" = "204"
done
for path in classes-of-service/solo_reg outbound-routes/regcid outbound-routes/regpai trunks/regpai queues/610 queues/611 classes-of-service/solo_it sounds/benvenuto sounds/avviso; do
    ui_status=$(api x-app DELETE "/$tenant_slug/$path" "$acme_cookie")
    check "DELETE $path (stato $ui_status: $(head -c 120 /root/ui-x-app.body))" test "$ui_status" = "204" -o "$ui_status" = "200"
done
for x in 112 113; do
    ui_status=$(api x-fm DELETE "/$tenant_slug/extensions/$x/follow-me" "$acme_cookie")
    check "DELETE follow-me di $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
for x in 110 111 112 113 114; do
    ui_status=$(api x-int DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
rm -rf "$import_dir"
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$cleanup_apps_time"
check "nessun canale rimasto in Asterisk" wait_for 10 ari_channels_are_zero
ast_cli "logger remove channel $ca_log" >/dev/null || true
rm -f "$ca_log"
# Il riavvio di questa sezione cambia il PID di riferimento della sezione 17.
pid_before=$(asterisk_pid)

else
    skip_section 16i
fi
if want 16j; then
echo "== 16j. servizi di chiamata con SIPp: parcheggio, paging, filtro segretaria, guasti di ARI, trunk, isolamento"
# Dati nuovi (REST): interni 120-126 (telefoni sulle porte 5081-5087), lotti
# «auto» (750, slot 751-752, 120 s) e «rapido» (760, slot 761-762, 30 s), con
# il ritorno a chi ha parcheggiato e la riserva 125; gruppi di paging «tutti»
# (780: 121, 122, 123; 20 s) e «solo» (781: 124; 10 s); filtro segretaria su
# 126 (segretaria 125, 5 s, passano il numero del provider e l'interno 121);
# un DID per interno chiamato dal provider. I telefoni sono SIPp, tranne
# quello del trasferimento assistito (attended.py: due dialoghi e Replaces).
# La risposta automatica del paging si prova sulle intestazioni ricevute
# dagli UAS, non su telefoni veri. Riusa gli aiuti della sezione 16i (ca_*),
# con un canale di log verboso suo.
ca_log=/var/log/yggdrasil/asterisk-16j.log
ast_cli "logger add channel $ca_log notice,warning,error,verbose(3)" >/dev/null || true
check "canale di log verboso $ca_log attivo" wait_for 5 test -f "$ca_log"
ca_mark
for pair in 120:5081 121:5082 122:5083 123:5084 124:5085 125:5086 126:5087; do
    check "interno ${pair%:*} creato e registrato dalla porta ${pair#*:}" ca_phone "${pair%:*}" "${pair#*:}"
done

# sv_live <lotto> <espressione Python su s (slot -> voce)>: vista dal vivo
# del lotto di acme.
sv_live() {
    [ "$(api sv-live GET "/$tenant_slug/parking-lots/$1/live" "$acme_cookie")" = "200" ] &&
        [ "$(json_get /root/ui-sv-live.body "(lambda s: $2)({x['slot']: x for x in d['slots']})")" = "True" ]
}
sv_live_show() {
    api sv-live GET "/$tenant_slug/parking-lots/$1/live" "$acme_cookie" >/dev/null
    head -c 400 /root/ui-sv-live.body
}
# sv_devstate <device>: stato di un device Custom di Asterisk.
sv_devstate() {
    ast_cli 'devstate list' 2>/dev/null | grep -F "'$1'" | sed -n "s/.*State: '\([A-Z_]*\)'.*/\1/p"
}
sv_devstate_is() {
    [ "$(sv_devstate "$1")" = "$2" ]
}
# sv_hint_is <slot> <stato>: lo stato dell'hint dello slot (core show hint).
sv_hint_is() {
    ast_cli "core show hint $1" 2>/dev/null | grep -F "Custom:ygg-$tenant_slug-park-$1" | grep -q "State:$2"
}
# sv_parked_channel <lotto>: id del canale fermo in Stasis nel context del
# lotto (la chiamata parcheggiata alla cieca).
sv_parked_channel() {
    ari_curl "$ari_url/channels" | python3 -c '
import json, sys
for c in json.load(sys.stdin):
    dp = c.get("dialplan") or {}
    if dp.get("context") == sys.argv[1] and dp.get("app_name") == "Stasis":
        print(c["id"])
        break' "tenant-$tenant_slug-park_$1"
}
# sv_var <canale> <variabile>: valore della variabile (o funzione) via ARI.
sv_var() {
    ari_curl -G --data-urlencode "variable=$2" "$ari_url/channels/$1/variable" |
        python3 -c 'import json, sys; print(json.load(sys.stdin).get("value", ""))' 2>/dev/null || true
}
# sv_bridges <prefisso> <canali>: un solo bridge con quel prefisso, con quel
# numero di canali.
sv_bridges() {
    [ "$(ari_curl "$ari_url/bridges" | python3 -c '
import json, sys
found = [b for b in json.load(sys.stdin) if b["id"].startswith(sys.argv[1])]
print(len(found) == 1 and len(found[0]["channels"]) == int(sys.argv[2]))' "$1" "$2" 2>/dev/null)" = "True" ]
}
sv_no_bridge() {
    [ "$(ari_curl "$ari_url/bridges" | python3 -c '
import json, sys
print(not [b for b in json.load(sys.stdin) if b["id"].startswith(sys.argv[1])])' "$1" 2>/dev/null)" = "True" ]
}
# sv_call <interno> <scenario> <numero> [argomenti di sipp…]: chiamata
# autenticata dell'interno in primo piano.
sv_call() {
    local user="ca_user_$1" pass="ca_pass_$1" scenario="$2" number="$3"
    shift 3
    sipp_relay tel run 60 -sf "/sipp/$scenario" -s "$number" \
        -key caller "${!user}" -au "${!user}" -ap "${!pass}" -m 1 "$@" "$pbx"
}
# sv_call_bg <nome> <interno> <scenario> <numero> [argomenti…]: la stessa in
# background (poi sipp_relay tel wait <nome>).
sv_call_bg() {
    local name="$1" user="ca_user_$2" pass="ca_pass_$2" scenario="$3" number="$4"
    shift 4
    sipp_relay tel start "$name" -sf "/sipp/$scenario" -s "$number" \
        -key caller "${!user}" -au "${!user}" -ap "${!pass}" -m 1 "$@" "$pbx"
}
# sv_uas <nome> <scenario> <porta> [argomenti…]: telefono in ascolto.
sv_uas() {
    local name="$1" scenario="$2" port="$3"
    shift 3
    sipp_relay tel start "$name" -sf "/sipp/$scenario" -p "$port" -m 1 "$@"
}
# sv_provider <nome> <DID> <porta> <millisecondi>: il provider chiama il DID
# e chiude dopo la durata, in background.
sv_provider() {
    sipp_relay prov start "$1" -sf /sipp/call-noauth.xml -s "$2" -p "$3" -d "$4" -m 1 "$pbx"
}
# sv_reconciled: righe «servizi di chiamata riconciliati» nel log del servizio.
sv_reconciled() {
    grep -c 'servizi di chiamata riconciliati' /var/log/yggdrasil/yggdrasil.log || true
}
sv_reconciled_above() {
    [ "$(sv_reconciled)" -gt "$1" ]
}
sv_last_reconcile_has() {
    local text
    for text in "$@"; do
        grep 'servizi di chiamata riconciliati' /var/log/yggdrasil/yggdrasil.log | tail -n 1 | grep -qF -- "$text" || return 1
    done
}
# sv_cdr <passaggio> <espressione Python su r>: come ca_cdr, ma il record
# più recente con quel passaggio (il numero di un gruppo di paging o di uno
# slot è mostrato censurato, come un numero esterno); con caller:<numero>,
# il più recente di quel chiamante.
cat >/root/sv-cdr.py <<'PYEOF'
import json, sys

rows = json.load(open(sys.argv[1]))["rows"]
kind, expr = sys.argv[2], sys.argv[3]
if kind.startswith("caller:"):
    found = [r for r in rows if r["caller"]["number"] == kind[7:]]
else:
    found = [r for r in rows if any(x["kind"] == kind for x in r["steps"])]
if not found:
    print("   nessun record con il passaggio", kind)
    sys.exit(1)
r = found[0]
k = [x["kind"] for x in r["steps"]]
def s(kind):
    return [x for x in r["steps"] if x["kind"] == kind]
def subj(kind):
    return [x["subject"] for x in s(kind)]
if not eval(expr):
    print("   record:", r["direction"], r["outcome"], r["answered_by"],
          [(x["kind"], x["subject"], x.get("outcome"), x.get("detail")) for x in r["steps"]])
    sys.exit(1)
PYEOF
sv_cdr_once() {
    [ "$(cdr_fetch cdr-sv "$acme_cookie")" = "200" ] && python3 /root/sv-cdr.py /root/ui-cdr-sv.body "$1" "$2" >/dev/null
}
sv_cdr() {
    wait_for 15 sv_cdr_once "$1" "$2" || true
    python3 /root/sv-cdr.py /root/ui-cdr-sv.body "$1" "$2"
}
# sv_cut_ari <PID>: chiude (shutdown) le connessioni TCP del processo verso
# ARI (porta 8088), WebSocket delle applicazioni compresi, come una rete che
# cade: un duplicato del descrittore preso con pidfd_getfd, poi shutdown.
# Il processo non lo sa finché non legge. Stampa quante ne ha chiuse.
cat >/root/sv-cut-ari.py <<'PYEOF'
import ctypes, os, socket, sys

pid = int(sys.argv[1])
inodes = set()
for table in ("/proc/net/tcp", "/proc/net/tcp6"):
    try:
        lines = open(table).read().splitlines()[1:]
    except OSError:
        continue
    for line in lines:
        fields = line.split()
        remote, state, inode = fields[2], fields[3], fields[9]
        if state == "01" and int(remote.rsplit(":", 1)[1], 16) == 8088:
            inodes.add(inode)
libc = ctypes.CDLL(None, use_errno=True)
pidfd = os.pidfd_open(pid)
closed = 0
for fd in os.listdir(f"/proc/{pid}/fd"):
    try:
        link = os.readlink(f"/proc/{pid}/fd/{fd}")
    except OSError:
        continue
    if not (link.startswith("socket:[") and link[8:-1] in inodes):
        continue
    copy = libc.syscall(438, pidfd, int(fd), 0)
    if copy < 0:
        continue
    sock = socket.socket(fileno=copy)
    try:
        sock.shutdown(socket.SHUT_RDWR)
        closed += 1
    except OSError:
        pass
    sock.close()
print(closed)
PYEOF
sv_cut_ari() {
    python3 /root/sv-cut-ari.py "$1"
}

echo "-- 1. dati: lotti, gruppi di paging, filtro segretaria, DID"
sv_time=$(date +%s)
ui_status=$(api_json lotto-auto POST "/$tenant_slug/parking-lots" "$acme_cookie" \
    '{"name":"auto","number":"750","first_slot":751,"slot_count":2,"fallback":{"kind":"extension","number":"125"}}')
check "POST /parking-lots auto (750, slot 751-752) -> 201 (stato $ui_status: $(head -c 200 /root/ui-lotto-auto.body))" test "$ui_status" = "201"
ui_status=$(api_json lotto-rapido POST "/$tenant_slug/parking-lots" "$acme_cookie" \
    '{"name":"rapido","number":"760","first_slot":761,"slot_count":2,"timeout_s":30,"fallback":{"kind":"extension","number":"125"}}')
check "POST /parking-lots rapido (760, slot 761-762, 30 s) -> 201 (stato $ui_status: $(head -c 200 /root/ui-lotto-rapido.body))" test "$ui_status" = "201"
ui_status=$(api_json pg-tutti POST "/$tenant_slug/page-groups" "$acme_cookie" \
    '{"name":"tutti","number":"780","members":["121","122","123"],"max_seconds":20}')
check "POST /page-groups tutti (780: 121, 122, 123; 20 s) -> 201 (stato $ui_status: $(head -c 200 /root/ui-pg-tutti.body))" test "$ui_status" = "201"
ui_status=$(api_json pg-solo POST "/$tenant_slug/page-groups" "$acme_cookie" \
    '{"name":"solo","number":"781","members":["124"],"max_seconds":10}')
check "POST /page-groups solo (781: 124; 10 s) -> 201 (stato $ui_status: $(head -c 200 /root/ui-pg-solo.body))" test "$ui_status" = "201"
ui_status=$(api_json sf-126 PUT "/$tenant_slug/extensions/126/secretary-filter" "$acme_cookie" \
    '{"secretaries":["125"],"ring_seconds":5,"pass_numbers":["0699887766"],"pass_extensions":["121"]}')
check "PUT filtro segretaria di 126 -> 200 (stato $ui_status: $(head -c 200 /root/ui-sf-126.body))" test "$ui_status" = "200"
ui_status=$(api sf-126-on PUT "/$tenant_slug/extensions/126/secretary-filter/active" "$acme_cookie" 'active=true')
check "PUT filtro segretaria di 126 attivo -> 200 (stato $ui_status)" test "$ui_status" = "200"
for x in 121 122 123 124 126; do
    check "rotta DID 06120000$((x - 100)) -> interno $x" ca_did "sv$x" "06120000$((x - 100))" extension "$x"
done
check "ultimo reload riuscito dopo le modifiche, entro 30 s" wait_for 30 reload_ok_since "$sv_time"
sleep 2
check "extensions.conf: hint dello slot 751 sul device Custom" \
    grep -qxF "exten => 751,hint,Custom:ygg-$tenant_slug-park-751" /etc/yggdrasil/asterisk/extensions.conf
check "Asterisk ha caricato l'hint dello slot 751" wait_for 10 sv_hint_is 751 Idle
check "filtro di 126 attivo in AstDB" ca_astdb_is "ygg/$tenant_slug/secretary" 126 1

echo "-- 2. parcheggio con trasferimento cieco al lotto, BLF, ripresa da un altro interno"
ca_mark
check "121 risponde e trasferisce alla cieca a 750" sv_uas ua-121 uas-refer.xml 5082 -s 750
check "il provider chiama 121 (DID 0612000021) e resta in linea 25 s" sv_provider pv-1 0612000021 5090 25000
check "121 ha trasferito (SIPp di 121: codice 0)" sipp_relay tel wait ua-121 20
check "vista dal vivo: 751 parcheggiato da 121 (YGG_PARKER da CUT(BLINDTRANSFER))" \
    wait_for 10 sv_live auto 'list(s) == [751] and s[751]["state"] == "parked" and s[751]["parked_by"] == "121" and s[751]["remaining_s"] <= 120'
echo "   vista: $(sv_live_show auto)"
check "BLF: Custom:ygg-$tenant_slug-park-751 INUSE (DEVICE_STATE scritto via ARI)" \
    wait_for 5 sv_devstate_is "Custom:ygg-$tenant_slug-park-751" INUSE
check "BLF: l'hint di 751 è InUse" wait_for 5 sv_hint_is 751 InUse
parked_id=$(sv_parked_channel auto)
limit=$(sv_var "$parked_id" 'TIMEOUT(absolute)')
check "TIMEOUT(absolute) del canale parcheggiato in Stasis fra 400 e 421 s (letto: ${limit:-nessuno})" \
    python3 -c 'import sys; sys.exit(0 if 400 <= float(sys.argv[1]) <= 421 else 1)' "${limit:-0}"
check "122 compone 751 e riprende" sv_call_bg rt-122 122 call-closed-by-pbx.xml 751
check "vista dal vivo: 751 collegato" wait_for 10 sv_live auto 's[751]["state"] == "connected"'
check "bridge della conversazione ripresa (ygg-park-) con due canali" wait_for 5 sv_bridges ygg-park- 2
limit=$(sv_var "$parked_id" 'TIMEOUT(absolute)')
check "dopo la ripresa TIMEOUT(absolute) è azzerato (letto: ${limit:-nessuno})" \
    python3 -c 'import sys; sys.exit(0 if float(sys.argv[1] or 0) == 0 else 1)' "${limit:-0}"
check "il provider chiude dopo 25 s (SIPp: codice 0)" sipp_relay prov wait pv-1 40
check "122 ha ricevuto il BYE" sipp_relay tel wait rt-122 15
check "slot libero: vista vuota" wait_for 10 sv_live auto 'not s'
check "BLF: 751 di nuovo NOT_INUSE" wait_for 5 sv_devstate_is "Custom:ygg-$tenant_slug-park-751" NOT_INUSE
check "bridge della ripresa distrutto" wait_for 5 sv_no_bridge ygg-park-
check "registro: parcheggiata su 751 (ChannelVarset di YGG_PARK_STEP), ripresa da 122" ca_cdr 0612000021 \
    'subj("parked") == ["751"] and s("parked")[0].get("name") == "auto" and subj("retrieved") == ["751"] and s("retrieved")[0].get("from") == "122"'

echo "-- 3. lotto pieno: la terza chiamata va alla riserva; seconda ripresa dello stesso slot e slot vuoto"
check "121 trasferisce a 750" sv_uas ua-121 uas-refer.xml 5082 -s 750
check "122 trasferisce a 750" sv_uas ua-122 uas-refer.xml 5083 -s 750
check "123 trasferisce a 750" sv_uas ua-123 uas-refer.xml 5084 -s 750
check "125 (riserva del lotto) risponde" sv_uas ua-125 uas.xml 5086
check "il provider chiama 121 (30 s)" sv_provider pv-1 0612000021 5090 30000
check "121 ha trasferito" sipp_relay tel wait ua-121 20
check "751 occupato" wait_for 10 sv_live auto 'list(s) == [751]'
check "il provider chiama 122 (30 s)" sv_provider pv-2 0612000022 5091 30000
check "122 ha trasferito" sipp_relay tel wait ua-122 20
check "752 occupato: lotto pieno" wait_for 10 sv_live auto 'list(s) == [751, 752] and s[752]["parked_by"] == "122"'
check "il provider chiama 123 (6 s)" sv_provider pv-3 0612000023 5092 6000
check "123 ha trasferito" sipp_relay tel wait ua-123 20
check "lotto pieno: la chiamata arriva a 125, la riserva" sipp_relay tel wait ua-125 20
check "il provider della terza chiamata chiude" sipp_relay prov wait pv-3 15
check "registro: lotto pieno -> risponde 125" ca_cdr 0612000023 'subj("ring") == ["123", "125"] and "parked" not in k'
check "lo slot 751 e il 752 restano occupati" sv_live auto 'list(s) == [751, 752]'
ca_mark
check "120 riprende 751" sv_call_bg rt-120 120 call-closed-by-pbx.xml 751
check "751 collegato" wait_for 10 sv_live auto 's[751]["state"] == "connected"'
check "124 compone 751 subito dopo: messaggio e chiusura (vince la prima ripresa)" \
    sv_call 124 call-closed-by-pbx.xml 751
check "log: messaggio dello slot vuoto (pbx-invalidpark)" ca_log_has 'pbx-invalidpark'
check "751 è ancora collegato a 120" sv_live auto 's[751]["state"] == "connected"'
check "i provider chiudono" sipp_relay prov wait pv-1 40
check "il secondo provider chiude" sipp_relay prov wait pv-2 15
check "120 ha ricevuto il BYE" sipp_relay tel wait rt-120 15
check "lotto vuoto" wait_for 10 sv_live auto 'not s'
check "registro: 751 ripreso da 120" ca_cdr 0612000021 's("retrieved")[0].get("from") == "120"'
ca_mark
check "120 compone lo slot vuoto 752: messaggio e chiusura" sv_call 120 call-closed-by-pbx.xml 752
check "log: messaggio dello slot vuoto" ca_log_has 'pbx-invalidpark'

echo "-- 4. chiamata diretta al lotto (consultazione) abbandonata: lo slot torna libero"
ca_mark
check "120 chiama 750 e riaggancia dopo 5 s" sv_call_bg cs-120 120 call-auth.xml 750 -d 5000
check "vista dal vivo: 751 prenotato da 120, senza chiamante" \
    wait_for 5 sv_live auto 'list(s) == [751] and s[751]["state"] == "reserved" and s[751]["parked_by"] == "120" and s[751]["caller"] is None'
check "BLF: 751 INUSE durante la consultazione" wait_for 5 sv_devstate_is "Custom:ygg-$tenant_slug-park-751" INUSE
check "log: annuncio del numero dello slot" wait_for 5 ca_log_has 'digits/7'
check "120 ha riagganciato" sipp_relay tel wait cs-120 20
check "consultazione abbandonata: lotto vuoto" wait_for 10 sv_live auto 'not s'
check "BLF: 751 di nuovo NOT_INUSE" wait_for 5 sv_devstate_is "Custom:ygg-$tenant_slug-park-751" NOT_INUSE

echo "-- 5. trasferimento assistito al lotto (telefono attended.py): parcheggio sullo slot annunciato, ripresa"
check "telefono di 121 (attended.py) in ascolto sulla porta 5082" sipp_relay tel pystart at-121 attended.py \
    --pbx "$pbx" "--user=$ca_user_121" "--password=$ca_pass_121" --port 5082 --target 750 --consult 3
check "il provider chiama 121 (25 s)" sv_provider pv-1 0612000021 5090 25000
check "121: consultazione, REFER con Replaces, NOTIFY finale 200 (codice 0)" sipp_relay tel wait at-121 40
check "vista dal vivo: 751 parcheggiato da 121 con il chiamante" \
    wait_for 10 sv_live auto 'list(s) == [751] and s[751]["state"] == "parked" and s[751]["parked_by"] == "121" and s[751]["caller"] is not None'
check "122 riprende 751" sv_call_bg rt-122 122 call-closed-by-pbx.xml 751
check "751 collegato" wait_for 10 sv_live auto 's[751]["state"] == "connected"'
check "il provider chiude" sipp_relay prov wait pv-1 40
check "122 ha ricevuto il BYE" sipp_relay tel wait rt-122 15
check "lotto vuoto" wait_for 10 sv_live auto 'not s'
check "registro: assistito -> parcheggiata su 751, ripresa da 122" ca_cdr 0612000021 \
    'subj("parked") == ["751"] and s("retrieved")[0].get("from") == "122"'

echo "-- 6. timeout del parcheggio con ritorno a chi ha parcheggiato"
check "123 trasferisce a 760" sv_uas ua-123 uas-refer.xml 5084 -s 760
check "il provider chiama 123 (45 s)" sv_provider pv-3 0612000023 5092 45000
check "123 ha trasferito" sipp_relay tel wait ua-123 20
check "vista di rapido: 761 parcheggiato da 123, scade entro 30 s" \
    wait_for 10 sv_live rapido 'list(s) == [761] and s[761]["parked_by"] == "123" and s[761]["remaining_s"] <= 30'
check "123 di nuovo in ascolto per il ritorno" sv_uas ua-123 uas.xml 5084
check "allo scadere la chiamata torna a 123, che risponde; il provider chiude" sipp_relay prov wait pv-3 60
check "123 ha ricevuto il BYE" sipp_relay tel wait ua-123 15
check "rapido vuoto" wait_for 5 sv_live rapido 'not s'
check "registro: parcheggiata su 761, timeout, risposta di 123" ca_cdr 0612000023 \
    'subj("parked") == ["761"] and "park_timeout" in k and r["answered_by"] == "123"'

echo "-- 7. connessione ARI interrotta con una conversazione ripresa e due chiamate parcheggiate"
check "121 trasferisce a 750" sv_uas ua-121 uas-refer.xml 5082 -s 750
check "il provider chiama 121 (45 s)" sv_provider pv-1 0612000021 5090 45000
check "121 ha trasferito" sipp_relay tel wait ua-121 20
check "751 parcheggiato" wait_for 10 sv_live auto 'list(s) == [751]'
check "122 riprende 751" sv_call_bg rt-122 122 call-closed-by-pbx.xml 751
check "751 collegato" wait_for 10 sv_live auto 's[751]["state"] == "connected"'
check "123 trasferisce a 760" sv_uas ua-123 uas-refer.xml 5084 -s 760
check "il provider chiama 123 (50 s)" sv_provider pv-3 0612000023 5092 50000
check "123 ha trasferito" sipp_relay tel wait ua-123 20
check "124 trasferisce a 760" sv_uas ua-124 uas-refer.xml 5085 -s 760
check "il provider chiama 124 (60 s)" sv_provider pv-4 0612000024 5093 60000
check "124 ha trasferito" sipp_relay tel wait ua-124 20
check "761 e 762 parcheggiati" wait_for 10 sv_live rapido 'list(s) == [761, 762]'
reconciled_before=$(sv_reconciled)
cut=$(sv_cut_ari "$(svc_pid)")
check "connessioni di yggdrasil verso ARI chiuse (chiuse: ${cut:-0})" test "${cut:-0}" -ge 1
check "yggdrasil si riconnette e riconcilia entro 30 s" wait_for 30 sv_reconciled_above "$reconciled_before"
echo "   $(grep 'servizi di chiamata riconciliati' /var/log/yggdrasil/yggdrasil.log | tail -n 1)"
check "riconciliazione: due parcheggi ripresi, una conversazione lasciata intatta" \
    sv_last_reconcile_has 'resumed: 2' 'connected: 1'
check "la conversazione ripresa è intatta: bridge con due canali" sv_bridges ygg-park- 2
check "751 ancora collegato, 761 e 762 ancora parcheggiati" \
    sv_live auto 's[751]["state"] == "connected"'
check "761 e 762 ancora parcheggiati dopo la riconnessione" sv_live rapido 'list(s) == [761, 762]'
check "120 riprende 761 dopo la riconnessione" sv_call_bg rt-120 120 call-closed-by-pbx.xml 761
check "761 collegato" wait_for 10 sv_live rapido 's[761]["state"] == "connected"'
check "124 in ascolto per il ritorno di 762" sv_uas ua-124 uas.xml 5085
check "il primo provider chiude: la conversazione ripresa prima della caduta è durata fino alla fine" \
    sipp_relay prov wait pv-1 40
check "122 ha ricevuto il BYE" sipp_relay tel wait rt-122 15
check "il provider di 761 chiude" sipp_relay prov wait pv-3 30
check "120 ha ricevuto il BYE" sipp_relay tel wait rt-120 15
check "il timeout di 762 scatta ancora: torna a 124, che risponde; il provider chiude" sipp_relay prov wait pv-4 40
check "124 ha ricevuto il BYE" sipp_relay tel wait ua-124 15
check "lotti vuoti" wait_for 10 sv_live rapido 'not s'
check "registro: 762 scaduto dopo la caduta, risposta di 124" ca_cdr 0612000024 \
    'subj("parked") == ["762"] and "park_timeout" in k and r["answered_by"] == "124"'
check "registro: 761 ripreso da 120 dopo la caduta" ca_cdr 0612000023 's("retrieved")[0].get("from") == "120"'

echo "-- 8. rigenerazione della configurazione con una chiamata parcheggiata e un paging in corso"
check "121 trasferisce a 750" sv_uas ua-121 uas-refer.xml 5082 -s 750
check "il provider chiama 121 (45 s)" sv_provider pv-1 0612000021 5090 45000
check "121 ha trasferito" sipp_relay tel wait ua-121 20
check "751 parcheggiato" wait_for 10 sv_live auto 'list(s) == [751]'
for pair in 121:5082 122:5083 123:5084; do
    check "UAS di ${pair%:*} in ascolto (membro del paging)" sv_uas "pm-${pair%:*}" uas.xml "${pair#*:}"
done
page_start=$SECONDS
check "120 chiama il gruppo tutti (780)" sv_call_bg pg-120 120 call-closed-by-pbx.xml 780
check "paging in corso: bridge ygg-page- con chi chiama e tre telefoni" wait_for 10 sv_bridges ygg-page- 4
regen_time=$(date +%s)
ui_status=$(api interno-127 POST "/$tenant_slug/extensions" "$acme_cookie" 'number=127&display_name=Prova+127')
check "POST /extensions 127 durante parcheggio e paging -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$regen_time"
check "dopo il reload il paging è ancora in corso con tutti i telefoni" sv_bridges ygg-page- 4
check "dopo il reload 751 è ancora parcheggiato" sv_live auto 'list(s) == [751] and s[751]["state"] == "parked"'
check "il paging finisce alla durata massima (20 s): BYE a chi chiama" sipp_relay tel wait pg-120 30
page_elapsed=$((SECONDS - page_start))
check "durata del paging fra 18 e 28 s ($page_elapsed s)" test "$page_elapsed" -ge 18 -a "$page_elapsed" -le 28
for x in 121 122 123; do
    check "il telefono $x ha ricevuto il BYE alla fine" sipp_relay tel wait "pm-$x" 10
done
check "122 riprende 751 dopo il reload" sv_call_bg rt-122 122 call-closed-by-pbx.xml 751
check "751 collegato" wait_for 10 sv_live auto 's[751]["state"] == "connected"'
check "il provider chiude" sipp_relay prov wait pv-1 40
check "122 ha ricevuto il BYE" sipp_relay tel wait rt-122 15
check "registro: paging del gruppo tutti, risposto, senza squilli dei telefoni chiamati" sv_cdr paging \
    'subj("paging") == ["tutti"] and r["outcome"] == "Risposta" and r["caller"]["number"] == "120" and "ring" not in k'
check "registro: 751 ripreso da 122 dopo il reload" ca_cdr 0612000021 's("retrieved")[0].get("from") == "122"'

echo "-- 9. paging one_way: intestazioni della risposta automatica, membro occupato saltato, durata massima"
check "125 risponde a 123" sv_uas ua-125 uas.xml 5086
check "123 è occupato: chiama 125 per 30 s" sv_call_bg bz-123 123 call-auth.xml 125 -d 30000
sleep 3
for pair in 121:5082 122:5083 123:5084; do
    check "UAS di ${pair%:*} in ascolto" sv_uas "pm-${pair%:*}" uas.xml "${pair#*:}"
done
page_start=$SECONDS
check "120 chiama il gruppo tutti: chiuso dal PBX alla durata massima" sv_call 120 call-closed-by-pbx.xml 780
page_elapsed=$((SECONDS - page_start))
check "durata del paging fra 18 e 28 s ($page_elapsed s)" test "$page_elapsed" -ge 18 -a "$page_elapsed" -le 28
for x in 121 122; do
    check "il telefono $x ha risposto e ricevuto il BYE" sipp_relay tel wait "pm-$x" 10
    check "INVITE a $x con Call-Info: answer-after=0 (PJSIP_HEADER)" \
        test "$(sipp_count tel "pm-$x" 'Call-Info: answer-after=0')" -gt 0
    check "INVITE a $x con Alert-Info: auto answer" \
        test "$(sipp_count tel "pm-$x" 'Alert-Info: auto answer')" -gt 0
done
invites_123=$(sipp_count tel pm-123 'INVITE sip:')
check "123 occupato saltato: nessun INVITE (ricevuti: ${invites_123:-?})" test "$invites_123" = "0"
check "UAS di 123 fermato" sipp_relay tel stop pm-123
check "la chiamata di 123 finisce" sipp_relay tel wait bz-123 30
check "125 ha ricevuto il BYE" sipp_relay tel wait ua-125 10
check "registro: paging del gruppo tutti, 123 non squilla" sv_cdr paging \
    'subj("paging") == ["tutti"] and r["outcome"] == "Risposta" and "ring" not in k'

echo "-- 10. paging: il telefono rifiuta (ChannelDestroyed subito) o non risponde mai"
check "124 rifiuta con 503" sv_uas ua-124 uas-congested.xml 5085
page_start=$SECONDS
check "120 chiama il gruppo solo" sv_call_bg pr-120 120 call-auth-refused.xml 781
check "chiamata chiusa" sipp_relay tel wait pr-120 15
page_elapsed=$((SECONDS - page_start))
check "nessun telefono raggiungibile: tono di occupato (486) entro 6 s ($page_elapsed s)" \
    test "$(sipp_count tel pr-120 'SIP/2.0 486')" -gt 0 -a "$page_elapsed" -le 6
check "124 ha ricevuto l'ACK del 503" sipp_relay tel wait ua-124 5
check "124 squilla senza rispondere" sv_uas ua-124 uas-ring.xml 5085
page_start=$SECONDS
check "120 chiama il gruppo solo: chiusa senza risposta" sv_call_bg pr-120 120 call-auth-refused.xml 781
check "chiamata chiusa" sipp_relay tel wait pr-120 25
page_elapsed=$((SECONDS - page_start))
check "chiusa dopo 9-16 s, al tempo massimo dello squillo ($page_elapsed s)" \
    test "$page_elapsed" -ge 9 -a "$page_elapsed" -le 16
check "124 ha ricevuto il CANCEL" sipp_relay tel wait ua-124 10
check "nessun bridge di paging rimasto" wait_for 5 sv_no_bridge ygg-page-

echo "-- 11. paging e connessione ARI interrotta: l'annuncio si chiude per tutti"
for pair in 121:5082 122:5083 123:5084; do
    check "UAS di ${pair%:*} in ascolto" sv_uas "pm-${pair%:*}" uas.xml "${pair#*:}"
done
page_start=$SECONDS
check "120 chiama il gruppo tutti" sv_call_bg pg-120 120 call-closed-by-pbx.xml 780
check "paging in corso" wait_for 10 sv_bridges ygg-page- 4
cut=$(sv_cut_ari "$(svc_pid)")
check "connessioni verso ARI chiuse (chiuse: ${cut:-0})" test "${cut:-0}" -ge 1
check "chi chiama riceve il BYE" sipp_relay tel wait pg-120 15
page_elapsed=$((SECONDS - page_start))
check "paging chiuso prima della durata massima ($page_elapsed s)" test "$page_elapsed" -lt 18
for x in 121 122 123; do
    check "il telefono $x è chiuso (nessun ramo di riserva per i membri)" sipp_relay tel wait "pm-$x" 10
done
check "nessun bridge di paging rimasto" wait_for 10 sv_no_bridge ygg-page-
check "nessun canale rimasto" wait_for 10 ari_channels_are_zero

echo "-- 12. filtro segretaria: la segretaria risponde e passa la chiamata con *48"
check "125 (segretaria) risponde e trasferisce a *48126" sv_uas ua-125 uas-refer.xml 5086 -s '*48126'
check "126 risponde" sv_uas ua-126 uas.xml 5087
check "120 chiama 126 (12 s)" sv_call 120 call-auth.xml 126 -d 12000
check "la segretaria ha trasferito" sipp_relay tel wait ua-125 10
check "126 ha risposto e ricevuto il BYE" sipp_relay tel wait ua-126 10
check "registro: filtrata, squilla la segretaria (non la gamba Local), passata a 126" ca_cdr 126 \
    'subj("screened") == ["126"] and subj("passed_by_secretary") == ["126"] and subj("ring")[-1] == "126" and subj("ring") == ["125", "126"]'

echo "-- 13. filtro: il numero che passa, nessuna risposta della segretaria, *48 da chi non è segretaria"
check "126 risponde" sv_uas ua-126 uas.xml 5087
check "125 in ascolto (non deve ricevere INVITE)" sv_uas ua-125 uas.xml 5086
check "il provider (numero che passa) chiama 126" sipp_relay prov run 40 -sf /sipp/call-noauth.xml \
    -s 0612000026 -p 5090 -d 3000 -m 1 "$pbx"
check "126 ha risposto" sipp_relay tel wait ua-126 10
check "125 non ha ricevuto INVITE" test "$(sipp_count tel ua-125 'INVITE sip:')" = "0"
check "UAS di 125 fermato" sipp_relay tel stop ua-125
check "registro: numero che passa, nessun passaggio filtrata" ca_cdr 0612000026 \
    '"screened" not in k and r["answered_by"] == "126"'
check "125 squilla senza rispondere" sv_uas ua-125 uas-ring.xml 5086
check "126 risponde" sv_uas ua-126 uas.xml 5087
check "120 chiama 126 (12 s): la segretaria non risponde, squilla 126" sv_call 120 call-auth.xml 126 -d 12000
check "125 ha ricevuto il CANCEL dopo lo squillo" sipp_relay tel wait ua-125 10
check "126 ha risposto (uscita ring_target)" sipp_relay tel wait ua-126 10
check "registro: filtrata, risposta di 126 dopo la segretaria" ca_cdr 126 \
    '"screened" in k and "passed_by_secretary" not in k and r["answered_by"] == "126" and subj("ring") == ["125", "126"]'
check "125 risponde" sv_uas ua-125 uas.xml 5086
check "126 in ascolto (non deve ricevere INVITE)" sv_uas ua-126 uas.xml 5087
check "122 (non segretaria) compone *48126: segue il filtro" sv_call 122 call-auth.xml '*48126' -d 3000
check "la chiamata è arrivata alla segretaria 125" sipp_relay tel wait ua-125 10
check "126 non ha ricevuto INVITE" test "$(sipp_count tel ua-126 'INVITE sip:')" = "0"
check "UAS di 126 fermato" sipp_relay tel stop ua-126

echo "-- 14. *47 dal telefono dell'interno filtrato"
check "*47 da 126" ca_code 126 '*47'
check "dopo *47: filtro spento in AstDB" ca_astdb_is "ygg/$tenant_slug/secretary" 126 0
check "126 risponde" sv_uas ua-126 uas.xml 5087
check "125 in ascolto (non deve ricevere INVITE)" sv_uas ua-125 uas.xml 5086
check "120 chiama 126: squilla subito 126" sv_call 120 call-auth.xml 126 -d 3000
check "126 ha risposto" sipp_relay tel wait ua-126 10
check "125 non ha ricevuto INVITE" test "$(sipp_count tel ua-125 'INVITE sip:')" = "0"
check "UAS di 125 fermato" sipp_relay tel stop ua-125
check "*47 da 126 (di nuovo)" ca_code 126 '*47'
check "di nuovo *47: filtro attivo in AstDB" ca_astdb_is "ygg/$tenant_slug/secretary" 126 1
check "*47 da 120 (senza filtro): rifiutato" ca_code 120 '*47'

echo "-- 15. applicazione non connessa: rami di riserva di parcheggio, ripresa, paging e filtro"
main_pid_16j=$(svc_pid)
check "yggdrasil fermato con SIGSTOP (PID ${main_pid_16j:-nessuno})" kill -STOP "$main_pid_16j"
cut=$(sv_cut_ari "$main_pid_16j")
check "connessioni verso ARI chiuse con yggdrasil fermo (chiuse: ${cut:-0})" test "${cut:-0}" -ge 1
sleep 2
ca_mark
check "121 trasferisce a 750" sv_uas ua-121 uas-refer.xml 5082 -s 750
check "125 (riserva del lotto) risponde" sv_uas ua-125 uas.xml 5086
check "il provider chiama 121 (8 s)" sv_provider pv-1 0612000021 5090 8000
check "121 ha trasferito" sipp_relay tel wait ua-121 20
check "parcheggio senza applicazione: risponde la riserva 125" sipp_relay tel wait ua-125 20
check "il provider chiude" sipp_relay prov wait pv-1 15
check "ripresa di 751 senza applicazione" sv_call_bg pr-120 120 call-auth-refused.xml 751
check "chiusa" sipp_relay tel wait pr-120 15
check "ripresa senza applicazione: occupato (486)" test "$(sipp_count tel pr-120 'SIP/2.0 486')" -gt 0
check "paging senza applicazione" sv_call_bg pr-120 120 call-auth-refused.xml 780
check "chiusa" sipp_relay tel wait pr-120 15
check "paging senza applicazione: occupato (486)" test "$(sipp_count tel pr-120 'SIP/2.0 486')" -gt 0
check "125 (segretaria) risponde" sv_uas ua-125 uas.xml 5086
check "126 in ascolto (non deve ricevere INVITE)" sv_uas ua-126 uas.xml 5087
check "120 chiama 126: filtro senza applicazione, squilla la segretaria" sv_call 120 call-auth.xml 126 -d 3000
check "la segretaria ha risposto" sipp_relay tel wait ua-125 10
check "126 non ha ricevuto INVITE" test "$(sipp_count tel ua-126 'INVITE sip:')" = "0"
check "UAS di 126 fermato" sipp_relay tel stop ua-126
check "126 risponde" sv_uas ua-126 uas.xml 5087
check "125 in ascolto (non deve ricevere INVITE)" sv_uas ua-125 uas.xml 5086
check "121 (interno che passa) chiama 126 senza applicazione" sv_call 121 call-auth.xml 126 -d 3000
check "126 ha risposto" sipp_relay tel wait ua-126 10
check "125 non ha ricevuto INVITE" test "$(sipp_count tel ua-125 'INVITE sip:')" = "0"
check "UAS di 125 fermato" sipp_relay tel stop ua-125
check "126 risponde" sv_uas ua-126 uas.xml 5087
check "il provider (numero che passa) chiama 126 senza applicazione" sipp_relay prov run 40 \
    -sf /sipp/call-noauth.xml -s 0612000026 -p 5090 -d 3000 -m 1 "$pbx"
check "126 ha risposto" sipp_relay tel wait ua-126 10
stasis_failed=$(tail -n "+$ca_log_start" "$ca_log" | grep -cF "Stasis app 'yggdrasil-services' doesn't exist" || true)
check "log: le sei chiamate hanno trovato Stasis senza applicazione e sono andate alla riserva (avvisi: ${stasis_failed:-0})" \
    test "${stasis_failed:-0}" -ge 6
reconciled_before=$(sv_reconciled)
check "yggdrasil ripreso con SIGCONT" kill -CONT "$main_pid_16j"
check "yggdrasil si riconnette e riconcilia entro 30 s" wait_for 30 sv_reconciled_above "$reconciled_before"
check "nessun canale rimasto" wait_for 10 ari_channels_are_zero

echo "-- 16. dal trunk: slot, lotto, gruppo e *48 rifiutati"
ca_mark
for number in 751 750 780 '*48126'; do
    check "il provider compone $number: rifiutato" sipp_relay prov run 30 -sf /sipp/call-noauth-closed.xml \
        -s "$number" -p 5090 -m 1 "$pbx"
done
check "log: nessuna chiamata del trunk è entrata in yggdrasil-services" ca_log_lacks 'yggdrasil-services'

echo "-- 17. isolamento fra tenant: lo stesso lotto in beta non vede le chiamate di acme"
ui_status=$(ui_request login-beta-sv -X POST -H 'Content-Type: application/x-www-form-urlencoded' \
    --data 'username=mrossi&password=password123' "$ui_base/beta/login")
check "login nel tenant beta -> 200 (stato $ui_status)" test "$ui_status" = "200"
beta_cookie_sv=$(session_cookie login-beta-sv)
beta_time=$(date +%s)
ui_status=$(api beta-120 POST /beta/extensions "$beta_cookie_sv" 'number=120&display_name=Beta+120')
check "POST /beta/extensions 120 -> 201 (stato $ui_status)" test "$ui_status" = "201"
user_beta_120=$(json_get /root/ui-beta-120.body 'd["sip_username"]')
password_beta_120=$(json_get /root/ui-beta-120.body 'd["sip_password"]')
ui_status=$(api_json beta-lotto POST /beta/parking-lots "$beta_cookie_sv" \
    '{"name":"auto","number":"750","first_slot":751,"slot_count":2,"fallback":{"kind":"extension","number":"120"}}')
check "POST /beta/parking-lots auto (stessi numeri di acme) -> 201 (stato $ui_status: $(head -c 200 /root/ui-beta-lotto.body))" \
    test "$ui_status" = "201"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$beta_time"
check "endpoint beta-120 caricato" wait_for 30 ca_endpoint_loaded "$user_beta_120"
check "REGISTER di beta-120 (porta 5088)" sipp_relay tel run 30 -sf /sipp/register.xml -s "$user_beta_120" \
    -au "$user_beta_120" -ap "$password_beta_120" -key contact_port 5088 -p 5088 -m 1 "$pbx"
check "121 trasferisce a 750" sv_uas ua-121 uas-refer.xml 5082 -s 750
check "il provider chiama 121 (30 s)" sv_provider pv-1 0612000021 5090 30000
check "121 ha trasferito" sipp_relay tel wait ua-121 20
check "acme: 751 parcheggiato" wait_for 10 sv_live auto 'list(s) == [751]'
ca_mark
check "beta-120 compone 751: lo slot di beta è vuoto, messaggio e chiusura" sipp_relay tel run 40 \
    -sf /sipp/call-closed-by-pbx.xml -s 751 -key caller "$user_beta_120" -au "$user_beta_120" \
    -ap "$password_beta_120" -m 1 "$pbx"
check "log: messaggio dello slot vuoto per beta" ca_log_has 'pbx-invalidpark'
check "acme: 751 ancora parcheggiato" sv_live auto 'list(s) == [751] and s[751]["state"] == "parked"'
ui_status=$(api beta-live GET /beta/parking-lots/auto/live "$beta_cookie_sv")
check "beta: vista del lotto auto vuota (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-beta-live.body 'len(d["slots"])')" = "200 0"
check "BLF di beta: 751 non in uso mentre quello di acme lo è" \
    test "$(sv_devstate "Custom:ygg-beta-park-751")" != "INUSE" -a "$(sv_devstate "Custom:ygg-$tenant_slug-park-751")" = "INUSE"
check "beta-120 compone 780 (gruppo di acme): 404" sipp_relay tel run 30 -sf /sipp/call-rejected.xml -s 780 \
    -key caller "$user_beta_120" -au "$user_beta_120" -ap "$password_beta_120" -m 1 "$pbx"
check "122 (acme) riprende 751" sv_call_bg rt-122 122 call-closed-by-pbx.xml 751
check "751 collegato" wait_for 10 sv_live auto 's[751]["state"] == "connected"'
check "il provider chiude" sipp_relay prov wait pv-1 40
check "122 ha ricevuto il BYE" sipp_relay tel wait rt-122 15
check "registro di acme: 751 ripreso da 122" ca_cdr 0612000021 's("retrieved")[0].get("from") == "122"'
sv_beta_cdr_once() {
    local tenant_slug=beta
    [ "$(cdr_fetch cdr-beta "$beta_cookie_sv")" = "200" ] && python3 /root/sv-cdr.py /root/ui-cdr-beta.body caller:120 "$1" >/dev/null
}
sv_beta_cdr() {
    wait_for 15 sv_beta_cdr_once "$1" || true
    python3 /root/sv-cdr.py /root/ui-cdr-beta.body caller:120 "$1"
}
check "registro di beta: la chiamata di beta-120 a 751, senza passaggi di parcheggio di acme" \
    sv_beta_cdr 'r["direction"] == "Interna" and "parked" not in k and "retrieved" not in k'

echo "-- 18. pulizia"
cleanup_sv_time=$(date +%s)
for x in sv121 sv122 sv123 sv124 sv126; do
    ui_status=$(api x-rotta DELETE "/$tenant_slug/inbound-routes/$x" "$acme_cookie")
    check "DELETE rotta $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
for path in page-groups/tutti page-groups/solo extensions/126/secretary-filter parking-lots/auto parking-lots/rapido; do
    ui_status=$(api x-sv DELETE "/$tenant_slug/$path" "$acme_cookie")
    check "DELETE $path (stato $ui_status: $(head -c 120 /root/ui-x-sv.body))" test "$ui_status" = "204" -o "$ui_status" = "200"
done
for x in 120 121 122 123 124 125 126 127; do
    ui_status=$(api x-int DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
ui_status=$(api x-beta DELETE /beta/parking-lots/auto "$beta_cookie_sv")
check "DELETE /beta/parking-lots/auto (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
ui_status=$(api x-beta DELETE /beta/extensions/120 "$beta_cookie_sv")
check "DELETE /beta/extensions/120 (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$cleanup_sv_time"
check "nessun canale rimasto in Asterisk" wait_for 10 ari_channels_are_zero
ast_cli "logger remove channel $ca_log" >/dev/null || true
# sv-cut-ari.py e sv-cdr.py servono ancora alle sezioni 16k e 16l.
rm -f "$ca_log"

else
    skip_section 16j
fi
if want 16k; then
echo "== 16k. voicemail e conferenze con telefoni veri: casella, MWI, email, *97, *98, destinazioni, sale, ARI, trunk, isolamento"
# Dati nuovi (REST): interni 130-135 (telefoni sulle porte 5081-5086),
# caselle 130 (PIN 1234, avviso email con allegato) e 131 (PIN 2345), server
# SMTP del tenant su 127.0.0.1:2525 senza cifratura, sala 850 (PIN 1111,
# moderatore 9999, al massimo 3, attendi il moderatore); in beta l'interno
# 130 (porta 5088) con la sua casella e la sua sala 850. I telefoni sono
# packaging/test/sipp/vmphone.py: restano accesi per tutta la sezione
# (registrazione con la MWI fuori dialogo, RTP continuo, DTMF RFC 4733 a
# tempo) e ricevono i comandi da `run.sh ctl`. Il provider resta SIPp. Il
# server SMTP finto è Python con la sola libreria standard (asyncio) e gira
# in questo container. Riusa gli aiuti delle sezioni 16i e 16j (ca_*, sv_*),
# con un canale di log verboso suo.
ca_log=/var/log/yggdrasil/asterisk-16k.log
ast_cli "logger add channel $ca_log notice,warning,error,verbose(3)" >/dev/null || true
check "canale di log verboso $ca_log attivo" wait_for 5 test -f "$ca_log"
ca_mark
vm_spool=/var/lib/yggdrasil/asterisk/asterisk-var/spool/voicemail
vm_conf=/etc/yggdrasil/asterisk/voicemail.conf
vk_seq=0
# vk_ext <telefono> <interno> [cookie] [tenant]: crea l'interno; utente e
# password SIP restano in /root/ui-vk-int-<telefono>.body.
vk_ext() {
    local name="$1" number="$2" cookie="${3:-$acme_cookie}" tenant="${4:-$tenant_slug}" status
    status=$(api "vk-int-$name" POST "/$tenant/extensions" "$cookie" "number=$number&display_name=Prova+$number")
    [ "$status" = "201" ] || { echo "   POST interno $number -> $status"; return 1; }
}
# vk_start <telefono> <porta>: avvia il telefono dell'interno creato con
# vk_ext e lo registra (Contact sulla porta).
vk_start() {
    local name="$1" port="$2" user password
    user=$(json_get "/root/ui-vk-int-$name.body" 'd["sip_username"]')
    password=$(json_get "/root/ui-vk-int-$name.body" 'd["sip_password"]')
    [ -n "$user" ] && [ -n "$password" ] || return 1
    wait_for 30 ca_endpoint_loaded "$user" || return 1
    sipp_relay tel pystart "$name" vmphone.py --pbx "$pbx" "--user=$user" "--password=$password" \
        --port "$port" --name "$name" || return 1
    vk "$name" reg
}
# vk <telefono> <comando…>: un comando al telefono, ok se il telefono
# risponde «ok» (vedi vmphone.py).
vk() {
    local name="$1"
    shift
    vk_seq=$((vk_seq + 1))
    sipp_relay tel ctl "$name" "$vk_seq" "$@"
}
# vkp <comando…>: un comando al telefono del provider (pv, container prov).
vkp() {
    vk_seq=$((vk_seq + 1))
    sipp_relay prov ctl pv "$vk_seq" "$@"
}
vk_count() {
    sipp_count tel "$1" "$2"
}
# vk_inbox <tenant> <casella> <cartella>: quanti messaggi (file .txt).
vk_msgs() {
    find "$vm_spool/tenant-$1/$2/$3" -maxdepth 1 -name 'msg*.txt' 2>/dev/null | wc -l
}
vk_msgs_are() {
    [ "$(vk_msgs "$1" "$2" "$3")" = "$4" ]
}
# vk_box <casella> <espressione Python su b>: la riga della casella in
# GET /voicemail-boxes di acme.
vk_box() {
    [ "$(api vk-boxes GET "/$tenant_slug/voicemail-boxes" "$acme_cookie")" = "200" ] &&
        [ "$(json_get /root/ui-vk-boxes.body "(lambda b: $2)({x['extension']: x for x in d}['$1'])")" = "True" ]
}
# vk_live <espressione Python su d (vista) e p (partecipanti per numero)>:
# vista dal vivo della sala 850 di acme.
vk_live() {
    [ "$(api vk-live GET "/$tenant_slug/conference-rooms/850/live" "$acme_cookie")" = "200" ] &&
        [ "$(json_get /root/ui-vk-live.body "(lambda p: $1)({x['caller']: x for x in d['participants']})")" = "True" ]
}
# vk_live_wait <secondi> <espressione>: come vk_live, riprovando; se non
# riesce stampa la vista.
vk_live_wait() {
    local seconds="$1"
    shift
    wait_for "$seconds" vk_live "$@" && return 0
    echo "   vista: $(vk_live_show)"
    return 1
}
vk_live_show() {
    api vk-live GET "/$tenant_slug/conference-rooms/850/live" "$acme_cookie" >/dev/null
    head -c 600 /root/ui-vk-live.body
}
# vk_channel <numero>: il canale ARI del partecipante della sala 850.
vk_channel() {
    api vk-live GET "/$tenant_slug/conference-rooms/850/live" "$acme_cookie" >/dev/null
    json_get /root/ui-vk-live.body "[x['channel'] for x in d['participants'] if x['caller'] == '$1'][0]"
}
# vk_conf_pin <file>: il PIN della casella 130 nel voicemail.conf, senza
# stamparlo: «uguale» se è $2.
vk_conf_pin_is() {
    python3 - "$vm_conf" "$1" "$2" <<'PYEOF'
import sys
path, box, wanted = sys.argv[1:4]
section, pins = None, {}
for line in open(path):
    line = line.split(";", 1)[0].strip()
    if line.startswith("[") and line.endswith("]"):
        section = line[1:-1]
    elif section == "tenant-acme" and "=>" in line:
        name, _, rest = line.partition("=>")
        pins[name.strip()] = rest.split(",", 1)[0].strip()
sys.exit(0 if pins.get(box) == wanted else 1)
PYEOF
}
ca_played_prompt() {
    ca_log_has "Playing '$1."
}
# ca_prompts: i prompt riprodotti dopo ca_mark, in ordine (per la diagnosi).
ca_prompts() {
    tail -n "+$ca_log_start" "$ca_log" | sed -n "s/.*Playing '\([^'.]*\)\..*/\1/p" | tr '\n' ' '
}
# vk_prompt <prompt>: il prompt è riprodotto entro 5 s (le riproduzioni ARI
# partono dopo il cambio di stato); se no stampa quelli riprodotti.
vk_prompt() {
    wait_for 5 ca_played_prompt "$1" && return 0
    echo "   prompt: $(ca_prompts)"
    return 1
}
ca_prompt_count() {
    tail -n "+$ca_log_start" "$ca_log" | grep -cF "Playing '$1." || true
}
yg_log_count() {
    grep -cF -- "$1" /var/log/yggdrasil/yggdrasil.log || true
}
yg_log_above() {
    [ "$(yg_log_count "$1")" -gt "$2" ]
}
# Server SMTP finto: ogni email in <cartella>/NNN.eml (busta in testa, righe
# X-Busta-*); con --cert e --key offre STARTTLS con quel certificato.
cat >/root/smtp-finto.py <<'PYEOF'
import argparse, asyncio, os, ssl

parser = argparse.ArgumentParser()
parser.add_argument("--port", type=int, required=True)
parser.add_argument("--out", required=True)
parser.add_argument("--cert")
parser.add_argument("--key")
args = parser.parse_args()
os.makedirs(args.out, exist_ok=True)
tls = None
if args.cert:
    tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    tls.load_cert_chain(args.cert, args.key)
counter = {"n": len([n for n in os.listdir(args.out) if n.endswith(".eml")])}


def log(text):
    with open(os.path.join(args.out, "eventi.log"), "a") as fh:
        fh.write(text + "\n")


async def session(reader, writer):
    async def say(line):
        writer.write((line + "\r\n").encode())
        await writer.drain()

    log("connessione")
    await say("220 smtp-finto ESMTP")
    sender, rcpts, secure = None, [], False
    while True:
        raw = await reader.readline()
        if not raw:
            break
        line = raw.decode(errors="replace").rstrip("\r\n")
        verb = line.split(" ", 1)[0].upper()
        log("comando " + verb)
        if verb in ("EHLO", "HELO"):
            if tls is not None and not secure:
                await say("250-smtp-finto")
                await say("250 STARTTLS")
            else:
                await say("250 smtp-finto")
        elif verb == "STARTTLS" and tls is not None and not secure:
            await say("220 pronto per TLS")
            try:
                await writer.start_tls(tls)
            except Exception as err:  # noqa: BLE001
                log("STARTTLS non riuscito: " + type(err).__name__)
                break
            secure = True
            log("STARTTLS riuscito")
        elif verb == "MAIL":
            sender, rcpts = line[10:].strip(), []
            await say("250 ok")
        elif verb == "RCPT":
            rcpts.append(line[8:].strip())
            await say("250 ok")
        elif verb == "DATA":
            await say("354 avanti")
            body = []
            while True:
                part = await reader.readline()
                if not part or part in (b".\r\n", b".\n"):
                    break
                body.append(part[1:] if part.startswith(b"..") else part)
            counter["n"] += 1
            path = os.path.join(args.out, f"{counter['n']:03d}.eml")
            with open(path + ".tmp", "wb") as fh:
                fh.write(f"X-Busta-Mittente: {sender}\r\n".encode())
                for rcpt in rcpts:
                    fh.write(f"X-Busta-Destinatario: {rcpt}\r\n".encode())
                fh.write(b"".join(body))
            os.rename(path + ".tmp", path)
            log("email ricevuta")
            await say("250 ok: messaggio accettato")
        elif verb == "RSET":
            sender, rcpts = None, []
            await say("250 ok")
        elif verb == "NOOP":
            await say("250 ok")
        elif verb == "QUIT":
            await say("221 arrivederci")
            break
        else:
            await say("502 comando non gestito")
    writer.close()


async def main():
    server = await asyncio.start_server(session, "127.0.0.1", args.port)
    log("in ascolto")
    async with server:
        await server.serve_forever()

asyncio.run(main())
PYEOF
# vk_mail_check <file .eml>: avviso della casella 130 a mario@example.test,
# con l'audio WAV allegato.
cat >/root/vk-mail.py <<'PYEOF'
import email, sys
from email import policy

raw = open(sys.argv[1], "rb").read()
msg = email.message_from_bytes(raw, policy=policy.default)
problems = []
if "<mario@example.test>" not in msg.get_all("X-Busta-Destinatario", []):
    problems.append("destinatario della busta")
if "pbx@example.test" not in str(msg["From"]):
    problems.append("mittente")
if "casella 130" not in str(msg["Subject"]):
    problems.append("oggetto")
body = msg.get_body(preferencelist=("plain",))
text = body.get_content() if body else ""
if "casella 130" not in text or "Chiamante:" not in text:
    problems.append("corpo")
audio = [p for p in msg.iter_attachments() if p.get_content_type() == "audio/wav"]
if len(audio) != 1:
    problems.append(f"allegati audio/wav: {len(audio)}")
else:
    data = audio[0].get_payload(decode=True) or b""
    if not (data.startswith(b"RIFF") and len(data) > 8000):
        problems.append(f"allegato non WAV o troppo corto ({len(data)} byte)")
    if audio[0].get_content_disposition() != "attachment":
        problems.append("disposizione dell'allegato")
if problems:
    print("   email:", ", ".join(problems))
    sys.exit(1)
PYEOF
smtp_dir=/root/smtp-16k
rm -rf "$smtp_dir" "$smtp_dir-tls"
smtp_pid=""
smtp_tls_pid=""
vk_eml_count() {
    find "$1" -maxdepth 1 -name '*.eml' 2>/dev/null | wc -l
}
vk_eml_count_is() {
    [ "$(vk_eml_count "$1")" = "$2" ]
}
vk_smtp_test() {
    [ "$(api vk-smtp-test POST "/$tenant_slug/settings/smtp/test" "$acme_cookie" '')" = "200" ] &&
        [ "$(json_get /root/ui-vk-smtp-test.body "$1")" = "True" ]
}

echo "-- 1. dati: interni, caselle, server SMTP; voicemail.conf, MWI e Asterisk non root"
vk_time=$(date +%s)
for x in 130 131 132 133 134 135; do
    check "interno $x creato" vk_ext "ph$x" "$x"
done
ui_status=$(api_json vk-box-130 PUT "/$tenant_slug/extensions/130/voicemail" "$acme_cookie" \
    '{"enabled":true,"pin":{"set":"1234"},"email":"mario@example.test","attach":true}')
check "PUT casella 130 (PIN, email con allegato) -> 200 (stato $ui_status: $(head -c 200 /root/ui-vk-box-130.body))" \
    test "$ui_status" = "200"
check "la risposta della casella 130 non riporta il PIN (pin_set: true)" \
    test "$(json_get /root/ui-vk-box-130.body 'd["pin_set"] and "1234" not in open("/root/ui-vk-box-130.body").read()')" = "True"
ui_status=$(api_json vk-box-131 PUT "/$tenant_slug/extensions/131/voicemail" "$acme_cookie" \
    '{"enabled":true,"pin":{"set":"2345"}}')
check "PUT casella 131 -> 200 (stato $ui_status: $(head -c 200 /root/ui-vk-box-131.body))" test "$ui_status" = "200"
ui_status=$(api_json vk-smtp PUT "/$tenant_slug/settings/smtp" "$acme_cookie" \
    '{"host":"127.0.0.1","port":2525,"security":"none","from":"pbx@example.test"}')
check "PUT /settings/smtp (127.0.0.1:2525, senza cifratura) -> 200 (stato $ui_status: $(head -c 200 /root/ui-vk-smtp.body))" \
    test "$ui_status" = "200"
check "reload riuscito dopo le modifiche, entro 30 s" wait_for 30 reload_ok_since "$vk_time"
check "Asterisk gira come utente yggdrasil (non root)" \
    test "$(ps -o user= -p "$(asterisk_pid)" | tr -d ' ')" = "yggdrasil"
check "/etc/yggdrasil/asterisk yggdrasil:yggdrasil 700" owner_mode_is /etc/yggdrasil/asterisk "yggdrasil:yggdrasil 700"
check "voicemail.conf yggdrasil:yggdrasil 640" owner_mode_is "$vm_conf" "yggdrasil:yggdrasil 640"
check "voicemail.conf: casella 130 nel context tenant-acme con il PIN del pannello" vk_conf_pin_is 130 1234
check "voicemail.conf: niente externpassnotify, mailcmd né email=" \
    not grep -Eq '^(externpassnotify|mailcmd|email) *=' "$vm_conf"
check "voicemail.conf: pollmailboxes e pollfreq = 15" \
    test "$(grep -cE '^(pollmailboxes = yes|pollfreq = 15)$' "$vm_conf")" = "2"
check "pjsip.conf: mailboxes = 130@tenant-acme sull'endpoint di 130" \
    grep -qxF 'mailboxes = 130@tenant-acme' /etc/yggdrasil/asterisk/pjsip.conf
vk_users() {
    ast_cli "voicemail show users for tenant-acme" 2>/dev/null
}
vk_users_have() {
    vk_users | grep -Eq "^tenant-acme +130 " && vk_users | grep -Eq "^tenant-acme +131 "
}
check "app_voicemail (utente yggdrasil) ha letto voicemail.conf: caselle 130 e 131" wait_for 15 vk_users_have
for pair in 130:5081 131:5082 132:5083 133:5084 134:5085 135:5086; do
    check "telefono di ${pair%:*} avviato e registrato dalla porta ${pair#*:}" vk_start "ph${pair%:*}" "${pair#*:}"
done
check "MWI: NOTIFY iniziale «Messages-Waiting: no» per 130 dopo la registrazione" vk ph130 mwi no 20
ui_status=$(api vk-smtp-test POST "/$tenant_slug/settings/smtp/test" "$acme_cookie" '')
check "email di prova con il server SMTP spento: non spedita (stato $ui_status: $(head -c 200 /root/ui-vk-smtp-test.body))" \
    test "$ui_status $(json_get /root/ui-vk-smtp-test.body 'd["sent"]')" = "200 False"

echo "-- 2. nessuna risposta: 130 squilla 20 s, poi la casella; MWI accesa; SMTP giù"
check "130 squilla senza rispondere" vk ph130 mode ring
check "130: mark" vk ph130 mark
check "132 manda il tono" vk ph132 tone on
ca_mark
notify_retry_before=$(yg_log_count 'avviso di un messaggio vocale non spedito (tentativo 1)')
ring_start=$SECONDS
check "132 chiama 130: risponde la casella dopo lo squillo" vk ph132 call 130 60
ring_elapsed=$((SECONDS - ring_start))
check "la casella risponde dopo lo squillo dell'interno (fra 18 e 30 s: $ring_elapsed s)" \
    test "$ring_elapsed" -ge 18 -a "$ring_elapsed" -le 30
check "130 ha squillato" vk ph130 incoming 1
check "130 ha ricevuto il CANCEL" vk ph130 waitcancel 1
check "132 resta in linea 20 s (saluto, bip, messaggio)" vk ph132 sleep 20
check "132 chiude" vk ph132 bye
check "log: saluto «non disponibile» (vm-isunavail) e bip" \
    test "$(ca_played_prompt vm-isunavail && ca_played_prompt beep && echo si)" = "si"
check "MWI: NOTIFY «Messages-Waiting: yes» per 130" vk ph130 mwi yes 20
check "spool: un messaggio nell'INBOX di 130 (.txt e .wav)" \
    test "$(vk_msgs acme 130 INBOX) $(ls "$vm_spool/tenant-acme/130/INBOX/" 2>/dev/null | grep -c '^msg0000\.wav$')" = "1 1"
check "REST: la casella 130 ha 1 messaggio nuovo" wait_for 10 vk_box 130 'b["new"] == 1 and b["old"] == 0'
ui_status=$(api vk-msgs GET "/$tenant_slug/voicemail-boxes/130/messages" "$acme_cookie")
check "REST: messaggio di 132 nell'INBOX, almeno 6 s (stato $ui_status: $(head -c 300 /root/ui-vk-msgs.body))" \
    test "$ui_status $(json_get /root/ui-vk-msgs.body 'len(d) == 1 and d[0]["folder"] == "inbox" and d[0]["caller"] == "132" and d[0]["duration_s"] >= 6')" = "200 True"
check "registro: 130 non risponde, casella 130 con il messaggio lasciato (esito da VMSTATUS)" ca_cdr 130 \
    'subj("voicemail") == ["130"] and s("voicemail")[0]["outcome"] == "messaggio lasciato" and s("voicemail")[0]["duration_ms"] > 10000'
check "SMTP giù: l'avviso non è spedito e si ritenta (log «tentativo 1»)" \
    wait_for 40 yg_log_above 'avviso di un messaggio vocale non spedito (tentativo 1)' "$notify_retry_before"
check "SMTP giù: il messaggio resta nella casella" vk_msgs_are acme 130 INBOX 1

echo "-- 3. server SMTP su: il nuovo tentativo spedisce l'avviso con l'audio allegato; prova e STARTTLS"
python3 /root/smtp-finto.py --port 2525 --out "$smtp_dir" >/dev/null 2>&1 &
smtp_pid=$!
check "server SMTP finto in ascolto su 127.0.0.1:2525" wait_for 10 grep -qx 'in ascolto' "$smtp_dir/eventi.log"
check "avviso arrivato al server finto al nuovo tentativo (entro 100 s)" wait_for 100 vk_eml_count_is "$smtp_dir" 1
check "avviso: a mario@example.test, oggetto e corpo del modello, WAV allegato" python3 /root/vk-mail.py "$smtp_dir/001.eml"
check "il registro del servizio non riporta l'indirizzo email della casella" absent_from_logs 'mario@example.test'
check "dopo l'invio il messaggio resta nella casella (cancella dopo l'invio spento)" vk_msgs_are acme 130 INBOX 1
check "email di prova con il server su: spedita" vk_smtp_test 'd["sent"] is True'
check "email di prova arrivata al server finto" wait_for 10 vk_eml_count_is "$smtp_dir" 2
check "email di prova: oggetto «Email di prova di Yggdrasil»" grep -q '^Subject: Email di prova di Yggdrasil' "$smtp_dir/002.eml"
# STARTTLS: il server finto lo offre con un certificato autofirmato, che
# lettre (radici webpki-roots, nessuna configurazione per un'altra CA) deve
# rifiutare; senza STARTTLS offerto, «starttls» non ricade sul testo in
# chiaro. Un invio riuscito con STARTTLS non si prova: servirebbe un
# certificato di una CA pubblica.
openssl req -x509 -newkey rsa:2048 -nodes -keyout /root/smtp-16k.key -out /root/smtp-16k.crt \
    -days 2 -subj /CN=127.0.0.1 -addext subjectAltName=IP:127.0.0.1 >/dev/null 2>&1
python3 /root/smtp-finto.py --port 2526 --out "$smtp_dir-tls" --cert /root/smtp-16k.crt --key /root/smtp-16k.key >/dev/null 2>&1 &
smtp_tls_pid=$!
check "server SMTP finto con STARTTLS in ascolto su 127.0.0.1:2526" wait_for 10 grep -qx 'in ascolto' "$smtp_dir-tls/eventi.log"
ui_status=$(api_json vk-smtp PUT "/$tenant_slug/settings/smtp" "$acme_cookie" \
    '{"host":"127.0.0.1","port":2526,"security":"starttls","from":"pbx@example.test"}')
check "PUT /settings/smtp starttls su 2526 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "STARTTLS con certificato autofirmato: email di prova non spedita, con un errore" \
    vk_smtp_test 'd["sent"] is False and d["error"] is not None'
echo "   esito della prova con STARTTLS: $(head -c 200 /root/ui-vk-smtp-test.body)"
check "STARTTLS: negoziato dal server finto e interrotto dal client" \
    test "$(grep -c '^comando STARTTLS$' "$smtp_dir-tls/eventi.log") $(grep -c '^STARTTLS non riuscito' "$smtp_dir-tls/eventi.log")" = "1 1"
check "STARTTLS: nessuna email arrivata" vk_eml_count_is "$smtp_dir-tls" 0
ui_status=$(api_json vk-smtp PUT "/$tenant_slug/settings/smtp" "$acme_cookie" \
    '{"host":"127.0.0.1","port":2525,"security":"starttls","from":"pbx@example.test"}')
check "PUT /settings/smtp starttls verso il server senza STARTTLS -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "starttls verso un server che non lo offre: email non spedita (nessun ripiego in chiaro)" \
    vk_smtp_test 'd["sent"] is False'
check "nessuna email in chiaro arrivata" vk_eml_count_is "$smtp_dir" 2
ui_status=$(api_json vk-smtp PUT "/$tenant_slug/settings/smtp" "$acme_cookie" \
    '{"host":"127.0.0.1","port":2525,"security":"none","from":"pbx@example.test"}')
check "PUT /settings/smtp di nuovo senza cifratura -> 200 (stato $ui_status)" test "$ui_status" = "200"
kill "$smtp_tls_pid" 2>/dev/null || true
wait "$smtp_tls_pid" 2>/dev/null || true
smtp_tls_pid=""

echo "-- 4. *97 dal telefono di 130: PIN, ascolto del messaggio; la spia si spegne"
check "130: mark" vk ph130 mark
ca_mark
check "130 chiama *97" vk ph130 call '*97'
check "130 aspetta il prompt" vk ph130 sleep 2
check "130 compone il PIN 1234#" vk ph130 dtmf '1234#'
check "130 aspetta il riepilogo" vk ph130 sleep 7
check "130 preme 1 (ascolta)" vk ph130 dtmf 1
check "130 ascolta busta e messaggio" vk ph130 sleep 28
check "130 preme # (esce)" vk ph130 dtmf '#'
check "il PBX chiude dopo il congedo" vk ph130 waitbye 15
echo "   prompt: $(ca_prompts)"
check "log: PIN accettato (menu vm-opts, nessun vm-incorrect)" \
    test "$(ca_played_prompt vm-opts && echo si) $(ca_prompt_count vm-incorrect)" = "si 0"
check "MWI: NOTIFY «Messages-Waiting: no» dopo la lettura" vk ph130 mwi no 20
check "spool: il messaggio letto è passato in Old" \
    test "$(vk_msgs acme 130 INBOX) $(vk_msgs acme 130 Old)" = "0 1"
check "REST: 0 nuovi, 1 vecchio" wait_for 10 vk_box 130 'b["new"] == 0 and b["old"] == 1'
check "registro: accesso alla casella 130 da *97" sv_cdr caller:130 'subj("voicemail_access") == ["130"]'

echo "-- 5. occupato: saluto «occupato», MWI accesa; cancellazione dalla REST, la spia si spegne"
check "130 occupato" vk ph130 mode busy
check "130: mark" vk ph130 mark
ca_mark
check "132 chiama 130: occupato, risponde la casella" vk ph132 call 130 20
check "132 parla dopo il saluto" vk ph132 sleep 18
check "132 chiude" vk ph132 bye
check "log: saluto «occupato» (vm-isonphone)" ca_played_prompt vm-isonphone
check "MWI: NOTIFY «Messages-Waiting: yes»" vk ph130 mwi yes 20
check "spool: 1 nuovo e 1 vecchio" test "$(vk_msgs acme 130 INBOX) $(vk_msgs acme 130 Old)" = "1 1"
check "registro: occupato, messaggio lasciato" ca_cdr 130 \
    'subj("voicemail") == ["130"] and s("voicemail")[0]["outcome"] == "messaggio lasciato"'
check "secondo avviso arrivato al server finto" wait_for 40 vk_eml_count_is "$smtp_dir" 3
ui_status=$(api vk-msgs GET "/$tenant_slug/voicemail-boxes/130/messages" "$acme_cookie")
vk_row=$(json_get /root/ui-vk-msgs.body '["%s/%s/%s" % (x["folder"], x["index"], x["id"]) for x in d if x["folder"] == "inbox"][0]')
check "REST: elenco dei messaggi di 130 con la riga nuova (${vk_row:-nessuna})" test "$ui_status" = "200" -a -n "$vk_row"
check "130: mark" vk ph130 mark
ui_status=$(api vk-del DELETE "/$tenant_slug/voicemail-boxes/130/messages/$vk_row" "$acme_cookie")
check "DELETE del messaggio nuovo dalla REST -> 204 (stato $ui_status)" test "$ui_status" = "204"
check "spool: INBOX vuota, Old intatta" test "$(vk_msgs acme 130 INBOX) $(vk_msgs acme 130 Old)" = "0 1"
check "MWI: NOTIFY «Messages-Waiting: no» entro 25 s dalla cancellazione (pollmailboxes)" vk ph130 mwi no 25

echo "-- 6. riaggancio prima del bip: nessun messaggio, esito nel registro"
check "131 occupato" vk ph131 mode busy
check "132 chiama 131" vk ph132 call 131 20
check "132 riaggancia durante il saluto" vk ph132 sleep 2
check "132 chiude" vk ph132 bye
check "spool: nessun messaggio per 131" vk_msgs_are acme 131 INBOX 0
check "registro: casella 131 senza messaggio (hangup handler, VMSTATUS)" ca_cdr 131 \
    'subj("voicemail") == ["131"] and s("voicemail")[0]["outcome"] == "nessun messaggio"'

echo "-- 7. cambio del PIN dal telefono: app_voicemail (non root) riscrive voicemail.conf, l'osservatore lo riporta"
# Un osservatore registra ogni versione di voicemail.conf (inode, proprietario,
# modo, intestazione «;!», PIN di 130 uguale al nuovo): la rigenerazione
# chiesta dall'osservatore di yggdrasil sostituisce il file subito dopo la
# riscrittura di app_voicemail, quindi lo stato va colto mentre accade.
cat >/root/vk-conf-watch.py <<'PYEOF'
import os, pwd, sys, time
path, out, pin = sys.argv[1:4]
seen = None
deadline = time.time() + 120
with open(out, "w", buffering=1) as fh:
    while time.time() < deadline and not os.path.exists(out + ".stop"):
        try:
            st = os.stat(path)
            text = open(path).read()
        except OSError:
            time.sleep(0.02)
            continue
        key = (st.st_ino, st.st_mtime_ns, st.st_size)
        if key != seen:
            seen = key
            section, value = None, None
            for line in text.splitlines():
                line = line.split(";", 1)[0].strip()
                if line.startswith("[") and line.endswith("]"):
                    section = line[1:-1]
                elif section == "tenant-acme" and line.startswith("130") and "=>" in line:
                    value = line.partition("=>")[2].split(",", 1)[0].strip()
            fh.write(f"{st.st_ino} {pwd.getpwuid(st.st_uid).pw_name}:{st.st_mode & 0o777:o} "
                     f"{'intestazione' if text.startswith(';!') else 'generato'} "
                     f"{'pin-nuovo' if value == pin else 'pin-altro'}\n")
        time.sleep(0.02)
PYEOF
vm_inode=$(stat -c %i "$vm_conf")
rm -f /root/vk-conf-watch.txt /root/vk-conf-watch.txt.stop
python3 /root/vk-conf-watch.py "$vm_conf" /root/vk-conf-watch.txt 739154 &
conf_watch_pid=$!
pin_import_before=$(yg_log_count 'il PIN della casella vocale 130 è cambiato dal telefono; riportato nel database')
ca_mark
check "130 chiama *97" vk ph130 call '*97'
check "130 aspetta il prompt" vk ph130 sleep 2
for digits in '1234#' 0 5 '739154#' '739154#'; do
    check "130 compone ${#digits} tasti" vk ph130 dtmf "$digits"
    check "130 aspetta" vk ph130 sleep 3
done
check "130 chiude" vk ph130 bye
check "log: vm-passchanged" ca_played_prompt vm-passchanged
check "voicemail.conf ha il PIN nuovo" wait_for 10 vk_conf_pin_is 130 739154
check "l'osservatore di yggdrasil riporta il PIN nel database (log senza il PIN)" \
    wait_for 20 yg_log_above 'il PIN della casella vocale 130 è cambiato dal telefono; riportato nel database' "$pin_import_before"
sleep 3
touch /root/vk-conf-watch.txt.stop
wait "$conf_watch_pid" 2>/dev/null || true
echo "   versioni di voicemail.conf viste: $(tr '\n' '|' </root/vk-conf-watch.txt)"
check "app_voicemail (utente yggdrasil) ha riscritto voicemail.conf sul posto: stesso inode, yggdrasil:640, intestazione «;!», PIN nuovo" \
    grep -qxF "$vm_inode yggdrasil:640 intestazione pin-nuovo" /root/vk-conf-watch.txt
check "poi la rigenerazione ha sostituito il file (inode nuovo) tenendo il PIN nuovo, yggdrasil:640" \
    test "$(tail -n 1 /root/vk-conf-watch.txt | cut -d' ' -f2-)" = "yggdrasil:640 generato pin-nuovo" -a \
    "$(tail -n 1 /root/vk-conf-watch.txt | cut -d' ' -f1)" != "$vm_inode"
regen_time=$(date +%s)
ui_status=$(api_json vk-box-131 PUT "/$tenant_slug/extensions/131/voicemail" "$acme_cookie" \
    '{"enabled":true,"pin":"keep"}')
check "una modifica di un'altra casella rigenera la configurazione -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$regen_time"
check "dopo la rigenerazione voicemail.conf ha ancora il PIN cambiato dal telefono" vk_conf_pin_is 130 739154
check "il PIN nuovo non compare nel registro del servizio" absent_from_logs 739154
check "il PIN nuovo non compare nel log di Asterisk" not grep -qF 739154 "$ca_log"
ca_mark
check "130 chiama *97 con il PIN nuovo" vk ph130 call '*97'
check "130 aspetta il prompt" vk ph130 sleep 2
check "130 compone il PIN nuovo" vk ph130 dtmf '739154#'
check "130 aspetta il riepilogo" vk ph130 sleep 9
check "130 chiude" vk ph130 bye
echo "   prompt: $(ca_prompts)"
check "log: PIN nuovo accettato (menu vm-opts, nessun vm-incorrect)" \
    test "$(ca_played_prompt vm-opts && echo si) $(ca_prompt_count vm-incorrect)" = "si 0"

echo "-- 8. destinazioni voicemail: IVR, ring group, filtro segretaria, rotte in entrata (anche voicemail_main)"
ui_status=$(ca_upload vksaluto /root/benvenuto.wav)
check "POST /sounds vksaluto -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api_json vk-ivr POST "/$tenant_slug/ivrs" "$acme_cookie" \
    '{"name":"vmmenu","greeting":"vksaluto","options":{"3":{"kind":"voicemail","number":"131","greeting":"none"}},"timeout_s":3,"timeout_repeats":1,"no_input":{"kind":"hangup","number":""},"invalid_attempts":1,"invalid":{"kind":"hangup","number":""},"direct_dial":false}')
check "POST /ivrs vmmenu (3 -> casella 131, solo bip) -> 201 (stato $ui_status: $(head -c 200 /root/ui-vk-ivr.body))" test "$ui_status" = "201"
ui_status=$(api_json vk-rg POST "/$tenant_slug/ring-groups" "$acme_cookie" \
    '{"name":"vmgruppo","strategy":"all","members":[{"extension":"133"}],"ring_s":5,"no_answer":{"kind":"voicemail","number":"131","greeting":"busy"}}')
check "POST /ring-groups vmgruppo (nessuna risposta -> casella 131, «occupato») -> 201 (stato $ui_status: $(head -c 200 /root/ui-vk-rg.body))" test "$ui_status" = "201"
ui_status=$(api_json vk-sf PUT "/$tenant_slug/extensions/134/secretary-filter" "$acme_cookie" \
    '{"secretaries":["135"],"ring_seconds":5,"no_answer":{"kind":"destination","destination":{"kind":"voicemail","number":"131","greeting":"unavailable"}}}')
check "PUT filtro segretaria di 134 (nessuna risposta -> casella 131) -> 200 (stato $ui_status: $(head -c 200 /root/ui-vk-sf.body))" test "$ui_status" = "200"
ui_status=$(api vk-sf-on PUT "/$tenant_slug/extensions/134/secretary-filter/active" "$acme_cookie" 'active=true')
check "filtro di 134 attivo -> 200 (stato $ui_status)" test "$ui_status" = "200"
vk_dest_time=$(date +%s)
check "rotta DID 0612000031 -> IVR vmmenu" ca_did vkivr 0612000031 ivr vmmenu
check "rotta DID 0612000032 -> ring group vmgruppo" ca_did vkrg 0612000032 ring_group vmgruppo
check "rotta DID 0612000033 -> interno 134 (filtrato)" ca_did vksf 0612000033 extension 134
check "rotta DID 0612000034 -> casella 131" ca_did vkvm 0612000034 voicemail 131
check "rotta DID 0612000035 -> accesso alle caselle" ca_did vkvmm 0612000035 voicemail_main ''
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$vk_dest_time"
sleep 2
ca_mark
# Il provider che lascia un messaggio è un telefono vmphone.py nel container
# del provider (stesso indirizzo del trunk prov, senza autenticazione): manda
# audio. Senza RTP in arrivo app_voicemail chiude la registrazione dopo 4 s
# («No audio available») e riaggancia, che SIPp senza RTP non regge.
check "telefono del provider avviato (porta 5091)" sipp_relay prov pystart pv vmphone.py --pbx "$pbx" \
    --user=0699887766 --password=nessuna --port 5091 --name pv
check "il provider manda il tono" vkp tone on
check "il provider chiama l'IVR" vkp call 0612000031
check "il provider aspetta il saluto" vkp sleep 1
check "il provider preme 3" vkp dtmf 3
check "il provider lascia il messaggio" vkp sleep 12
check "il provider chiude" vkp bye
check "log: IVR -> VoiceMail(131@tenant-acme,s)" ca_log_has '"131@tenant-acme,s")'
check "registro: IVR -> casella 131, messaggio lasciato" ca_cdr 0612000031 \
    '"ivr" in k and subj("voicemail") == ["131"] and s("voicemail")[0]["outcome"] == "messaggio lasciato"'
check "133 squilla senza rispondere" vk ph133 mode ring
check "135 (segretaria) squilla senza rispondere" vk ph135 mode ring
ca_mark
check "il provider chiama il ring group: risponde la casella dopo lo squillo" vkp call 0612000032
check "il provider lascia il messaggio" vkp sleep 14
check "il provider chiude" vkp bye
check "log: ring group -> VoiceMail(131@tenant-acme,b)" ca_log_has '"131@tenant-acme,b")'
check "registro: ring group senza risposta -> casella 131" ca_cdr 0612000032 \
    '"ring_group" in k and subj("voicemail") == ["131"] and s("voicemail")[0]["outcome"] == "messaggio lasciato"'
ca_mark
check "il provider chiama 134 (filtrato): la segretaria non risponde, risponde la casella" vkp call 0612000033
check "il provider lascia il messaggio" vkp sleep 14
check "il provider chiude" vkp bye
check "log: filtro senza risposta -> VoiceMail(131@tenant-acme,u)" ca_log_has '"131@tenant-acme,u")'
check "registro: filtrata, poi casella 131" ca_cdr 0612000033 \
    '"screened" in k and subj("voicemail") == ["131"]'
ca_mark
check "il provider chiama la casella 131 dalla rotta" vkp call 0612000034
check "il provider lascia il messaggio" vkp sleep 14
check "il provider chiude" vkp bye
check "log: rotta -> VoiceMail(131@tenant-acme,u)" ca_log_has '"131@tenant-acme,u")'
check "registro: rotta -> casella 131" ca_cdr 0612000034 'subj("voicemail") == ["131"]'
ca_mark
check "il provider chiama l'accesso alle caselle" sipp_relay prov run 60 -sf /sipp/call-noauth.xml \
    -s 0612000035 -d 5000 -m 1 "$pbx"
check "log: rotta -> VoiceMailMain(@tenant-acme), chiede la casella (vm-login)" \
    test "$(ca_log_has 'VoiceMailMain("' && ca_log_has '"@tenant-acme")' && ca_played_prompt vm-login && echo si)" = "si"
check "registro: rotta -> accesso alle caselle" ca_cdr 0612000035 '"voicemail_access" in k'
check "spool: quattro messaggi per 131" vk_msgs_are acme 131 INBOX 4

echo "-- 9. *98 da 132: numero e PIN di 131"
ca_mark
check "132 chiama *98" vk ph132 call '*98'
check "132 aspetta il prompt" vk ph132 sleep 2
check "132 compone la casella 131#" vk ph132 dtmf '131#'
check "132 aspetta" vk ph132 sleep 3
check "132 compone il PIN 2345#" vk ph132 dtmf '2345#'
check "132 aspetta il riepilogo" vk ph132 sleep 9
echo "   prompt: $(ca_prompts)"
check "log: casella e PIN accettati, quattro messaggi (digits/4, menu vm-opts, nessun vm-incorrect)" \
    test "$(ca_played_prompt digits/4 && ca_played_prompt vm-opts && echo si) $(ca_prompt_count vm-incorrect)" = "si 0"

echo "-- 10. spool: cancellazione e spostamento dalla REST con la casella aperta e un messaggio in registrazione"
# 132 resta dentro la casella 131 (VoiceMailMain) mentre la REST cancella e
# sposta, e mentre il provider lascia un messaggio nuovo: le operazioni sullo
# spool prendono lo stesso blocco di cartella di app_voicemail.
vk_rows() {
    api vk-msgs-131 GET "/$tenant_slug/voicemail-boxes/131/messages" "$acme_cookie" >/dev/null
    json_get /root/ui-vk-msgs-131.body '" ".join("%s/%s/%s" % (x["folder"], x["index"], x["id"]) for x in sorted(d, key=lambda x: (x["folder"], x["index"])))'
}
rows=$(vk_rows)
read -r vk_r0 vk_r1 _ <<<"$rows"
check "REST: quattro righe nell'INBOX di 131 ($rows)" test "$(wc -w <<<"$rows")" = "4"
check "il provider chiama la casella 131 e comincia il messaggio" vkp call 0612000034
sleep 8
ui_status=$(api vk-del DELETE "/$tenant_slug/voicemail-boxes/131/messages/$vk_r1" "$acme_cookie")
check "DELETE del secondo messaggio di 131 durante la registrazione -> 204 (stato $ui_status)" test "$ui_status" = "204"
ui_status=$(api_json vk-move PUT "/$tenant_slug/voicemail-boxes/131/messages/$vk_r0/folder" "$acme_cookie" '{"folder":"old"}')
check "spostamento del primo messaggio in Old -> 200 (stato $ui_status: $(head -c 120 /root/ui-vk-move.body))" test "$ui_status" = "200"
check "il provider continua il messaggio" vkp sleep 6
check "il provider chiude" vkp bye
check "132 chiude la casella (se app_voicemail non l'ha già chiusa per inattività)" vk ph132 bye
check "registro: accesso alle caselle da *98" sv_cdr caller:132 '"voicemail_access" in k'
vk_spool_ok() {
    python3 - "$vm_spool/tenant-acme/131" <<'PYEOF'
import os, re, sys
root = sys.argv[1]
problems, ids = [], []
for folder, wanted in (("INBOX", 3), ("Old", 1)):
    path = os.path.join(root, folder)
    names = sorted(os.listdir(path)) if os.path.isdir(path) else []
    if any(n.startswith(".lock") for n in names):
        problems.append(f"{folder}: blocco rimasto")
    msgs = sorted({n[:7] for n in names if re.fullmatch(r"msg\d{4}\.\w+", n)})
    if msgs != [f"msg{i:04d}" for i in range(len(msgs))]:
        problems.append(f"{folder}: numerazione non contigua {msgs}")
    if len(msgs) != wanted:
        problems.append(f"{folder}: {len(msgs)} messaggi invece di {wanted}")
    for m in msgs:
        if not (os.path.exists(os.path.join(path, m + ".txt")) and os.path.exists(os.path.join(path, m + ".wav"))):
            problems.append(f"{folder}/{m}: .txt o .wav mancante")
            continue
        text = open(os.path.join(path, m + ".txt")).read()
        found = re.search(r"^msg_id=(.+)$", text, re.M)
        ids.append(found.group(1) if found else None)
if len(set(ids)) != len(ids) or None in ids:
    problems.append("msg_id ripetuti o mancanti")
if problems:
    print("   spool:", "; ".join(problems))
    sys.exit(1)
PYEOF
}
check "spool di 131: 3 in INBOX e 1 in Old, numerati senza buchi, nessun blocco rimasto, nessun messaggio perso" vk_spool_ok
vk_users_131() {
    [ "$(vk_users | awk '$1 == "tenant-acme" && $2 == "131" { print $NF }')" = "3" ]
}
check "app_voicemail conta 3 messaggi nuovi in 131 (dopo pollfreq)" wait_for 25 vk_users_131
check "REST: 3 nuovi e 1 vecchio in 131" vk_box 131 'b["new"] == 3 and b["old"] == 1'
check "log: nessun errore di blocco di app_voicemail" not ca_log_has 'Couldn'"'"'t lock'

echo "-- 11. sala 850: PIN sbagliato tre volte, attesa del moderatore con la musica, ingresso del moderatore"
vk_room_time=$(date +%s)
ui_status=$(api_json vk-sala POST "/$tenant_slug/conference-rooms" "$acme_cookie" \
    '{"number":"850","name":"riunione","user_pin":{"set":"1111"},"admin_pin":{"set":"9999"},"max_members":3,"wait_for_admin":true}')
check "POST /conference-rooms 850 -> 201 (stato $ui_status: $(head -c 200 /root/ui-vk-sala.body))" test "$ui_status" = "201"
check "la sala salvata non riporta i PIN" not grep -qE '1111|9999' /root/ui-vk-sala.body
ui_status=$(api vk-sala-trunk POST "/$tenant_slug/inbound-routes" "$acme_cookie" \
    'name=vksala&trunk=prov&did=0612000036&destination_kind=conference&destination_number=850')
check "rotta in entrata verso la sala non raggiungibile da trunk: rifiutata (stato $ui_status)" \
    test "${ui_status:0:1}" = "4"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$vk_room_time"
sleep 2
ca_mark
pin_wrong_before=$(yg_log_count 'conferenza: PIN errato')
check "133 chiama 850" vk ph133 call 850
check "133 aspetta conf-getpin" vk ph133 sleep 2
for i in 1 2 3; do
    check "133: PIN sbagliato $i" vk ph133 dtmf '0000#'
    check "133 aspetta" vk ph133 sleep 3
done
check "tre PIN sbagliati: il PBX chiude" vk ph133 waitbye 15
check "log: conf-getpin e conf-invalidpin" test "$(ca_played_prompt conf-getpin && ca_played_prompt conf-invalidpin && echo si)" = "si"
check "log del servizio: tre «PIN errato»" test "$(($(yg_log_count 'conferenza: PIN errato') - pin_wrong_before))" = "3"
ca_mark
check "133 manda il tono" vk ph133 tone on
check "133 chiama 850" vk ph133 call 850
check "133 aspetta conf-getpin" vk ph133 sleep 2
check "133 compone il PIN partecipante" vk ph133 dtmf '1111#'
check "133 aspetta il moderatore" vk ph133 sleep 4
check "log: conf-waitforleader" vk_prompt conf-waitforleader
check "133 nel bridge di attesa ygg-confwait-$tenant_slug-850" wait_for 10 sv_bridges "ygg-confwait-$tenant_slug-850" 1
check "133 sente la musica nel bridge di attesa" vk ph133 rtpin 2 50
check "134 chiama 850" vk ph134 call 850
check "134 aspetta conf-getpin" vk ph134 sleep 2
check "134 compone il PIN partecipante" vk ph134 dtmf '1111#'
check "due in attesa" wait_for 15 sv_bridges "ygg-confwait-$tenant_slug-850" 2
check "vista dal vivo: 133 e 134 partecipanti" vk_live_wait 5 'sorted(p) == ["133", "134"] and all(x["role"] == "user" for x in p.values())'
ca_mark
check "135 chiama 850" vk ph135 call 850
check "135 aspetta conf-getpin" vk ph135 sleep 2
check "135 compone il PIN moderatore" vk ph135 dtmf '9999#'
check "i tre nel bridge della sala ygg-conf-$tenant_slug-850 (mixing,dtmf_events)" \
    wait_for 15 sv_bridges "ygg-conf-$tenant_slug-850" 3
vk_wait_empty() {
    sv_no_bridge "ygg-confwait-$tenant_slug-850" || sv_bridges "ygg-confwait-$tenant_slug-850" 0
}
check "nessuno resta nel bridge di attesa" wait_for 5 vk_wait_empty
vk_bridge_type() {
    ari_curl "$ari_url/bridges/ygg-conf-$tenant_slug-850" | python3 -c 'import json, sys; b = json.load(sys.stdin); print(b["bridge_type"], ",".join(sorted(b.get("bridge_class", "").split())) or "-")' 2>/dev/null || true
}
echo "   bridge della sala: $(vk_bridge_type)"
check "il bridge della sala è di tipo mixing" test "$(vk_bridge_type | cut -d' ' -f1)" = "mixing"
check "vista dal vivo: 135 moderatore, tre presenti" \
    vk_live_wait 10 'sorted(p) == ["133", "134", "135"] and p["135"]["role"] == "admin" and p["133"]["role"] == "user"'
check "135 sente 133 nella sala" vk ph135 rtpin 2 50

echo "-- 12. sala piena; tasti in sala: 1 silenzia e riattiva, * blocca e sblocca (moderatore)"
ca_mark
check "132 chiama 850" vk ph132 call 850
check "132 aspetta conf-getpin" vk ph132 sleep 2
check "132 compone il PIN partecipante" vk ph132 dtmf '1111#'
check "sala piena: il PBX chiude la chiamata di 132" vk ph132 waitbye 15
check "log: conf-full" vk_prompt conf-full
ca_mark
check "133 preme 1" vk ph133 dtmf 1
check "vista dal vivo: 133 silenziato" vk_live_wait 5 'p["133"]["muted"] and not p["134"]["muted"]'
check "log: conf-muted riprodotto a un canale nel bridge" vk_prompt conf-muted
check "133 preme 1 di nuovo" vk ph133 dtmf 1
check "vista dal vivo: 133 riattivato" vk_live_wait 5 'not p["133"]["muted"]'
check "log: conf-unmuted" vk_prompt conf-unmuted
check "134 (partecipante) preme *: ignorato" vk ph134 dtmf '*'
check "vista dal vivo: sala non bloccata" vk_live_wait 1 'd["locked"] is False'
check "135 (moderatore) preme *" vk ph135 dtmf '*'
check "vista dal vivo: sala bloccata" vk_live_wait 5 'd["locked"] is True'
check "log: conf-lockednow" vk_prompt conf-lockednow
check "135 preme * di nuovo" vk ph135 dtmf '*'
check "vista dal vivo: sala sbloccata" vk_live_wait 5 'd["locked"] is False'

echo "-- 13. comandi dalla REST: silenzia, riattiva, espelli, blocca, sblocca"
ch_134=$(vk_channel 134)
check "canale di 134 nella vista dal vivo (${ch_134:-nessuno})" test -n "$ch_134"
ui_status=$(api vk-cmd POST "/$tenant_slug/conference-rooms/850/participants/$ch_134/mute" "$acme_cookie" '')
check "POST …/participants/134/mute -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "vista dal vivo: 134 silenziato" vk_live_wait 5 'p["134"]["muted"]'
ui_status=$(api vk-cmd POST "/$tenant_slug/conference-rooms/850/participants/$ch_134/unmute" "$acme_cookie" '')
check "POST …/participants/134/unmute -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "vista dal vivo: 134 riattivato" vk_live_wait 5 'not p["134"]["muted"]'
ui_status=$(api vk-cmd POST "/$tenant_slug/conference-rooms/850/participants/$ch_134/kick" "$acme_cookie" '')
check "POST …/participants/134/kick -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "134 espulso: il PBX chiude la sua chiamata" vk ph134 waitbye 10
check "vista dal vivo: restano 133 e 135" vk_live_wait 5 'sorted(p) == ["133", "135"]'
ui_status=$(api vk-cmd POST "/$tenant_slug/conference-rooms/850/lock" "$acme_cookie" '')
check "POST …/850/lock -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "vista dal vivo: bloccata" vk_live_wait 5 'd["locked"] is True'
ca_mark
check "134 chiama 850 bloccata" vk ph134 call 850
check "134 aspetta conf-getpin" vk ph134 sleep 2
check "134 compone il PIN partecipante" vk ph134 dtmf '1111#'
check "sala bloccata: il PBX chiude la chiamata di 134" vk ph134 waitbye 15
check "log: conf-locked" vk_prompt conf-locked
ui_status=$(api vk-cmd POST "/$tenant_slug/conference-rooms/850/unlock" "$acme_cookie" '')
check "POST …/850/unlock -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "vista dal vivo: sbloccata" vk_live_wait 5 'd["locked"] is False'
check "133 preme # (esce)" vk ph133 dtmf '#'
check "il PBX chiude la chiamata di 133" vk ph133 waitbye 10
check "vista dal vivo: resta 135" vk_live_wait 5 'sorted(p) == ["135"]'
ca_mark
check "134 rientra" vk ph134 call 850
check "134 aspetta conf-getpin" vk ph134 sleep 2
check "134 compone il PIN partecipante" vk ph134 dtmf '1111#'
check "134 entra subito (il moderatore c'è): due nella sala" wait_for 15 sv_bridges "ygg-conf-$tenant_slug-850" 2
# conf-thereare, il numero (un file digits/…) e conf-otherinparty, in ordine.
vk_count_announced() {
    ca_prompts | grep -Eq '(^| )conf-thereare digits/[^ ]+ conf-otherinparty( |$)'
}
wait_for 10 vk_count_announced || true
echo "   prompt: $(ca_prompts)"
check "log: a 134 l'annuncio dei presenti (conf-thereare, number:1, conf-otherinparty)" vk_count_announced

echo "-- 14. isolamento: in beta la stessa sala 850 e la casella 130 sono altre"
ui_status=$(ui_request login-beta-vk -X POST -H 'Content-Type: application/x-www-form-urlencoded' \
    --data 'username=mrossi&password=password123' "$ui_base/beta/login")
check "login nel tenant beta -> 200 (stato $ui_status)" test "$ui_status" = "200"
beta_cookie_vk=$(session_cookie login-beta-vk)
beta_vk_time=$(date +%s)
check "beta: interno 130 creato" vk_ext phb130 130 "$beta_cookie_vk" beta
ui_status=$(api_json vk-beta-box PUT /beta/extensions/130/voicemail "$beta_cookie_vk" '{"enabled":true,"pin":{"set":"4321"}}')
check "beta: PUT casella 130 -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api_json vk-beta-sala POST /beta/conference-rooms "$beta_cookie_vk" '{"number":"850","name":"beta"}')
check "beta: POST /conference-rooms 850 (senza PIN) -> 201 (stato $ui_status: $(head -c 200 /root/ui-vk-beta-sala.body))" test "$ui_status" = "201"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$beta_vk_time"
check "beta: telefono di 130 avviato e registrato dalla porta 5088" vk_start phb130 5088
check "voicemail.conf: context tenant-beta separato con la casella 130" \
    test "$(awk '/^\[tenant-beta\]/ { s = 1; next } /^\[/ { s = 0 } s && /^130 => /' "$vm_conf" | wc -l)" = "1"
sleep 2
ca_mark
check "beta-130 chiama 850" vk phb130 call 850
check "beta-130 entra nella sala di beta (nessun PIN)" wait_for 15 sv_bridges "ygg-conf-beta-850" 1
check "la sala di acme ha ancora due canali" sv_bridges "ygg-conf-$tenant_slug-850" 2
check "log: conf-onlyperson a beta-130 (prima persona della sua sala)" vk_prompt conf-onlyperson
check "vista dal vivo di acme: solo 134 e 135" vk_live_wait 1 'sorted(p) == ["134", "135"]'
ui_status=$(api vk-beta-live GET /beta/conference-rooms/850/live "$beta_cookie_vk")
check "vista dal vivo di beta: un partecipante (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-vk-beta-live.body 'len(d["participants"])')" = "200 1"
check "beta-130 chiude" vk phb130 bye
ca_mark
check "beta-130 chiama *97" vk phb130 call '*97'
check "beta-130 aspetta il prompt" vk phb130 sleep 2
check "beta-130 compone il PIN della casella 130 di acme" vk phb130 dtmf '739154#'
check "beta-130 aspetta" vk phb130 sleep 4
check "log: il PIN di acme non apre la casella 130 di beta (vm-incorrect)" ca_played_prompt vm-incorrect
check "beta-130 compone il suo PIN" vk phb130 dtmf '4321#'
check "beta-130 aspetta il riepilogo" vk phb130 sleep 9
check "beta-130 chiude" vk phb130 bye
echo "   prompt: $(ca_prompts)"
check "log: col suo PIN la casella di beta si apre, senza messaggi (vm-no, menu vm-opts)" \
    test "$(ca_played_prompt vm-no && ca_played_prompt vm-opts && echo si)" = "si"
ui_status=$(api vk-beta-boxes GET /beta/voicemail-boxes "$beta_cookie_vk")
check "REST di beta: casella 130 vuota, nessuna casella di acme (stato $ui_status: $(head -c 200 /root/ui-vk-beta-boxes.body))" \
    test "$ui_status $(json_get /root/ui-vk-beta-boxes.body '[(x["extension"], x["new"], x["old"]) for x in d] == [("130", 0, 0)]')" = "200 True"
check "spool: tenant-beta/130 senza messaggi" test "$(vk_msgs beta 130 INBOX) $(vk_msgs beta 130 Old)" = "0 0"
check "acme: casella 130 con il suo messaggio vecchio" vk_box 130 'b["old"] == 1'

echo "-- 15. connessione ARI interrotta con la sala viva: la sala si ricostruisce"
reconciled_before=$(sv_reconciled)
cut=$(sv_cut_ari "$(svc_pid)")
check "connessioni di yggdrasil verso ARI chiuse (chiuse: ${cut:-0})" test "${cut:-0}" -ge 1
check "yggdrasil si riconnette e riconcilia entro 30 s" wait_for 30 sv_reconciled_above "$reconciled_before"
check "il bridge della sala è rimasto con i due canali" sv_bridges "ygg-conf-$tenant_slug-850" 2
check "vista dal vivo dopo la riconnessione: 134 e 135, 135 moderatore" \
    vk_live_wait 10 'sorted(p) == ["134", "135"] and p["135"]["role"] == "admin"'
check "134 manda il tono" vk ph134 tone on
check "audio nella sala dopo la riconnessione" vk ph135 rtpin 2 50
check "135 preme * dopo la riconnessione" vk ph135 dtmf '*'
check "vista dal vivo: la sala ricostruita risponde ai tasti (bloccata)" vk_live_wait 5 'd["locked"] is True'
check "registro: 134 in conferenza nella sala 850" sv_cdr caller:134 'subj("conference") == ["850"]'
ui_status=$(api vk-cmd POST "/$tenant_slug/conference-rooms/850/end" "$acme_cookie" '')
check "POST …/850/end -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "sala chiusa: il PBX chiude la chiamata di 134" vk ph134 waitbye 10
check "sala chiusa: il PBX chiude la chiamata di 135" vk ph135 waitbye 10
check "nessun bridge della sala rimasto" wait_for 10 sv_no_bridge "ygg-conf-$tenant_slug-850"
check "nessun canale rimasto" wait_for 10 ari_channels_are_zero

echo "-- 16. dal trunk: *97, *98 e la sala rifiutati"
ca_mark
for number in '*97' '*98' 850; do
    check "il provider compone $number: rifiutato" sipp_relay prov run 30 -sf /sipp/call-noauth-closed.xml \
        -s "$number" -p 5090 -m 1 "$pbx"
done
check "log: nessuna chiamata del trunk è arrivata a VoiceMailMain o a yggdrasil-services" \
    test "$(ca_log_lacks 'VoiceMailMain' && ca_log_lacks 'yggdrasil-services' && echo si)" = "si"

echo "-- 17. pulizia"
cleanup_vk_time=$(date +%s)
for name in ph130 ph131 ph132 ph133 ph134 ph135 phb130; do
    vk "$name" quit >/dev/null || true
done
vkp quit >/dev/null || true
for x in vkivr vkrg vksf vkvm vkvmm; do
    ui_status=$(api x-rotta DELETE "/$tenant_slug/inbound-routes/$x" "$acme_cookie")
    check "DELETE rotta $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
for path in ivrs/vmmenu ring-groups/vmgruppo extensions/134/secretary-filter conference-rooms/850 sounds/vksaluto settings/smtp; do
    ui_status=$(api x-vk DELETE "/$tenant_slug/$path" "$acme_cookie")
    check "DELETE $path (stato $ui_status: $(head -c 120 /root/ui-x-vk.body))" test "$ui_status" = "204" -o "$ui_status" = "200"
done
for x in 130 131 132 133 134 135; do
    ui_status=$(api x-int DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
check "la casella dell'interno 130 cancellato è in deleted/ dello spool di acme, con il suo messaggio" \
    test -n "$(find "$vm_spool/tenant-acme/deleted" -path '*/130-*/Old/msg0000.wav' 2>/dev/null | head -n 1)"
for path in conference-rooms/850 extensions/130; do
    ui_status=$(api x-vk DELETE "/beta/$path" "$beta_cookie_vk")
    check "DELETE /beta/$path (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$cleanup_vk_time"
check "nessun canale rimasto in Asterisk" wait_for 10 ari_channels_are_zero
kill "$smtp_pid" 2>/dev/null || true
wait "$smtp_pid" 2>/dev/null || true
ast_cli "logger remove channel $ca_log" >/dev/null || true
# sv-cut-ari.py e sv-cdr.py servono ancora alla sezione 16l.
rm -rf "$ca_log" /root/vk-conf-watch.py /root/vk-conf-watch.txt /root/vk-conf-watch.txt.stop /root/smtp-finto.py /root/vk-mail.py \
    /root/smtp-16k.key /root/smtp-16k.crt "$smtp_dir" "$smtp_dir-tls"

else
    skip_section 16k
fi
if want 16l; then
echo "== 16l. registrazioni con telefoni veri: regole, avviso, tasto *1, sale, ascolto, audit, scadenza, CSV"
# Dati nuovi (REST): interni 140-145 (telefoni vmphone.py sulle porte
# 5081-5086): 142 registra tutte le sue chiamate, 143 può registrare a
# richiesta, 145 registra quelle che riceve; audio «recavviso» della libreria;
# code 640 (registrata, membro 141), 641 (registrata, membro 142) e 642 (non
# registrata, membro 145); ring group «recgruppo» (651, membro 145); rotte in
# entrata registrate recin1 (DID 0612000041 -> 140) e recin2 (0612000043 ->
# coda 641), non registrata recin3 (0612000044 -> 144); rotta in uscita
# registrata recusc (_55XXXX, trunk prov); sala 860 registrata (PIN 1111,
# moderatore 9999, attendi il moderatore, avviso «recavviso»). Utenti (relay
# MongoDB): «privacy» (ruolo privacy-admin del seed) in acme e in beta,
# «ascolto» (solo CallRecordings: Lettura) in acme. Nel container del
# provider tre telefoni vmphone.py: rp (porta 5091, chiama i DID), rx (5092,
# numero +390699887711 e nome «=SOMMA(1;2)») e ro (5060, risponde alle
# chiamate in uscita del trunk prov). Il bip e l'avviso si vedono nel log
# verboso di Asterisk, sul canale che li sente. Riusa gli aiuti delle sezioni
# 16i-16k (ca_*, sv_*, vk_*). La cancellazione per scadenza riavvia il
# servizio (il primo giro della pulizia parte 60 s dopo l'avvio): è l'ultimo
# caso della sezione.
#
# Limiti della prova (scritti anche nel report del Task 10):
# - lo stop di una registrazione di sala che fa yggdrasil quando la sala si
#   svuota (`live` 200, poi `POST /recordings/live/{nome}/stop`) dipende da
#   una gara: all'uscita dell'ultimo canale Asterisk la chiude da sé, e
#   yggdrasil di solito la trova già fra le salvate. Qui lo stop con il nome
#   codificato (`%2F`) si prova con ARI, sulla registrazione viva di una sala
#   aperta, e si verifica che yggdrasil raccolga il file a `RecordingFinished`;
# - se `RecordingFinished` arriva o se il file lo raccoglie la guardia di
#   10 s si distingue solo dal tempo: la prova stampa il tempo di raccolta.
ca_log=/var/log/yggdrasil/asterisk-16l.log
ast_cli "logger add channel $ca_log notice,warning,error,verbose(3)" >/dev/null || true
check "canale di log verboso $ca_log attivo" wait_for 5 test -f "$ca_log"
ca_mark
rec_var=/var/lib/yggdrasil/asterisk/asterisk-var
rec_root=$rec_var/recordings/$tenant_slug
rec_monitor=$rec_var/spool/monitor
rec_room_spool=$rec_var/spool/recording/$tenant_slug
rec_sound=/var/lib/yggdrasil/asterisk/sounds/$tenant_slug/recavviso
rec_json='{"enabled":true,"announce":true,"announce_sound":null}'
# rec_login <nome> <tenant> <utente>: login con la password di mrossi;
# stampa il cookie.
rec_login() {
    local status
    status=$(ui_request "$1" "${login_form[@]}" --data "tenant=$2&username=$3&password=password123" \
        "$ui_base/api/tenant_login")
    [ "$status" = "303" ] && session_cookie "$1"
}
# rp, rx, ro <comando…>: un comando ai telefoni del container del provider.
rec_prov() {
    local name="$1"
    shift
    vk_seq=$((vk_seq + 1))
    sipp_relay prov ctl "$name" "$vk_seq" "$@"
}
# ca_played_on <interno> <audio>: dopo ca_mark il canale del telefono
# dell'interno (PJSIP/acme-<interno>-…) ha riprodotto l'audio (nome senza
# estensione, anche un percorso assoluto).
ca_played_on() {
    # Niente grep -q: vedi ca_log_has.
    tail -n "+$ca_log_start" "$ca_log" | grep -F -- "$tenant_slug-$1-" | grep -F -- "Playing '$2." >/dev/null
}
# ca_heard <interno> <audio>: come ca_played_on, riprovando per 5 s (il
# canale di log scrive in modo asincrono); se no stampa le riproduzioni
# dopo ca_mark.
ca_heard() {
    wait_for 5 ca_played_on "$1" "$2" && return 0
    echo "   riproduzioni: $(tail -n "+$ca_log_start" "$ca_log" | grep -F "Playing '" | sed -n "s/.*<\([^>]*\)> Playing '\([^']*\)'.*/\1 \2/p" | tr '\n' '|')"
    return 1
}
ca_played_on_count() {
    tail -n "+$ca_log_start" "$ca_log" | grep -F -- "$tenant_slug-$1-" | grep -cF -- "Playing '$2." || true
}
# rec_monitor_count: tratti del tasto ancora nella cartella di lavoro.
rec_monitor_count() {
    find "$rec_monitor" -maxdepth 1 -name '*-od.wav' 2>/dev/null | wc -l
}
rec_monitor_is() {
    [ "$(rec_monitor_count)" = "$1" ]
}
# rec_size <file>: dimensione in byte (0 se manca).
rec_size() {
    stat -c %s "$1" 2>/dev/null || echo 0
}
# rec_not_growing <file>: il file esiste e non cresce in 2 s (tratto chiuso).
rec_not_growing() {
    local before
    before=$(rec_size "$1")
    sleep 2
    [ "$before" -gt 44 ] && [ "$(rec_size "$1")" = "$before" ]
}
rec_growing() {
    local before
    before=$(rec_size "$1")
    sleep 2
    [ "$(rec_size "$1")" -gt "$before" ]
}
# Registrazioni nuove (dopo rec_mark) nell'elenco REST letto da privacy:
# l'espressione Python vede rs (in ordine d'inizio), pairs ((tipo
# d'origine, oggetto)) e wav_ok(r): un file del tenant con il linkedid nel
# nome (o conf-<sala>- per le sale) e la dimensione dei metadati, WAV mono
# 8 kHz 16 bit, durata dall'intestazione uguale a duration_s (±1 s).
cat >/root/rec-new.py <<'PYEOF'
import json, os, sys, wave

body, seen, root, expr = sys.argv[1:5]
d = json.load(open(body))
old = set(open(seen).read().split()) if os.path.exists(seen) else set()
rs = sorted((r for r in d["recordings"] if r["id"] not in old), key=lambda r: r["started_ms"])


def kind(r):
    return r["origin"]["kind"]


def subj(r):
    o = r["origin"]
    return o.get("number") or o.get("extension") or o.get("id") or ""


pairs = [(kind(r), subj(r)) for r in rs]


def wav_ok(r):
    tag = f"conf-{subj(r)}-" if kind(r) == "conference" else r["linkedid"] + "-"
    for top, _, names in os.walk(root):
        for n in names:
            p = os.path.join(top, n)
            if not (n.endswith(".wav") and n.startswith(tag)) or os.path.getsize(p) != r["size_bytes"]:
                continue
            try:
                with wave.open(p) as w:
                    fmt = (w.getnchannels(), w.getframerate(), w.getsampwidth())
                    secs = w.getnframes() / w.getframerate()
            except Exception:
                continue
            if fmt == (1, 8000, 2) and abs(secs - r["duration_s"]) <= 1 and r["duration_s"] > 0:
                return True
    return False


if not eval(expr):
    print("   registrazioni nuove:", [(kind(r), subj(r), r["linkedid"], r["duration_s"], r["size_bytes"],
                                       r["extensions"], r["missing"], wav_ok(r)) for r in rs])
    for top, _, names in os.walk(root):
        for n in sorted(names):
            if any(n.startswith(r["linkedid"] + "-") or n.startswith("conf-") for r in rs):
                print("   file:", os.path.join(top, n)[len(root):], os.path.getsize(os.path.join(top, n)))
    sys.exit(1)
PYEOF
rec_fetch() {
    [ "$(api rec-list GET "/$tenant_slug/recordings" "$rec_cookie")" = "200" ]
}
rec_mark() {
    rec_fetch && json_get /root/ui-rec-list.body '" ".join(r["id"] for r in d["recordings"])' >/root/rec-seen.txt
}
rec_new_once() {
    rec_fetch && python3 /root/rec-new.py /root/ui-rec-list.body /root/rec-seen.txt "$rec_root" "$1" >/dev/null
}
rec_new() {
    wait_for 20 rec_new_once "$1" || true
    rec_fetch
    python3 /root/rec-new.py /root/ui-rec-list.body /root/rec-seen.txt "$rec_root" "$1"
}
# rec_id <espressione Python su r>: id della registrazione più recente
# dell'elenco (privacy) che la soddisfa.
rec_id() {
    rec_fetch >/dev/null
    json_get /root/ui-rec-list.body "[r['id'] for r in sorted(d['recordings'], key=lambda r: -r['started_ms']) if (lambda r: $1)(r)][0]"
}
# rec_cdr_any <oggetto>: un record della prima pagina del registro ha un
# passo recording con quell'oggetto.
rec_cdr_any_once() {
    [ "$(cdr_fetch cdr-rec "$acme_cookie")" = "200" ] &&
        [ "$(json_get /root/ui-cdr-rec.body "any(x['kind'] == 'recording' and x['subject'] == '$1' for r in d['rows'] for x in r['steps'])")" = "True" ]
}
rec_cdr_any() {
    wait_for 15 rec_cdr_any_once "$1"
}
# rec_steps <chiamato|caller:numero> <passi attesi>: i passi recording del
# record più recente, come (oggetto, regola|tasto), uguali all'elenco Python.
rec_steps() {
    if [ "${1#caller:}" != "$1" ]; then
        sv_cdr "$1" "sorted((x['subject'], x.get('detail')) for x in s('recording')) == $2"
    else
        ca_cdr "$1" "sorted((x['subject'], x.get('detail')) for x in s('recording')) == $2"
    fi
}

echo "-- 1. dati: audio, utenti, interni, code, ring group, rotte, telefoni"
rec_time=$(date +%s)
ui_status=$(ca_upload recavviso /root/benvenuto.wav)
check "POST /sounds recavviso -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "utenti privacy (acme e beta) e ascolto creati in MongoDB" mongo_rec utenti
check "esito della creazione: $(cat "$rec_relay_file" 2>/dev/null)" grep -qx 'utenti-registrazioni-creati' "$rec_relay_file"
rec_cookie=$(rec_login login-rec-privacy "$tenant_slug" privacy)
check "login di privacy (privacy-admin) in acme" test -n "$rec_cookie"
rec_ascolto_cookie=$(rec_login login-rec-ascolto "$tenant_slug" ascolto)
check "login di ascolto (solo CallRecordings: Lettura) in acme" test -n "$rec_ascolto_cookie"
rec_beta_cookie=$(rec_login login-rec-beta beta privacy)
check "login di privacy (privacy-admin) in beta" test -n "$rec_beta_cookie"
for x in 140 141 142 143 144 145; do
    check "interno $x creato" vk_ext "ph$x" "$x"
done
for pair in 142:record_mode=all 143:record_on_demand=true 145:record_mode=inbound; do
    ui_status=$(api rec-opt PUT "/$tenant_slug/extensions/${pair%%:*}/options" "$acme_cookie" "${pair#*:}")
    check "PUT /extensions/${pair%%:*}/options ${pair#*:} -> 200 (stato $ui_status: $(head -c 200 /root/ui-rec-opt.body))" \
        test "$ui_status" = "200"
done
ui_status=$(api rec-opt-get GET "/$tenant_slug/extensions/142" "$acme_cookie")
check "GET /extensions/142: record_mode all (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-rec-opt-get.body 'd["record_mode"]')" = "200 all"
for q in 640:141:true 641:142:true 642:145:false; do
    number=${q%%:*}
    member=${q#*:}
    member=${member%%:*}
    ui_status=$(api "rec-q-$number" POST "/$tenant_slug/queues" "$acme_cookie" \
        "number=$number&display_name=Rec+$number&strategy=ring_all&members=$member")
    check "POST /queues $number (membro $member) -> 201 (stato $ui_status)" test "$ui_status" = "201"
    ui_status=$(api_json "rec-qs-$number" PUT "/$tenant_slug/queues/$number/settings" "$acme_cookie" \
        "{\"display_name\":\"Rec $number\",\"strategy\":\"ring_all\",\"members\":[\"$member\"],\"announce_every_s\":0,\"agent_ring_s\":15,\"retry_s\":1,\"wrapup_s\":0,\"dynamic_agents\":[],\"record\":{\"enabled\":${q##*:},\"announce\":true,\"announce_sound\":null}}")
    check "PUT /queues/$number/settings (registrata: ${q##*:}) -> 200 (stato $ui_status: $(head -c 200 "/root/ui-rec-qs-$number.body"))" \
        test "$ui_status" = "200"
done
check "GET /queues/640: record acceso" \
    test "$(api rec-q-get GET "/$tenant_slug/queues/640" "$acme_cookie") $(json_get /root/ui-rec-q-get.body 'd["record"]["enabled"]')" = "200 True"
ui_status=$(api_json rec-rg POST "/$tenant_slug/ring-groups" "$acme_cookie" \
    '{"name":"recgruppo","number":"651","strategy":"all","members":[{"extension":"145"}],"ring_s":15,"no_answer":{"kind":"hangup","number":""}}')
check "POST /ring-groups recgruppo (651, membro 145) -> 201 (stato $ui_status: $(head -c 200 /root/ui-rec-rg.body))" test "$ui_status" = "201"
check "rotta DID 0612000041 -> 140" ca_did recin1 0612000041 extension 140
check "rotta DID 0612000043 -> coda 641" ca_did recin2 0612000043 queue 641
check "rotta DID 0612000044 -> 144" ca_did recin3 0612000044 extension 144
for route in recin1 recin2; do
    ui_status=$(api_json rec-route PUT "/$tenant_slug/inbound-routes/$route/record" "$acme_cookie" "$rec_json")
    check "PUT /inbound-routes/$route/record -> 200 (stato $ui_status: $(head -c 200 /root/ui-rec-route.body))" test "$ui_status" = "200"
done
ui_status=$(api rec-out POST "/$tenant_slug/outbound-routes" "$acme_cookie" \
    'name=recusc&priority=7&pattern=_55XXXX&strip=0&prepend=&trunk=prov')
check "POST /outbound-routes recusc _55XXXX -> 201 (stato $ui_status: $(head -c 200 /root/ui-rec-out.body))" test "$ui_status" = "201"
ui_status=$(api_json rec-route PUT "/$tenant_slug/outbound-routes/recusc/record" "$acme_cookie" "$rec_json")
check "PUT /outbound-routes/recusc/record -> 200 (stato $ui_status: $(head -c 200 /root/ui-rec-route.body))" test "$ui_status" = "200"
check "reload riuscito dopo le modifiche, entro 30 s" wait_for 30 reload_ok_since "$rec_time"
check "features.conf: automixmon su *1 e ygg_recdeny (bip d'errore)" \
    test "$(grep -cxE 'automixmon => \*1|ygg_recdeny => \*1,self,Playback,beeperr' /etc/yggdrasil/asterisk/features.conf)" = "2"
check "pjsip.conf: set_var YGG_OD=143 e YGG_REC_OUT=142" \
    test "$(grep -cxE 'set_var = (YGG_OD=143|YGG_REC_OUT=142)' /etc/yggdrasil/asterisk/pjsip.conf)" = "2"
check "cartella delle registrazioni del tenant yggdrasil:yggdrasil 700" owner_mode_is "$rec_root" "yggdrasil:yggdrasil 700"
for pair in 140:5081 141:5082 142:5083 143:5084 144:5085 145:5086; do
    check "telefono di ${pair%:*} avviato e registrato dalla porta ${pair#*:}" vk_start "ph${pair%:*}" "${pair#*:}"
    check "${pair%:*} risponde alle chiamate" vk "ph${pair%:*}" mode answer
    check "${pair%:*} manda il tono" vk "ph${pair%:*}" tone on
done
check "telefono rp del provider avviato (porta 5091)" sipp_relay prov pystart rp vmphone.py --pbx "$pbx" \
    --user=0699887766 --password=nessuna --port 5091 --name rp
check "telefono rx del provider avviato (porta 5092, nome «=SOMMA(1;2)»)" sipp_relay prov pystart rx vmphone.py \
    --pbx "$pbx" --user=+390699887711 --password=nessuna --port 5092 --name rx '--display==SOMMA(1;2)'
check "telefono ro del provider avviato (porta 5060, risponde al trunk)" sipp_relay prov pystart ro vmphone.py \
    --pbx "$pbx" --user=provider --password=nessuna --port 5060 --name ro
check "ro risponde alle chiamate" rec_prov ro mode answer
check "rp manda il tono" rec_prov rp tone on
check "rx manda il tono" rec_prov rx tone on
ui_status=$(api rec-settings GET "/$tenant_slug/settings/recordings" "$rec_cookie")
check "GET /settings/recordings: 30 giorni, nessun audio dell'avviso (stato $ui_status: $(head -c 200 /root/ui-rec-settings.body))" \
    test "$ui_status $(json_get /root/ui-rec-settings.body '(d["retention_days"], d["announce_sound"])')" = "200 (30, None)"
check "elenco delle registrazioni letto da privacy" rec_mark

echo "-- 2. rotta in entrata registrata, nessun audio del tenant: il bip al posto dell'avviso, un file"
ca_mark
check "rp chiama il DID 0612000041 (rotta recin1)" rec_prov rp call 0612000041
check "rp resta in linea" rec_prov rp sleep 7
check "rp chiude" rec_prov rp bye
check "log: il bip al chiamante prima del collegamento, nessun avviso della libreria" \
    test "$(ca_played_prompt beep && echo si) $(ca_prompt_count "$rec_sound")" = "si 0"
check "elenco: una registrazione della rotta recin1, interno 140, WAV mono 8 kHz 16 bit con durata e dimensione dei metadati" \
    rec_new 'pairs == [("inbound_route", "recin1")] and rs[0]["extensions"] == ["140"] and wav_ok(rs[0])'
check "file nella cartella del giorno (UTC) <linkedid>-<epoch>-r.wav, senza numeri di telefono nel nome" \
    test "$(find "$rec_root/$(date -u +%Y/%m/%d)" -name '*-r.wav' | wc -l) $(find "$rec_root" -name '*0699887766*' | wc -l)" = "1 0"
check "registro: un passo recording della rotta recin1 (regola)" rec_steps 0612000041 '[("recin1", "regola")]'
rec_inbound_id=$(rec_id 'r["origin"]["kind"] == "inbound_route"')
check "registrazione della rotta in entrata trovata (${rec_inbound_id:-nessuna})" test -n "$rec_inbound_id"

echo "-- 3. audio dell'avviso del tenant (Scrittura); ascolto non lo cambia"
rec_time=$(date +%s)
ui_status=$(api_json rec-settings-put PUT "/$tenant_slug/settings/recordings" "$rec_ascolto_cookie" \
    '{"retention_days":30,"announce_sound":"recavviso"}')
check "PUT /settings/recordings da ascolto (solo Lettura) -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(api_json rec-settings-put PUT "/$tenant_slug/settings/recordings" "$rec_cookie" \
    '{"retention_days":30,"announce_sound":"recavviso"}')
check "PUT /settings/recordings audio recavviso -> 200 (stato $ui_status: $(head -c 200 /root/ui-rec-settings-put.body))" \
    test "$ui_status" = "200"
check "reload riuscito dopo il cambio dell'audio, entro 30 s" wait_for 30 reload_ok_since "$rec_time"
sleep 2
check "elenco" rec_mark

echo "-- 4. coda registrata: avviso a chi chiama prima di Queue, il file è la conversazione con l'operatore"
ca_mark
check "144 chiama la coda 640" vk ph144 call 640
check "144 resta in linea (avviso, risposta di 141)" vk ph144 sleep 9
check "144 chiude" vk ph144 bye
check "log: l'avviso della libreria (percorso del tenant) a 144" ca_heard 144 "$rec_sound"
check "elenco: una registrazione della coda 640 (interni 141 e 144), WAV coerente" \
    rec_new 'pairs == [("queue", "640")] and sorted(rs[0]["extensions"]) == ["141", "144"] and wav_ok(rs[0])'
check "registro: un passo recording della coda 640" rec_steps caller:144 '[("640", "regola")]'
rec_queue_id=$(rec_id 'r["origin"]["kind"] == "queue" and r["origin"]["id"] == "640"')

echo "-- 5. rotta registrata -> coda registrata -> membro con regola «tutte»: un solo file e un solo passo, origine la rotta (Review Focus 1)"
check "elenco" rec_mark
ca_mark
check "rp chiama il DID 0612000043 (rotta recin2 -> coda 641 -> 142)" rec_prov rp call 0612000043
check "rp resta in linea" rec_prov rp sleep 9
check "rp chiude" rec_prov rp bye
check "log: un solo avviso (al chiamante, dalla rotta)" test "$(ca_prompt_count "$rec_sound")" = "1"
check "log: 142 (il membro) non sente l'avviso" not ca_played_on 142 "$rec_sound"
check "elenco: una sola registrazione, della rotta recin2" \
    rec_new 'pairs == [("inbound_route", "recin2")] and wav_ok(rs[0])'
check "registro: un solo passo recording, della rotta recin2" rec_steps 0612000043 '[("recin2", "regola")]'

echo "-- 6. rotta in uscita registrata: l'avviso al chiamato (A di Dial), il bip al chiamante, il file sul chiamato"
check "elenco" rec_mark
ca_mark
check "140 chiama 551234 (rotta recusc)" vk ph140 call 551234
check "140 resta in linea" vk ph140 sleep 6
check "140 chiude" vk ph140 bye
check "log: l'avviso della libreria al chiamato (il provider)" ca_played_prompt "$rec_sound"
check "log: il bip a 140" ca_heard 140 beep
check "elenco: una registrazione della rotta recusc, WAV coerente" \
    rec_new 'pairs == [("outbound_route", "recusc")] and wav_ok(rs[0])'
check "registro: un passo recording della rotta recusc" rec_steps caller:140 '[("recusc", "regola")]'
rec_outbound_id=$(rec_id 'r["origin"]["kind"] == "outbound_route"')
rec_outbound_linkedid=$(json_get /root/ui-rec-list.body "[r['linkedid'] for r in d['recordings'] if r['id'] == '$rec_outbound_id'][0]")

echo "-- 7. regola dell'interno fra interni: il chiamato sente l'avviso, il chiamante il bip; con la regola il *1 dà il bip d'errore"
check "elenco" rec_mark
ca_mark
check "143 (tasto) chiama 142 (regola «tutte»)" vk ph143 call 142
check "143 aspetta" vk ph143 sleep 2
check "143 preme *1" vk ph143 dtmf '*1'
check "143 aspetta" vk ph143 sleep 3
check "log: il bip d'errore (beeperr) a 143" ca_heard 143 beeperr
check "nessun tratto a richiesta in spool/monitor" rec_monitor_is 0
check "143 chiude" vk ph143 bye
check "log: l'avviso a 142 (chiamato)" ca_heard 142 "$rec_sound"
check "log: il bip a 143 (chiamante)" ca_heard 143 beep
check "elenco: una registrazione dell'interno 142, WAV coerente" \
    rec_new 'pairs == [("extension", "142")] and wav_ok(rs[0])'
check "elenco" rec_mark
ca_mark
check "142 (regola sulle chiamate che fa, YGG_REC_OUT) chiama 144" vk ph142 call 144
check "142 resta in linea" vk ph142 sleep 5
check "142 chiude" vk ph142 bye
check "log: l'avviso a 144 (chiamato)" ca_heard 144 "$rec_sound"
check "log: il bip a 142 (chiamante)" ca_heard 142 beep
check "elenco: una registrazione dell'interno 142, WAV coerente" \
    rec_new 'pairs == [("extension", "142")] and wav_ok(rs[0])'

echo "-- 8. tasto *1 del chiamante (X): avvio e arresto con il bip, un secondo tratto, file legati alla chiamata"
check "elenco" rec_mark
ca_mark
check "143 chiama 144" vk ph143 call 144
check "143 aspetta" vk ph143 sleep 2
check "143 preme *1 (avvio)" vk ph143 dtmf '*1'
check "un tratto in spool/monitor" wait_for 5 rec_monitor_is 1
rec_od_file=$(find "$rec_monitor" -maxdepth 1 -name '*-od.wav' | head -n 1)
check "il tratto cresce" rec_growing "$rec_od_file"
check "143 preme *1 (arresto)" vk ph143 dtmf '*1'
check "143 aspetta" vk ph143 sleep 2
check "dopo il secondo *1 il tratto è chiuso (non cresce)" rec_not_growing "$rec_od_file"
check "143 preme *1 (secondo tratto)" vk ph143 dtmf '*1'
check "due tratti in spool/monitor" wait_for 5 rec_monitor_is 2
check "143 aspetta" vk ph143 sleep 3
check "143 preme *1 (arresto)" vk ph143 dtmf '*1'
check "143 aspetta" vk ph143 sleep 1
check "143 chiude" vk ph143 bye
check "log: il bip a tutte e due le parti a ogni avvio e arresto (almeno 4 per parte)" \
    test "$(ca_played_on_count 143 beep)" -ge 4 -a "$(ca_played_on_count 144 beep)" -ge 4
check "nessun bip d'errore" not ca_played_on 143 beeperr
check "a chiamata chiusa i tratti lasciano spool/monitor" wait_for 20 rec_monitor_is 0
check "elenco: due tratti a richiesta di 143, stessa chiamata, WAV coerenti" \
    rec_new 'pairs == [("on_demand", "143"), ("on_demand", "143")] and len({r["linkedid"] for r in rs}) == 1 and all(wav_ok(r) for r in rs)'
check "registro: un passo recording per tratto (tasto, 143)" rec_steps caller:143 '[("143", "tasto"), ("143", "tasto")]'

echo "-- 9. tasto del chiamato (x): 144 chiama 143, *1 di 143; l'hangup handler del lato chiamato scrive il passo"
check "elenco" rec_mark
ca_mark
check "144 chiama 143" vk ph144 call 143
check "144 aspetta" vk ph144 sleep 2
check "143 (chiamato) preme *1" vk ph143 dtmf '*1'
check "un tratto in spool/monitor" wait_for 5 rec_monitor_is 1
check "143 aspetta" vk ph143 sleep 3
check "143 preme *1 (arresto)" vk ph143 dtmf '*1'
check "143 aspetta" vk ph143 sleep 1
check "144 (chiamante) chiude" vk ph144 bye
check "a chiamata chiusa il tratto lascia spool/monitor" wait_for 20 rec_monitor_is 0
check "elenco: un tratto a richiesta di 143, WAV coerente" \
    rec_new 'pairs == [("on_demand", "143")] and wav_ok(rs[0])'
check "registro: il passo recording del lato chiamato (tasto, 143)" rec_steps caller:144 '[("143", "tasto")]'

echo "-- 10. U() annidata: il membro con regola «in entrata» registra, il *1 del chiamante (X) diventa il bip d'errore"
for rec_target in 642:coda 651:ring-group; do
    check "elenco" rec_mark
    ca_mark
    check "143 (tasto) chiama ${rec_target#*:} ${rec_target%%:*} (membro 145)" vk ph143 call "${rec_target%%:*}"
    check "143 aspetta la risposta di 145" vk ph143 sleep 6
    check "log: l'avviso al membro 145 (U() del Dial, sys_recanswer)" ca_heard 145 "$rec_sound"
    check "143 preme *1" vk ph143 dtmf '*1'
    check "143 aspetta" vk ph143 sleep 3
    check "${rec_target#*:}: il bip d'errore (beeperr) a 143 (MASTER_CHANNEL ygg_recdeny)" ca_heard 143 beeperr
    check "${rec_target#*:}: nessun tratto a richiesta in spool/monitor" rec_monitor_is 0
    check "143 chiude" vk ph143 bye
    check "${rec_target#*:}: elenco: solo la registrazione dell'interno 145, WAV coerente" \
        rec_new 'pairs == [("extension", "145")] and wav_ok(rs[0])'
    check "${rec_target#*:}: registro: un passo recording dell'interno 145 (regola)" rec_steps caller:143 '[("145", "regola")]'
done

echo "-- 11. tratto a richiesta, poi trasferimento cieco verso la coda registrata: il tratto si chiude, parte la regola, *1 dà il bip d'errore (Review Focus 2)"
check "elenco" rec_mark
ca_mark
check "143 chiama 144" vk ph143 call 144
check "143 aspetta" vk ph143 sleep 2
check "143 preme *1 (tratto sul canale di 144)" vk ph143 dtmf '*1'
check "un tratto in spool/monitor" wait_for 5 rec_monitor_is 1
rec_od_file=$(find "$rec_monitor" -maxdepth 1 -name '*-od.wav' | head -n 1)
rec_linkedid=$(basename "$rec_od_file" | sed 's/-[0-9]*-od\.wav$//')
check "143 aspetta" vk ph143 sleep 2
check "143 trasferisce 144 alla cieca verso la coda 640 (REFER)" vk ph143 refer 640
# Dopo il 202 il PBX non chiude il dialogo di chi trasferisce: lo chiude il
# telefono, come un UA dopo un trasferimento cieco.
check "143 chiude il suo dialogo dopo il trasferimento" vk ph143 bye
check "144 aspetta l'avviso e la risposta di 141" vk ph144 sleep 7
rec_rule_file=$(find "$rec_root" -name "$rec_linkedid-*-r.wav" | head -n 1)
check "la regola della coda apre un file con il linkedid della chiamata (${rec_rule_file:-nessuno})" test -n "$rec_rule_file"
check "il tratto a richiesta è chiuso (StopMixMonitor della regola)" rec_not_growing "$rec_od_file"
check "il file della regola cresce" rec_growing "$rec_rule_file"
check "144 preme *1" vk ph144 dtmf '*1'
check "144 aspetta" vk ph144 sleep 3
check "log: il bip d'errore (beeperr) a 144" ca_heard 144 beeperr
check "nessun tratto nuovo in spool/monitor" rec_monitor_is 1
check "144 chiude" vk ph144 bye
check "a chiamata chiusa il tratto lascia spool/monitor" wait_for 20 rec_monitor_is 0
check "elenco: il tratto a richiesta di 143 e la registrazione della coda 640, stessa chiamata, WAV coerenti" \
    rec_new 'sorted(pairs) == [("on_demand", "143"), ("queue", "640")] and len({r["linkedid"] for r in rs}) == 1 and all(wav_ok(r) for r in rs)'
check "registro: il passo del tratto a richiesta e quello della coda sulla stessa chiamata" \
    rec_steps caller:143 '[("143", "tasto"), ("640", "regola")]'

echo "-- 12. sala 860 registrata: avviso a chi entra, registrazione dal primo nel bridge, riconnessione ARI, sala svuotata in attesa del moderatore, stop con il nome codificato"
rec_time=$(date +%s)
ui_status=$(api_json rec-sala POST "/$tenant_slug/conference-rooms" "$acme_cookie" \
    '{"number":"860","name":"registrata","user_pin":{"set":"1111"},"admin_pin":{"set":"9999"},"max_members":5,"wait_for_admin":true,"record":true,"record_announce_sound":"recavviso"}')
check "POST /conference-rooms 860 (registrata, avviso recavviso) -> 201 (stato $ui_status: $(head -c 200 /root/ui-rec-sala.body))" \
    test "$ui_status" = "201"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$rec_time"
sleep 2
# rec_room_files: registrazioni della sala ancora nello spool di Asterisk.
rec_room_files() {
    find "$rec_room_spool" -name 'conf-860-*.wav' 2>/dev/null
}
rec_room_count_is() {
    [ "$(rec_room_files | wc -l)" = "$1" ]
}
# rec_live <nome>: codice HTTP di GET /recordings/live/{nome} con il nome
# codificato per intero (/ -> %2F).
rec_encoded() {
    python3 -c 'import sys, urllib.parse; print(urllib.parse.quote(sys.argv[1], safe=""))' "$1"
}
rec_live() {
    ari_curl -o /dev/null -w '%{http_code}' "$ari_url/recordings/live/$(rec_encoded "$1")" || true
}
rec_room_name() {
    rec_room_files | head -n 1 | sed "s|^$rec_var/spool/recording/||; s|\.wav\$||"
}
check "elenco" rec_mark
ca_mark
check "143 chiama 860" vk ph143 call 860
check "143 aspetta conf-getpin" vk ph143 sleep 2
for i in 1 2 3; do
    check "143: PIN sbagliato $i" vk ph143 dtmf '0000#'
    check "143 aspetta" vk ph143 sleep 3
done
check "tre PIN sbagliati: il PBX chiude" vk ph143 waitbye 15
check "141 chiama 860" vk ph141 call 860
check "141 aspetta conf-getpin" vk ph141 sleep 2
check "141 compone il PIN partecipante" vk ph141 dtmf '1111#'
check "141 nel bridge di attesa" wait_for 15 sv_bridges "ygg-confwait-$tenant_slug-860" 1
check "log: l'avviso della sala (audio della libreria, sound:/percorso assoluto) a 141" ca_heard 141 "$rec_sound"
check "log: l'avviso non arriva a 143, respinto prima di entrare" not ca_played_on 143 "$rec_sound"
sleep 3
check "nessuna registrazione con la sola attesa del moderatore" rec_room_count_is 0
check "140 chiama 860" vk ph140 call 860
check "140 aspetta conf-getpin" vk ph140 sleep 2
check "140 compone il PIN moderatore" vk ph140 dtmf '9999#'
check "140 e 141 nel bridge della sala" wait_for 15 sv_bridges "ygg-conf-$tenant_slug-860" 2
check "log: l'avviso a 140" vk_prompt "$rec_sound"
check "un file della sala nello spool (spool/recording/acme/AAAA/MM/GG/conf-860-…)" wait_for 10 rec_room_count_is 1
rec_room_1=$(rec_room_name)
check "ARI: la registrazione $rec_room_1 è viva (GET /recordings/live, nome codificato)" test "$(rec_live "$rec_room_1")" = "200"
reconciled_before=$(sv_reconciled)
cut=$(sv_cut_ari "$(svc_pid)")
check "connessioni di yggdrasil verso ARI chiuse (chiuse: ${cut:-0})" test "${cut:-0}" -ge 1
check "yggdrasil si riconnette e riconcilia entro 30 s" wait_for 30 sv_reconciled_above "$reconciled_before"
check "dopo la riconnessione la registrazione è la stessa, ancora viva (nessun file nuovo)" \
    test "$(rec_live "$rec_room_1") $(rec_room_files | wc -l) $(rec_room_name)" = "200 1 $rec_room_1"
check "140 (moderatore) esce" vk ph140 bye
rec_wait_start=$SECONDS
check "141 torna nel bridge di attesa" wait_for 15 sv_bridges "ygg-confwait-$tenant_slug-860" 1
check "sala svuotata con 141 in attesa: il file lascia lo spool (raccolto da yggdrasil) entro 25 s" wait_for 25 rec_room_count_is 0
echo "   raccolta del primo file della sala dopo $((SECONDS - rec_wait_start)) s (la guardia scatta a 10 s)"
check "elenco: una registrazione della sala 860 con 140 e 141 e il linkedid, WAV coerente" \
    rec_new 'pairs == [("conference", "860")] and sorted(rs[0]["extensions"]) == ["140", "141"] and rs[0]["linkedid"] != "" and wav_ok(rs[0])'
check "elenco" rec_mark
ca_mark
check "140 rientra" vk ph140 call 860
check "140 aspetta conf-getpin" vk ph140 sleep 2
check "140 compone il PIN moderatore" vk ph140 dtmf '9999#'
check "140 e 141 di nuovo nel bridge della sala" wait_for 15 sv_bridges "ygg-conf-$tenant_slug-860" 2
check "una registrazione nuova al rientro" wait_for 10 rec_room_count_is 1
rec_room_2=$(rec_room_name)
check "il nome è nuovo ($rec_room_2)" test -n "$rec_room_2" -a "$rec_room_2" != "$rec_room_1"
check "141 parla" vk ph141 sleep 4
ui_status=$(ari_curl -o /dev/null -w '%{http_code}' -X POST "$ari_url/recordings/live/$(rec_encoded "$rec_room_2")/stop" || true)
check "ARI: POST /recordings/live/{nome con %2F}/stop -> 204 (stato $ui_status)" test "$ui_status" = "204"
rec_wait_start=$SECONDS
check "yggdrasil raccoglie il file a sala aperta (RecordingFinished) entro 25 s" wait_for 25 rec_room_count_is 0
echo "   raccolta del secondo file della sala dopo $((SECONDS - rec_wait_start)) s"
check "elenco: la seconda registrazione della sala, WAV coerente" \
    rec_new 'pairs == [("conference", "860")] and wav_ok(rs[0])'
check "141 esce" vk ph141 bye
check "140 esce" vk ph140 bye
check "nessun bridge della sala rimasto" wait_for 15 sv_no_bridge "ygg-conf-$tenant_slug-860"
check "nessun file della sala rimasto nello spool" rec_room_count_is 0
check "registro: il passo recording della sala per 141 (ammesso; YGG_CONF_REC messo via ARI)" \
    rec_steps caller:141 '[("860", "regola")]'
check "registro: nessun passo recording per 143 (respinto)" sv_cdr caller:143 '"recording" not in k'

echo "-- 13. elenco, ascolto e download con e senza permesso, mascheramento, audit, 404 fra tenant"
ui_status=$(api rec-admin GET "/$tenant_slug/recordings" "$acme_cookie")
check "mrossi (tenant-admin, CallRecordings: Nessuno): GET /recordings -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(api rec-admin GET "/$tenant_slug/recordings/$rec_inbound_id/audio" "$acme_cookie")
check "mrossi: GET /recordings/{id}/audio -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(api rec-ascolto GET "/$tenant_slug/recordings" "$rec_ascolto_cookie")
check "ascolto (senza PersonalData): il chiamante esterno mascherato, il numero assente dalla risposta (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-rec-ascolto.body "'•' in [r for r in d['recordings'] if r['id'] == '$rec_inbound_id'][0]['caller']") $(grep -c 0699887766 /root/ui-rec-ascolto.body)" = "200 True 0"
check "privacy (PersonalData): il chiamante esterno completo" \
    test "$(json_get /root/ui-rec-list.body "'0699887766' in [r for r in d['recordings'] if r['id'] == '$rec_inbound_id'][0]['caller']")" = "True"
rec_size_meta=$(json_get /root/ui-rec-list.body "[r['size_bytes'] for r in d['recordings'] if r['id'] == '$rec_inbound_id'][0]")
ui_status=$(api rec-audio GET "/$tenant_slug/recordings/$rec_inbound_id/audio" "$rec_cookie")
check "privacy: GET /recordings/{id}/audio -> 200 audio/wav, RIFF, la dimensione dei metadati (stato $ui_status)" \
    test "$ui_status $(header_values rec-audio content-type) $(head -c 4 /root/ui-rec-audio.body) $(rec_size /root/ui-rec-audio.body)" = "200 audio/wav RIFF $rec_size_meta"
ui_status=$(api rec-download GET "/$tenant_slug/recordings/$rec_inbound_id/download" "$rec_cookie")
check "privacy: GET /recordings/{id}/download -> 200 con Content-Disposition attachment (stato $ui_status: $(header_values rec-download content-disposition))" \
    test "$ui_status" = "200" -a -n "$(header_values rec-download content-disposition | grep -E '^attachment; filename="registrazione-[0-9]{4}-[0-9]{2}-[0-9]{2}-.+\.wav"$')"
ui_status=$(api rec-audio-2 GET "/$tenant_slug/recordings/$rec_inbound_id/audio" "$rec_ascolto_cookie")
check "ascolto: GET /recordings/{id}/audio -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "audit letto da MongoDB" mongo_rec audit
echo "   audit: $(tr '\n' '|' <"$rec_relay_file")"
check "audit: ascolto e download di privacy e ascolto di ascolto, con l'id della registrazione" \
    test "$(grep -cxE "recording\.(listen $rec_inbound_id privacy|download $rec_inbound_id privacy|listen $rec_inbound_id ascolto)" "$rec_relay_file")" -ge 3
check "audit: nessun numero di telefono" not grep -qE '0699887766|0612000041' "$rec_relay_file"
ui_status=$(api rec-beta GET "/beta/recordings/$rec_inbound_id" "$rec_beta_cookie")
check "beta (privacy-admin): GET /recordings/{id di acme} -> 404 (stato $ui_status)" test "$ui_status" = "404"
ui_status=$(api rec-beta GET "/beta/recordings/$rec_inbound_id/audio" "$rec_beta_cookie")
check "beta: GET /recordings/{id di acme}/audio -> 404 (stato $ui_status)" test "$ui_status" = "404"
ui_status=$(api rec-beta GET /beta/recordings "$rec_beta_cookie")
check "beta: elenco vuoto (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-rec-beta.body 'len(d["recordings"])')" = "200 0"

echo "-- 14. cancellazione manuale: 403 senza Scrittura; 204, file e metadati via, il passo del registro resta"
ui_status=$(api rec-del DELETE "/$tenant_slug/recordings/$rec_outbound_id" "$rec_ascolto_cookie")
check "ascolto: DELETE /recordings/{id} -> 403 (stato $ui_status)" test "$ui_status" = "403"
check "il file della rotta in uscita c'è (linkedid $rec_outbound_linkedid)" \
    test -n "$(find "$rec_root" -name "$rec_outbound_linkedid-*.wav" | head -n 1)"
ui_status=$(api rec-del DELETE "/$tenant_slug/recordings/$rec_outbound_id" "$rec_cookie")
check "privacy: DELETE /recordings/{id} -> 204 (stato $ui_status)" test "$ui_status" = "204"
ui_status=$(api rec-del GET "/$tenant_slug/recordings/$rec_outbound_id" "$rec_cookie")
check "GET /recordings/{id} cancellata -> 404 (stato $ui_status)" test "$ui_status" = "404"
check "il file è cancellato" test -z "$(find "$rec_root" -name "$rec_outbound_linkedid-*.wav" | head -n 1)"
check "registro: il passo recording della rotta recusc resta" rec_cdr_any recusc
check "audit letto da MongoDB" mongo_rec audit
check "audit: la cancellazione di privacy con l'id" grep -qxF "recording.delete $rec_outbound_id privacy" "$rec_relay_file"

echo "-- 15. esportazione CSV: un nome esterno che comincia come una formula e un numero +39; mascheramento e apostrofo"
check "rx (+390699887711, nome «=SOMMA(1;2)») chiama il DID 0612000044" rec_prov rx call 0612000044
check "rx resta in linea" rec_prov rx sleep 3
check "rx chiude" rec_prov rx bye
check "registro: la chiamata di rx a 0612000044" ca_cdr 0612000044 'r["answered_by"] == "144"'
rec_today=$(date +%F)
# rec_csv <file> <numeri visibili: si|no>: BOM, intestazione di 13 colonne,
# nessun campo che comincia come una formula senza l'apostrofo; con «si» la
# riga di rx ha '+39 0699887711 (spazi a parte) e '=SOMMA(1;2), con «no»
# nessuna traccia del numero e del nome di rx; qualche chiamata registrata
# («sì» nell'ultima colonna).
cat >/root/rec-csv.py <<'PYEOF'
import csv, io, sys

raw = open(sys.argv[1], "rb").read()
visible = sys.argv[2] == "si"
problems = []
if not raw.startswith(b"\xef\xbb\xbf"):
    problems.append("BOM mancante")
rows = list(csv.reader(io.StringIO(raw.decode("utf-8-sig")), delimiter=";"))
if not rows or len(rows[0]) != 13 or rows[0][-1] != "Registrata":
    problems.append(f"intestazione: {rows[:1]}")
for row in rows[1:]:
    for field in row:
        if field[:1] in ("=", "+", "-", "@", "\t", "\r"):
            problems.append(f"campo non neutralizzato: {field!r}")
if not any(row and row[-1] == "sì" for row in rows[1:]):
    problems.append("nessuna chiamata registrata")
text = raw.decode("utf-8-sig")
if visible:
    rx = [row for row in rows[1:] if any(f.replace(" ", "") == "'+390699887711" for f in row)]
    if not rx or "'=SOMMA(1;2)" not in rx[0]:
        problems.append(f"riga di rx: {rx[:1]}")
elif "0699887711" in text or "=SOMMA" in text:
    problems.append("numero o nome di rx in chiaro")
if problems:
    print("   csv:", "; ".join(problems[:5]))
    sys.exit(1)
PYEOF
ui_status=$(api rec-csv-admin GET "/$tenant_slug/cdr/export?from=$rec_today&to=$rec_today" "$acme_cookie")
check "mrossi (Cdr, senza PersonalData): GET /cdr/export -> 200 text/csv, file registro-chiamate-$tenant_slug-$rec_today-$rec_today.csv (stato $ui_status)" \
    test "$ui_status $(header_values rec-csv-admin content-type | cut -d';' -f1)" = "200 text/csv" -a \
    -n "$(header_values rec-csv-admin content-disposition | grep -F "filename=\"registro-chiamate-$tenant_slug-$rec_today-$rec_today.csv\"")"
check "CSV di mrossi: BOM, 13 colonne, formule neutralizzate, numero e nome di rx censurati" python3 /root/rec-csv.py /root/ui-rec-csv-admin.body no
ui_status=$(api rec-csv-registro GET "/$tenant_slug/cdr/export?from=$rec_today&to=$rec_today" "$registro_cookie")
check "registro (Cdr e PersonalData): GET /cdr/export -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "CSV di registro: '+390699887711 e '=SOMMA(1;2) con l'apostrofo, nessuna formula" python3 /root/rec-csv.py /root/ui-rec-csv-registro.body si
check "audit letto da MongoDB" mongo_rec audit
echo "   audit: $(grep '^cdr\.export' "$rec_relay_file" | tail -n 2 | tr '\n' '|')"
# Le date dei filtri sono gli istanti in RFC 3339 (inizio del giorno di «da»).
check "audit: due esportazioni (mrossi e registro) con il numero di righe e i filtri" \
    test "$(grep -cE "^cdr\.export righe=[1-9][0-9]*;numero=no;da=${rec_today}T[^;]*;a=[^;]+;direzione=;esito= (mrossi|registro)$" "$rec_relay_file")" -ge 2

echo "-- 16. cancellazione per scadenza: anteprima, giro della pulizia dopo il riavvio, file orfano"
check "una registrazione (coda 640, ${rec_queue_id:-nessuna}) finita 3 giorni fa" mongo_rec invecchia "$rec_queue_id"
check "esito: $(cat "$rec_relay_file" 2>/dev/null)" grep -qx 'invecchiate=1' "$rec_relay_file"
rec_queue_linkedid=$(json_get /root/ui-rec-list.body "[r['linkedid'] for r in d['recordings'] if r['id'] == '$rec_queue_id'][0]")
check "il file della coda 640 c'è (linkedid $rec_queue_linkedid)" test -n "$(find "$rec_root" -name "$rec_queue_linkedid-*-r.wav" | head -n 1)"
# Un file senza metadati più vecchio della conservazione: un orfano.
install -d -o yggdrasil -g yggdrasil -m 0700 "$rec_root/2020" "$rec_root/2020/01" "$rec_root/2020/01/01"
install -o yggdrasil -g yggdrasil -m 0644 /root/ui-rec-audio.body "$rec_root/2020/01/01/orfano-16l.wav"
# Con Python: il touch di BusyBox (alpine) non accetta date relative.
python3 -c 'import os, sys, time; t = time.time() - 3 * 86400; os.utime(sys.argv[1], (t, t))' \
    "$rec_root/2020/01/01/orfano-16l.wav"
rec_fetch
rec_total=$(json_get /root/ui-rec-list.body 'len(d["recordings"])')
ui_status=$(api_json rec-retention PUT "/$tenant_slug/settings/recordings" "$rec_cookie" '{"retention_days":1,"dry_run":true}')
check "anteprima della conservazione a 1 giorno: 1 registrazione da cancellare, nulla salvato (stato $ui_status: $(head -c 200 /root/ui-rec-retention.body))" \
    test "$ui_status $(json_get /root/ui-rec-retention.body 'd["preview"]')" = "200 1"
check "dopo l'anteprima la conservazione è ancora 30" \
    test "$(api rec-settings GET "/$tenant_slug/settings/recordings" "$rec_cookie") $(json_get /root/ui-rec-settings.body 'd["retention_days"]')" = "200 30"
ui_status=$(api_json rec-retention PUT "/$tenant_slug/settings/recordings" "$rec_cookie" '{"retention_days":0}')
check "conservazione 0 giorni: 422 (stato $ui_status)" test "$ui_status" = "422"
ui_status=$(api_json rec-retention PUT "/$tenant_slug/settings/recordings" "$rec_cookie" '{"retention_days":1}')
check "conservazione 1 giorno salvata (stato $ui_status)" test "$ui_status" = "200"
for name in ph140 ph141 ph142 ph143 ph144 ph145; do
    vk "$name" quit >/dev/null || true
done
for name in rp rx ro; do
    rec_prov "$name" quit >/dev/null || true
done
ast_cli "logger remove channel $ca_log" >/dev/null || true
old_main_pid=$(svc_pid)
old_asterisk_pid=$(asterisk_pid)
check "riavvio del servizio ($init_system): il primo giro della pulizia parte 60 s dopo l'avvio" svc_restart
check "nuovo processo principale e /healthz a 200 entro 60 s" wait_for 60 restarted_and_healthy "$old_main_pid"
check "nuovo Asterisk in esecuzione entro 120 s" wait_for 120 new_asterisk_running "$old_asterisk_pid"
main_pid=$(svc_pid)
pid_before=$(asterisk_pid)
rec_expired_gone() {
    [ "$(api rec-exp GET "/$tenant_slug/recordings/$rec_queue_id" "$rec_cookie")" = "404" ]
}
check "la registrazione scaduta non c'è più (GET -> 404) entro 150 s" wait_for 150 rec_expired_gone
check "il suo file è cancellato" test -z "$(find "$rec_root" -name "$rec_queue_linkedid-*-r.wav" | head -n 1)"
check "il file orfano più vecchio della conservazione è cancellato" test ! -e "$rec_root/2020/01/01/orfano-16l.wav"
rec_fetch
check "le altre registrazioni restano ($((rec_total - 1)))" \
    test "$(json_get /root/ui-rec-list.body 'len(d["recordings"])')" = "$((rec_total - 1))"
check "registro: i passi recording della coda 640 restano" rec_cdr_any 640

echo "-- 17. pulizia"
cleanup_rec_time=$(date +%s)
ui_status=$(api_json rec-retention PUT "/$tenant_slug/settings/recordings" "$rec_cookie" '{"retention_days":30,"announce_sound":""}')
check "conservazione di nuovo 30 giorni, avviso tolto (stato $ui_status)" test "$ui_status" = "200"
rec_fetch
for id in $(json_get /root/ui-rec-list.body '" ".join(r["id"] for r in d["recordings"])'); do
    ui_status=$(api x-rec DELETE "/$tenant_slug/recordings/$id" "$rec_cookie")
    check "DELETE registrazione $id (stato $ui_status)" test "$ui_status" = "204"
done
check "nessun file WAV rimasto nella cartella del tenant" test -z "$(find "$rec_root" -name '*.wav' | head -n 1)"
for x in recin1 recin2 recin3; do
    ui_status=$(api x-rotta DELETE "/$tenant_slug/inbound-routes/$x" "$acme_cookie")
    check "DELETE rotta $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
for path in outbound-routes/recusc conference-rooms/860 ring-groups/recgruppo queues/640 queues/641 queues/642 sounds/recavviso; do
    ui_status=$(api x-rec DELETE "/$tenant_slug/$path" "$acme_cookie")
    check "DELETE $path (stato $ui_status: $(head -c 120 /root/ui-x-rec.body))" test "$ui_status" = "204" -o "$ui_status" = "200"
done
for x in 140 141 142 143 144 145; do
    ui_status=$(api x-int DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$cleanup_rec_time"
check "nessun canale rimasto in Asterisk" wait_for 10 ari_channels_are_zero
rm -rf "$ca_log" /root/rec-new.py /root/rec-csv.py /root/rec-seen.txt /root/sv-cut-ari.py /root/sv-cdr.py \
    "$rec_relay_file" "$rec_root/2020"

else
    skip_section 16l
fi
if want 16m; then
echo "== 16m. sicurezza con SIPp: blocchi automatici e sblocco, reti fidate, scansione, reload con una chiamata in corso, login web, dietro proxy, reti ammesse, solo fidate, scadenza, controllo dell'hardening, rotazione di security.log"
# Gli IP dei container: $SIPP_PHONE_IP (telefoni, l'IP da bloccare),
# $SIPP_ALT_IP (secondo IP pulito: il suo trunk alt è stato cancellato in 16h)
# e $SIPP_PROVIDER_IP (trunk prov, sempre fidato: zona implicita). Interni
# nuovi: 170 (REGISTER dal container dei telefoni, porta 5077), 171 (dal
# container alt, porta 5090, risponde alla chiamata del caso 5) e 172 (reti
# ammesse: solo $SIPP_ALT_IP, porta 5091). Rotta in entrata «sicurezza»
# (DID 0612000070 -> 171). Tutto passa dalla REST di piattaforma
# /platform/security/... (sessione di piattaforma, da 127.0.0.1: loopback,
# sempre fidato). Il trunk reg della 16c ha l'host $SIPP_PHONE_IP: lo si
# cancella, altrimenti l'IP dei telefoni sarebbe un host di trunk, fidato e
# mai bloccato. Il servizio viene riavviato per il caso 6 (configurazione
# behind_proxy di breve durata) prima degli altri casi: il riavvio azzera
# anche la memoria delle autenticazioni riuscite (moltiplicatore ×4 della
# soglia di sip_password), così 5 password errate bastano.
# Soglie predefinite (spec §3 e scostamenti): sip_password 5 eventi
# (ChallengeResponseFailed con un account esistente, FailedACL delle reti
# ammesse, due per tentativo), sip_scan 3 account inesistenti distinti
# (InvalidAccountID), web_login 10 login falliti. Durata base 1 ora.
#
# Limiti della prova (scritti anche nel report del Task 10):
# - l'ACL globale risponde 403 senza scrivere eventi: le richieste respinte
#   non compaiono negli eventi;
# - caso 11: le righe che Asterisk scrive fra la copia e lo svuotamento di
#   security.log si perdono (pochi millisecondi, scritto in log_file.rs);
#   il primo account della scansione può cadere prima o dopo la rotazione,
#   dipende dal giro del supervisore (ogni 5 s).
sec_log=/var/log/yggdrasil/security.log
sec_acl=/etc/yggdrasil/asterisk/pjsip.conf
sec_badpass=passwordsbagliata16m
sec_spoof=203.0.113.9
# sec_get <nome> <percorso>: GET della REST di piattaforma; stampa il codice.
sec_get() {
    api "sec-$1" GET "$2" "$platform_cookie"
}
# sec_send <nome> <metodo> <percorso> [JSON]: modifica con la sessione di
# piattaforma; stampa il codice.
sec_send() {
    if [ $# -gt 3 ]; then
        api_json "sec-$1" "$2" "$3" "$platform_cookie" "$4"
    else
        api "sec-$1" "$2" "$3" "$platform_cookie"
    fi
}
# sec_ban_id <ip> <regola>: id del blocco attivo di <ip> con quella regola,
# o nulla.
sec_ban_id() {
    sec_get bans /platform/security/bans >/dev/null
    json_get /root/ui-sec-bans.body "next((b['id'] for b in d if b['ip'] == '$1' and b['rule'] == '$2'), '')"
}
sec_banned() {
    [ -n "$(sec_ban_id "$1" "$2")" ]
}
# sec_ban_field <ip> <regola> <espressione Python su b>.
sec_ban_field() {
    sec_get bans /platform/security/bans >/dev/null
    json_get /root/ui-sec-bans.body "next((($3) for b in d if b['ip'] == '$1' and b['rule'] == '$2'), '')"
}
# sec_not_banned <ip>: nessun blocco attivo per <ip>.
sec_not_banned() {
    [ "$(sec_get bans /platform/security/bans)" = "200" ] &&
        [ "$(json_get /root/ui-sec-bans.body "len([b for b in d if b['ip'] == '$1'])")" = "0" ]
}
# sec_unban <ip> <regola>: toglie il blocco attivo via REST (204).
sec_unban() {
    local id
    id=$(sec_ban_id "$1" "$2")
    [ -n "$id" ] && [ "$(sec_send unban DELETE "/platform/security/bans/$id")" = "204" ]
}
# sec_events <ip> <esito> [regola]: quanti eventi in memoria per <ip> con
# quell'esito (e quella regola).
sec_events() {
    sec_get events /platform/security/events >/dev/null
    json_get /root/ui-sec-events.body "len([e for e in d if e['ip'] == '$1' and e['outcome'] == '$2' and ('${3:-}' == '' or e['rule'] == '${3:-}')])"
}
sec_events_at_least() {
    local count
    count=$(sec_events "$1" "$2" "${4:-}")
    [ -n "$count" ] && [ "$count" -ge "$3" ]
}
# sec_add_network <rete> <zona>, sec_remove_network <rete>.
sec_add_network() {
    [ "$(sec_send rete POST /platform/security/networks "{\"network\":\"$1\",\"zone\":\"$2\",\"note\":\"prova 16m\"}")" = "201" ]
}
sec_remove_network() {
    [ "$(sec_send rete-via DELETE "/platform/security/networks/${1//\//%2F}")" = "204" ]
}
sec_acl_has() {
    grep -qxF -- "$1" "$sec_acl"
}
sec_acl_lacks() {
    ! grep -qxF -- "$1" "$sec_acl"
}
# Registrazioni con SIPp (vedi packaging/test/sipp/register-*.xml):
# sec_reg <tel|alt> <interno> <porta>: riuscita (200);
# sec_refused <tel|alt> <utente> <password> <porta>: rifiutata dopo la sfida
#   (401 o 403 alla REGISTER con le credenziali);
# sec_scan <tel|alt> <account inesistente> <porta>: due InvalidAccountID;
# sec_blocked <tel|alt> <interno> <porta>: 403 subito, senza sfida (ACL).
sec_reg() {
    local user="sec_user_$2" pass="sec_pass_$2"
    sipp_relay "$1" run 30 -sf /sipp/register.xml -s "${!user}" -au "${!user}" -ap "${!pass}" \
        -key contact_port "$3" -p "$3" -m 1 "$pbx"
}
sec_refused() {
    sipp_relay "$1" run 30 -sf /sipp/register-badpass.xml -s "$2" -au "$2" -ap "$3" \
        -key contact_port "$4" -p "$4" -m 1 "$pbx"
}
sec_scan() {
    sipp_relay "$1" run 30 -sf /sipp/register-unknown.xml -s "$2" -au "$2" -ap qualunque \
        -key contact_port "$3" -p "$3" -m 1 "$pbx"
}
sec_blocked() {
    local user="sec_user_$2" pass="sec_pass_$2"
    sipp_relay "$1" run 30 -sf /sipp/register-blocked.xml -s "${!user}" -au "${!user}" -ap "${!pass}" \
        -key contact_port "$3" -p "$3" -m 1 "$pbx"
}
sec_endpoint_loaded() {
    local user="sec_user_$1"
    ca_endpoint_loaded "${!user}"
}
# sec_ext <interno>: crea l'interno; utente e password SIP in
# sec_user_<interno> e sec_pass_<interno>.
sec_ext() {
    local status
    status=$(api "sec-int-$1" POST "/$tenant_slug/extensions" "$acme_cookie" "number=$1&display_name=Sicurezza+$1")
    [ "$status" = "201" ] || { echo "   POST interno $1 -> $status"; return 1; }
    printf -v "sec_user_$1" '%s' "$(json_get "/root/ui-sec-int-$1.body" 'd["sip_username"]')"
    printf -v "sec_pass_$1" '%s' "$(json_get "/root/ui-sec-int-$1.body" 'd["sip_password"]')"
}

echo "-- 0. dati: sessione di piattaforma, trunk reg tolto, interni, rotta; zone implicite e modo di security.log"
sec_time=$(date +%s)
ui_status=$(ui_request sec-login-piattaforma -X POST -H 'Content-Type: application/x-www-form-urlencoded' \
    --data 'username=root&password=password123' "$ui_base/platform/login")
check "login di piattaforma -> 200 (stato $ui_status)" test "$ui_status" = "200"
platform_cookie=$(header_values sec-login-piattaforma set-cookie | sed -n 's/^\(ygg_platform_session=[^;]*\).*/\1/p' | head -n 1)
check "cookie della sessione di piattaforma" test -n "$platform_cookie"
ui_status=$(api sec-x DELETE "/$tenant_slug/inbound-routes/registrato" "$acme_cookie")
check "DELETE rotta registrato (trunk reg) (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
ui_status=$(api sec-x DELETE "/$tenant_slug/trunks/reg" "$acme_cookie")
check "DELETE trunk reg (host $SIPP_PHONE_IP) (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
for x in 170 171 172; do
    check "interno $x creato" sec_ext "$x"
done
check "rotta DID 0612000070 -> 171" ca_did sicurezza 0612000070 extension 171
check "reload riuscito dopo le modifiche, entro 30 s" wait_for 30 reload_ok_since "$sec_time"
ui_status=$(sec_get reti /platform/security/networks)
check "GET /platform/security/networks: nessuna rete, implicite loopback e $SIPP_PROVIDER_IP/32 (trunk prov), non $SIPP_PHONE_IP (stato $ui_status: $(head -c 300 /root/ui-sec-reti.body))" \
    test "$ui_status $(json_get /root/ui-sec-reti.body "(len(d['entries']), '127.0.0.0/8' in [i['network'] for i in d['implicit']], '$SIPP_PROVIDER_IP/32' in [i['network'] for i in d['implicit']], '$SIPP_PHONE_IP/32' in [i['network'] for i in d['implicit']])")" \
    = "200 (0, True, True, False)"
ui_status=$(sec_get accesso /platform/security/access)
check "GET /platform/security/access: tutti per i tre servizi (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-sec-accesso.body '(d["sip"], d["web_tenant"], d["web_piattaforma"])')" \
    = "200 ('tutti', 'tutti', 'tutti')"
ui_status=$(sec_get impostazioni /platform/security/settings)
check "GET /platform/security/settings: soglie 5/3/10, durata base 3600 s (stato $ui_status: $(head -c 300 /root/ui-sec-impostazioni.body))" \
    test "$ui_status $(json_get /root/ui-sec-impostazioni.body '(d["sip_password"]["threshold"], d["sip_scan"]["threshold"], d["web_login"]["threshold"], d["ban_base_s"])')" \
    = "200 (5, 3, 10, 3600)"
cp /root/ui-sec-impostazioni.body /root/sec-impostazioni-iniziali.json
check "security.log yggdrasil:yggdrasil 600" owner_mode_is "$sec_log" "yggdrasil:yggdrasil 600"
check "logger.conf di Asterisk: security.log => [json]security" \
    grep -qxF "$sec_log => [json]security" /etc/yggdrasil/asterisk/logger.conf
check "modulo res_security_log.so in stato Running" module_is_running res_security_log.so
check "pjsip.conf senza [ygg-firewall] (nessuna rete, nessun blocco)" not grep -qxF '[ygg-firewall]' "$sec_acl"

echo "-- 6. login web sbagliato 10 volte: 403 anche con le credenziali giuste; X-Forwarded-For falsificato da un peer non fidato non sposta il blocco"
# Il pannello ascolta solo su 127.0.0.1 (loopback: sempre fidato). Per
# avere un client di rete: configurazione behind_proxy di breve durata su
# 0.0.0.0 con trusted_proxies = loopback, e richieste dall'IP di questo
# container ($PBX_IP), che non è un proxy fidato: il suo X-Forwarded-For
# va ignorato. Da 127.0.0.1 (proxy fidato) l'X-Forwarded-For vale.
cp -p "$config_file" /root/config.toml.16m
# Se un controllo fallisce prima del ripristino, il file torna com'era
# (stesso inode, proprietario e modo) prima della diagnostica.
restore_16m_config() {
    if [ -f /root/config.toml.16m ]; then
        cat /root/config.toml.16m >"$config_file" && rm -f /root/config.toml.16m
    fi
}
restore_on_exit=restore_16m_config
python3 - "$config_file" <<'PYEOF'
import sys
path = sys.argv[1]
text = open(path).read()
text = text.replace('mode = "direct_http"', 'mode = "behind_proxy"', 1)
text = text.replace('bind_addr = "127.0.0.1"', 'bind_addr = "0.0.0.0"\ntrusted_proxies = ["127.0.0.1/32", "::1/128"]', 1)
# Stesso file (stesso inode, proprietario e modo): solo il contenuto cambia.
with open(path, "w") as f:
    f.write(text)
PYEOF
check "config.toml in behind_proxy su 0.0.0.0, trusted_proxies loopback (root:yggdrasil 640)" \
    test "$(grep -cxE 'mode = "behind_proxy"|bind_addr = "0.0.0.0"|trusted_proxies = \["127.0.0.1/32", "::1/128"\]' "$config_file") $(stat -c '%U:%G %a' "$config_file")" \
    = "3 root:yggdrasil 640"
old_main_pid=$(svc_pid)
old_asterisk_pid=$(asterisk_pid)
check "riavvio del servizio ($init_system) in behind_proxy" svc_restart
check "nuovo processo principale e /healthz a 200 entro 60 s" wait_for 60 restarted_and_healthy "$old_main_pid"
check "nuovo Asterisk in esecuzione entro 120 s" wait_for 120 new_asterisk_running "$old_asterisk_pid"
check "ARI risponde 200 entro 60 s" wait_for 60 ari_info_is_200
sec_pbx_base="http://$PBX_IP:8080"
# sec_web <nome> <curl args…>: richiesta da $PBX_IP verso $PBX_IP:8080.
sec_web() {
    local name="$1"
    shift
    ui_request "$name" --interface "$PBX_IP" "$@"
}
sec_web_login() {
    sec_web "$1" "${login_form[@]}" "${@:3}" --data "tenant=$tenant_slug&username=mrossi&password=$2" \
        "$sec_pbx_base/api/tenant_login"
}
ui_status=$(sec_web_login sec-web-prima password123)
check "da $PBX_IP il login giusto passa prima dei tentativi (303, stato $ui_status)" test "$ui_status" = "303"
sec_web_statuses=""
for i in $(seq 1 10); do
    sec_web_statuses+="$(sec_web_login sec-web-errato "$sec_badpass" -H "X-Forwarded-For: $sec_spoof") "
done
check "10 login sbagliati da $PBX_IP con X-Forwarded-For: $sec_spoof: nessun 403 né 5xx (stati: $sec_web_statuses)" \
    not grep -qE '(^| )(403|5[0-9][0-9]|000) ' <<<"$sec_web_statuses"
check "blocco web_login di $PBX_IP entro 15 s" wait_for 15 sec_banned "$PBX_IP" web_login
check "il blocco ha ambito web, dura 3600 s, recidiva 0, senza autore" \
    test "$(sec_ban_field "$PBX_IP" web_login '(b["scope"], b["end"] - b["start"], b["recidive"], b["by"])')" = "('web', 3600, 0, None)"
check "nessun blocco per l'IP falsificato $sec_spoof" sec_not_banned "$sec_spoof"
ui_status=$(sec_web_login sec-web-giusto password123)
check "da $PBX_IP con le credenziali giuste: 403 (stato $ui_status)" test "$ui_status" = "403"
check "il 403 dice solo «Accesso non consentito da questa rete», senza cookie" \
    test "$(cat /root/ui-sec-web-giusto.body) $(header_values sec-web-giusto set-cookie | wc -l)" = "Accesso non consentito da questa rete 0"
ui_status=$(sec_web_login sec-web-falso password123 -H "X-Forwarded-For: $sec_spoof")
check "da $PBX_IP con X-Forwarded-For: $sec_spoof (peer non fidato, header ignorato): 403 (stato $ui_status)" \
    test "$ui_status" = "403"
ui_status=$(sec_web sec-web-pagina "$sec_pbx_base/$tenant_slug/login")
check "da $PBX_IP anche la pagina di login: 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(sec_web sec-web-salute "$sec_pbx_base/healthz")
check "da $PBX_IP /healthz resta raggiungibile (200, stato $ui_status)" test "$ui_status" = "200"
ui_status=$(ui_request sec-proxy-altro "${login_form[@]}" -H "X-Forwarded-For: $sec_spoof" \
    --data "tenant=$tenant_slug&username=mrossi&password=password123" "$ui_base/api/tenant_login")
check "dal proxy fidato (127.0.0.1) per il client $sec_spoof: login 303 (stato $ui_status)" test "$ui_status" = "303"
ui_status=$(ui_request sec-proxy-bloccato "${login_form[@]}" -H "X-Forwarded-For: $PBX_IP" \
    --data "tenant=$tenant_slug&username=mrossi&password=password123" "$ui_base/api/tenant_login")
check "dal proxy fidato (127.0.0.1) per il client $PBX_IP: 403 (stato $ui_status)" test "$ui_status" = "403"
check "eventi: 10 login falliti di $PBX_IP (9 contati, l'ultimo blocca), nessuno di $sec_spoof" \
    test "$(sec_events "$PBX_IP" contato web_login) $(sec_events "$PBX_IP" blocco web_login) $(sec_events "$sec_spoof" contato)" = "9 1 0"
check "sblocco di $PBX_IP via REST (204)" sec_unban "$PBX_IP" web_login
ui_status=$(sec_web_login sec-web-dopo password123)
check "da $PBX_IP dopo lo sblocco il login passa (303, stato $ui_status)" test "$ui_status" = "303"
cat /root/config.toml.16m >"$config_file"
check "config.toml di nuovo identico (direct_http su 127.0.0.1), root:yggdrasil 640" \
    test "$(cmp -s "$config_file" /root/config.toml.16m && echo identico) $(stat -c '%U:%G %a' "$config_file")" = "identico root:yggdrasil 640"
rm -f /root/config.toml.16m
restore_on_exit=""
old_main_pid=$(svc_pid)
old_asterisk_pid=$(asterisk_pid)
check "riavvio del servizio ($init_system) in direct_http" svc_restart
check "nuovo processo principale e /healthz a 200 entro 60 s" wait_for 60 restarted_and_healthy "$old_main_pid"
check "nuovo Asterisk in esecuzione entro 120 s" wait_for 120 new_asterisk_running "$old_asterisk_pid"
check "ARI risponde 200 entro 60 s" wait_for 60 ari_info_is_200
check "il pannello non ascolta più su $PBX_IP" test "$(sec_web sec-web-chiuso "$sec_pbx_base/healthz")" = "000"
for x in 170 171 172; do
    check "endpoint di $x caricato" wait_for 30 sec_endpoint_loaded "$x"
done

echo "-- 1. password sbagliata 5 volte dal telefono: IP bloccato (sip_password), REGISTER giusta rifiutata con 403; un altro IP si registra"
for i in 1 2 3 4 5; do
    check "tentativo $i: REGISTER di 170 da $SIPP_PHONE_IP con la password sbagliata rifiutata dopo la sfida" \
        sec_refused tel "$sec_user_170" "$sec_badpass" 5077
done
check "blocco sip_password di $SIPP_PHONE_IP in security_bans entro 15 s" wait_for 15 sec_banned "$SIPP_PHONE_IP" sip_password
check "il blocco ha ambito sip, dura 3600 s, recidiva 0" \
    test "$(sec_ban_field "$SIPP_PHONE_IP" sip_password '(b["scope"], b["end"] - b["start"], b["recidive"])')" = "('sip', 3600, 0)"
check "eventi: 4 contati e 1 blocco per $SIPP_PHONE_IP (sip_password)" \
    test "$(sec_events "$SIPP_PHONE_IP" contato sip_password) $(sec_events "$SIPP_PHONE_IP" blocco sip_password)" = "4 1"
check "pjsip.conf: [ygg-firewall] con deny = $SIPP_PHONE_IP/32 entro 15 s" wait_for 15 sec_acl_has "deny = $SIPP_PHONE_IP/32"
check "REGISTER di 170 (con la password giusta) da $SIPP_PHONE_IP: 403 senza sfida entro 30 s" \
    wait_for 30 sec_blocked tel 170 5077
check "171 si registra da $SIPP_ALT_IP (porta 5090)" sec_reg alt 171 5090
check "un blocco SIP non tocca il web: GET /$tenant_slug/login da 127.0.0.1 -> 200" \
    test "$(ui_request sec-web-sip "$ui_base/$tenant_slug/login")" = "200"

echo "-- 2. sblocco via REST: la registrazione torna a funzionare"
check "DELETE /platform/security/bans/{id} -> 204" sec_unban "$SIPP_PHONE_IP" sip_password
check "nessun blocco attivo per $SIPP_PHONE_IP" sec_not_banned "$SIPP_PHONE_IP"
check "lo storico dei 30 giorni tiene il blocco tolto" \
    test "$(sec_get storico '/platform/security/bans?history=true') $(json_get /root/ui-sec-storico.body "len([b for b in d if b['ip'] == '$SIPP_PHONE_IP' and b['rule'] == 'sip_password'])")" = "200 1"
check "170 si registra di nuovo da $SIPP_PHONE_IP entro 30 s" wait_for 30 sec_reg tel 170 5077
check "pjsip.conf: nessun deny per $SIPP_PHONE_IP" sec_acl_lacks "deny = $SIPP_PHONE_IP/32"

echo "-- 3. con $SIPP_PHONE_IP fra le reti fidate 10 password sbagliate non bloccano"
check "POST /platform/security/networks $SIPP_PHONE_IP/32 fidata -> 201" sec_add_network "$SIPP_PHONE_IP/32" fidata
sec_ignored_before=$(sec_events "$SIPP_PHONE_IP" ignorato_fidato)
for i in $(seq 1 10); do
    check "tentativo $i: REGISTER di 170 da $SIPP_PHONE_IP con la password sbagliata rifiutata dopo la sfida" \
        sec_refused tel "$sec_user_170" "$sec_badpass" 5077
done
check "eventi: 10 tentativi di $SIPP_PHONE_IP ignorati perché fidato, entro 10 s" \
    wait_for 10 sec_events_at_least "$SIPP_PHONE_IP" ignorato_fidato "$((sec_ignored_before + 10))"
check "nessun blocco per $SIPP_PHONE_IP" sec_not_banned "$SIPP_PHONE_IP"
check "170 si registra da $SIPP_PHONE_IP" sec_reg tel 170 5077
check "DELETE /platform/security/networks/$SIPP_PHONE_IP%2F32 -> 204" sec_remove_network "$SIPP_PHONE_IP/32"

echo "-- 4 e 5. scansione di 3 account inesistenti: blocco sip_scan; una chiamata in corso fra due IP non bloccati sopravvive al reload dell'ACL"
check "UAS di 171 in ascolto su $SIPP_ALT_IP:5090" sipp_relay alt start uas-171 -sf /sipp/uas.xml -p 5090 -m 1
check "il provider ($SIPP_PROVIDER_IP) chiama il DID 0612000070, 40 s, dalla porta 5064" \
    sipp_relay prov start sec-lunga -sf /sipp/call-noauth.xml -s 0612000070 -d 40000 -p 5064 -m 1 "$pbx"
check "la chiamata è in corso: 2 canali in Asterisk entro 15 s" wait_for 15 ari_channels_are 2
sec_reloads_before=$(status_field 'd["asterisk"]["reloads"]')
for account in sondaygg1 sondaygg2 sondaygg3; do
    check "REGISTER di $account (inesistente) da $SIPP_PHONE_IP rifiutata" sec_scan tel "$account" 5077
done
check "blocco sip_scan di $SIPP_PHONE_IP entro 15 s" wait_for 15 sec_banned "$SIPP_PHONE_IP" sip_scan
check "il blocco sip_scan ha ambito sip e recidiva 1 (secondo blocco SIP dell'IP in 24 ore): 7200 s" \
    test "$(sec_ban_field "$SIPP_PHONE_IP" sip_scan '(b["scope"], b["recidive"], b["end"] - b["start"])')" = "('sip', 1, 7200)"
check "pjsip.conf: deny = $SIPP_PHONE_IP/32 entro 15 s" wait_for 15 sec_acl_has "deny = $SIPP_PHONE_IP/32"
check "reload dell'ACL fatto (reloads oltre $sec_reloads_before) entro 15 s" wait_for 15 reloads_above "$sec_reloads_before"
check "REGISTER di 170 da $SIPP_PHONE_IP: 403 entro 30 s" wait_for 30 sec_blocked tel 170 5077
check "dopo il reload la chiamata è ancora in corso: 2 canali" ari_channels_are 2
check "la chiamata finisce normalmente (SIPp del provider: codice 0)" sipp_relay prov wait sec-lunga 60
check "171 ha risposto e ha ricevuto il BYE (SIPp di 171: codice 0)" sipp_relay alt wait uas-171 30
check "nessun canale rimasto" wait_for 10 ari_channels_are_zero
check "sblocco di $SIPP_PHONE_IP via REST" sec_unban "$SIPP_PHONE_IP" sip_scan

echo "-- 7. «Reti ammesse»: 172 si registra dalla rete ammessa ed è rifiutato da un'altra, anche con la password giusta"
sec_time=$(date +%s)
ui_status=$(api sec-ammesse PUT "/$tenant_slug/extensions/172/options" "$acme_cookie" "allowed_networks=$SIPP_ALT_IP/32")
check "PUT /extensions/172/options allowed_networks=$SIPP_ALT_IP/32 -> 200 (stato $ui_status: $(head -c 200 /root/ui-sec-ammesse.body))" \
    test "$ui_status" = "200"
check "GET /extensions/172: allowed_networks [$SIPP_ALT_IP/32]" \
    test "$(api sec-ammesse-get GET "/$tenant_slug/extensions/172" "$acme_cookie") $(json_get /root/ui-sec-ammesse-get.body 'd["allowed_networks"]')" \
    = "200 ['$SIPP_ALT_IP/32']"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$sec_time"
check "pjsip.conf: la sezione dell'endpoint di 172 ha deny = 0.0.0.0/0.0.0.0, deny = ::/0 e permit = $SIPP_ALT_IP/32" \
    python3 -c '
import sys
text, name, net = open(sys.argv[1]).read(), sys.argv[2], sys.argv[3]
section = text.split("[" + name + "]", 1)[1].split("\n[", 1)[0].splitlines()
need = ["deny = 0.0.0.0/0.0.0.0", "deny = ::/0", "permit = " + net]
sys.exit(0 if all(line in section for line in need) else 1)
' "$sec_acl" "$sec_user_172" "$SIPP_ALT_IP/32"
check "172 si registra da $SIPP_ALT_IP (porta 5091)" sec_reg alt 172 5091
sec_acl_before=$(sec_events "$SIPP_PHONE_IP" contato sip_password)
check "172 da $SIPP_PHONE_IP con la password giusta: rifiutato dopo la sfida (401)" \
    sec_refused tel "$sec_user_172" "$sec_pass_172" 5077
check "eventi: due FailedACL di $SIPP_PHONE_IP contati per sip_password, entro 10 s" \
    wait_for 10 sec_events_at_least "$SIPP_PHONE_IP" contato "$((sec_acl_before + 2))" sip_password
check "nessun blocco per $SIPP_PHONE_IP (soglia ×4: autenticazioni riuscite da quell'IP)" sec_not_banned "$SIPP_PHONE_IP"

echo "-- 8. «solo fidate» per SIP: un IP non fidato è rifiutato, uno fidato passa; il trunk prov resta ammesso"
ui_status=$(sec_send accesso PUT /platform/security/access '{"sip":"solo_fidate","web_tenant":"tutti","web_piattaforma":"tutti"}')
check "PUT /platform/security/access sip=solo_fidate -> 200 (stato $ui_status: $(head -c 200 /root/ui-sec-accesso.body))" \
    test "$ui_status" = "200"
check "pjsip.conf: deny = 0.0.0.0/0 e permit = $SIPP_PROVIDER_IP/32 (trunk prov) entro 15 s" \
    wait_for 15 sh -c 'grep -qxF "deny = 0.0.0.0/0" "$1" && grep -qxF "permit = $2/32" "$1"' sh "$sec_acl" "$SIPP_PROVIDER_IP"
check "REGISTER di 170 da $SIPP_PHONE_IP (non fidato): 403 entro 30 s" wait_for 30 sec_blocked tel 170 5077
check "REGISTER di 171 da $SIPP_ALT_IP (non fidato): 403" sec_blocked alt 171 5090
check "POST /platform/security/networks $SIPP_PHONE_IP/32 fidata -> 201" sec_add_network "$SIPP_PHONE_IP/32" fidata
check "pjsip.conf: permit = $SIPP_PHONE_IP/32 entro 15 s" wait_for 15 sec_acl_has "permit = $SIPP_PHONE_IP/32"
check "170 si registra da $SIPP_PHONE_IP (fidato) entro 30 s" wait_for 30 sec_reg tel 170 5077
ui_status=$(sec_send accesso PUT /platform/security/access '{"sip":"tutti","web_tenant":"tutti","web_piattaforma":"tutti"}')
check "PUT /platform/security/access sip=tutti -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "DELETE della rete fidata $SIPP_PHONE_IP/32 -> 204" sec_remove_network "$SIPP_PHONE_IP/32"
check "pjsip.conf senza deny = 0.0.0.0/0 entro 15 s" wait_for 15 sec_acl_lacks "deny = 0.0.0.0/0"
check "171 si registra di nuovo da $SIPP_ALT_IP entro 30 s" wait_for 30 sec_reg alt 171 5090

echo "-- 9. durata base di 1 minuto: il blocco scade e riapre l'accesso"
python3 -c '
import json, sys
d = json.load(open(sys.argv[1]))
d["ban_base_s"] = 60
print(json.dumps(d))
' /root/sec-impostazioni-iniziali.json >/root/sec-impostazioni-60.json
ui_status=$(sec_send impostazioni PUT /platform/security/settings "$(cat /root/sec-impostazioni-60.json)")
check "PUT /platform/security/settings ban_base_s=60 -> 200 (stato $ui_status: $(head -c 200 /root/ui-sec-impostazioni.body))" \
    test "$ui_status $(json_get /root/ui-sec-impostazioni.body 'd["ban_base_s"]')" = "200 60"
for account in sondaygg4 sondaygg5 sondaygg6; do
    check "REGISTER di $account (inesistente) da $SIPP_ALT_IP rifiutata" sec_scan alt "$account" 5090
done
check "blocco sip_scan di $SIPP_ALT_IP entro 15 s" wait_for 15 sec_banned "$SIPP_ALT_IP" sip_scan
check "il blocco dura 60 s (primo blocco dell'IP, recidiva 0)" \
    test "$(sec_ban_field "$SIPP_ALT_IP" sip_scan '(b["end"] - b["start"], b["recidive"])')" = "(60, 0)"
check "REGISTER di 171 da $SIPP_ALT_IP: 403 entro 30 s" wait_for 30 sec_blocked alt 171 5090
sec_expiry_start=$SECONDS
check "il blocco scade da solo entro 120 s" wait_for 120 sec_not_banned "$SIPP_ALT_IP"
echo "   blocco sparito dopo $((SECONDS - sec_expiry_start)) s"
check "pjsip.conf senza deny per $SIPP_ALT_IP entro 15 s" wait_for 15 sec_acl_lacks "deny = $SIPP_ALT_IP/32"
check "171 si registra di nuovo da $SIPP_ALT_IP entro 30 s" wait_for 30 sec_reg alt 171 5090
ui_status=$(sec_send impostazioni PUT /platform/security/settings "$(cat /root/sec-impostazioni-iniziali.json)")
check "impostazioni di nuovo quelle iniziali (durata base 3600 s, stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-sec-impostazioni.body 'd["ban_base_s"]')" = "200 3600"

echo "-- 11. rotazione di security.log oltre 10 MiB: nessun evento perso"
# Righe senza SecurityEvent (il lettore le salta) fino a 10 MiB e 1 KiB: il
# supervisore ruota al giro successivo (ogni 5 s). Il primo account della
# scansione arriva subito dopo il riempimento, gli altri due dopo la
# rotazione: il blocco sip_scan (3 account distinti) prova che il conteggio
# attraversa la rotazione.
rm -f "$sec_log.1"
python3 - "$sec_log" <<'PYEOF'
import os, sys
path = sys.argv[1]
line = b"[2026-12-02 00:00:00] SECURITY[1] res_security_log.c: riempimento della prova di rotazione\n"
target = 10 * 1024 * 1024 + 1024
size = os.path.getsize(path)
with open(path, "ab") as f:
    f.write(line * ((target - size) // len(line) + 1))
PYEOF
check "security.log oltre 10 MiB ($(stat -c %s "$sec_log") byte), sempre yggdrasil:yggdrasil 600" \
    test "$(stat -c %s "$sec_log")" -gt 10485760 -a "$(stat -c '%U:%G %a' "$sec_log")" = "yggdrasil:yggdrasil 600"
check "REGISTER di sondaygg7 (inesistente) da $SIPP_PHONE_IP rifiutata" sec_scan tel sondaygg7 5077
sec_rotated() {
    [ "$(stat -c %s "$sec_log.1" 2>/dev/null || echo 0)" -gt 10485760 ] && [ "$(stat -c %s "$sec_log")" -lt 1048576 ]
}
check "rotazione entro 20 s: security.log.1 oltre 10 MiB, security.log svuotato" wait_for 20 sec_rotated
check "security.log.1 yggdrasil:yggdrasil 600" owner_mode_is "$sec_log.1" "yggdrasil:yggdrasil 600"
# Nel formato [json] le virgolette del messaggio sono sotto escape.
echo "   sondaygg7 nel file ruotato: $(grep -cF 'AccountID=\"sondaygg7\"' "$sec_log.1" || true), nel file nuovo: $(grep -cF 'AccountID=\"sondaygg7\"' "$sec_log" || true)"
check "il primo account (sondaygg7) è nel file ruotato" grep -qF 'AccountID=\"sondaygg7\"' "$sec_log.1"
check "nessun blocco di $SIPP_PHONE_IP prima degli altri due account" sec_not_banned "$SIPP_PHONE_IP"
for account in sondaygg8 sondaygg9; do
    check "REGISTER di $account (inesistente) da $SIPP_PHONE_IP rifiutata" sec_scan tel "$account" 5077
done
check "blocco sip_scan di $SIPP_PHONE_IP entro 15 s: il primo account, prima della rotazione, è stato contato" \
    wait_for 15 sec_banned "$SIPP_PHONE_IP" sip_scan
check "sblocco di $SIPP_PHONE_IP via REST" sec_unban "$SIPP_PHONE_IP" sip_scan

echo "-- 12. AccountID forgiato: l'evento conta per chi lo manda, mai per un altro IP"
# pjsip decodifica i %XX dell'utente del From e res_security_log lo scrive
# senza escape (prova del 2026-12-02, al massimo 36 caratteri). Da
# $SIPP_ALT_IP (finestra sip_scan pulita dal blocco del caso 9; quella di
# $SIPP_PHONE_IP ha ancora gli account del caso 11): due account che
# aggiungono RemoteAddress di $SIPP_PHONE_IP (con il formato semplice e la
# prima RemoteAddress, tre di questi bloccavano la vittima) e uno con un
# ritorno a capo seguito da un SuccessfulAuth (con il formato semplice, una
# riga fisica forgiata). Con il formato [json] e l'ultima RemoteAddress i tre
# account contano per $SIPP_ALT_IP: blocco sip_scan per lui, niente per
# $SIPP_PHONE_IP.
sec_victim="IPV4%2F%2F$SIPP_PHONE_IP%2F"
sec_forged=("%22%2CRemoteAddress%3D%22$sec_victim" "%22%2CRemoteAddress%3D%22${sec_victim/IPV4/ipv4}"
    "%0ASecurityEvent%3D%22SuccessfulAuth%22")
check "account forgiati entro i 36 caratteri che Asterisk scrive (vittima di ${#SIPP_PHONE_IP} caratteri)" \
    test "$((24 + ${#SIPP_PHONE_IP}))" -le 36
# sec_ip_events_since <ip> <secondi epoch>: eventi di <ip> da quell'istante
# (la pagina tiene gli ultimi 500: un conteggio totale può anche scendere).
sec_ip_events_since() {
    sec_get events /platform/security/events >/dev/null
    json_get /root/ui-sec-events.body "len([e for e in d if e['ip'] == '$1' and e['at'] >= $2])"
}
# Gli eventi hanno l'ora in cui il lettore (un giro al secondo) li vede: si
# lascia passare quelli del caso 11 prima di fissare l'inizio.
sleep 3
sec_forged_start=$(date +%s)
# Una REGISTER respinta subito (403 dall'ACL, se il blocco arriva prima
# dell'ultimo account) fa fallire lo scenario: conta l'esito, non la singola.
for i in "${!sec_forged[@]}"; do
    if sec_scan alt "${sec_forged[$i]}" 5090; then
        echo "   account forgiato $((i + 1)): rifiutato dopo la sfida"
    else
        echo "   account forgiato $((i + 1)): respinto subito (blocco già attivo)"
    fi
done
check "blocco sip_scan di $SIPP_ALT_IP (il mittente vero) entro 15 s" wait_for 15 sec_banned "$SIPP_ALT_IP" sip_scan
check "nessun blocco per $SIPP_PHONE_IP (la vittima)" sec_not_banned "$SIPP_PHONE_IP"
check "eventi nuovi: almeno 3 per $SIPP_ALT_IP, nessuno per $SIPP_PHONE_IP" \
    test "$(sec_ip_events_since "$SIPP_ALT_IP" "$sec_forged_start")" -ge 3 -a "$(sec_ip_events_since "$SIPP_PHONE_IP" "$sec_forged_start")" -eq 0
# Il deny del caso 11 (sbloccato poco prima) esce con la rigenerazione
# distanziata dell'ACL.
check "pjsip.conf senza deny per $SIPP_PHONE_IP entro 15 s" wait_for 15 sec_acl_lacks "deny = $SIPP_PHONE_IP/32"
check "170 si registra da $SIPP_PHONE_IP entro 30 s" wait_for 30 sec_reg tel 170 5077
check "security.log: ogni riga con SecurityEvent è un oggetto JSON (nessuna riga fisica forgiata)" \
    python3 -c '
import json, sys
for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
    if "SecurityEvent" in line:
        json.loads(line)["logmsg"]["message"]
' "$sec_log"
check "sblocco di $SIPP_ALT_IP via REST" sec_unban "$SIPP_ALT_IP" sip_scan
check "pjsip.conf senza deny per $SIPP_ALT_IP entro 15 s" wait_for 15 sec_acl_lacks "deny = $SIPP_ALT_IP/32"

echo "-- 10. yggdrasil check-security: codice 0, nessun errore, solo gli avvisi attesi"
# Avvisi attesi sull'installazione di prova: nessuno (direct_http su
# 127.0.0.1, ARI su 127.0.0.1, AMI spento, file 0600/0640, canale security
# letto, rilevamento acceso, password generate, nessuna rete fidata,
# piattaforma inizializzata, servizio non root con NoNewPrivs). Elenco degli
# id ammessi come avviso, separati da spazi:
sec_expected_warnings=""
check "reti, accesso e blocchi di nuovo vuoti prima del controllo" \
    test "$(sec_get reti /platform/security/networks) $(json_get /root/ui-sec-reti.body 'len(d["entries"])') $(sec_get bans /platform/security/bans) $(json_get /root/ui-sec-bans.body 'len(d)')" \
    = "200 0 200 0"
check_status=0
"$tui_bin" check-security --config "$config_file" >/root/check-security.out 2>&1 || check_status=$?
sed 's/^/   | /' /root/check-security.out
check "yggdrasil check-security --config $config_file: codice 0 (codice $check_status)" test "$check_status" -eq 0
check "check-security: 17 controlli (il 16 «SIP cifrato» del pezzo 4 e il 17 «TFTP» del pezzo 5 della Fase 3), nessun errore" \
    test "$(grep -cE '^\[(ok|avviso|errore)\] [0-9]+\. ' /root/check-security.out) $(grep -c '^\[errore\]' /root/check-security.out || true)" = "17 0"
sec_unexpected=$(sed -n 's/^\[avviso\] \([0-9]*\)\..*/\1/p' /root/check-security.out | while read -r id; do
    case " $sec_expected_warnings " in *" $id "*) ;; *) echo "$id" ;; esac
done | tr '\n' ' ')
check "check-security: solo gli avvisi attesi (${sec_expected_warnings:-nessuno}; inattesi: ${sec_unexpected:-nessuno})" \
    test -z "$sec_unexpected"
ui_status=$(sec_get controllo /platform/security/check)
check "GET /platform/security/check: 17 esiti, nessun errore (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-sec-controllo.body '(len(d), len([c for c in d if c["level"] == "errore"]))')" = "200 (17, 0)"

echo "-- privacy: nessun AccountID di prova e nessuna password nel log del servizio, in security_bans e in platform_audit"
check "security_bans e platform_audit letti da MongoDB" mongo_rec sicurezza
sed 's/^/   | /' "$rec_relay_file"
check "security_bans: i blocchi della prova ($SIPP_PHONE_IP, $SIPP_ALT_IP, $PBX_IP)" \
    test "$(grep -cE "^ban .*\"ip\":\"($SIPP_PHONE_IP|$SIPP_ALT_IP|$PBX_IP)\"" "$rec_relay_file")" -ge 5
for action in security.network.add security.network.remove security.access.set security.ban.remove security.settings.set; do
    check "platform_audit: $action con l'IP del client (127.0.0.1)" \
        grep -q "^audit .*\"action\":\"$action\".*\"ip\":\"127.0.0.1\"" "$rec_relay_file"
done
# Etichette e valori: le password non si stampano.
sec_private_labels=("utente SIP di 170" "utente SIP di 172" "account inesistenti sondaygg*"
    "password sbagliata" "password SIP di 170" "password SIP di 172" "parola AccountID")
sec_private_values=("$sec_user_170" "$sec_user_172" sondaygg "$sec_badpass" "$sec_pass_170" "$sec_pass_172" AccountID)
for i in "${!sec_private_values[@]}"; do
    check "${sec_private_labels[$i]}: assente da security_bans e platform_audit" \
        not grep -qF -- "${sec_private_values[$i]}" "$rec_relay_file"
    check "${sec_private_labels[$i]}: assente dal log del servizio" absent_from_logs "${sec_private_values[$i]}"
done

echo "-- pulizia"
cleanup_sec_time=$(date +%s)
ui_status=$(api sec-x DELETE "/$tenant_slug/inbound-routes/sicurezza" "$acme_cookie")
check "DELETE rotta sicurezza (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
for x in 170 171 172; do
    ui_status=$(api sec-x DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$cleanup_sec_time"
check "pjsip.conf senza [ygg-firewall]" not grep -qxF '[ygg-firewall]' "$sec_acl"
rm -f /root/sec-impostazioni-iniziali.json /root/sec-impostazioni-60.json /root/check-security.out "$sec_log.1"
# Il servizio è stato riavviato nel caso 6: le sezioni successive
# confrontano con questi PID.
main_pid=$(svc_pid)
pid_before=$(asterisk_pid)

else
    skip_section 16m
fi
if want 16n; then
echo "== 16n. backup e ripristino: disattivati di default, backup manuale e pianificato, ripristino di un tenant a caldo, ripristino completo a freddo, file manomesso, migrazione sconosciuta, check-security"
# Spec §9 (Fase 2, pezzo 8). Il servizio gira per tutta la sezione, salvo la
# finestra del caso 6 (ripristino completo a freddo). Interni nuovi: 180
# (telefono SIPp sulla porta 5095, PIN della segreteria) e 181 (destinazione
# di una rotta). Rotta in entrata «bk16n» (DID 0612000090 -> 180) e audio
# «provabackup» (WAV). Tutto passa dalla REST di piattaforma
# /platform/backup/... (sessione di piattaforma da 127.0.0.1) e da quella del
# tenant acme. Da MongoDB si leggono solo impronte e indici e si cancella il
# DB del tenant (mongo_rec impronta, indici, elimina: vedi recordings_js in
# install-test.sh).
#
# Casi (numerazione del §9; i casi 7 e 8 girano dentro la finestra del 6, a
# servizio fermo e con il DB del tenant già cancellato, così «senza toccare
# nulla» si verifica davvero; il ripristino vero del caso 6 viene dopo):
#   0. backup interni disattivati di default: nessuna cartella, nessuna chiave,
#      check-security ok con la nota;
#   1. backup manuale da REST, modi dei file, nessuna password nel file;
#   2. modifiche (interno, rotta, audio, PIN) e ripristino del tenant da REST;
#   3. il secondo tenant non cambia;
#   4. backup «prima del ripristino» presente;
#   5. backup pianificato (attivato, ora a un minuto avanti, al più 3 minuti);
#   6. ripristino completo a freddo come utente yggdrasil, da root rifiutato;
#   7. file manomesso: rifiutato senza toccare nulla;
#   8. migrazione inventata nel manifesto: rifiutata con il nome;
#   9. check-security: nessun errore, avviso sulla chiave non salvata.
#
# Limiti della prova: il caso 8 ha bisogno di age e age-keygen 1.3 o più
# recenti (identità post-quantistiche): install-test.sh li copia in /relay/age
# (YGGDRASIL_AGE_DIR o PATH dell'host). Il caso 5 dipende dal fuso del
# container (l'ora locale del servizio è quella di `date`).
bk_dir=/var/lib/yggdrasil/backups
bk_keys=$bk_dir/chiavi.age-identity
bk_port=5095
bk_did=0612000090
bk_sound=provabackup
bk_sound_file="/var/lib/yggdrasil/asterisk/sounds/$tenant_slug/$bk_sound.wav"
bk_tmp=/var/tmp/bk16n
rm -rf "$bk_tmp"
mkdir -p "$bk_tmp"

# bk_get: GET /platform/backup; il corpo in /root/ui-bk-stato.body.
bk_get() {
    api bk-stato GET /platform/backup "$platform_cookie"
}
# bk_state <espressione Python su d>: valore dallo stato dei backup.
bk_state() {
    [ "$(bk_get)" = "200" ] || return 0
    json_get /root/ui-bk-stato.body "$1"
}
# bk_state_is <espressione> <valore atteso>.
bk_state_is() {
    [ "$(bk_state "$1")" = "$2" ]
}
# bk_send <nome> <metodo> <percorso> [JSON]: modifica con la sessione di
# piattaforma; stampa il codice.
bk_send() {
    if [ $# -gt 3 ]; then
        api_json "bk-$1" "$2" "$3" "$platform_cookie" "$4"
    else
        api "bk-$1" "$2" "$3" "$platform_cookie"
    fi
}
# bk_cli <nome> <comando…>: il comando come utente di servizio (runuser; su
# Alpine su -s /bin/sh), stdin vuoto, stdout in /root/bk-<nome>.out e stderr
# in /root/bk-<nome>.err; stampa il codice d'uscita.
bk_cli() {
    local name="$1" status=0
    shift
    if [ "$pkg_family" = apk ]; then
        timeout 300 su -s /bin/sh yggdrasil -c "$(printf '%q ' "$@")" \
            </dev/null >"/root/bk-$name.out" 2>"/root/bk-$name.err" || status=$?
    else
        timeout 300 runuser -u yggdrasil -- "$@" \
            </dev/null >"/root/bk-$name.out" 2>"/root/bk-$name.err" || status=$?
    fi
    echo "$status"
}
# bk_root <nome> <comando…>: lo stesso comando da root.
bk_root() {
    local name="$1" status=0
    shift
    timeout 300 "$@" </dev/null >"/root/bk-$name.out" 2>"/root/bk-$name.err" || status=$?
    echo "$status"
}
# bk_show <nome>: stdout e stderr del comando, indentati (il comando che
# stampa la chiave non passa da qui).
bk_show() {
    sed 's/^/   | /' "/root/bk-$1.out" "/root/bk-$1.err"
}
# bk_mongo <operazione> <argomento> <file>: risposta di mongo_rec in <file>.
bk_mongo() {
    mongo_rec "$1" "$2" && cp "$rec_relay_file" "$3"
}
# bk_snapshot <nome>: impronta e indici dei database di prova, in
# /root/bk16n/<nome>-{acme,beta,control,indici}.txt.
bk_snapshot() {
    bk_mongo impronta tenant_acme "$bk_tmp/$1-acme.txt" &&
        bk_mongo impronta tenant_beta "$bk_tmp/$1-beta.txt" &&
        bk_mongo impronta yggdrasil_control:tenants "$bk_tmp/$1-control.txt" &&
        bk_mongo indici tenant_acme "$bk_tmp/$1-indici.txt"
}
# bk_snapshot_ok <nome>: le quattro fotografie sono risposte vere.
bk_snapshot_ok() {
    grep -q '^collezioni=' "$bk_tmp/$1-acme.txt" "$bk_tmp/$1-beta.txt" "$bk_tmp/$1-control.txt" &&
        grep -q '^indici-di=' "$bk_tmp/$1-indici.txt"
}
# bk_same <a> <b> <parte>: due fotografie uguali.
bk_same() {
    [ -s "$bk_tmp/$1-$3.txt" ] && cmp -s "$bk_tmp/$1-$3.txt" "$bk_tmp/$2-$3.txt" && return 0
    diff "$bk_tmp/$1-$3.txt" "$bk_tmp/$2-$3.txt" | sed 's/^/   | /' | head -40 >&2
    return 1
}
# bk_same_but_pins <a> <b> <parte>: come bk_same, senza voicemail_written_pins.
bk_same_but_pins() {
    [ -s "$bk_tmp/$1-$3.txt" ] || return 1
    diff <(grep -v '^voicemail_written_pins ' "$bk_tmp/$1-$3.txt") \
        <(grep -v '^voicemail_written_pins ' "$bk_tmp/$2-$3.txt") | sed 's/^/   | /' | head -40 >&2
    [ "${PIPESTATUS[0]}" = 0 ]
}
# bk_same_all <a> <b>: tenant_acme, tenant_beta e tenants uguali.
bk_same_all() {
    bk_same "$1" "$2" acme && bk_same "$1" "$2" beta && bk_same "$1" "$2" control
}
# bk_acme_present: tenant_acme ha delle collezioni.
bk_acme_present() {
    bk_mongo impronta tenant_acme "$bk_tmp/presente.txt" && ! grep -qx 'collezioni=0' "$bk_tmp/presente.txt"
}
bk_acme_absent() {
    bk_mongo impronta tenant_acme "$bk_tmp/assente.txt" && grep -qx 'collezioni=0' "$bk_tmp/assente.txt"
}
# bk_login_admin / bk_login_platform / bk_login_beta: nuova sessione (il
# ripristino completo invalida le sessioni web).
bk_login_admin() {
    ui_request bk-login-admin "${login_form[@]}" -H "Origin: $ui_base" -H 'Sec-Fetch-Site: same-origin' \
        --data "tenant=$tenant_slug&username=mrossi&password=password123" "$ui_base/api/tenant_login" >/dev/null
    acme_cookie=$(session_cookie bk-login-admin)
    admin_cookie="$acme_cookie"
    [ -n "$acme_cookie" ]
}
bk_login_platform() {
    ui_request bk-login-piattaforma -X POST -H 'Content-Type: application/x-www-form-urlencoded' \
        --data 'username=root&password=password123' "$ui_base/platform/login" >/dev/null
    platform_cookie=$(header_values bk-login-piattaforma set-cookie | sed -n 's/^\(ygg_platform_session=[^;]*\).*/\1/p' | head -n 1)
    [ -n "$platform_cookie" ]
}
bk_login_beta() {
    ui_request bk-login-beta -X POST -H 'Content-Type: application/x-www-form-urlencoded' \
        --data 'username=mrossi&password=password123' "$ui_base/beta/login" >/dev/null
    beta_cookie=$(session_cookie bk-login-beta)
    [ -n "$beta_cookie" ]
}
bk_login_all() {
    bk_login_platform && bk_login_admin && bk_login_beta
}
# bk_admin_ok: l'amministratore di acme entra e legge l'interno 180 (il tenant
# non è più sospeso).
bk_admin_ok() {
    bk_login_admin && [ "$(api bk-ext GET "/$tenant_slug/extensions/180" "$acme_cookie")" = "200" ]
}
# bk_ext_field <campo>: campo dell'interno 180.
bk_ext_field() {
    api bk-ext GET "/$tenant_slug/extensions/180" "$acme_cookie" >/dev/null
    json_get /root/ui-bk-ext.body "d[\"$1\"]"
}
# bk_register <utente> <password>: REGISTER di 180 dal container dei telefoni.
bk_register() {
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$1" -au "$1" -ap "$2" \
        -key contact_port "$bk_port" -p "$bk_port" -m 1 "$pbx"
}
bk_route_destination() {
    api bk-rotta GET "/$tenant_slug/inbound-routes/bk16n" "$acme_cookie" >/dev/null
    json_get /root/ui-bk-rotta.body 'd["destination"]["number"]'
}
# bk_names <tipo>: i nomi dei file dello stato dei backup di quel tipo.
bk_names() {
    bk_state "' '.join(f['nome'] for f in d['file'] if f['tipo'] == '$1')"
}
bk_has_kind() {
    [ -n "$(bk_names "$1")" ]
}
# bk_stopped: servizio e Asterisk spenti.
bk_stopped() {
    [ -z "$(svc_pid)" ] && [ -z "$(asterisk_pid)" ]
}
# bk_up: il servizio riparte e torna sano, con Asterisk e ARI.
bk_up() {
    svc_start &&
        wait_for 60 health_is_200 &&
        wait_for 120 new_asterisk_running "" &&
        wait_for 60 ari_info_is_200
}
# bk_check_security <nome>: check-security da root; stampa il codice; l'uscita
# in /root/bk-<nome>.out.
bk_check_security() {
    local status=0
    "$tui_bin" check-security --config "$config_file" >"/root/bk-$1.out" 2>&1 || status=$?
    echo "$status"
}
# bk_check13 <file>: la riga del controllo 13 (backup), o nulla.
bk_check13() {
    grep -E '^\[(ok|avviso|errore)\] 13\. ' "$1" | head -n 1 || true
}
# bk_age_dir: la cartella con age e age-keygen (PATH o /relay/age).
bk_age_dir() {
    local d
    for d in "$(dirname "$(command -v age 2>/dev/null || echo /nonesiste/age)")" /relay/age; do
        if [ -x "$d/age" ] && [ -x "$d/age-keygen" ]; then
            echo "$d"
            return 0
        fi
    done
    return 1
}

cat >"$bk_tmp/migrazione.py" <<'PYEOF'
# Costruisce il backup del caso 8: copia il tar.gz in chiaro cambiando solo il
# manifesto (aggiunge una migrazione che il binario non conosce al primo DB).
import io, json, sys, tarfile

src, dst, name = sys.argv[1:4]
with tarfile.open(src, "r:gz") as tin, tarfile.open(dst, "w:gz", format=tarfile.GNU_FORMAT) as tout:
    for member in tin:
        data = tin.extractfile(member).read() if member.isfile() else None
        if member.name == "manifest.json":
            manifest = json.loads(data)
            manifest["databases"][0]["migrations"].append(name)
            data = json.dumps(manifest).encode()
            member.size = len(data)
        tout.addfile(member, io.BytesIO(data) if data is not None else None)
PYEOF
cat >"$bk_tmp/manomissione.py" <<'PYEOF'
# Cambia un byte a metà del file.
import sys

path = sys.argv[1]
data = bytearray(open(path, "rb").read())
data[len(data) // 2] ^= 0xFF
open(path, "wb").write(bytes(data))
PYEOF

echo "-- 0. backup interni disattivati di default: nessuna cartella, nessuna chiave, check-security ok con la nota"
check "nessuna cartella dei backup creata dal servizio ($bk_dir)" test ! -e "$bk_dir"
ui_status=$(bk_get)
check "GET /platform/backup -> 200 (stato $ui_status: $(head -c 300 /root/ui-bk-stato.body))" test "$ui_status" = "200"
check "impostazioni predefinite: pianificato spento, 02:30, 7 backup, segreterie incluse" \
    test "$(json_get /root/ui-bk-stato.body '(d["impostazioni"]["pianificato"], d["impostazioni"]["ora"], d["impostazioni"]["conserva"], d["impostazioni"]["includi_segreterie"])')" \
    = "(False, '02:30', 7, True)"
check "nessun backup, nessun esito, chiave non salvata" \
    test "$(json_get /root/ui-bk-stato.body '(len(d["file"]), d["ultimo_esito"], d["chiave_salvata"])')" = "(0, None, False)"
check "leggere lo stato non crea né la cartella né la chiave" test ! -e "$bk_dir" -a ! -e "$bk_keys"
check "nessun file di chiavi altrove sotto /var/lib/yggdrasil" \
    test -z "$(find /var/lib/yggdrasil -name 'chiavi.age-identity' 2>/dev/null | head -n 1)"
bk_status=$(bk_check_security check-iniziale)
sed 's/^/   | /' /root/bk-check-iniziale.out
check "check-security: codice 0 (codice $bk_status)" test "$bk_status" = "0"
check "check-security: il controllo 13 (backup) è ok ($(bk_check13 /root/bk-check-iniziale.out))" \
    test "$(bk_check13 /root/bk-check-iniziale.out | cut -c1-4)" = "[ok]"
ui_status=$(sec_get controllo /platform/security/check)
check "GET /platform/security/check: backup ok con la nota «backup interni disattivati» (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-sec-controllo.body "[(c['level'], 'backup interni disattivati' in (c['title'] + ' ' + c['remedy']).lower()) for c in d if c['id'] == 13]")" \
    = "200 [('ok', True)]"
check "anche dopo il controllo nessuna cartella né chiave" test ! -e "$bk_dir" -a ! -e "$bk_keys"

echo "-- dati: interni 180 e 181, rotta, audio, PIN della segreteria, telefono SIPp"
bk_time=$(date +%s)
ui_status=$(api bk-int-180 POST "/$tenant_slug/extensions" "$acme_cookie" 'number=180&display_name=Prova+backup+180')
check "POST interno 180 -> 201 (stato $ui_status)" test "$ui_status" = "201"
bk_user=$(json_get /root/ui-bk-int-180.body 'd["sip_username"]')
bk_pass=$(json_get /root/ui-bk-int-180.body 'd["sip_password"]')
check "utente e password SIP di 180 letti" test -n "$bk_user" -a -n "$bk_pass"
ui_status=$(api bk-int-181 POST "/$tenant_slug/extensions" "$acme_cookie" 'number=181&display_name=Prova+backup+181')
check "POST interno 181 -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "rotta bk16n: DID $bk_did -> interno 180" ca_did bk16n "$bk_did" extension 180
python3 - "$bk_tmp/provabackup.wav" <<'PYEOF'
import math, struct, sys, wave
with wave.open(sys.argv[1], "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000)
    w.writeframes(b"".join(struct.pack("<h", int(8000 * math.sin(i * 0.3))) for i in range(16000)))
PYEOF
ui_status=$(ca_upload "$bk_sound" "$bk_tmp/provabackup.wav")
check "POST /sounds $bk_sound -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "file dell'audio nella cartella del tenant" test -s "$bk_sound_file"
bk_sound_sha=$(sha256sum "$bk_sound_file" | cut -d' ' -f1)
ui_status=$(api_json bk-pin PUT "/$tenant_slug/extensions/180/voicemail" "$acme_cookie" '{"enabled":true,"pin":{"set":"482915"}}')
check "PUT segreteria di 180 con il PIN 482915 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo le modifiche, entro 30 s" wait_for 30 reload_ok_since "$bk_time"
check "voicemail.conf: casella 180 con il PIN 482915" wait_for 15 vk_conf_pin_is 180 482915
check "endpoint di 180 caricato entro 30 s" wait_for 30 ca_endpoint_loaded "$bk_user"
check "180 si registra dalla porta $bk_port" bk_register "$bk_user" "$bk_pass"
bk_snapshot prima || true
check "fotografie di tenant_acme, tenant_beta, tenants e degli indici lette" bk_snapshot_ok prima
check "tenant_acme ha almeno un indice unico (oltre a _id)" \
    test "$(grep -c 'unique=true' "$bk_tmp/prima-indici.txt" || true)" -ge 1

echo "-- 1. backup manuale da REST: file 0600, cartella 0700, nessuna password nel file"
ui_status=$(bk_send esegui POST /platform/backup/esegui)
check "POST /platform/backup/esegui -> 202 (stato $ui_status: $(head -c 200 /root/ui-bk-esegui.body))" test "$ui_status" = "202"
bk_b1=$(json_get /root/ui-bk-esegui.body 'd["nome"]')
check "il nome ha la forma yggdrasil-AAAAMMGG-HHMMSS-manuale.yggbak ($bk_b1)" \
    grep -qE '^yggdrasil-[0-9]{8}-[0-9]{6}-manuale\.yggbak$' <<<"$bk_b1"
check "il backup finisce entro 60 s: esito riuscito e file leggibile nell'elenco" \
    wait_for 60 bk_state_is "((d['ultimo_esito'] or {}).get('riuscito'), [f['leggibile'] for f in d['file'] if f['nome'] == '$bk_b1'])" "(True, [True])"
check "cartella $bk_dir yggdrasil:yggdrasil 700" owner_mode_is "$bk_dir" "yggdrasil:yggdrasil 700"
check "file $bk_b1 yggdrasil:yggdrasil 600" owner_mode_is "$bk_dir/$bk_b1" "yggdrasil:yggdrasil 600"
check "file delle chiavi yggdrasil:yggdrasil 600" owner_mode_is "$bk_keys" "yggdrasil:yggdrasil 600"
check "l'elenco dice: tipo manuale, tenant acme e beta, segreterie sì" \
    test "$(bk_state "[(f['tipo'], sorted(f['tenants']), f['segreterie']) for f in d['file'] if f['nome'] == '$bk_b1']")" \
    = "[('manuale', ['acme', 'beta'], True)]"
check "nessuna password SIP di 180 leggibile nel file di backup" not grep -qaF -- "$bk_pass" "$bk_dir/$bk_b1"
check "nessun utente SIP di 180 leggibile nel file di backup" not grep -qaF -- "$bk_user" "$bk_dir/$bk_b1"
check "nessun PIN (482915) leggibile nel file di backup" not grep -qaF -- 482915 "$bk_dir/$bk_b1"
bk_identity=$(head -n 1 "$bk_keys")
check "l'identità del file delle chiavi è una chiave post-quantistica" \
    grep -q '^AGE-SECRET-KEY-PQ-1' <<<"$bk_identity"
check "il file di backup non contiene la riga dell'identità" not grep -qaF -- "$bk_identity" "$bk_dir/$bk_b1"
# CLI: backup manuale con il servizio acceso, copiato in una cartella a parte.
mkdir -p "$bk_tmp/uscita"
chown yggdrasil:yggdrasil "$bk_tmp/uscita"
chmod 0755 "$bk_tmp" "$bk_tmp/uscita"
bk_status=$(bk_cli backup-uscita "$tui_bin" backup --config "$config_file" --uscita "$bk_tmp/uscita")
bk_show backup-uscita
check "yggdrasil backup --uscita (come yggdrasil): codice 0 (codice $bk_status)" test "$bk_status" = "0"
check "la copia in uscita è un file .yggbak 0600 di yggdrasil" \
    test "$(find "$bk_tmp/uscita" -name 'yggdrasil-*-manuale.yggbak' -printf '%u:%g %m\n' | head -n 1)" = "yggdrasil:yggdrasil 600"
check "l'uscita del comando riporta il nome del file e la dimensione" \
    grep -qE 'yggdrasil-[0-9]{8}-[0-9]{6}-manuale\.yggbak \([0-9]+ byte\)' /root/bk-backup-uscita.out
bk_status=$(bk_root backup-root "$tui_bin" backup --config "$config_file")
check "yggdrasil backup da root: rifiutato con codice 1 e il messaggio indica l'utente yggdrasil (codice $bk_status)" \
    test "$bk_status $(grep -c 'utente yggdrasil' /root/bk-backup-root.err || true)" = "1 1"
bk_status=$(bk_root backup-uso "$tui_bin" backup --non-esiste)
check "yggdrasil backup con un argomento sconosciuto: codice 64 (codice $bk_status)" test "$bk_status" = "64"
bk_status=$(bk_root restore-uso "$tui_bin" restore)
check "yggdrasil restore senza file: codice 64 (codice $bk_status)" test "$bk_status" = "64"
bk_status=$(bk_cli chiave "$tui_bin" backup chiave --config "$config_file")
check "yggdrasil backup chiave (come yggdrasil): codice 0 e l'identità di $bk_keys su stdout (codice $bk_status)" \
    test "$bk_status $(grep -cxF -- "$bk_identity" /root/bk-chiave.out || true)" = "0 1"
rm -f /root/bk-chiave.out
bk_status=$(bk_root chiave-root "$tui_bin" backup chiave --config "$config_file")
check "yggdrasil backup chiave da root: rifiutato con codice 1, senza stampare la chiave (codice $bk_status)" \
    test "$bk_status $(grep -c 'AGE-SECRET-KEY' /root/bk-chiave-root.out || true)" = "1 0"

echo "-- 2. modifica di un interno, di una rotta, di un audio e del PIN; ripristino del tenant da REST"
bk_time=$(date +%s)
ui_status=$(api bk-rotta-mod PUT "/$tenant_slug/inbound-routes/bk16n" "$acme_cookie" \
    "trunk=prov&did=$bk_did&destination_kind=extension&destination_number=181")
check "PUT rotta bk16n -> interno 181 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api bk-int-180-del DELETE "/$tenant_slug/extensions/180" "$acme_cookie")
check "DELETE interno 180 (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
ui_status=$(api bk-int-180-nuovo POST "/$tenant_slug/extensions" "$acme_cookie" 'number=180&display_name=Cambiato+180')
check "POST interno 180 di nuovo, con un altro nome e un'altra password SIP (stato $ui_status)" test "$ui_status" = "201"
bk_new_pass=$(json_get /root/ui-bk-int-180-nuovo.body 'd["sip_password"]')
check "la password SIP di 180 è cambiata" test -n "$bk_new_pass" -a "$bk_new_pass" != "$bk_pass"
ui_status=$(api bk-suono-del DELETE "/$tenant_slug/sounds/$bk_sound" "$acme_cookie")
check "DELETE audio $bk_sound (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
check "il file dell'audio non c'è più" test ! -e "$bk_sound_file"
ui_status=$(api_json bk-pin-nuovo PUT "/$tenant_slug/extensions/180/voicemail" "$acme_cookie" '{"enabled":true,"pin":{"set":"760318"}}')
check "PUT segreteria di 180 con il PIN 760318 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo le modifiche, entro 30 s" wait_for 30 reload_ok_since "$bk_time"
check "voicemail.conf: casella 180 con il PIN 760318" wait_for 15 vk_conf_pin_is 180 760318
check "prima del ripristino: nome dell'interno 180 «Cambiato 180», rotta verso 181" \
    test "$(bk_ext_field display_name) $(bk_route_destination)" = "Cambiato 180 181"
# Caso 3, prima parte: la fotografia di beta subito prima del ripristino.
bk_snapshot pre-ripristino || true
check "fotografie prima del ripristino lette" bk_snapshot_ok pre-ripristino
bk_time=$(date +%s)
ui_status=$(bk_send ripristina POST "/platform/backup/file/$bk_b1/ripristina" '{"tenant":"acme"}')
check "POST /platform/backup/file/$bk_b1/ripristina {\"tenant\":\"acme\"} -> 200 (stato $ui_status: $(head -c 300 /root/ui-bk-ripristina.body))" \
    test "$ui_status" = "200"
bk_safety=$(json_get /root/ui-bk-ripristina.body 'd["backup_di_sicurezza"]')
check "la risposta nomina il tenant, il backup ripristinato e quello di sicurezza ($bk_safety)" \
    test "$(json_get /root/ui-bk-ripristina.body '(d["tenant"], d["nome"])') $(grep -c 'prima_del_ripristino' <<<"$bk_safety")" = "('acme', '$bk_b1') 1"
check "il tenant torna attivo e l'amministratore entra entro 60 s" wait_for 60 bk_admin_ok
check "reload riuscito dopo il ripristino, entro 60 s" wait_for 60 reload_ok_since "$bk_time"
check "interno 180 tornato com'era: nome «Prova backup 180»" test "$(bk_ext_field display_name)" = "Prova backup 180"
check "la rotta bk16n torna verso 180" test "$(bk_route_destination)" = "180"
check "il file dell'audio $bk_sound è tornato, identico (SHA-256)" \
    test "$(sha256sum "$bk_sound_file" 2>/dev/null | cut -d' ' -f1)" = "$bk_sound_sha"
check "il PIN della segreteria di 180 è tornato 482915 (voicemail.conf), entro 30 s" wait_for 30 vk_conf_pin_is 180 482915
check "endpoint di 180 caricato di nuovo entro 60 s" wait_for 60 ca_endpoint_loaded "$bk_user"
check "180 si registra con la password SIP del backup entro 60 s" wait_for 60 bk_register "$bk_user" "$bk_pass"
ui_status=$(api bk-int-dup POST "/$tenant_slug/extensions" "$acme_cookie" 'number=180&display_name=Doppione')
check "un secondo interno 180 è rifiutato: l'indice unico c'è ancora (stato $ui_status)" test "$ui_status" -ge 400
bk_snapshot dopo || true
check "fotografie dopo il ripristino lette" bk_snapshot_ok dopo
check "gli indici di tenant_acme (unici compresi) sono quelli di prima" bk_same prima dopo indici

echo "-- 3. un secondo tenant non cambia"
check "tenant_beta: stessa impronta prima e dopo il ripristino di acme" bk_same pre-ripristino dopo beta
check "beta: l'interno 100 è ancora leggibile con la sua sessione" \
    test "$(api bk-beta-ext GET /beta/extensions/100 "$beta_cookie")" = "200"

echo "-- 4. backup «prima del ripristino» presente"
check "nell'elenco c'è il file di sicurezza $bk_safety, di tipo prima_del_ripristino e leggibile" \
    test "$(bk_state "[(f['tipo'], f['leggibile']) for f in d['file'] if f['nome'] == '$bk_safety']")" \
    = "[('prima_del_ripristino', True)]"
check "$bk_safety yggdrasil:yggdrasil 600" owner_mode_is "$bk_dir/$bk_safety" "yggdrasil:yggdrasil 600"
check "il file originale $bk_b1 è ancora lì" test -f "$bk_dir/$bk_b1"

echo "-- 5. backup pianificato: attivato, ora a un minuto avanti, il file compare entro 3 minuti"
bk_ora=$(python3 -c 'import datetime; print((datetime.datetime.now() + datetime.timedelta(minutes=1)).strftime("%H:%M"))')
ui_status=$(bk_send impostazioni PUT /platform/backup/impostazioni \
    "{\"pianificato\":true,\"ora\":\"$bk_ora\",\"conserva\":7,\"includi_segreterie\":true}")
check "PUT /platform/backup/impostazioni: pianificato, ora $bk_ora -> 200 (stato $ui_status: $(head -c 200 /root/ui-bk-impostazioni.body))" \
    test "$ui_status" = "200"
check "le impostazioni lette: pianificato acceso alle $bk_ora" \
    test "$(bk_state '(d["impostazioni"]["pianificato"], d["impostazioni"]["ora"])')" = "(True, '$bk_ora')"
check "il file pianificato compare entro 180 s (ora $bk_ora)" wait_for 180 bk_has_kind pianificato
bk_b5=$(bk_names pianificato | cut -d' ' -f1)
check "$bk_b5 yggdrasil:yggdrasil 600 e leggibile" \
    test "$(stat -c '%U:%G %a' "$bk_dir/$bk_b5" 2>/dev/null) $(bk_state "[f['leggibile'] for f in d['file'] if f['nome'] == '$bk_b5']")" \
    = "yggdrasil:yggdrasil 600 [True]"
check "l'ultimo esito è riuscito e nomina il file pianificato" \
    wait_for 30 bk_state_is "(d['ultimo_esito']['riuscito'], d['ultimo_esito']['file'])" "(True, '$bk_b5')"
ui_status=$(bk_send impostazioni-off PUT /platform/backup/impostazioni \
    '{"pianificato":false,"ora":"02:30","conserva":7,"includi_segreterie":true}')
check "pianificato spento di nuovo -> 200 (stato $ui_status)" test "$ui_status" = "200"

echo "-- 6. ripristino completo a freddo: servizio fermo, DB del tenant svuotato (collezioni e indici cancellati), yggdrasil restore --si come yggdrasil"
bk_status=$(bk_cli restore-acceso "$tui_bin" restore "$bk_dir/$bk_b1" --si --config "$config_file")
bk_show restore-acceso
check "con il servizio acceso il ripristino è rifiutato: codice 1 e «il servizio è acceso» (codice $bk_status)" \
    test "$bk_status $(grep -c 'il servizio è acceso' /root/bk-restore-acceso.err || true)" = "1 1"
check "tenant_acme è ancora lì dopo il rifiuto" bk_acme_present
check "il servizio ($init_system) si ferma" svc_stop
check "servizio e Asterisk fermi entro 60 s" wait_for 60 bk_stopped
check "tenant_acme cancellato da MongoDB" bk_mongo elimina tenant_acme "$bk_tmp/elimina.txt"
check "il DB è sparito: nessuna collezione, nessun indice" bk_acme_absent
bk_snapshot vuoto || true
check "fotografie del DB vuoto lette" bk_snapshot_ok vuoto
bk_status=$(bk_root restore-root "$tui_bin" restore "$bk_dir/$bk_b1" --si --config "$config_file")
check "da root il ripristino è rifiutato con codice 1 e indica l'utente yggdrasil (codice $bk_status)" \
    test "$bk_status $(grep -c 'utente yggdrasil' /root/bk-restore-root.err || true)" = "1 1"
check "il rifiuto di root non ha toccato nulla: tenant_acme ancora senza collezioni" bk_acme_absent

echo "-- 7. file manomesso (un byte cambiato): il ripristino rifiuta senza toccare nulla"
cp "$bk_dir/$bk_b1" "$bk_tmp/manomesso.yggbak"
python3 "$bk_tmp/manomissione.py" "$bk_tmp/manomesso.yggbak"
chmod 0644 "$bk_tmp/manomesso.yggbak"
check "il file manomesso è diverso dall'originale" not cmp -s "$bk_dir/$bk_b1" "$bk_tmp/manomesso.yggbak"
bk_status=$(bk_cli restore-manomesso "$tui_bin" restore "$bk_tmp/manomesso.yggbak" --si --config "$config_file")
bk_show restore-manomesso
check "yggdrasil restore del file manomesso: codice 1 (codice $bk_status)" test "$bk_status" = "1"
check "il messaggio d'errore c'è e non dice «riuscito»" \
    test -s /root/bk-restore-manomesso.err -a "$(grep -c 'Ripristino completo riuscito' /root/bk-restore-manomesso.out || true)" = "0"
bk_snapshot dopo-manomesso || true
check "nulla toccato: tenant_acme ancora vuoto, tenant_beta e tenants uguali" \
    bk_same_all vuoto dopo-manomesso

echo "-- 8. backup con una migrazione inventata nel manifesto: rifiutato con il nome della migrazione"
bk_age=$(bk_age_dir || true)
check "age e age-keygen 1.3+ disponibili nel container (PATH o /relay/age; vedi YGGDRASIL_AGE_DIR in install-test.sh): ${bk_age:-mancano}" \
    test -n "$bk_age"
bk_migr=prova16n:99
grep '^AGE-SECRET-KEY-PQ-1' "$bk_keys" | head -n 1 >"$bk_tmp/identita.txt"
chmod 0600 "$bk_tmp/identita.txt"
bk_recipient=$("$bk_age/age-keygen" -y "$bk_tmp/identita.txt" || true)
check "il destinatario della chiave di recupero è un age1pq…" grep -q '^age1pq' <<<"$bk_recipient"
check "decifratura del backup con l'identità della macchina" \
    "$bk_age/age" -d -i "$bk_tmp/identita.txt" -o "$bk_tmp/chiaro.tar.gz" "$bk_dir/$bk_b1"
check "manifesto cambiato (aggiunta $bk_migr al primo DB)" \
    python3 "$bk_tmp/migrazione.py" "$bk_tmp/chiaro.tar.gz" "$bk_tmp/migrazione.tar.gz" "$bk_migr"
check "ricifratura con la stessa identità" \
    "$bk_age/age" -r "$bk_recipient" -o "$bk_tmp/migrazione.yggbak" "$bk_tmp/migrazione.tar.gz"
chmod 0644 "$bk_tmp/migrazione.yggbak"
rm -f "$bk_tmp/chiaro.tar.gz" "$bk_tmp/migrazione.tar.gz" "$bk_tmp/identita.txt"
bk_status=$(bk_cli restore-migrazione "$tui_bin" restore "$bk_tmp/migrazione.yggbak" --si --config "$config_file")
bk_show restore-migrazione
check "yggdrasil restore: codice 1 (codice $bk_status)" test "$bk_status" = "1"
check "il messaggio nomina la migrazione $bk_migr e dice che il backup è di una versione più nuova" \
    test "$(grep -c "migrazioni sconosciute.*$bk_migr" /root/bk-restore-migrazione.err || true) $(grep -c 'versione più nuova' /root/bk-restore-migrazione.err || true)" = "1 1"
bk_snapshot dopo-migrazione || true
check "nulla toccato: tenant_acme ancora vuoto, tenant_beta e tenants uguali" \
    bk_same_all vuoto dopo-migrazione
rm -f "$bk_tmp/manomesso.yggbak" "$bk_tmp/migrazione.yggbak"

echo "-- 6 (seguito). il ripristino vero, come yggdrasil; poi il servizio riparte"
bk_status=$(bk_cli restore-completo "$tui_bin" restore "$bk_dir/$bk_b1" --si --config "$config_file")
bk_show restore-completo
check "yggdrasil restore --si (come yggdrasil): codice 0 (codice $bk_status)" test "$bk_status" = "0"
check "l'uscita dice «Ripristino completo riuscito.» e che Asterisk si rigenera all'avvio" \
    test "$(grep -c 'Ripristino completo riuscito' /root/bk-restore-completo.out || true) $(grep -c 'rigenera la configurazione di Asterisk' /root/bk-restore-completo.out || true)" = "1 1"
check "l'uscita non contiene l'identità della chiave né la password SIP" \
    not grep -qF -e "$bk_identity" -e "$bk_pass" /root/bk-restore-completo.out /root/bk-restore-completo.err
check "il servizio ($init_system) riparte: sano, con Asterisk e ARI" bk_up
# Fotografia di beta prima dei login: dalla Fase 4 il login scrive
# last_login_at nel documento dell'utente (spec utenti e ruoli, §7.1).
check "fotografia di tenant_beta subito dopo il ripristino, prima dei login" \
    bk_mongo impronta tenant_beta "$bk_tmp/ripristinato-beta.txt"
check "sessioni nuove: piattaforma, amministratore di acme, amministratore di beta" bk_login_all
check "l'amministratore di acme legge l'interno 180 entro 60 s" wait_for 60 bk_admin_ok
check "interno 180 a posto: nome «Prova backup 180»" test "$(bk_ext_field display_name)" = "Prova backup 180"
check "la rotta bk16n verso 180" test "$(bk_route_destination)" = "180"
check "il file dell'audio $bk_sound è tornato, identico" \
    test "$(sha256sum "$bk_sound_file" 2>/dev/null | cut -d' ' -f1)" = "$bk_sound_sha"
bk_snapshot completo || true
check "fotografie dopo il ripristino completo lette" bk_snapshot_ok completo
check "gli indici di tenant_acme (unici compresi) sono tornati quelli di prima" bk_same prima completo indici
# Il ripristino completo svuota gli hash dei PIN scritti di ogni tenant
# ripristinato (spec §7.4): voicemail_written_pins non si confronta.
check "tenant_beta com'era (impronta uguale a prima, hash dei PIN a parte)" bk_same_but_pins pre-ripristino ripristinato beta
check "tenant_beta: hash dei PIN scritti svuotati dal ripristino completo" \
    grep -qx 'voicemail_written_pins 0 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855' "$bk_tmp/completo-beta.txt"
ui_status=$(api bk-int-dup2 POST "/$tenant_slug/extensions" "$acme_cookie" 'number=180&display_name=Doppione')
check "un secondo interno 180 è rifiutato (stato $ui_status)" test "$ui_status" -ge 400
check "endpoint di 180 caricato entro 90 s" wait_for 90 ca_endpoint_loaded "$bk_user"
check "180 si registra con la password SIP del backup entro 60 s" wait_for 60 bk_register "$bk_user" "$bk_pass"
check "il PIN della segreteria di 180 è 482915 (voicemail.conf), entro 30 s" wait_for 30 vk_conf_pin_is 180 482915
check "la chiave di recupero è la stessa (file delle chiavi intatto, 0600)" \
    test "$(head -n 1 "$bk_keys")" = "$bk_identity" -a "$(stat -c '%U:%G %a' "$bk_keys")" = "yggdrasil:yggdrasil 600"
check "i backup della cartella sono ancora tutti lì" test -f "$bk_dir/$bk_b1" -a -f "$bk_dir/$bk_safety" -a -f "$bk_dir/$bk_b5"
# Le sezioni successive confrontano con questi PID.
main_pid=$(svc_pid)
pid_before=$(asterisk_pid)

echo "-- 9. check-security: nessun errore dopo il backup; avviso sulla chiave non salvata"
bk_status=$(bk_check_security check-finale)
sed 's/^/   | /' /root/bk-check-finale.out
check "check-security: codice 0, nessun errore (codice $bk_status)" \
    test "$bk_status $(grep -c '^\[errore\]' /root/bk-check-finale.out || true)" = "0 0"
check "il controllo 13 (backup) è un avviso e dice che la chiave non risulta salvata ($(bk_check13 /root/bk-check-finale.out))" \
    test "$(bk_check13 /root/bk-check-finale.out | cut -c1-8) $(bk_check13 /root/bk-check-finale.out | grep -ci 'chiave di recupero non risulta salvata' || true)" = "[avviso] 1"
ui_status=$(sec_get controllo /platform/security/check)
check "GET /platform/security/check: il 13 è un avviso sulla chiave, nessun errore (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-sec-controllo.body "[(c['level'], 'chiave di recupero non risulta salvata' in c['remedy'].lower()) for c in d if c['id'] == 13] + [len([c for c in d if c['level'] == 'errore'])]")" \
    = "200 [('avviso', True), 0]"

echo "-- privacy: nessuna identità age, password SIP o PIN nei log del servizio e nell'audit di piattaforma"
check "platform_audit letto da MongoDB" mongo_rec sicurezza
for action in backup.run backup.settings backup.restore.tenant backup.restore.full; do
    check "platform_audit: $action" grep -q "^audit .*\"action\":\"$action\"" "$rec_relay_file"
done
bk_private_labels=("identità age" "password SIP di 180" "password SIP cambiata" "PIN 482915" "PIN 760318")
bk_private_values=("$bk_identity" "$bk_pass" "$bk_new_pass" 482915 760318)
for i in "${!bk_private_values[@]}"; do
    check "${bk_private_labels[$i]}: assente dall'audit di piattaforma" not grep -qF -- "${bk_private_values[$i]}" "$rec_relay_file"
    check "${bk_private_labels[$i]}: assente dal log del servizio" absent_from_logs "${bk_private_values[$i]}"
done
check "l'identità age non compare in /var/log/yggdrasil né nell'uscita dei comandi" \
    not grep -rqF -- "$bk_identity" /var/log/yggdrasil /root/bk-*.out /root/bk-*.err

echo "-- pulizia"
rm -rf "$bk_tmp"
rm -f /root/bk-*.out /root/bk-*.err
# La rotta, l'audio e gli interni di prova (i backup restano: la sezione 21
# controlla i loro permessi).
bk_time=$(date +%s)
ui_status=$(api bk-x DELETE "/$tenant_slug/inbound-routes/bk16n" "$acme_cookie")
check "DELETE rotta bk16n (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
ui_status=$(api bk-x DELETE "/$tenant_slug/sounds/$bk_sound" "$acme_cookie")
check "DELETE audio $bk_sound (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
for x in 180 181; do
    ui_status=$(api bk-x DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$bk_time"
main_pid=$(svc_pid)
pid_before=$(asterisk_pid)

else
    skip_section 16n
fi
if want 16o; then
echo "== 16o. provisioning dei telefoni in HTTPS: file Yealink e Snom, registrazione con le credenziali scaricate, isolamento, sconosciuti, prov_scan, HTTP in chiaro, servizio provisioning, reti del tenant, rotazione, limite di frequenza, riferimenti, pannello, TUI, segreti, tenant sospeso"
# Configurazione direct_tls di breve durata su 0.0.0.0 (HTTPS 8443, HTTP
# 8080) con un certificato firmato dalla CA della sezione 4 (IP $PBX_IP e
# 127.0.0.1 fra i nomi alternativi); la CA va ai container SIPp con
# «run.sh prov-ca», che verificano il certificato senza -k. Il ripristino
# rimette config.toml com'era e riavvia in direct_http. Interni nuovi 190 e
# 191 (acme) e 290 (beta); telefoni Yealink T54W 80:5E:C0:AA:16:01 -> 190,
# Snom D785 00:04:13:AA:16:02 -> 191, Yealink T31P 80:5E:C0:AA:16:03 -> 290
# (beta). Le richieste a /_prov/ partono dal container dei telefoni
# ($SIPP_PHONE_IP) o da quello alt ($SIPP_ALT_IP), entrambi non fidati.
# Le password SIP e i token non compaiono mai nelle descrizioni dei
# controlli: il log del test non li deve contenere.
#
# Scostamenti dalla spec (§16), scritti anche nel report del Task 11:
# - caso 1: l'URL con il token si legge dalla REST solo a provisioning
#   acceso, quindi la piattaforma lo accende, si legge l'URL, lo spegne
#   (404) e lo riaccende;
# - caso 14: il limitatore conta solo le risposte negative (decisione del
#   Task 7), quindi le 61 richieste usano il token giusto con un nome di
#   file non riconosciuto (404 senza evento) invece di un file comune; un
#   file comune resta 200 subito dopo;
# - caso 19: si sospende beta, non acme (stessa prova, nessun effetto sulle
#   sessioni di acme usate dagli altri casi).
pv_dir=/etc/yggdrasil/prova-16o
pv_https="https://$PBX_IP:8443"
pv_plain="http://$PBX_IP:8080"
pv_ua_yealink="Yealink SIP-T54W 96.86.0.100 80:5e:c0:aa:16:01"
pv_ua_snom="Mozilla/4.0 (compatible; snomD785-SIP 10.1.159.12)"
pv_fake_token=inventatoinventatoinventato16o99
# pv_get <tel|alt> <nome> <url> [user-agent]: la risposta di run.sh prov-get
# in /root/prov-<nome>.txt (status, intestazioni, body).
pv_get() {
    local out
    out=$(sipp_relay "$1" prov-get "$2" "$3" "${4:-}") || return 1
    sed -n 's/^   | //p' <<<"$out" >"/root/prov-$2.txt"
}
pv_status() {
    sed -n 's/^status //p' "/root/prov-$1.txt" | head -n 1
}
# pv_header <nome> <intestazione in minuscolo>: i valori, uno per riga.
pv_header() {
    sed -n '/^body$/q; s/^header '"$2"': //p' "/root/prov-$1.txt"
}
# pv_body <nome>: il corpo, dopo la riga «body».
pv_body() {
    sed '1,/^body$/d' "/root/prov-$1.txt"
}
# pv_fetch <tel|alt> <nome> <url> [user-agent]: stampa lo stato HTTP.
pv_fetch() {
    pv_get "$@" && pv_status "$2"
}
# pv_burst <tel|alt> <nome> <volte> <url>: gli stati, uno per riga, in
# /root/prov-<nome>.stati e i Retry-After in /root/prov-<nome>.retry.
pv_burst() {
    local out
    out=$(sipp_relay "$1" prov-burst "$2" "$3" "$4") || return 1
    sed -n 's/^   | [0-9]* \([0-9]*\) .*/\1/p' <<<"$out" >"/root/prov-$2.stati"
    sed -n 's/^   | [0-9]* [0-9]* \(.*\)/\1/p' <<<"$out" >"/root/prov-$2.retry"
    [ "$(wc -l <"/root/prov-$2.stati")" -eq "$3" ]
}
# pv_platform <JSON>: PUT /platform/provisioning; stampa il codice.
pv_platform() {
    api_json prov-piattaforma PUT /platform/provisioning "$platform_cookie" "$1"
}
# pv_url <nome> <slug> <cookie>: l'URL di provisioning del tenant (con il
# token) da GET /<slug>/provisioning, o nulla.
pv_url() {
    [ "$(api "$1" GET "/$2/provisioning" "$3")" = "200" ] || return 0
    json_get "/root/ui-$1.body" 'd["url"] or ""'
}
# pv_token_of <url>: il token dell'URL di provisioning.
pv_token_of() {
    sed -n 's#^.*/_prov/\([^/]*\)/$#\1#p' <<<"$1"
}
# pv_events <ip>: quanti eventi prov_scan di <ip> sono in memoria.
pv_events() {
    sec_get events /platform/security/events >/dev/null
    json_get /root/ui-sec-events.body "len([e for e in d if e['ip'] == '$1' and e['rule'] == 'prov_scan'])"
}
# pv_phone <nome> <metodo> <percorso> <JSON>: REST dei telefoni di acme.
pv_phone() {
    api_json "$1" "$2" "$3" "$acme_cookie" "$4"
}
pv_restart() {
    old_main_pid=$(svc_pid)
    old_asterisk_pid=$(asterisk_pid)
    check "riavvio del servizio ($init_system) in $1" svc_restart
    check "nuovo processo principale e /healthz a 200 entro 60 s" wait_for 60 restarted_and_healthy "$old_main_pid"
    check "nuovo Asterisk in esecuzione entro 120 s" wait_for 120 new_asterisk_running "$old_asterisk_pid"
    check "ARI risponde 200 entro 60 s" wait_for 60 ari_info_is_200
}

echo "-- 0. preparazione: utenti e ruoli, interni 190, 191 e 290, certificato, CA ai container SIPp, direct_tls"
check "ruoli solo-telefoni-lettura e senza-telefoni, utenti tecnico e senza-telefoni (MongoDB)" mongo_rec telefoni-ruoli
check "il ruolo senza-telefoni non ha grant di Phones ($(cat "$rec_relay_file"))" \
    grep -qx 'ruoli-telefoni-creati senza-telefoni-phones=0' "$rec_relay_file"
pv_time=$(date +%s)
for x in 190 191; do
    ui_status=$(api "pv-int-$x" POST "/$tenant_slug/extensions" "$acme_cookie" "number=$x&display_name=Telefono+$x")
    check "POST /$tenant_slug/extensions $x -> 201 (stato $ui_status)" test "$ui_status" = "201"
done
pv_user_190=$(json_get /root/ui-pv-int-190.body 'd["sip_username"]')
pv_pass_190=$(json_get /root/ui-pv-int-190.body 'd["sip_password"]')
pv_user_191=$(json_get /root/ui-pv-int-191.body 'd["sip_username"]')
pv_pass_191=$(json_get /root/ui-pv-int-191.body 'd["sip_password"]')
check "utenti SIP $tenant_slug-190 e $tenant_slug-191, password presenti" \
    test "$pv_user_190 $pv_user_191" = "$tenant_slug-190 $tenant_slug-191" -a -n "$pv_pass_190" -a -n "$pv_pass_191"
ui_status=$(api pv-int-290 POST /beta/extensions "$beta_cookie" "number=290&display_name=Telefono+290")
check "POST /beta/extensions 290 -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "reload riuscito dopo gli interni nuovi, entro 30 s" wait_for 30 reload_ok_since "$pv_time"
pv_phone_json() {
    printf '{"mac":"%s","vendor":"%s","model":"%s","extension":"%s"}' "$@"
}
ui_status=$(pv_phone pv-tel-1601 POST "/$tenant_slug/phones" "$(pv_phone_json 80:5E:C0:AA:16:01 yealink T54W 190)")
check "POST /$tenant_slug/phones Yealink T54W 80:5E:C0:AA:16:01 -> 190: 201 (stato $ui_status: $(head -c 200 /root/ui-pv-tel-1601.body))" \
    test "$ui_status" = "201"
check "il MAC è normalizzato (80:5e:c0:aa:16:01) e il telefono non ha mai scaricato" \
    test "$(json_get /root/ui-pv-tel-1601.body '(d["phone"]["mac"], d["phone"]["extension"], "mai_scaricato" in d["warnings"])')" \
    = "('80:5e:c0:aa:16:01', '190', True)"
ui_status=$(pv_phone pv-tel-1602 POST "/$tenant_slug/phones" "$(pv_phone_json 00:04:13:AA:16:02 snom D785 191)")
check "POST /$tenant_slug/phones Snom D785 00:04:13:AA:16:02 -> 191: 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api_json pv-tel-1603 POST /beta/phones "$beta_cookie" "$(pv_phone_json 80:5E:C0:AA:16:03 yealink T31P 290)")
check "POST /beta/phones Yealink T31P 80:5E:C0:AA:16:03 -> 290: 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(pv_phone pv-tel-doppio POST "/$tenant_slug/phones" "$(pv_phone_json 80-5e-c0-aa-16-01 yealink T54W "")")
check "lo stesso MAC scritto in un'altra forma: 409 (stato $ui_status)" test "$ui_status" = "409"

cat >"$tls_dir/prov16o.ext" <<CNF
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = serverAuth
subjectAltName = IP:$PBX_IP, IP:127.0.0.1, DNS:localhost
CNF
check "richiesta di certificato per $PBX_IP" openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -subj "/CN=$PBX_IP" -keyout "$tls_dir/prov16o.key" -out "$tls_dir/prov16o.csr"
check "certificato per $PBX_IP e 127.0.0.1 firmato dalla CA locale" openssl x509 -req -in "$tls_dir/prov16o.csr" \
    -CA "$tls_dir/ca.crt" -CAkey "$tls_dir/ca.key" -CAcreateserial -days 2 \
    -extfile "$tls_dir/prov16o.ext" -out "$tls_dir/prov16o.crt"
install -d -o root -g yggdrasil -m 0750 "$pv_dir"
install -o root -g yggdrasil -m 0640 "$tls_dir/prov16o.crt" "$pv_dir/cert.pem"
install -o root -g yggdrasil -m 0640 "$tls_dir/prov16o.key" "$pv_dir/key.pem"
check "certificato e chiave in $pv_dir, root:yggdrasil 640" \
    test "$(stat -c '%U:%G %a' "$pv_dir/cert.pem" "$pv_dir/key.pem" | sort -u)" = "root:yggdrasil 640"
pv_ca_b64=$(base64 <"$tls_dir/ca.crt" | tr -d '\n')
check "la CA arriva al container dei telefoni (/work/ca.pem)" sipp_relay tel prov-ca "$pv_ca_b64"
check "la CA arriva al container alt (/work/ca.pem)" sipp_relay alt prov-ca "$pv_ca_b64"

cp -p "$config_file" /root/config.toml.16o
restore_16o_config() {
    if [ -f /root/config.toml.16o ]; then
        cat /root/config.toml.16o >"$config_file" && rm -f /root/config.toml.16o
    fi
}
restore_on_exit=restore_16o_config
python3 - "$config_file" "$pv_dir" <<'PYEOF'
import sys
path, cert_dir = sys.argv[1], sys.argv[2]
text = open(path).read()
text = text.replace('mode = "direct_http"', 'mode = "direct_tls"', 1)
text = text.replace('bind_addr = "127.0.0.1"', 'bind_addr = "0.0.0.0"', 1)
text = text.replace('http_port = 8080', 'http_port = 8080\nhttps_port = 8443\ncert_path = "%s/cert.pem"\nkey_path = "%s/key.pem"' % (cert_dir, cert_dir), 1)
# Stesso file (stesso inode, proprietario e modo): solo il contenuto cambia.
with open(path, "w") as f:
    f.write(text)
PYEOF
check "config.toml in direct_tls su 0.0.0.0, HTTPS 8443 con il certificato di prova (root:yggdrasil 640)" \
    test "$(grep -cxE 'mode = "direct_tls"|bind_addr = "0.0.0.0"|https_port = 8443|cert_path = "'"$pv_dir"'/cert.pem"|key_path = "'"$pv_dir"'/key.pem"' "$config_file") $(stat -c '%U:%G %a' "$config_file")" \
    = "5 root:yggdrasil 640"
# Pannello e /healthz passano all'HTTPS (la CA è nello store di sistema dalla
# sezione 4): il listener HTTP serve solo /_prov/ e reindirizza il resto.
pv_ui_base_saved="$ui_base"
pv_health_saved="$health_url"
ui_base=https://127.0.0.1:8443
health_url=$ui_base/healthz
pv_restart direct_tls
ui_status=$(ui_request pv-http-salute http://127.0.0.1:8080/healthz)
check "in direct_tls l'HTTP reindirizza /healthz all'HTTPS (301, stato $ui_status)" test "$ui_status" = "301"
check "endpoint di 190 e 191 caricati" wait_for 30 ca_endpoint_loaded "$pv_user_190"
check "endpoint di 191 caricato" wait_for 30 ca_endpoint_loaded "$pv_user_191"
ui_status=$(api pv-piattaforma-iniziale GET /platform/provisioning "$platform_cookie")
check "GET /platform/provisioning: nessun URL pubblico né host SIP, HTTP in chiaro spento (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pv-piattaforma-iniziale.body '(d["public_url"], d["sip_host"], d["allow_plain_http"])')" \
    = "200 (None, None, False)"
ui_status=$(api pv-impostazioni-spente GET "/$tenant_slug/provisioning" "$acme_cookie")
check "GET /$tenant_slug/provisioning a provisioning spento: enabled False, nessun URL (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pv-impostazioni-spente.body '(d["enabled"], d["url"])')" = "200 (False, None)"

echo "-- 1. provisioning spento: il token giusto con il MAC giusto riceve 404"
pv_platform_on="{\"public_url\":\"$pv_https\",\"sip_host\":\"$PBX_IP\",\"allow_plain_http\":false}"
ui_status=$(pv_platform "$pv_platform_on")
check "PUT /platform/provisioning public_url $pv_https, sip_host $PBX_IP -> 200 (stato $ui_status: $(head -c 200 /root/ui-prov-piattaforma.body))" \
    test "$ui_status" = "200"
pv_url_1=$(pv_url pv-url-acme "$tenant_slug" "$acme_cookie")
pv_tok_1=$(pv_token_of "$pv_url_1")
check "l'URL di acme è $pv_https/_prov/<token>/ con un token di 32 caratteri" \
    test "${pv_url_1%/_prov/*}|${#pv_tok_1}" = "$pv_https|32"
pv_url_beta=$(pv_url pv-url-beta beta "$beta_cookie")
pv_tok_beta=$(pv_token_of "$pv_url_beta")
check "l'URL di beta ha un token diverso da quello di acme" test "${#pv_tok_beta}" = "32" -a "$pv_tok_beta" != "$pv_tok_1"
ui_status=$(pv_platform '{"public_url":null,"sip_host":null,"allow_plain_http":false}')
check "PUT /platform/provisioning senza URL né host SIP (spento) -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "a provisioning spento il file di 190 riceve 404" \
    test "$(pv_fetch tel spento "${pv_url_1}805ec0aa1601.cfg" "$pv_ua_yealink")" = "404"
check "il 404 ha il corpo vuoto" test -z "$(pv_body spento)"
check "nessun evento prov_scan per $SIPP_PHONE_IP" test "$(pv_events "$SIPP_PHONE_IP")" = "0"
ui_status=$(pv_platform "$pv_platform_on")
check "la piattaforma riaccende il provisioning -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api pv-impostazioni-accese GET "/$tenant_slug/provisioning" "$acme_cookie")
check "GET /$tenant_slug/provisioning: enabled True, URL in chiaro per l'amministratore (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pv-impostazioni-accese.body '(d["enabled"], d["url_masked"])')" = "200 (True, False)"

echo "-- 2. Yealink in HTTPS dal container dei telefoni: 200, no-store, account e URL del token"
check "GET del file di 190 in HTTPS -> 200" \
    test "$(pv_fetch tel y190 "${pv_url_1}805ec0aa1601.cfg" "$pv_ua_yealink")" = "200"
check "intestazioni: Cache-Control no-store, X-Content-Type-Options nosniff, nessun Set-Cookie" \
    test "$(pv_header y190 cache-control)|$(pv_header y190 x-content-type-options)|$(pv_header y190 set-cookie | wc -l)" = "no-store|nosniff|0"
pv_body y190 >/root/prov-y190.cfg
check "il file contiene $tenant_slug-190 come utente SIP" grep -qxF "account.1.user_name = $tenant_slug-190" /root/prov-y190.cfg
check "il file contiene la password di 190 data alla creazione" grep -qxF "account.1.password = $pv_pass_190" /root/prov-y190.cfg
check "il file punta a $PBX_IP:5060 per la registrazione" \
    test "$(sed -n 's/^account\.1\.sip_server\.1\.address = //p' /root/prov-y190.cfg):$(sed -n 's/^account\.1\.sip_server\.1\.port = //p' /root/prov-y190.cfg)" = "$PBX_IP:5060"
check "static.auto_provision.server.url è l'URL del token" \
    grep -qxF "static.auto_provision.server.url = $pv_url_1" /root/prov-y190.cfg
ui_status=$(api pv-dettaglio-1601 GET "/$tenant_slug/phones/805ec0aa1601" "$acme_cookie")
check "il telefono annota lo scaricamento: IP $SIPP_PHONE_IP, file, User-Agent, https (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pv-dettaglio-1601.body '(d["last_fetch"]["ip"], d["last_fetch"]["file"], d["last_fetch"]["user_agent"], d["last_fetch"]["scheme"])')" \
    = "200 ('$SIPP_PHONE_IP', '805ec0aa1601.cfg', '$pv_ua_yealink', 'https')"

echo "-- 3. il file funziona: 190 si registra con le credenziali scaricate e chiama 191"
pv_file_user_190=$(sed -n 's/^account\.1\.auth_name = //p' /root/prov-y190.cfg)
pv_file_pass_190=$(sed -n 's/^account\.1\.password = //p' /root/prov-y190.cfg)
check "190 (credenziali dal file Yealink) si registra da $SIPP_PHONE_IP: 200 OK" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$pv_file_user_190" -au "$pv_file_user_190" -ap "$pv_file_pass_190" \
    -key contact_port 5093 -p 5093 -m 1 "$pbx"

echo "-- 4. Snom: XML ben formato con user_pass; il file comune snomD785.htm senza password"
check "GET del file Snom di 191 -> 200" \
    test "$(pv_fetch tel s191 "${pv_url_1}000413aa1602.xml" "$pv_ua_snom")" = "200"
pv_body s191 >/root/prov-s191.xml
cat >/root/prov-snom.py <<'PYEOF'
# Stampa «utente password» dal file Snom (fallisce se l'XML non è ben formato).
import sys
import xml.etree.ElementTree as ET

root = ET.parse(sys.argv[1]).getroot()
settings = root.find("phone-settings")
print(settings.find("user_name").text, settings.find("user_pass").text)
PYEOF
pv_snom_creds=$(python3 /root/prov-snom.py /root/prov-s191.xml 2>/dev/null || true)
check "il file Snom è XML ben formato (xml.etree) e user_name è $tenant_slug-191" \
    test "${pv_snom_creds%% *}" = "$tenant_slug-191"
check "user_pass del file Snom è la password di 191" test "${pv_snom_creds#* }" = "$pv_pass_191"
check "Content-Type del file Snom: XML ($(pv_header s191 content-type))" grep -qi xml <<<"$(pv_header s191 content-type)"
check "191 (credenziali dal file Snom) si registra da $SIPP_PHONE_IP (porta 5094)" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$tenant_slug-191" -au "$tenant_slug-191" -ap "${pv_snom_creds#* }" \
    -key contact_port 5094 -p 5094 -m 1 "$pbx"
check "UAS di 191 in ascolto su $SIPP_PHONE_IP:5094" sipp_relay tel start pv-uas-191 -sf /sipp/uas.xml -p 5094 -m 1
check "190 chiama 191 con le credenziali del file (SIPp di 190: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 191 -key caller "$pv_file_user_190" \
    -au "$pv_file_user_190" -ap "$pv_file_pass_190" -d 2000 -m 1 "$pbx"
check "191 squilla, risponde e riceve il BYE (SIPp di 191: codice 0)" sipp_relay tel wait pv-uas-191 30
check "nessun canale rimasto" wait_for 10 ari_channels_are_zero
check "GET del file comune snomD785.htm -> 200" \
    test "$(pv_fetch tel scomune "${pv_url_1}snomD785.htm" "$pv_ua_snom")" = "200"
pv_body scomune >/root/prov-scomune.htm
check "il file comune non contiene user_pass né le password di 190 e 191" \
    test "$(grep -c 'user_pass' /root/prov-scomune.htm || true) $(grep -cF -- "$pv_pass_190" /root/prov-scomune.htm || true) $(grep -cF -- "$pv_pass_191" /root/prov-scomune.htm || true)" = "0 0 0"

echo "-- 5. isolamento fra tenant e fra produttori"
check "token di acme con il MAC di un telefono di beta: 404" \
    test "$(pv_fetch tel iso-1 "${pv_url_1}805ec0aa1603.cfg" "$pv_ua_yealink")" = "404"
check "token di beta con il MAC di un telefono di acme: 404" \
    test "$(pv_fetch tel iso-2 "${pv_url_beta}805ec0aa1601.cfg" "$pv_ua_yealink")" = "404"
check "nome di file Snom per il MAC Yealink: 404" \
    test "$(pv_fetch tel iso-3 "${pv_url_1}805ec0aa1601.xml" "$pv_ua_snom")" = "404"
check "token di beta con il MAC del suo telefono: 200 e utente beta-290" \
    test "$(pv_fetch tel iso-4 "${pv_url_beta}805ec0aa1603.cfg" "$pv_ua_yealink") $(pv_body iso-4 | grep -c '^account.1.user_name = beta-290$')" = "200 1"
check "il file di beta non contiene niente di acme" not grep -qF "$tenant_slug-" <<<"$(pv_body iso-4)"

echo "-- 6. telefono sconosciuto: 404, compare fra gli sconosciuti, adottato riceve un file senza account"
pv_ua_unknown="Yealink SIP-T54W 96.86.0.100 80:5e:c0:aa:16:09"
check "token giusto con un MAC non registrato: 404" \
    test "$(pv_fetch tel sconosciuto "${pv_url_1}805ec0aa1609.cfg" "$pv_ua_unknown")" = "404"
ui_status=$(api pv-sconosciuti GET "/$tenant_slug/provisioning/unknown" "$acme_cookie")
check "GET /$tenant_slug/provisioning/unknown: 80:5e:c0:aa:16:09 con IP, User-Agent e suggerimenti yealink T54W (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pv-sconosciuti.body "[(u['ip'], u['user_agent'], u['vendor_hint'], u['model_hint']) for u in d if u['mac'] == '80:5e:c0:aa:16:09']")" \
    = "200 [('$SIPP_PHONE_IP', '$pv_ua_unknown', 'yealink', 'T54W')]"
check "nessun evento prov_scan per un solo MAC sconosciuto" test "$(pv_events "$SIPP_PHONE_IP")" = "0"
ui_status=$(pv_phone pv-adotta POST "/$tenant_slug/phones" '{"mac":"80:5e:c0:aa:16:09","vendor":"yealink","model":"T54W"}')
check "il telefono creato dalla voce degli sconosciuti (senza interno) -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "il telefono adottato riceve 200" \
    test "$(pv_fetch tel adottato "${pv_url_1}805ec0aa1609.cfg" "$pv_ua_unknown")" = "200"
check "il file del telefono adottato non ha nessun account, ma l'URL di provisioning" \
    test "$(pv_body adottato | grep -c '^account\.' || true) $(pv_body adottato | grep -cxF "static.auto_provision.server.url = $pv_url_1" || true)" = "0 1"

echo "-- 7. prov_scan: 10 token inventati da $SIPP_ALT_IP bloccano l'IP (ambito web); il token giusto riceve 403; lo sblocco rimette 200"
check "il file comune Yealink da $SIPP_ALT_IP prima dei tentativi: 200" \
    test "$(pv_fetch alt alt-prima "${pv_url_1}y000000000096.cfg" "$pv_ua_yealink")" = "200"
check "10 richieste da $SIPP_ALT_IP con un token inventato" \
    pv_burst alt alt-inventato 10 "$pv_https/_prov/$pv_fake_token/y000000000096.cfg"
check "le 10 richieste ricevono 404 ($(sort /root/prov-alt-inventato.stati | uniq -c | tr -s ' \n' ' '))" \
    test "$(sort -u /root/prov-alt-inventato.stati)" = "404"
check "blocco prov_scan di $SIPP_ALT_IP in security_bans entro 15 s" wait_for 15 sec_banned "$SIPP_ALT_IP" prov_scan
check "il blocco ha ambito web" test "$(sec_ban_field "$SIPP_ALT_IP" prov_scan 'b["scope"]')" = "web"
check "eventi prov_scan di $SIPP_ALT_IP: almeno 10, senza il token inventato" \
    test "$(pv_events "$SIPP_ALT_IP")" -ge 10 -a "$(grep -cF -- "$pv_fake_token" /root/ui-sec-events.body || true)" = "0"
pv_alt_blocked() {
    [ "$(pv_fetch alt alt-bloccato "${pv_url_1}y000000000096.cfg" "$pv_ua_yealink")" = "403" ]
}
check "il token giusto da $SIPP_ALT_IP riceve 403 entro 15 s" wait_for 15 pv_alt_blocked
check "sblocco di $SIPP_ALT_IP dalla REST di piattaforma (204)" sec_unban "$SIPP_ALT_IP" prov_scan
pv_alt_ok() {
    [ "$(pv_fetch alt alt-sbloccato "${pv_url_1}y000000000096.cfg" "$pv_ua_yealink")" = "200" ]
}
check "dopo lo sblocco il token giusto da $SIPP_ALT_IP riceve 200 entro 15 s" wait_for 15 pv_alt_ok

echo "-- 8. trenta MAC sconosciuti dallo stesso IP non fidato non bloccano"
check "30 MAC sconosciuti da $SIPP_ALT_IP con il token giusto" \
    pv_burst alt alt-trenta 30 "${pv_url_1}805ec0bb00{i}.cfg"
check "le 30 richieste ricevono 404, nessun 429 ($(sort /root/prov-alt-trenta.stati | uniq -c | tr -s ' \n' ' '))" \
    test "$(sort -u /root/prov-alt-trenta.stati)" = "404"
sleep 3
check "nessun blocco per $SIPP_ALT_IP" sec_not_banned "$SIPP_ALT_IP"
api pv-sconosciuti-30 GET "/$tenant_slug/provisioning/unknown" "$acme_cookie" >/dev/null
check "i 30 MAC compaiono fra gli sconosciuti di acme" \
    test "$(json_get /root/ui-pv-sconosciuti-30.body "len([u for u in d if u['mac'].startswith('80:5e:c0:bb:00:') and u['ip'] == '$SIPP_ALT_IP'])")" = "30"

echo "-- 9. HTTP in chiaro: 403 senza reindirizzamento; permesso solo alle reti fidate; avviso di check-security"
pv_plain_url="$pv_plain/_prov/$pv_tok_1/805ec0aa1601.cfg"
check "HTTP con allow_plain_http spento: 403" test "$(pv_fetch tel chiaro-1 "$pv_plain_url" "$pv_ua_yealink")" = "403"
check "il 403 dice «Provisioning solo in HTTPS», senza Location" \
    test "$(pv_body chiaro-1)|$(pv_header chiaro-1 location | wc -l)" = "Provisioning solo in HTTPS|0"
pv_platform_plain="{\"public_url\":\"$pv_https\",\"sip_host\":\"$PBX_IP\",\"allow_plain_http\":true}"
ui_status=$(pv_platform "$pv_platform_plain")
check "PUT /platform/provisioning allow_plain_http true -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "HTTP permesso ma da un IP non fidato ($SIPP_PHONE_IP): 403" \
    test "$(pv_fetch tel chiaro-2 "$pv_plain_url" "$pv_ua_yealink")" = "403"
check "POST /platform/security/networks $SIPP_PHONE_IP/32 fidata -> 201" sec_add_network "$SIPP_PHONE_IP/32" fidata
pv_plain_ok() {
    [ "$(pv_fetch tel chiaro-3 "$pv_plain_url" "$pv_ua_yealink")" = "200" ]
}
check "con $SIPP_PHONE_IP fra le reti fidate l'HTTP riceve 200 entro 15 s" wait_for 15 pv_plain_ok
check "il file in chiaro contiene l'account di 190" grep -qxF "account.1.user_name = $tenant_slug-190" <(pv_body chiaro-3)
pv_check_status=0
"$tui_bin" check-security --config "$config_file" >/root/prov-check-security.out 2>&1 || pv_check_status=$?
sed 's/^/   | /' /root/prov-check-security.out
check "check-security: il controllo 14 è un avviso sull'HTTP in chiaro ($(grep -E '^\[(ok|avviso|errore)\] 14\. ' /root/prov-check-security.out || true))" \
    test "$(grep -cE '^\[avviso\] 14\. .*HTTP in chiaro permesso' /root/prov-check-security.out || true)" = "1"
check "DELETE della rete fidata $SIPP_PHONE_IP/32 -> 204" sec_remove_network "$SIPP_PHONE_IP/32"
ui_status=$(pv_platform "$pv_platform_on")
check "allow_plain_http di nuovo spento -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "HTTP di nuovo 403" test "$(pv_fetch tel chiaro-4 "$pv_plain_url" "$pv_ua_yealink")" = "403"
pv_check_status=0
"$tui_bin" check-security --config "$config_file" >/root/prov-check-security.out 2>&1 || pv_check_status=$?
check "check-security: il controllo 14 torna ok ($(grep -E '^\[(ok|avviso|errore)\] 14\. ' /root/prov-check-security.out || true))" \
    test "$(grep -cE '^\[ok\] 14\. ' /root/prov-check-security.out || true)" = "1"

echo "-- 10. servizio provisioning «solo fidate»: /_prov/ rifiutato da un IP non fidato, il pannello del tenant no"
ui_status=$(sec_send accesso PUT /platform/security/access '{"sip":"tutti","web_tenant":"tutti","web_piattaforma":"tutti","provisioning":"solo_fidate"}')
check "PUT /platform/security/access provisioning=solo_fidate -> 200 (stato $ui_status)" test "$ui_status" = "200"
pv_alt_refused() {
    [ "$(pv_fetch alt solo-fidate "${pv_url_1}y000000000096.cfg" "$pv_ua_yealink")" = "403" ]
}
check "da $SIPP_ALT_IP /_prov/ riceve 403 entro 15 s" wait_for 15 pv_alt_refused
check "da $SIPP_ALT_IP la pagina di login del tenant risponde 200 (servizi separati)" \
    test "$(pv_fetch alt solo-fidate-login "$pv_https/$tenant_slug/login")" = "200"
ui_status=$(sec_send accesso PUT /platform/security/access '{"sip":"tutti","web_tenant":"tutti","web_piattaforma":"tutti","provisioning":"tutti"}')
check "PUT /platform/security/access provisioning=tutti -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "da $SIPP_ALT_IP /_prov/ di nuovo 200 entro 15 s" wait_for 15 pv_alt_ok

echo "-- 11. reti del tenant: con le sole reti di $SIPP_ALT_IP il container dei telefoni riceve 404, senza evento"
pv_events_before=$(pv_events "$SIPP_PHONE_IP")
ui_status=$(api_json pv-reti PUT "/$tenant_slug/provisioning" "$acme_cookie" \
    "{\"sip_host\":null,\"resync_min\":60,\"language\":\"it\",\"networks\":[\"$SIPP_ALT_IP/32\"]}")
check "PUT /$tenant_slug/provisioning networks [$SIPP_ALT_IP/32] -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "dal container dei telefoni il file di 190: 404" \
    test "$(pv_fetch tel reti-fuori "${pv_url_1}805ec0aa1601.cfg" "$pv_ua_yealink")" = "404"
check "da $SIPP_ALT_IP (nelle reti) il file comune: 200" \
    test "$(pv_fetch alt reti-dentro "${pv_url_1}y000000000096.cfg" "$pv_ua_yealink")" = "200"
check "nessun evento prov_scan in più per $SIPP_PHONE_IP" test "$(pv_events "$SIPP_PHONE_IP")" = "$pv_events_before"
api pv-rifiuto GET "/$tenant_slug/phones/805ec0aa1601" "$acme_cookie" >/dev/null
check "il telefono 80:5e:c0:aa:16:01 registra lo scaricamento rifiutato da $SIPP_PHONE_IP" \
    test "$(json_get /root/ui-pv-rifiuto.body 'd["last_refused"]["ip"]')" = "$SIPP_PHONE_IP"
ui_status=$(api_json pv-reti PUT "/$tenant_slug/provisioning" "$acme_cookie" \
    '{"sip_host":null,"resync_min":60,"language":"it","networks":[]}')
check "reti del tenant di nuovo vuote -> 200 (stato $ui_status)" test "$ui_status" = "200"

echo "-- 12. rotazione con grazia, poi immediata"
ui_status=$(api pv-ruota POST "/$tenant_slug/provisioning/token" "$acme_cookie")
pv_url_2=$(json_get /root/ui-pv-ruota.body 'd["url"]')
pv_tok_2=$(pv_token_of "$pv_url_2")
check "POST /$tenant_slug/provisioning/token -> 200 con un token nuovo e la fine della grazia (stato $ui_status)" \
    test "$ui_status ${#pv_tok_2} $([ "$pv_tok_2" != "$pv_tok_1" ] && echo nuovo) $(json_get /root/ui-pv-ruota.body 'd["previous_until"] is not None')" \
    = "200 32 nuovo True"
check "il vecchio token serve ancora il file di 190" \
    test "$(pv_fetch tel grazia "${pv_url_1}805ec0aa1601.cfg" "$pv_ua_yealink")" = "200"
check "il file servito col vecchio token contiene già l'URL nuovo" \
    test "$(pv_body grazia | grep -cxF "static.auto_provision.server.url = $pv_url_2" || true) $(pv_body grazia | grep -cF -- "$pv_tok_1" || true)" = "1 0"
ui_status=$(api_json pv-ruota-subito POST "/$tenant_slug/provisioning/token" "$acme_cookie" '{"immediate":true}')
pv_url_3=$(json_get /root/ui-pv-ruota-subito.body 'd["url"]')
pv_tok_3=$(pv_token_of "$pv_url_3")
check "rotazione immediata -> 200 con un terzo token, senza grazia (stato $ui_status)" \
    test "$ui_status ${#pv_tok_3} $([ "$pv_tok_3" != "$pv_tok_2" ] && [ "$pv_tok_3" != "$pv_tok_1" ] && echo nuovo) $(json_get /root/ui-pv-ruota-subito.body 'd["previous_until"]')" \
    = "200 32 nuovo None"
check "il secondo token, appena sostituito, riceve 404" \
    test "$(pv_fetch tel immediata-vecchio "${pv_url_2}805ec0aa1601.cfg" "$pv_ua_yealink")" = "404"
check "il primo token riceve 404" \
    test "$(pv_fetch tel immediata-primo "${pv_url_1}805ec0aa1601.cfg" "$pv_ua_yealink")" = "404"
check "il token nuovo riceve 200" \
    test "$(pv_fetch tel immediata-nuovo "${pv_url_3}805ec0aa1601.cfg" "$pv_ua_yealink")" = "200"
pv_url="$pv_url_3"

echo "-- 13. password rigenerata: il file ha quella nuova e non più la vecchia"
ui_status=$(fn_call pv-rigenera "$acme_cookie" "$ui_base" extension_regenerate_password "tenant=$tenant_slug&number=190")
pv_new_pass_190=$(json_get /root/ui-pv-rigenera.body 'd["sip_password"]')
check "rigenerazione della password SIP di 190 -> 200 con una password diversa (stato $ui_status)" \
    test "$ui_status" = "200" -a -n "$pv_new_pass_190" -a "$pv_new_pass_190" != "$pv_pass_190"
check "il file di 190 dopo la rigenerazione: 200" \
    test "$(pv_fetch tel rigenerata "${pv_url}805ec0aa1601.cfg" "$pv_ua_yealink")" = "200"
check "il file contiene la password nuova e non la vecchia" \
    test "$(pv_body rigenerata | grep -cxF "account.1.password = $pv_new_pass_190" || true) $(pv_body rigenerata | grep -cF -- "$pv_pass_190" || true)" = "1 0"

echo "-- 14. limite di frequenza: 61 richieste negative da $SIPP_ALT_IP, almeno un 429, nessun blocco"
check "61 richieste da $SIPP_ALT_IP con il token giusto e un nome non riconosciuto" \
    pv_burst alt alt-limite 61 "${pv_url}prova16o-{i}.txt"
check "almeno un 429 ($(sort /root/prov-alt-limite.stati | uniq -c | tr -s ' \n' ' '))" \
    grep -qx 429 /root/prov-alt-limite.stati
check "solo 404 e 429" test -z "$(grep -vxE '404|429' /root/prov-alt-limite.stati)"
check "il 429 ha Retry-After in secondi interi, almeno 1 ($(grep -v '^-$' /root/prov-alt-limite.retry | sort -u | tr '\n' ' '))" \
    test -z "$(paste -d ' ' /root/prov-alt-limite.stati /root/prov-alt-limite.retry | awk '$1 == 429 && !($2 ~ /^[1-9][0-9]*$/)')"
sleep 3
check "nessun blocco per $SIPP_ALT_IP" sec_not_banned "$SIPP_ALT_IP"
check "un file comune da $SIPP_ALT_IP resta 200 (il limitatore conta solo le risposte negative)" \
    test "$(pv_fetch alt alt-dopo-limite "${pv_url}y000000000096.cfg" "$pv_ua_yealink")" = "200"

echo "-- 15. riferimenti, limite per interno e cancellazione"
ui_status=$(pv_phone pv-assegna PUT "/$tenant_slug/phones/805ec0aa1609" '{"vendor":"yealink","model":"T54W","extension":"190"}')
check "un secondo telefono su 190 (Telefoni registrabili 1): 409 (stato $ui_status)" test "$ui_status" = "409"
check "il 409 dice «L'interno 190 ha già 1 telefono su 1»" grep -qF "L'interno 190 ha già 1 telefono su 1" /root/ui-pv-assegna.body
ui_status=$(api pv-opzioni-2 PUT "/$tenant_slug/extensions/190/options" "$acme_cookie" 'max_devices=2')
check "PUT /$tenant_slug/extensions/190/options max_devices=2 -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(pv_phone pv-assegna PUT "/$tenant_slug/phones/805ec0aa1609" '{"vendor":"yealink","model":"T54W","extension":"190"}')
check "ora il secondo telefono va su 190 -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api pv-opzioni-1 PUT "/$tenant_slug/extensions/190/options" "$acme_cookie" 'max_devices=1')
check "abbassare max_devices di 190 a 1 con 2 telefoni: 409 (stato $ui_status)" test "$ui_status" = "409"
check "il 409 dice «L'interno 190 ha già 2 telefoni su 1»" grep -qF "L'interno 190 ha già 2 telefoni su 1" /root/ui-pv-opzioni-1.body
ui_status=$(api pv-del-190 DELETE "/$tenant_slug/extensions/190" "$acme_cookie")
check "cancellare l'interno 190 con i telefoni assegnati: 409 (stato $ui_status)" test "$ui_status" = "409"
check "il 409 nomina il telefono 80:5e:c0:aa:16:01" grep -qF 'phone 80:5e:c0:aa:16:01' /root/ui-pv-del-190.body

echo "-- 16. pannello e permessi: pagina dei telefoni, 403 senza Phones, nessun segreto nella pagina e nell'anteprima, URL mascherato in lettura"
ui_status=$(ui_request pv-pagina -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/phones")
check "GET /$tenant_slug/admin/phones (amministratore) -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "la pagina ha il titolo Telefoni e il foglio di stile del tema" body_has pv-pagina '>Telefoni</h1>' '/pkg/yggdrasil.css'
pv_no_phones_cookie=$(rec_login pv-login-senza "$tenant_slug" senza-telefoni || true)
check "login di senza-telefoni" test -n "$pv_no_phones_cookie"
ui_status=$(ui_request pv-pagina-negata -H "Cookie: $pv_no_phones_cookie" "$ui_base/$tenant_slug/admin/phones")
check "GET /$tenant_slug/admin/phones (senza Phones) -> 403 «Accesso negato» (stato $ui_status)" \
    test "$ui_status $(body_has pv-pagina-negata 'Accesso negato' && echo negato)" = "403 negato"
ui_status=$(api pv-elenco-negato GET "/$tenant_slug/phones" "$pv_no_phones_cookie")
check "GET /$tenant_slug/phones (senza Phones) -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(ui_request pv-pagina-telefono -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/phones/805ec0aa1601")
check "GET /$tenant_slug/admin/phones/805ec0aa1601 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "la pagina del telefono mostra il MAC" body_has pv-pagina-telefono '80:5e:c0:aa:16:01'
ui_status=$(api pv-anteprima GET "/$tenant_slug/phones/805ec0aa1601/preview" "$acme_cookie")
check "GET /$tenant_slug/phones/805ec0aa1601/preview -> 200 con password e token mascherati (stato $ui_status)" \
    test "$ui_status $(grep -cxF 'account.1.password = ********' /root/ui-pv-anteprima.body || true) $(grep -cF '/_prov/<token>/' /root/ui-pv-anteprima.body || true)" = "200 1 1"
for i in 1 2 3; do
    pv_tok_var="pv_tok_$i"
    check "il token $i non compare nella pagina del telefono né nell'anteprima" \
        test "$(grep -cF -- "${!pv_tok_var}" /root/ui-pv-pagina-telefono.body /root/ui-pv-anteprima.body | awk -F: '{s += $2} END {print s}')" = "0"
done
check "le password di 190 (vecchia e nuova) non compaiono nella pagina del telefono né nell'anteprima" \
    test "$(cat /root/ui-pv-pagina-telefono.body /root/ui-pv-anteprima.body | grep -cF -e "$pv_pass_190" -e "$pv_new_pass_190" || true)" = "0"
pv_reader_cookie=$(rec_login pv-login-tecnico "$tenant_slug" tecnico || true)
check "login di tecnico (Phones: Lettura)" test -n "$pv_reader_cookie"
ui_status=$(api pv-lettura GET "/$tenant_slug/provisioning" "$pv_reader_cookie")
check "GET /$tenant_slug/provisioning con Phones: Lettura: URL mascherato (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pv-lettura.body '(d["url_masked"], d["url"].endswith("/_prov/********/"))')" = "200 (True, True)"
check "la risposta in lettura non contiene il token" not grep -qF -- "$pv_tok_3" /root/ui-pv-lettura.body
ui_status=$(api pv-lettura-ruota POST "/$tenant_slug/provisioning/token" "$pv_reader_cookie")
check "con Phones: Lettura la rotazione è negata (403, stato $ui_status)" test "$ui_status" = "403"

echo "-- 17. TUI: yggdrasil tui --raw elenca i telefoni di acme con MAC e interno"
tui_input pv-tui "$ca_tenant_login" '{"Call":{"id":1,"op":{"op":"phones_list"}}}'
check "tui --raw con phones_list: codice 0" test "$(tui_raw pv-tui "$tui_bin" tui --raw)" = "0"
check "l'elenco ha 80:5e:c0:aa:16:01 e 80:5e:c0:aa:16:09 su 190, 00:04:13:aa:16:02 su 191" \
    test "$(tui_reply pv-tui 1 'sorted((p["mac"], p["extension"]) for p in r["Ok"] if p["extension"] in ("190", "191"))')" \
    = "[('00:04:13:aa:16:02', '191'), ('80:5e:c0:aa:16:01', '190'), ('80:5e:c0:aa:16:09', '190')]"

echo "-- 15 (fine). cancellazione del telefono: 204, poi il file riceve 404"
ui_status=$(api pv-del-1601 DELETE "/$tenant_slug/phones/805ec0aa1601" "$acme_cookie")
check "DELETE /$tenant_slug/phones/805ec0aa1601 -> 204 (stato $ui_status)" test "$ui_status" = "204"
check "il file di 80:5e:c0:aa:16:01 riceve 404" \
    test "$(pv_fetch tel cancellato "${pv_url}805ec0aa1601.cfg" "$pv_ua_yealink")" = "404"

echo "-- 19. tenant sospeso: il token di beta riceve 404, dopo la riattivazione 200"
check "beta sospeso in MongoDB" mongo_rec stato-tenant beta:suspended
check "esito: tenant beta suspended trovati=1" grep -qx 'tenant beta suspended trovati=1' "$rec_relay_file"
pv_beta_is() {
    [ "$(pv_fetch tel beta-stato "${pv_url_beta}805ec0aa1603.cfg" "$pv_ua_yealink")" = "$1" ]
}
check "il telefono di beta riceve 404 entro 5 s" wait_for 5 pv_beta_is 404
check "beta riattivato in MongoDB" mongo_rec stato-tenant beta:active
check "il telefono di beta riceve di nuovo 200 entro 5 s" wait_for 5 pv_beta_is 200

echo "-- 18. segreti: password e token assenti dai log e dagli audit; le azioni ci sono"
check "audit_log di acme e platform_audit letti da MongoDB" mongo_rec prov-registri
for action in phone.create phone.update phone.delete provisioning.settings provisioning.token.rotate; do
    check "audit_log di acme: $action" grep -q "^acme .*\"action\":\"$action\"" "$rec_relay_file"
done
check "audit_log di acme: rotazione con grazia e immediata, senza token" \
    test "$(grep -c '^acme .*"action":"provisioning.token.rotate"' "$rec_relay_file") $(grep -c '^acme .*"action":"provisioning.token.rotate".*"subject":"grazia 7 giorni"' "$rec_relay_file") $(grep -c '^acme .*"action":"provisioning.token.rotate".*"subject":"immediata"' "$rec_relay_file")" = "2 1 1"
check "platform_audit: provisioning.settings.set" grep -q '^piattaforma .*"action":"provisioning.settings.set"' "$rec_relay_file"
pv_private_labels=("password di 190" "password nuova di 190" "password di 191" "token 1 di acme" "token 2 di acme"
    "token 3 di acme" "token di beta")
pv_private_values=("$pv_pass_190" "$pv_new_pass_190" "$pv_pass_191" "$pv_tok_1" "$pv_tok_2" "$pv_tok_3" "$pv_tok_beta")
for i in "${!pv_private_values[@]}"; do
    check "${pv_private_labels[$i]}: assente da audit_log e platform_audit" \
        not grep -qF -- "${pv_private_values[$i]}" "$rec_relay_file"
    check "${pv_private_labels[$i]}: assente dal log del servizio" absent_from_logs "${pv_private_values[$i]}"
    check "${pv_private_labels[$i]}: assente da asterisk.log" \
        not grep -qF -- "${pv_private_values[$i]}" /var/log/yggdrasil/asterisk.log
done

else
    skip_section 16o
fi
if want 16p; then
echo "== 16p. catalogo dei modelli e tasti programmabili: sei produttori, file e credenziali, nomi ambigui, DECT, modelli dei tasti, tasti propri, BLF su Asterisk (anche dalla postazione e verso lo slot), validazione, orfani, impostazioni ereditate, PUT parziale, pezzo 1 intatto, pannello, TUI, segreti"
# Gira dentro la 16o (Ruling 8 del piano): riusa la configurazione
# direct_tls, la CA nei container SIPp, prov-get e l'URL del token ($pv_url),
# e lascia alla pulizia della 16o il ritorno a direct_http. Interni nuovi
# 192-196 (e 197, creato e cancellato nel caso 12); lotto p16p (7160, slot
# 7161-7163); telefoni dei produttori nuovi e di due basi DECT. Il «telefono
# di 190» è il Yealink T54W 80:5e:c0:aa:16:09 della 16o: il T54W
# 80:5e:c0:aa:16:01 è già stato cancellato dal caso 15 della 16o.
# Le password SIP non compaiono mai nelle descrizioni dei controlli.
kp_ua_grandstream="Grandstream Model HW GRP2614 SW 1.0.5.15 DevId 000b82aa1611"
kp_ua_fanvil="Fanvil X4U 2.12.1 0c383eaa1612"
kp_ua_vvx="PolycomVVX-VVX_450-UA/6.4.0.1234"
kp_ua_edge="PolycomEdgeE-Edge_E450-UA/8.0.0.1234"
kp_ua_w70b="Yealink W70B 146.85.0.20 80:5e:c0:aa:16:15"
kp_ua_gigaset="Gigaset N870 IP PRO/83.V2.11.0+build.a546b91;7C2F80AA1616"
kp_ua_t54w="$pv_ua_unknown"
# kp_file <nome> <file> <user-agent>: GET del file con il token della 16o;
# stampa lo stato, il corpo in /root/prov-<nome>.out.
kp_file() {
    local status
    status=$(pv_fetch tel "$1" "${pv_url}$2" "$3") || return 1
    pv_body "$1" >"/root/prov-$1.out"
    echo "$status"
}
# kp_yealink_keys <file>: i tasti del file Yealink, «indice:tipo:valore» per
# quelli con un tipo diverso da 0, poi «vuoti=N» e «totale=N».
kp_yealink_keys() {
    python3 - "$1" <<'PYEOF'
import re, sys
keys = {}
for line in open(sys.argv[1]):
    m = re.match(r"^linekey\.(\d+)\.(type|value) = (.*)$", line.rstrip("\n"))
    if m:
        keys.setdefault(int(m.group(1)), {})[m.group(2)] = m.group(3)
used = ["%d:%s:%s" % (i, k["type"], k.get("value", "")) for i, k in sorted(keys.items()) if k["type"] != "0"]
print(" ".join(used + ["vuoti=%d" % sum(1 for k in keys.values() if k["type"] == "0"), "totale=%d" % len(keys)]))
PYEOF
}
# kp_xml <file> <espressione Python su root>: il valore, o nulla se l'XML
# non è ben formato.
kp_xml() {
    python3 -c '
import sys
import xml.etree.ElementTree as ET
root = ET.parse(sys.argv[1]).getroot()
print(eval(sys.argv[2]))
' "$1" "$2" 2>/dev/null || true
}
# kp_subscribe <nome> <utente> <password> <numero>: SUBSCRIBE dal container dei
# telefoni (run.sh sipp-subscribe), corpo del primo NOTIFY in /root/prov-<nome>.notify.
kp_subscribe() {
    local out status=0
    out=$(sipp_relay tel sipp-subscribe "$1" "$2" "$3" "$4" "$pbx") || status=$?
    printf '%s\n' "$out"
    sed -n '/^   | notify$/,$p' <<<"$out" | sed '1d; s/^   | //' >"/root/prov-$1.notify"
    return "$status"
}
# kp_hint_loaded <numero>: «dialplan show» del context interno ha l'hint del
# numero nel blocco del context stesso (non in uno incluso).
kp_hint_loaded() {
    ast_cli "dialplan show $1@tenant-$tenant_slug-sys_internal" 2>/dev/null |
        awk -v ctx="[ Context 'tenant-$tenant_slug-sys_internal'" -v ext="'$1' =>" '
            index($0, "[ ") == 1 { inside = (index($0, ctx) == 1) }
            inside && index($0, ext) && /hint:/ { found = 1 }
            END { exit !found }'
}
kp_keys() {
    api_json "$1" PUT "/$tenant_slug/phones/$2/keys" "$acme_cookie" "$3"
}

echo "-- 0. preparazione: interni 192-196, lotto p16p, Telefoni registrabili 2 su 192, 194 e 196, sei telefoni"
kp_time=$(date +%s)
for x in 192 193 194 195 196; do
    ui_status=$(api "kp-int-$x" POST "/$tenant_slug/extensions" "$acme_cookie" "number=$x&display_name=Telefono+$x")
    check "POST /$tenant_slug/extensions $x -> 201 (stato $ui_status)" test "$ui_status" = "201"
    printf -v "kp_pass_$x" '%s' "$(json_get "/root/ui-kp-int-$x.body" 'd["sip_password"]')"
done
check "password SIP di 192-196 presenti e tutte diverse" \
    test "$(printf '%s\n' "$kp_pass_192" "$kp_pass_193" "$kp_pass_194" "$kp_pass_195" "$kp_pass_196" | grep . | sort -u | wc -l)" -eq 5
for x in 192 194 196; do
    ui_status=$(api "kp-opz-$x" PUT "/$tenant_slug/extensions/$x/options" "$acme_cookie" 'max_devices=2')
    check "PUT /$tenant_slug/extensions/$x/options max_devices=2 -> 200 (stato $ui_status)" test "$ui_status" = "200"
done
ui_status=$(api_json kp-lotto POST "/$tenant_slug/parking-lots" "$acme_cookie" \
    '{"name":"p16p","number":"7160","first_slot":7161,"slot_count":3,"fallback":{"kind":"extension","number":"190"}}')
check "POST /$tenant_slug/parking-lots p16p (7160, slot 7161-7163) -> 201 (stato $ui_status: $(head -c 200 /root/ui-kp-lotto.body))" \
    test "$ui_status" = "201"
check "reload riuscito dopo interni e lotto, entro 30 s" wait_for 30 reload_ok_since "$kp_time"
for x in 192 193 194 195 196; do
    check "endpoint $tenant_slug-$x caricato" wait_for 30 ca_endpoint_loaded "$tenant_slug-$x"
done
kp_phone() {
    ui_status=$(pv_phone "kp-tel-$1" POST "/$tenant_slug/phones" "$2")
    check "POST /$tenant_slug/phones $3: 201 (stato $ui_status: $(head -c 200 "/root/ui-kp-tel-$1.body"))" test "$ui_status" = "201"
}
kp_phone 1611 '{"mac":"00:0B:82:AA:16:11","vendor":"grandstream","model":"GRP2614","extension":"192"}' "Grandstream GRP2614 -> 192"
kp_phone 1612 '{"mac":"0C:38:3E:AA:16:12","vendor":"fanvil","model":"X4U","extension":"193"}' "Fanvil X4U -> 193"
kp_phone 1613 '{"mac":"64:16:7F:AA:16:13","vendor":"poly","model":"VVX450","extension":"194"}' "Poly VVX450 -> 194"
kp_phone 1614 '{"mac":"48:25:67:AA:16:14","vendor":"poly","model":"EdgeE450","extension":"194"}' "Poly EdgeE450 -> 194 (secondo dispositivo)"
kp_phone 1615 '{"mac":"80:5E:C0:AA:16:15","vendor":"yealink","model":"W70B","extension":"195","extra_lines":[{"line":2,"extension":"196"}]}' \
    "Yealink W70B -> 195, linea 2 -> 196"
kp_phone 1616 '{"mac":"7C:2F:80:AA:16:16","vendor":"gigaset","model":"N870","extension":"196","extra_lines":[{"line":2,"extension":"192"}]}' \
    "Gigaset N870 -> 196, linea 2 -> 192"
check "il W70B ha la linea 2 su 196 nel dettaglio" \
    test "$(json_get /root/ui-kp-tel-1615.body '[(l["line"], l["extension"]) for l in d["extra_lines"]]')" = "[(2, '196')]"

echo "-- 1. catalogo: sei produttori con linee e tasti, le basi DECT senza tasti"
ui_status=$(api kp-modelli GET "/$tenant_slug/phones/models" "$acme_cookie")
check "GET /$tenant_slug/phones/models -> 200 con i sei produttori (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-kp-modelli.body 'sorted(set(m["vendor"] for m in d))')" \
    = "200 ['fanvil', 'gigaset', 'grandstream', 'poly', 'snom', 'yealink']"
check "GRP2614: 4 linee, 16 tasti, 4 posizioni di linea; T54W: 16 linee, 27 tasti" \
    test "$(json_get /root/ui-kp-modelli.body '[(m["lines"], m["keys"], m["line_keys"]) for m in d if m["model"] in ("GRP2614", "T54W")]')" \
    = "[(16, 27, 27), (4, 16, 4)]"
check "W70B e N870 sono basi DECT con 0 tasti (10 e 20 portatili)" \
    test "$(json_get /root/ui-kp-modelli.body '[(m["model"], m["kind"], m["lines"], m["keys"]) for m in d if m["model"] in ("W70B", "N870")]')" \
    = "[('W70B', 'dect_base', 10, 0), ('N870', 'dect_base', 20, 0)]"

echo "-- 15. pezzo 1 intatto (prima dei tasti e delle impostazioni nuove): Snom di 191 senza fkey, time_24_format, user_ringer; Yealink di 190 senza linekey"
check "GET del file Snom di 191 -> 200" test "$(kp_file kp-snom-prima 000413aa1602.xml "$pv_ua_snom")" = "200"
check "il file Snom di 191 non contiene fkey, time_24_format né user_ringer" \
    test "$(grep -cE 'fkey|time_24_format|user_ringer' /root/prov-kp-snom-prima.out || true)" = "0"
check "GET del file Yealink di 190 (80:5e:c0:aa:16:09) -> 200" \
    test "$(kp_file kp-t54w-prima 805ec0aa1609.cfg "$kp_ua_t54w")" = "200"
check "il file Yealink di 190 non contiene linekey, local_time.time_format né phone_setting.ring_type" \
    test "$(grep -cE '^(linekey|local_time\.time_format|phone_setting\.ring_type)' /root/prov-kp-t54w-prima.out || true)" = "0"

echo "-- 2. Grandstream: file del telefono in HTTPS, XML ben formato con l'account di 192; file comune senza password; 192 si registra"
check "GET cfg000b82aa1611.xml -> 200" test "$(kp_file kp-gs cfg000b82aa1611.xml "$kp_ua_grandstream")" = "200"
kp_gs_creds=$(kp_xml /root/prov-kp-gs.out '" ".join(root.find("config").find(p).text or "" for p in ("P35", "P36", "P34"))')
check "XML ben formato (xml.etree): P35 e P36 sono $tenant_slug-192" \
    test "$(cut -d ' ' -f 1,2 <<<"$kp_gs_creds")" = "$tenant_slug-192 $tenant_slug-192"
check "P34 è la password di 192" test "$(cut -d ' ' -f 3 <<<"$kp_gs_creds")" = "$kp_pass_192"
check "Content-Type XML ($(pv_header kp-gs content-type))" grep -qi xml <<<"$(pv_header kp-gs content-type)"
check "GET del file comune cfggrp2614.xml -> 200" test "$(kp_file kp-gs-comune cfggrp2614.xml "$kp_ua_grandstream")" = "200"
check "il file comune è XML ben formato, senza P34 né password" \
    test "$(kp_xml /root/prov-kp-gs-comune.out 'root.tag') $(grep -c '<P34>' /root/prov-kp-gs-comune.out || true) $(grep -cF -e "$kp_pass_192" -e "$kp_pass_196" /root/prov-kp-gs-comune.out || true)" \
    = "gs_provision 0 0"
check "192 (credenziali dal file Grandstream) si registra da $SIPP_PHONE_IP: 200 OK" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$(cut -d ' ' -f 1 <<<"$kp_gs_creds")" \
    -au "$(cut -d ' ' -f 2 <<<"$kp_gs_creds")" -ap "$(cut -d ' ' -f 3 <<<"$kp_gs_creds")" \
    -key contact_port 5101 -p 5101 -m 1 "$pbx"

echo "-- 3. Fanvil: XML sysConf con la password di 193 su una riga; 193 si registra"
check "GET 0c383eaa1612.cfg -> 200" test "$(kp_file kp-fv 0c383eaa1612.cfg "$kp_ua_fanvil")" = "200"
kp_fv_creds=$(kp_xml /root/prov-kp-fv.out '" ".join(root.find("sip/line[@index=\"1\"]/" + t).text or "" for t in ("RegisterUser", "RegisterPswd"))')
check "XML ben formato (sysConf): RegisterUser è $tenant_slug-193" test "${kp_fv_creds%% *}" = "$tenant_slug-193"
check "RegisterPswd è la password di 193, su una riga sola" \
    test "${kp_fv_creds#* }|$(grep -cF "<RegisterPswd>$kp_pass_193</RegisterPswd>" /root/prov-kp-fv.out)" = "$kp_pass_193|1"
check "193 (credenziali dal file Fanvil) si registra da $SIPP_PHONE_IP: 200 OK" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "${kp_fv_creds%% *}" -au "${kp_fv_creds%% *}" -ap "${kp_fv_creds#* }" \
    -key contact_port 5102 -p 5102 -m 1 "$pbx"

echo "-- 4. Poly: master e 000000000000.cfg senza password che citano -yggdrasil.cfg; il file del telefono XML con la password di 194 (VVX450 ed Edge E450)"
for kp_pair in 64167faa1613:"$kp_ua_vvx" 482567aa1614:"$kp_ua_edge"; do
    kp_mac=${kp_pair%%:*}
    kp_ua=${kp_pair#*:}
    check "GET $kp_mac.cfg (master) -> 200" test "$(kp_file "kp-poly-$kp_mac" "$kp_mac.cfg" "$kp_ua")" = "200"
    check "il master di $kp_mac cita $kp_mac-yggdrasil.cfg e non ha password" \
        test "$(kp_xml "/root/prov-kp-poly-$kp_mac.out" 'root.get("CONFIG_FILES")') $(grep -cF -e password -e "$kp_pass_194" "/root/prov-kp-poly-$kp_mac.out" || true)" \
        = "$kp_mac-yggdrasil.cfg 0"
    check "GET $kp_mac-yggdrasil.cfg -> 200" \
        test "$(kp_file "kp-polyf-$kp_mac" "$kp_mac-yggdrasil.cfg" "$kp_ua")" = "200"
    check "$kp_mac-yggdrasil.cfg è XML ben formato con l'utente $tenant_slug-194 e la sua password" \
        test "$(kp_xml "/root/prov-kp-polyf-$kp_mac.out" 'root.find("reg").get("reg.1.auth.userId") + " " + root.find("reg").get("reg.1.auth.password")')" \
        = "$tenant_slug-194 $kp_pass_194"
done
check "GET 000000000000.cfg -> 200" test "$(kp_file kp-poly-comune 000000000000.cfg "$kp_ua_vvx")" = "200"
check "000000000000.cfg cita [PHONE_MAC_ADDRESS]-yggdrasil.cfg e non ha password" \
    test "$(kp_xml /root/prov-kp-poly-comune.out 'root.get("CONFIG_FILES")') $(grep -c password /root/prov-kp-poly-comune.out || true)" \
    = "[PHONE_MAC_ADDRESS]-yggdrasil.cfg 0"

echo "-- 5. nomi ambigui: un nome Poly per il MAC Yealink e un nome Yealink/Fanvil/Poly per il MAC Gigaset ricevono 404, senza prov_scan"
kp_events_before=$(pv_events "$SIPP_PHONE_IP")
check "805ec0aa1615-yggdrasil.cfg (MAC del W70B): 404" \
    test "$(kp_file kp-ambiguo-1 805ec0aa1615-yggdrasil.cfg "$kp_ua_w70b")" = "404"
check "7c2f80aa1616.cfg (MAC del Gigaset): 404" \
    test "$(kp_file kp-ambiguo-2 7c2f80aa1616.cfg "$kp_ua_gigaset")" = "404"
check "nessun evento prov_scan in più per $SIPP_PHONE_IP" test "$(pv_events "$SIPP_PHONE_IP")" = "$kp_events_before"

echo "-- 6. DECT Yealink: il W70B ha 195 sulla linea 1 e 196 sulla linea 2 (portatile 2); 196 si registra con la linea 2"
check "GET 805ec0aa1615.cfg -> 200" test "$(kp_file kp-w70b 805ec0aa1615.cfg "$kp_ua_w70b")" = "200"
check "account.1 è $tenant_slug-195 e account.2 è $tenant_slug-196" \
    test "$(sed -n 's/^account\.1\.user_name = //p' /root/prov-kp-w70b.out) $(sed -n 's/^account\.2\.user_name = //p' /root/prov-kp-w70b.out)" \
    = "$tenant_slug-195 $tenant_slug-196"
check "handset.2.incoming_lines = 2, nessun linekey" \
    test "$(grep -cxF 'handset.2.incoming_lines = 2' /root/prov-kp-w70b.out) $(grep -c '^linekey' /root/prov-kp-w70b.out || true)" = "1 0"
check "le password della linea 1 e della linea 2 sono quelle di 195 e 196" \
    test "$(sed -n 's/^account\.1\.password = //p' /root/prov-kp-w70b.out)|$(sed -n 's/^account\.2\.password = //p' /root/prov-kp-w70b.out)" \
    = "$kp_pass_195|$kp_pass_196"
kp_w70b_user_2=$(sed -n 's/^account\.2\.auth_name = //p' /root/prov-kp-w70b.out)
check "196 (credenziali della linea 2 del W70B) si registra da $SIPP_PHONE_IP: 200 OK" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$kp_w70b_user_2" -au "$kp_w70b_user_2" \
    -ap "$(sed -n 's/^account\.2\.password = //p' /root/prov-kp-w70b.out)" \
    -key contact_port 5103 -p 5103 -m 1 "$pbx"

echo "-- 7. DECT Gigaset: 7C2F80AA1616.xml è XML ben formato con le password di 196 e 192"
check "GET 7C2F80AA1616.xml -> 200" test "$(kp_file kp-gigaset 7C2F80AA1616.xml "$kp_ua_gigaset")" = "200"
check "XML ben formato: SipAccount.00001 è $tenant_slug-196, SipAccount.00002 è $tenant_slug-192" \
    test "$(kp_xml /root/prov-kp-gigaset.out '" ".join(p.get("value") for p in root.iter("param") if p.get("name").endswith(".UserName"))')" \
    = "$tenant_slug-196 $tenant_slug-192"
check "le password dei due portatili sono quelle di 196 e 192" \
    test "$(kp_xml /root/prov-kp-gigaset.out '"|".join(p.get("value") for p in root.iter("param") if p.get("name").endswith(".AuthPassword"))')" \
    = "$kp_pass_196|$kp_pass_192"

echo "-- 8. modello dei tasti del tenant per il T54W: BLF 191, parcheggio 7161, chiamata rapida, segreteria, linea 1"
kp_template='{"keys":[{"module":0,"index":1,"kind":{"type":"blf","extension":"191"}},{"module":0,"index":2,"kind":{"type":"park","slot":7161}},{"module":0,"index":3,"kind":{"type":"speed_dial","number":"0612345678"}},{"module":0,"index":4,"kind":{"type":"service","code":"voicemail"}},{"module":0,"index":5,"kind":{"type":"line","line":1}}]}'
ui_status=$(api_json kp-modello PUT "/$tenant_slug/phone-templates/yealink/T54W" "$acme_cookie" "$kp_template")
check "PUT /$tenant_slug/phone-templates/yealink/T54W -> 200 con 5 tasti (stato $ui_status: $(head -c 200 /root/ui-kp-modello.body))" \
    test "$ui_status $(json_get /root/ui-kp-modello.body 'len(d["keys"])')" = "200 5"
kp_template_keys="1:16:191 2:16:7161 3:13:0612345678 4:13:*97 5:15: vuoti=22 totale=27"
check "GET del file di 190 -> 200" test "$(kp_file kp-t54w-modello 805ec0aa1609.cfg "$kp_ua_t54w")" = "200"
check "il file ha i cinque tasti e «nessuna funzione» nelle altre 22 posizioni ($(kp_yealink_keys /root/prov-kp-t54w-modello.out))" \
    test "$(kp_yealink_keys /root/prov-kp-t54w-modello.out)" = "$kp_template_keys"
check "il tasto 5 è la linea 1" grep -qxF 'linekey.5.line = 1' /root/prov-kp-t54w-modello.out
ui_status=$(api kp-dettaglio-1609 GET "/$tenant_slug/phones/805ec0aa1609" "$acme_cookie")
check "il dettaglio del telefono di 190 dice che i tasti vengono dal modello (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-kp-dettaglio-1609.body 'd["keys_source"]')" = "200 template"

echo "-- 9. tasti propri: un solo BLF 192, poi il ritorno al modello"
ui_status=$(kp_keys kp-propri 805ec0aa1609 '{"mode":"custom","keys":[{"module":0,"index":1,"kind":{"type":"blf","extension":"192"}}]}')
check "PUT /$tenant_slug/phones/805ec0aa1609/keys custom con BLF 192 -> 200 (stato $ui_status: $(head -c 200 /root/ui-kp-propri.body))" \
    test "$ui_status $(json_get /root/ui-kp-propri.body 'd["mode"]')" = "200 custom"
check "GET del file di 190 -> 200" test "$(kp_file kp-t54w-propri 805ec0aa1609.cfg "$kp_ua_t54w")" = "200"
check "il file ha solo il BLF 192 ($(kp_yealink_keys /root/prov-kp-t54w-propri.out))" \
    test "$(kp_yealink_keys /root/prov-kp-t54w-propri.out)" = "1:16:192 vuoti=26 totale=27"
ui_status=$(kp_keys kp-eredita 805ec0aa1609 '{"mode":"inherit"}')
check "PUT .../keys inherit -> 200 (stato $ui_status)" test "$ui_status $(json_get /root/ui-kp-eredita.body 'd["mode"]')" = "200 inherit"
check "GET del file di 190 -> 200" test "$(kp_file kp-t54w-eredita 805ec0aa1609.cfg "$kp_ua_t54w")" = "200"
check "il file ha di nuovo i cinque tasti del modello" \
    test "$(kp_yealink_keys /root/prov-kp-t54w-eredita.out)" = "$kp_template_keys"

echo "-- 10. BLF su Asterisk: SUBSCRIBE con Event: dialog da 190 e dalla postazione 193 verso 191 e lo slot 7161"
check "hint di 191 nel context tenant-$tenant_slug-sys_internal" wait_for 10 kp_hint_loaded 191
check "hint dello slot 7161 nel context tenant-$tenant_slug-sys_internal" kp_hint_loaded 7161
check "subscribe_context di $tenant_slug-190 è tenant-$tenant_slug-sys_internal" \
    grep -qE "^ *subscribe_context *: tenant-$tenant_slug-sys_internal *$" <<<"$(ast_cli "pjsip show endpoint $tenant_slug-190")"
kp_user_190=$(sed -n 's/^account\.1\.auth_name = //p' /root/prov-kp-t54w-eredita.out)
kp_pass_190=$(sed -n 's/^account\.1\.password = //p' /root/prov-kp-t54w-eredita.out)
for kp_target in 191 7161; do
    check "SUBSCRIBE di 190 (credenziali dal file) per $kp_target: 200 OK e NOTIFY" \
        kp_subscribe "kp-sub-190-$kp_target" "$kp_user_190" "$kp_pass_190" "$kp_target"
    check "il NOTIFY per $kp_target è un dialog-info di $kp_target ($(tr -d '\n' <"/root/prov-kp-sub-190-$kp_target.notify" | head -c 300))" \
        test "$(kp_xml "/root/prov-kp-sub-190-$kp_target.notify" 'root.tag.endswith("dialog-info") and ("sip:" + "'"$kp_target"'@") in root.get("entity", "")')" = "True"
done
kp_time=$(date +%s)
ui_status=$(api kp-postazione PUT "/$tenant_slug/extensions/193/options" "$acme_cookie" 'hot_desk=true&max_devices=1')
check "PUT /$tenant_slug/extensions/193/options hot_desk=true -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo la postazione, entro 30 s" wait_for 30 reload_ok_since "$kp_time"
kp_desk_endpoint() {
    ast_cli "pjsip show endpoint $tenant_slug-193" >/root/prov-kp-desk-endpoint.txt 2>&1
    grep -qE "^ *context *: tenant-$tenant_slug-desk_193 *$" /root/prov-kp-desk-endpoint.txt &&
        grep -qE "^ *subscribe_context *: tenant-$tenant_slug-sys_internal *$" /root/prov-kp-desk-endpoint.txt
}
check "l'endpoint della postazione 193 ha context desk_193 e subscribe_context sys_internal entro 30 s" wait_for 30 kp_desk_endpoint
for kp_target in 191 7161; do
    check "SUBSCRIBE della postazione 193 per $kp_target: 200 OK e NOTIFY" \
        kp_subscribe "kp-sub-193-$kp_target" "${kp_fv_creds%% *}" "${kp_fv_creds#* }" "$kp_target"
    check "il NOTIFY per $kp_target dalla postazione è un dialog-info di $kp_target" \
        test "$(kp_xml "/root/prov-kp-sub-193-$kp_target.notify" 'root.tag.endswith("dialog-info") and ("sip:" + "'"$kp_target"'@") in root.get("entity", "")')" = "True"
done
kp_time=$(date +%s)
ui_status=$(api kp-postazione-no PUT "/$tenant_slug/extensions/193/options" "$acme_cookie" 'hot_desk=false&max_devices=1')
check "193 torna un interno normale -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito entro 30 s" wait_for 30 reload_ok_since "$kp_time"

echo "-- 11. validazione: 422 per BLF, slot, posizione, linea e DECT; 409 per una linea in più verso un interno pieno"
kp_one_key() {
    printf '{"mode":"custom","keys":[{"module":0,"index":%s,"kind":%s}]}' "$1" "$2"
}
ui_status=$(kp_keys kp-v-blf 805ec0aa1609 "$(kp_one_key 1 '{"type":"blf","extension":"199"}')")
check "BLF verso l'interno inesistente 199: 422 (stato $ui_status: $(head -c 200 /root/ui-kp-v-blf.body))" test "$ui_status" = "422"
ui_status=$(kp_keys kp-v-slot 805ec0aa1609 "$(kp_one_key 1 '{"type":"park","slot":7170}')")
check "slot 7170, fuori dai lotti: 422 (stato $ui_status: $(head -c 200 /root/ui-kp-v-slot.body))" test "$ui_status" = "422"
ui_status=$(kp_keys kp-v-pos 805ec0aa1609 "$(kp_one_key 30 '{"type":"blf","extension":"191"}')")
check "tasto 30 su un T54W (27 tasti): 422 (stato $ui_status: $(head -c 200 /root/ui-kp-v-pos.body))" test "$ui_status" = "422"
check "il 422 indica la posizione 30" test "$(json_get /root/ui-kp-v-pos.body '[e["index"] for e in d["errors"]]')" = "[30]"
ui_status=$(api_json kp-v-linea PUT "/$tenant_slug/phone-templates/yealink/T31G" "$acme_cookie" \
    '{"keys":[{"module":0,"index":1,"kind":{"type":"line","line":3}}]}')
check "linea 3 su un T31G (2 linee): 422 (stato $ui_status: $(head -c 200 /root/ui-kp-v-linea.body))" test "$ui_status" = "422"
ui_status=$(pv_phone kp-v-pieno PUT "/$tenant_slug/phones/805ec0aa1615" \
    '{"vendor":"yealink","model":"W70B","extension":"195","extra_lines":[{"line":2,"extension":"196"},{"line":3,"extension":"191"}]}')
check "linea 3 del W70B verso 191 (1 telefono su 1): 409 (stato $ui_status)" test "$ui_status" = "409"
check "il 409 dice «L'interno 191 ha già 1 telefono su 1»" grep -qF "L'interno 191 ha già 1 telefono su 1" /root/ui-kp-v-pieno.body
ui_status=$(kp_keys kp-v-dect 805ec0aa1615 "$(kp_one_key 1 '{"type":"blf","extension":"191"}')")
check "tasti su un W70B: 422 (stato $ui_status: $(head -c 200 /root/ui-kp-v-dect.body))" test "$ui_status" = "422"
check "il file di 190 non è cambiato dopo i rifiuti" \
    test "$(kp_file kp-t54w-dopo-422 805ec0aa1609.cfg "$kp_ua_t54w") $(kp_yealink_keys /root/prov-kp-t54w-dopo-422.out)" = "200 $kp_template_keys"

echo "-- 12. orfani: 192 non si cancella (Grandstream e linea 2 del Gigaset); un BLF verso 197 cancellato sparisce dal file con l'avviso tasto_orfano"
ui_status=$(api kp-del-192 DELETE "/$tenant_slug/extensions/192" "$acme_cookie")
check "DELETE /$tenant_slug/extensions/192: 409 (stato $ui_status)" test "$ui_status" = "409"
check "il 409 nomina il Grandstream 00:0b:82:aa:16:11 e il Gigaset 7c:2f:80:aa:16:16" \
    body_has kp-del-192 'phone 00:0b:82:aa:16:11' 'phone 7c:2f:80:aa:16:16'
kp_time=$(date +%s)
ui_status=$(api kp-int-197 POST "/$tenant_slug/extensions" "$acme_cookie" "number=197&display_name=Telefono+197")
check "POST /$tenant_slug/extensions 197 -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(kp_keys kp-blf-197 805ec0aa1609 '{"mode":"custom","keys":[{"module":0,"index":1,"kind":{"type":"blf","extension":"191"}},{"module":0,"index":2,"kind":{"type":"blf","extension":"197"}}]}')
check "tasti propri del telefono di 190: BLF 191 e BLF 197 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "il file ha i BLF 191 e 197" \
    test "$(kp_file kp-t54w-197 805ec0aa1609.cfg "$kp_ua_t54w") $(kp_yealink_keys /root/prov-kp-t54w-197.out)" = "200 1:16:191 2:16:197 vuoti=25 totale=27"
ui_status=$(api kp-del-197 DELETE "/$tenant_slug/extensions/197" "$acme_cookie")
check "DELETE dell'interno 197 con un BLF verso di lui: non bloccato (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
check "il file non ha più il BLF 197" \
    test "$(kp_file kp-t54w-orfano 805ec0aa1609.cfg "$kp_ua_t54w") $(kp_yealink_keys /root/prov-kp-t54w-orfano.out)" = "200 1:16:191 vuoti=26 totale=27"
ui_status=$(api kp-orfano GET "/$tenant_slug/phones/805ec0aa1609" "$acme_cookie")
check "il dettaglio ha l'avviso tasto_orfano sulla posizione 2 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-kp-orfano.body '[(w["module"], w["index"]) for w in d["warnings"] if isinstance(w, dict) and w.get("type") == "tasto_orfano"]')" \
    = "200 [(0, 2)]"
ui_status=$(kp_keys kp-eredita-2 805ec0aa1609 '{"mode":"inherit"}')
check "il telefono di 190 torna al modello (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo 197, entro 30 s" wait_for 30 reload_ok_since "$kp_time"

echo "-- 13. impostazioni ereditate: 12 ore e suoneria 2 nel tenant, 24 ore solo sul Grandstream"
ui_status=$(api_json kp-imp PUT "/$tenant_slug/provisioning" "$acme_cookie" \
    '{"sip_host":null,"resync_min":60,"language":"it","networks":[],"time_format":"h12","ringtone":"ring2"}')
check "PUT /$tenant_slug/provisioning time_format h12, ringtone ring2 -> 200 (stato $ui_status: $(head -c 200 /root/ui-kp-imp.body))" \
    test "$ui_status" = "200"
kp_fetch_all() {
    kp_file "kp-$1-y" 805ec0aa1609.cfg "$kp_ua_t54w" >/dev/null &&
        kp_file "kp-$1-gs" cfg000b82aa1611.xml "$kp_ua_grandstream" >/dev/null &&
        kp_file "kp-$1-poly" 64167faa1613-yggdrasil.cfg "$kp_ua_vvx" >/dev/null &&
        kp_file "kp-$1-fv" 0c383eaa1612.cfg "$kp_ua_fanvil" >/dev/null &&
        kp_file "kp-$1-w70b" 805ec0aa1615.cfg "$kp_ua_w70b" >/dev/null &&
        kp_file "kp-$1-gigaset" 7C2F80AA1616.xml "$kp_ua_gigaset" >/dev/null
}
kp_hours() {
    printf '%s %s %s' \
        "$(sed -n 's/^local_time\.time_format = //p' "/root/prov-kp-$1-y.out")" \
        "$(kp_xml "/root/prov-kp-$1-gs.out" 'root.find("config").find("P122").text')" \
        "$(kp_xml "/root/prov-kp-$1-poly.out" 'root.find("lcl").get("lcl.datetime.time.24HourClock")')"
}
check "i sei file scaricati" kp_fetch_all h12
check "Yealink, Grandstream e Poly a 12 ore (0 0 0: $(kp_hours h12))" test "$(kp_hours h12)" = "0 0 0"
check "suoneria 2 nei fissi: Yealink Ring2.wav, Poly ringer3, Fanvil Type 2" \
    test "$(sed -n 's/^phone_setting\.ring_type = //p' /root/prov-kp-h12-y.out) $(kp_xml /root/prov-kp-h12-poly.out 'root.find("reg").get("reg.1.ringType")') $(kp_xml /root/prov-kp-h12-fv.out 'root.find("sip/line[@index=\"1\"]/RingType").text')" \
    = "Ring2.wav ringer3 Type 2"
check "nessuna suoneria nei file DECT (W70B e Gigaset)" \
    test "$(grep -cE 'ring_type|RingType|ringType|Ring[0-9]' /root/prov-kp-h12-w70b.out /root/prov-kp-h12-gigaset.out | awk -F: '{s += $NF} END {print s}')" = "0"
ui_status=$(pv_phone kp-override PUT "/$tenant_slug/phones/000b82aa1611" \
    '{"vendor":"grandstream","model":"GRP2614","extension":"192","overrides":{"time_format":"h24"}}')
check "override h24 sul Grandstream -> 200 (stato $ui_status: $(head -c 200 /root/ui-kp-override.body))" \
    test "$ui_status $(json_get /root/ui-kp-override.body 'd["effective"]["time_format"]')" = "200 h24"
check "i sei file scaricati di nuovo" kp_fetch_all h24
check "solo il Grandstream torna a 24 ore (0 1 0: $(kp_hours h24))" test "$(kp_hours h24)" = "0 1 0"

echo "-- 14. PUT parziale: senza extra_lines il W70B tiene la linea 2"
ui_status=$(pv_phone kp-parziale PUT "/$tenant_slug/phones/805ec0aa1615" '{"vendor":"yealink","model":"W70B","extension":"195","label":"Base DECT"}')
check "PUT /$tenant_slug/phones/805ec0aa1615 senza extra_lines -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "il dettaglio ha ancora la linea 2 su 196" \
    test "$(json_get /root/ui-kp-parziale.body '([(l["line"], l["extension"]) for l in d["extra_lines"]], d["phone"]["label"])')" = "([(2, '196')], 'Base DECT')"
check "il file del W70B ha ancora account.2 di 196" \
    test "$(kp_file kp-w70b-parziale 805ec0aa1615.cfg "$kp_ua_w70b") $(sed -n 's/^account\.2\.user_name = //p' /root/prov-kp-w70b-parziale.out)" \
    = "200 $tenant_slug-196"

echo "-- 16. pannello e permessi: scheda «Modelli dei tasti», 403 senza Phones e in sola lettura, pagina del W70B senza password"
ui_status=$(ui_request kp-pagina -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/phones?scheda=modelli")
check "GET /$tenant_slug/admin/phones?scheda=modelli (amministratore) -> 200 con «Modelli dei tasti» (stato $ui_status)" \
    test "$ui_status $(body_has kp-pagina 'Modelli dei tasti' && echo scheda)" = "200 scheda"
ui_status=$(ui_request kp-pagina-negata -H "Cookie: $pv_no_phones_cookie" "$ui_base/$tenant_slug/admin/phones?scheda=modelli")
check "la stessa pagina senza Phones -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(api_json kp-tasti-lettura PUT "/$tenant_slug/phones/805ec0aa1609/keys" "$pv_reader_cookie" '{"mode":"inherit"}')
check "PUT .../keys con Phones: Lettura -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(api kp-modello-lettura GET "/$tenant_slug/phone-templates/yealink/T54W" "$pv_reader_cookie")
check "GET del modello T54W con Phones: Lettura -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(ui_request kp-pagina-w70b -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/phones/805ec0aa1615")
check "GET /$tenant_slug/admin/phones/805ec0aa1615 -> 200 con il MAC (stato $ui_status)" \
    test "$ui_status $(body_has kp-pagina-w70b '80:5e:c0:aa:16:15' && echo mac)" = "200 mac"
check "la pagina del W70B non contiene le password di 195 e 196" \
    test "$(grep -cF -e "$kp_pass_195" -e "$kp_pass_196" /root/ui-kp-pagina-w70b.body || true)" = "0"

echo "-- 17. TUI: phone_keys_get sul telefono di 190 dà i tasti effettivi"
tui_input kp-tui "$ca_tenant_login" '{"Call":{"id":1,"op":{"op":"phone_keys_get","mac":"80:5e:c0:aa:16:09"}}}'
check "tui --raw con phone_keys_get: codice 0" test "$(tui_raw kp-tui "$tui_bin" tui --raw)" = "0"
check "modo inherit e i cinque tasti effettivi (BLF 191, BLF 7161, rapida, *97, linea 1)" \
    test "$(tui_reply kp-tui 1 '(r["Ok"]["mode"], [(k["index"], k["action"]["type"]) for k in r["Ok"]["effective"]])')" \
    = "('inherit', [(1, 'blf'), (2, 'blf'), (3, 'speed_dial'), (4, 'speed_dial'), (5, 'line')])"

else
    skip_section 16p
fi
if want 16q; then
echo "== 16q. file personalizzati e firmware: caricamento, predefinito, scelte del tenant, isolamento, Grandstream, Poly, Snom, stato, cancellazione, Aggiunte, escape, validazione e sandbox, File intero, ripiego, ritorno al predefinito, permessi, pannello, TUI, backup, check-security, segreti"
# Spec del pezzo 3 della Fase 3, §17 (Ruling 6 del piano): gira dentro la 16o
# e prima della pulizia della 16p, perché riusa la configurazione direct_tls,
# la CA nei container SIPp, l'URL del token ($pv_url) e i telefoni delle due
# sezioni: Yealink T54W 80:5e:c0:aa:16:09 di 190 (il T54W della spec,
# 80:5e:c0:aa:16:01, l'ha già cancellato la 16o), Snom D785 di 191,
# Grandstream GRP2614 di 192 e Poly VVX450 di 194. Il «secondo tenant» della
# spec (globex) qui è beta. I firmware sono file casuali (nessun firmware
# vero, nessun telefono fisico): si scaricano con «run.sh prov-sum», che
# stampa dimensione e SHA-256 del corpo invece del corpo.
# Scostamenti dalla spec: «lo stesso file di nuovo» (caso 1) si carica con
# un'altra versione, perché la stessa versione per lo stesso modello è un 422
# prima del confronto dei file (spec §9.1); il 422 si prova a parte. Ordine: il backup (caso 20) gira prima del
# ritorno al predefinito (caso 15), quando i file personalizzati ci sono; i
# segreti e l'audit (caso 19) alla fine, dopo le cancellazioni. Il caso 8
# alterna gli IP dei due container SIPp: last_fetch si riscrive solo con IP o
# file cambiati (una volta al minuto altrimenti).
# Le password SIP, il token e le sorgenti dei template non compaiono mai nelle
# descrizioni dei controlli.
fq_dir=/var/lib/yggdrasil/firmware
fq_tmp=/var/tmp/fq16q
rm -rf "$fq_tmp"
mkdir -p "$fq_tmp"
fq_ua_t54w_old="Yealink SIP-T54W 96.85.0.5 805ec0aa1609"
fq_ua_t54w_new="Yealink SIP-T54W 96.86.0.70 805ec0aa1609"
fq_fake_short=0123456789abcdef
fq_fake_token=inventatoinventatoinventato16q01
# fq_sum <tel|alt> <nome> <GET|HEAD> <url> [user-agent] [intestazione]: run.sh
# prov-sum; stato, intestazioni, size e sha256 in /root/prov-<nome>.txt.
fq_sum() {
    local out
    out=$(sipp_relay "$1" prov-sum "$2" "$3" "$4" "${5:-}" "${6:-}") || return 1
    sed -n 's/^   | //p' <<<"$out" >"/root/prov-$2.txt"
}
# fq_sum_line <nome> <campo>: «status», «size» o «sha256» da fq_sum.
fq_sum_line() {
    sed -n "s/^$2 //p" "/root/prov-$1.txt" | head -n 1
}
# fq_download <nome> <url>: GET dal container dei telefoni; stampa
# «<stato> <size> <sha256>».
fq_download() {
    fq_sum tel "$1" GET "$2" "$kp_ua_t54w" || return 1
    printf '%s %s %s' "$(fq_sum_line "$1" status)" "$(fq_sum_line "$1" size)" "$(fq_sum_line "$1" sha256)"
}
# fq_upload <nome> <file> <query>: POST /platform/firmware con il corpo grezzo;
# stampa il codice.
fq_upload() {
    ui_request "$1" -X POST -H "Cookie: $platform_cookie" -H 'Content-Type: application/octet-stream' \
        --data-binary "@$2" "$ui_base/platform/firmware?$3"
}
# fq_check <nome> <query> <byte>: POST /platform/firmware/check senza corpo
# (revisione finale, I4); stampa il codice.
fq_check() {
    ui_request "$1" -X POST -H "Cookie: $platform_cookie" "$ui_base/platform/firmware/check?$2&size=$3"
}
# fq_template_json <modo> <sorgente>: il corpo JSON di un file personalizzato.
fq_template_json() {
    python3 -c 'import json, sys; print(json.dumps({"mode": sys.argv[1], "source": sys.argv[2]}))' "$1" "$2"
}
# fq_put_template <nome> <produttore/modello> <modo> <sorgente>: PUT; stampa il codice.
fq_put_template() {
    api_json "$1" PUT "/$tenant_slug/phone-files/$2" "$acme_cookie" "$(fq_template_json "$3" "$4")"
}
# fq_choice <nome> <slug> <cookie> <produttore/modello> <JSON>: PUT della scelta.
fq_choice() {
    api_json "$1" PUT "/$2/firmware/$4" "$3" "$5"
}
# fq_default <nome> <produttore/modello> <JSON>: PUT del predefinito.
fq_default() {
    api_json "$1" PUT "/platform/firmware/defaults/$2" "$platform_cookie" "$3"
}
# fq_files_snapshot <nome>: scarica i file con MAC dei quattro telefoni (più
# il master comune Poly) e ne scrive gli SHA-256 in $fq_tmp/<nome>.sha; i
# corpi in /root/prov-fq-<nome>-<n>.out (1 è il Yealink di 190, 2 lo Snom).
fq_files_snapshot() {
    local f n=0
    : >"$fq_tmp/$1.sha"
    for f in "805ec0aa1609.cfg|$kp_ua_t54w" "000413aa1602.xml|$pv_ua_snom" \
        "cfg000b82aa1611.xml|$kp_ua_grandstream" "64167faa1613.cfg|$kp_ua_vvx" \
        "64167faa1613-yggdrasil.cfg|$kp_ua_vvx" "000000000000.cfg|$kp_ua_vvx"; do
        n=$((n + 1))
        [ "$(kp_file "fq-$1-$n" "${f%%|*}" "${f#*|}")" = "200" ] || return 1
        printf '%s %s\n' "${f%%|*}" "$(sha256sum <"/root/prov-fq-$1-$n.out" | cut -d' ' -f1)" >>"$fq_tmp/$1.sha"
    done
}
# fq_check15 <file>: la riga del controllo 15 di check-security, o nulla.
fq_check15() {
    grep -E '^\[(ok|avviso|errore)\] 15\. ' "$1" | head -n 1 || true
}
fq_check_security() {
    local status=0
    "$tui_bin" check-security --config "$config_file" >"/root/fq-$1.out" 2>&1 || status=$?
    echo "$status"
}
# fq_parts: i caricamenti parziali rimasti nella cartella dei firmware.
fq_parts() {
    find "$fq_dir" -maxdepth 1 -name '.upload-*' 2>/dev/null | wc -l
}
fq_bins() {
    find "$fq_dir" -maxdepth 1 -type f -name '*.bin' 2>/dev/null | wc -l
}

echo "-- 0. preparazione: SHA-256 dei file dei quattro telefoni, quattro firmware finti, nomi degli interni"
check "i file con MAC dei quattro telefoni e il master comune Poly scaricati (prima)" fq_files_snapshot prima
sed 's/^/   | /' "$fq_tmp/prima.sha"
check "prima: il file di 190 non ha static.firmware.url, il file Snom ha update_policy settings_only" \
    test "$(grep -c '^static\.firmware\.url' /root/prov-fq-prima-1.out || true) $(kp_xml /root/prov-fq-prima-2.out 'root.find(".//update_policy").text')" \
    = "0 settings_only"
check "prima: snomD785-firmware.htm riceve 404 (nessun firmware effettivo)" \
    test "$(pv_fetch tel fq-snom-stato-prima "${pv_url}snomD785-firmware.htm" "$pv_ua_snom")" = "404"
api fq-int-190 GET "/$tenant_slug/extensions/190" "$acme_cookie" >/dev/null
api fq-int-191 GET "/$tenant_slug/extensions/191" "$acme_cookie" >/dev/null
fq_name_190=$(json_get /root/ui-fq-int-190.body 'd["display_name"]')
fq_name_191=$(json_get /root/ui-fq-int-191.body 'd["display_name"]')
check "nomi di 190 e 191 letti ($fq_name_190, $fq_name_191)" test -n "$fq_name_190" -a -n "$fq_name_191"
for fw in yealink:5 grandstream:3 poly:2 snom:1; do
    head -c "$((${fw#*:} * 1024 * 1024))" /dev/urandom >"$fq_tmp/${fw%%:*}.bin"
    printf -v "fq_sha_${fw%%:*}" '%s' "$(sha256sum "$fq_tmp/${fw%%:*}.bin" | cut -d' ' -f1)"
done
# I rifiuti prima del corpo si provano con il controllo preventivo senza corpo
# (POST /platform/firmware/check, revisione finale I4) e con un caricamento
# vero di qualche MiB in HTTP/1.1 con «Expect: 100-continue», come dice il
# README (in HTTP/2 curl non aspetta il 100 e riporta 000): senza,
# il servizio risponde senza leggere il corpo e chiude la connessione mentre
# curl sta ancora inviando, e curl riporta 000.
check "quattro firmware finti da 5, 3, 2 e 1 MiB con i loro SHA-256" \
    test "$(stat -c %s "$fq_tmp/yealink.bin" "$fq_tmp/grandstream.bin" "$fq_tmp/poly.bin" "$fq_tmp/snom.bin" | tr '\n' ' ')" \
    = "5242880 3145728 2097152 1048576 " -a "${#fq_sha_yealink}${#fq_sha_snom}" = "6464"

echo "-- 1. caricamento: 201 con lo SHA-256 giusto, file 0600 in una cartella 0700; doppione 409; SHA-256 sbagliato 422; versione con / 422; Fanvil 422; controllo preventivo 204/413/422/409; Expect: 100-continue"
fq_q_yealink="vendor=yealink&models=T54W&version=96.86.0.70&file_name=T54W-96.86.0.70.rom&note=prova+16q"
ui_status=$(fq_upload fq-up-yealink "$fq_tmp/yealink.bin" "$fq_q_yealink&sha256=$fq_sha_yealink")
check "POST /platform/firmware Yealink T54W 96.86.0.70 (5 MiB) -> 201 (stato $ui_status: $(head -c 300 /root/ui-fq-up-yealink.body))" \
    test "$ui_status" = "201"
fq_short_yealink=$(json_get /root/ui-fq-up-yealink.body 'd["short_id"]')
fq_name_yealink=$(json_get /root/ui-fq-up-yealink.body 'd["file_name"]')
check "la risposta ha lo SHA-256 di sha256sum, 5242880 byte, short_id di 16 cifre esadecimali, file presente" \
    test "$(json_get /root/ui-fq-up-yealink.body '(d["sha256"], d["size"], d["file_present"])') ${#fq_short_yealink}" \
    = "('$fq_sha_yealink', 5242880, True) 16"
check "file $fq_dir/$fq_sha_yealink.bin yggdrasil:yggdrasil 600" owner_mode_is "$fq_dir/$fq_sha_yealink.bin" "yggdrasil:yggdrasil 600"
check "cartella $fq_dir yggdrasil:yggdrasil 700" owner_mode_is "$fq_dir" "yggdrasil:yggdrasil 700"
check "il file sul disco è identico a quello caricato" cmp -s "$fq_tmp/yealink.bin" "$fq_dir/$fq_sha_yealink.bin"
check "nessun caricamento parziale (.upload-*) rimasto" test "$(fq_parts)" = "0"
ui_status=$(fq_upload fq-up-doppio "$fq_tmp/yealink.bin" "vendor=yealink&models=T54W&version=96.86.0.71&file_name=T54W-96.86.0.71.rom")
check "lo stesso file di nuovo (con un'altra versione) -> 409, file già presente (stato $ui_status: $(head -c 200 /root/ui-fq-up-doppio.body))" \
    test "$ui_status" = "409"
ui_status=$(fq_check fq-up-versione "vendor=yealink&models=T54W&version=96.86.0.70&file_name=altro.rom" 1048576)
check "controllo preventivo: un altro file con la stessa versione per il T54W -> 422 (stato $ui_status: $(head -c 200 /root/ui-fq-up-versione.body))" \
    test "$ui_status $(grep -c "c'è già" /root/ui-fq-up-versione.body || true)" = "422 1"
ui_status=$(ui_request fq-up-versione-100 -X POST -H "Cookie: $platform_cookie" -H 'Content-Type: application/octet-stream' \
    --http1.1 -H 'Expect: 100-continue' --data-binary "@$fq_tmp/grandstream.bin" \
    "$ui_base/platform/firmware?vendor=yealink&models=T54W&version=96.86.0.70&file_name=altro.rom")
check "lo stesso caricamento con 3 MiB di corpo in HTTP/1.1 con Expect: 100-continue -> 422 visto da curl, non 000 (stato $ui_status: $(head -c 200 /root/ui-fq-up-versione-100.body))" \
    test "$ui_status" = "422"
ui_status=$(fq_check fq-up-grande "vendor=yealink&models=T54W&version=96.86.0.99&file_name=grande.rom" 629145600)
check "controllo preventivo: 600 MiB -> 413 con il limite di 512 MiB (stato $ui_status: $(head -c 200 /root/ui-fq-up-grande.body))" \
    test "$ui_status $(grep -c '512 MiB' /root/ui-fq-up-grande.body || true)" = "413 1"
ui_status=$(fq_check fq-up-libero "vendor=yealink&models=T54W&version=96.86.0.99&file_name=libero.rom" 1048576)
check "controllo preventivo di un caricamento ammesso -> 204 (stato $ui_status: $(head -c 200 /root/ui-fq-up-libero.body))" \
    test "$ui_status" = "204"
# Un caricamento lento in corso (1 MiB/s, SHA-256 sbagliato: finisce in 422 e
# non lascia nulla): il controllo preventivo di un altro risponde 409.
fq_slow_status="$fq_tmp/lento.status"
(ui_request fq-up-lento -X POST -H "Cookie: $platform_cookie" -H 'Content-Type: application/octet-stream' \
    --limit-rate 1M --data-binary "@$fq_tmp/yealink.bin" \
    "$ui_base/platform/firmware?vendor=yealink&models=T57W&version=96.86.0.98&file_name=lento.rom&sha256=$(printf '0%.0s' $(seq 64))" \
    >"$fq_slow_status") &
fq_slow_pid=$!
fq_has_part() {
    [ "$(fq_parts)" != "0" ]
}
check "il caricamento lento è cominciato (un parziale nella cartella) entro 10 s" wait_for 10 fq_has_part
ui_status=$(fq_check fq-up-occupato "vendor=yealink&models=T54W&version=96.86.0.99&file_name=occupato.rom" 1048576)
check "controllo preventivo con un caricamento in corso -> 409 (stato $ui_status: $(head -c 200 /root/ui-fq-up-occupato.body))" \
    test "$ui_status $(grep -c 'già in corso' /root/ui-fq-up-occupato.body || true)" = "409 1"
wait "$fq_slow_pid" || true
check "il caricamento lento finisce con 422 (SHA-256 sbagliato) e nessun parziale ($(cat "$fq_slow_status"))" \
    test "$(cat "$fq_slow_status") $(fq_parts)" = "422 0"
fq_q_grandstream="vendor=grandstream&models=GRP2614&version=1.0.13.21&file_name=grp2600fw.bin"
ui_status=$(fq_upload fq-up-sha "$fq_tmp/grandstream.bin" "$fq_q_grandstream&sha256=$(printf '0%.0s' $(seq 64))")
check "Grandstream con uno SHA-256 sbagliato -> 422 (stato $ui_status: $(head -c 200 /root/ui-fq-up-sha.body))" test "$ui_status" = "422"
check "nessun file nuovo nella cartella (un solo .bin) e nessun parziale" test "$(fq_bins) $(fq_parts)" = "1 0"
ui_status=$(fq_check fq-up-barra "vendor=grandstream&models=GRP2614&version=1.0%2F13&file_name=grp2600fw.bin" 1024)
check "controllo preventivo: una versione con / -> 422 (stato $ui_status: $(head -c 200 /root/ui-fq-up-barra.body))" test "$ui_status" = "422"
ui_status=$(fq_check fq-up-fanvil "vendor=fanvil&models=X4U&version=2.12.1&file_name=x4u.z" 1024)
check "controllo preventivo: un firmware Fanvil -> 422: Fanvil si aggiorna dalla pagina web del telefono (stato $ui_status)" test "$ui_status" = "422"
ui_status=$(ui_request fq-up-fanvil-100 -X POST -H "Cookie: $platform_cookie" -H 'Content-Type: application/octet-stream' \
    --http1.1 -H 'Expect: 100-continue' --data-binary "@$fq_tmp/grandstream.bin" \
    "$ui_base/platform/firmware?vendor=fanvil&models=X4U&version=2.12.1&file_name=x4u.z")
check "lo stesso caricamento Fanvil con 3 MiB di corpo in HTTP/1.1 con Expect: 100-continue -> 422 visto da curl (stato $ui_status)" test "$ui_status" = "422"
check "ancora un solo .bin e nessun parziale" test "$(fq_bins) $(fq_parts)" = "1 0"
ui_status=$(fq_upload fq-up-grandstream "$fq_tmp/grandstream.bin" "$fq_q_grandstream&sha256=$fq_sha_grandstream")
check "POST Grandstream GRP2614 1.0.13.21 -> 201 (stato $ui_status: $(head -c 200 /root/ui-fq-up-grandstream.body))" test "$ui_status" = "201"
ui_status=$(fq_upload fq-up-poly "$fq_tmp/poly.bin" "vendor=poly&models=VVX450&version=6.4.6.2012&file_name=VVX450-6.4.6.2012.sip.ld&sha256=$fq_sha_poly")
check "POST Poly VVX450 6.4.6.2012 -> 201 (stato $ui_status: $(head -c 200 /root/ui-fq-up-poly.body))" test "$ui_status" = "201"
ui_status=$(fq_upload fq-up-snom "$fq_tmp/snom.bin" "vendor=snom&models=D785&version=10.1.175.12&file_name=snomD785-10.1.175.12-r.bin&sha256=$fq_sha_snom")
check "POST Snom D785 10.1.175.12 -> 201 (stato $ui_status: $(head -c 200 /root/ui-fq-up-snom.body))" test "$ui_status" = "201"
for v in grandstream poly snom; do
    printf -v "fq_short_$v" '%s' "$(json_get "/root/ui-fq-up-$v.body" 'd["short_id"]')"
    printf -v "fq_name_$v" '%s' "$(json_get "/root/ui-fq-up-$v.body" 'd["file_name"]')"
done
check "quattro .bin nella cartella, tutti 600, nessun parziale" \
    test "$(fq_bins) $(fq_parts) $(stat -c %a "$fq_dir"/*.bin | sort -u)" = "4 0 600"
ui_status=$(api fq-libreria GET /platform/firmware "$platform_cookie")
check "GET /platform/firmware: quattro voci, 11 MiB in tutto (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-libreria.body '(len(d["entries"]), d["total_size"])')" = "200 (4, 11534336)"

echo "-- 2. predefinito di piattaforma per Yealink T54W: il file di 190 ha static.firmware.url; GET 200 con lo stesso SHA-256; HEAD con Content-Length ed ETag; Range ignorato"
ui_status=$(fq_default fq-def-yealink yealink/T54W '{"version":"96.86.0.70"}')
check "PUT /platform/firmware/defaults/yealink/T54W 96.86.0.70 -> 200 (stato $ui_status: $(head -c 200 /root/ui-fq-def-yealink.body))" \
    test "$ui_status" = "200"
fq_url_yealink="${pv_url}fw-$fq_short_yealink-$fq_name_yealink"
check "GET del file di 190 -> 200" test "$(kp_file fq-y190-def 805ec0aa1609.cfg "$kp_ua_t54w")" = "200"
check "static.firmware.url è l'URL del token con fw-<short_id>-$fq_name_yealink" \
    grep -qxF "static.firmware.url = $fq_url_yealink" /root/prov-fq-y190-def.out
check "il firmware Yealink dal container dei telefoni: 200, 5242880 byte, lo stesso SHA-256" \
    test "$(fq_download fq-dl-yealink "$fq_url_yealink")" = "200 5242880 $fq_sha_yealink"
check "intestazioni: application/octet-stream, no-store, ETag con lo SHA-256, nessun Accept-Ranges" \
    test "$(pv_header fq-dl-yealink content-type)|$(pv_header fq-dl-yealink cache-control)|$(pv_header fq-dl-yealink etag)|$(pv_header fq-dl-yealink accept-ranges | wc -l)" \
    = "application/octet-stream|no-store|\"$fq_sha_yealink\"|0"
check "HEAD: 200, Content-Length 5242880, ETag, corpo vuoto" \
    test "$(fq_sum tel fq-head-yealink HEAD "$fq_url_yealink" "$kp_ua_t54w" && echo "$(fq_sum_line fq-head-yealink status) $(pv_header fq-head-yealink content-length) $(pv_header fq-head-yealink etag) $(fq_sum_line fq-head-yealink size)")" \
    = "200 5242880 \"$fq_sha_yealink\" 0"
check "Range: bytes=0-99 ignorato: 200 con il corpo intero (Task 1, V8)" \
    test "$(fq_sum tel fq-range GET "$fq_url_yealink" "$kp_ua_t54w" "Range: bytes=0-99" && echo "$(fq_sum_line fq-range status) $(fq_sum_line fq-range size)")" \
    = "200 5242880"
# Task 1, V4: Yealink non ha una chiave di confronto; il server non risponde
# mai 304, quindi un telefono che controlla due volte di fila riceve due
# volte il corpo intero. Se il telefono lo riscarica si sa solo con
# l'hardware: qui si registra il comportamento del server.
check "If-None-Match con l'ETag: ancora 200 con il corpo intero (nessun 304: un secondo check-sync riceve di nuovo il file)" \
    test "$(fq_sum tel fq-inm GET "$fq_url_yealink" "$kp_ua_t54w" "If-None-Match: \"$fq_sha_yealink\"" && echo "$(fq_sum_line fq-inm status) $(fq_sum_line fq-inm size)")" \
    = "200 5242880"
echo "   | V4: due richieste di fila del firmware Yealink ricevono due volte 200 con il corpo intero (nessuna chiave di confronto nel file, nessun 304)"

echo "-- 3. scelta del tenant: off toglie static.firmware.url e l'URL dà 404; platform lo rimette"
ui_status=$(fq_choice fq-off-acme "$tenant_slug" "$acme_cookie" yealink/T54W '{"type":"off"}')
check "PUT /$tenant_slug/firmware/yealink/T54W off -> 200 (stato $ui_status: $(head -c 200 /root/ui-fq-off-acme.body))" test "$ui_status" = "200"
check "il file di 190 non ha più static.firmware.url" \
    test "$(kp_file fq-y190-off 805ec0aa1609.cfg "$kp_ua_t54w") $(grep -c '^static\.firmware\.url' /root/prov-fq-y190-off.out || true)" = "200 0"
check "l'URL del firmware con il token di acme: 404 (non è effettivo per acme)" \
    test "$(fq_download fq-dl-off "$fq_url_yealink" | cut -d' ' -f1)" = "404"
ui_status=$(fq_choice fq-platform-acme "$tenant_slug" "$acme_cookie" yealink/T54W '{"type":"platform"}')
check "PUT ... platform -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "static.firmware.url torna e l'URL dà di nuovo 200" \
    test "$(kp_file fq-y190-torna 805ec0aa1609.cfg "$kp_ua_t54w") $(grep -cxF "static.firmware.url = $fq_url_yealink" /root/prov-fq-y190-torna.out || true) $(fq_download fq-dl-torna "$fq_url_yealink" | cut -d' ' -f1)" \
    = "200 1 200"

echo "-- 4. isolamento: beta (nessuna scelta) riceve il predefinito, con off 404; token inventato 404 ed evento; short_id inventato 404 senza evento"
fq_url_beta="${pv_url_beta}fw-$fq_short_yealink-$fq_name_yealink"
check "il firmware con il token di beta: 200 e lo stesso SHA-256" \
    test "$(fq_download fq-dl-beta "$fq_url_beta")" = "200 5242880 $fq_sha_yealink"
ui_status=$(fq_choice fq-off-beta beta "$beta_cookie" yealink/T54W '{"type":"off"}')
check "PUT /beta/firmware/yealink/T54W off -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "con off di beta il token di beta riceve 404" test "$(fq_download fq-dl-beta-off "$fq_url_beta" | cut -d' ' -f1)" = "404"
check "acme riceve ancora 200 (la scelta di beta non tocca acme)" test "$(fq_download fq-dl-acme-ancora "$fq_url_yealink" | cut -d' ' -f1)" = "200"
ui_status=$(fq_choice fq-platform-beta beta "$beta_cookie" yealink/T54W '{"type":"platform"}')
check "beta torna al predefinito -> 200 (stato $ui_status)" test "$ui_status" = "200"
fq_events_before=$(pv_events "$SIPP_PHONE_IP")
check "token inventato con il nome del firmware: 404" \
    test "$(fq_download fq-dl-inventato "$pv_https/_prov/$fq_fake_token/fw-$fq_short_yealink-$fq_name_yealink" | cut -d' ' -f1)" = "404"
check "un evento prov_scan in più per $SIPP_PHONE_IP" test "$(pv_events "$SIPP_PHONE_IP")" = "$((fq_events_before + 1))"
check "short_id inventato con il token giusto: 404" \
    test "$(fq_download fq-dl-short "${pv_url}fw-$fq_fake_short-$fq_name_yealink" | cut -d' ' -f1)" = "404"
check "nessun evento prov_scan per lo short_id inventato" test "$(pv_events "$SIPP_PHONE_IP")" = "$((fq_events_before + 1))"

echo "-- 5. Grandstream: con la scelta di acme P192, P232, P238 e P6767; il firmware con il nome fisso del telefono"
ui_status=$(fq_choice fq-gs-scelta "$tenant_slug" "$acme_cookie" grandstream/GRP2614 '{"type":"version","version":"1.0.13.21"}')
check "PUT /$tenant_slug/firmware/grandstream/GRP2614 1.0.13.21 -> 200 (stato $ui_status: $(head -c 200 /root/ui-fq-gs-scelta.body))" test "$ui_status" = "200"
check "GET cfg000b82aa1611.xml -> 200" test "$(kp_file fq-gs cfg000b82aa1611.xml "$kp_ua_grandstream")" = "200"
fq_gs_p=$(kp_xml /root/prov-fq-gs.out '"|".join((root.find("config").find(p).text or "") for p in ("P192", "P232", "P238", "P6767"))')
check "XML ben formato: P192 = $PBX_IP:8443/_prov/<token> senza schema, P232 = fw-<short_id>-, P238 = 1, P6767 = 2 (HTTPS)" \
    test "$fq_gs_p" = "$PBX_IP:8443/_prov/$pv_tok_3|fw-$fq_short_grandstream-|1|2"
check "fw-<short_id>-grp2600fw.bin (il nome che chiede il telefono): 200 e lo SHA-256 giusto" \
    test "$(fq_download fq-dl-gs "${pv_url}fw-$fq_short_grandstream-grp2600fw.bin")" = "200 3145728 $fq_sha_grandstream"

echo "-- 6. Poly: il master del VVX450 ha APP_FILE_PATH relativo senza token; 000000000000.cfg ha APP_FILE_PATH_VVX450"
ui_status=$(fq_choice fq-poly-scelta "$tenant_slug" "$acme_cookie" poly/VVX450 '{"type":"version","version":"6.4.6.2012"}')
check "PUT /$tenant_slug/firmware/poly/VVX450 6.4.6.2012 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "GET del master 64167faa1613.cfg -> 200" test "$(kp_file fq-poly-master 64167faa1613.cfg "$kp_ua_vvx")" = "200"
check "APP_FILE_PATH = fw-<short_id>-$fq_name_poly, nessun token nel master" \
    test "$(kp_xml /root/prov-fq-poly-master.out 'root.get("APP_FILE_PATH")') $(grep -cF -- "$pv_tok_3" /root/prov-fq-poly-master.out || true)" \
    = "fw-$fq_short_poly-$fq_name_poly 0"
check "GET 000000000000.cfg -> 200 con APP_FILE_PATH_VVX450 = fw-<short_id>-$fq_name_poly" \
    test "$(kp_file fq-poly-comune 000000000000.cfg "$kp_ua_vvx") $(kp_xml /root/prov-fq-poly-comune.out 'root.get("APP_FILE_PATH_VVX450")')" \
    = "200 fw-$fq_short_poly-$fq_name_poly"
check "il firmware Poly con il token: 200 e lo SHA-256 giusto" \
    test "$(fq_download fq-dl-poly "${pv_url}fw-$fq_short_poly-$fq_name_poly")" = "200 2097152 $fq_sha_poly"

echo "-- 7. Snom: senza firmware effettivo snomD785-firmware.htm 404; con la scelta 200 con l'URL del file, e il file di 191 ha update_policy auto_update"
check "snomD785-firmware.htm senza firmware effettivo: 404" \
    test "$(pv_fetch tel fq-snom-stato-404 "${pv_url}snomD785-firmware.htm" "$pv_ua_snom")" = "404"
ui_status=$(fq_choice fq-snom-scelta "$tenant_slug" "$acme_cookie" snom/D785 '{"type":"version","version":"10.1.175.12"}')
check "PUT /$tenant_slug/firmware/snom/D785 10.1.175.12 -> 200 (stato $ui_status)" test "$ui_status" = "200"
fq_url_snom="${pv_url}fw-$fq_short_snom-$fq_name_snom"
check "snomD785-firmware.htm: 200, XML ben formato con <firmware> = URL del firmware Snom" \
    test "$(pv_fetch tel fq-snom-stato "${pv_url}snomD785-firmware.htm" "$pv_ua_snom") $(pv_body fq-snom-stato >/root/prov-fq-snom-stato.out; kp_xml /root/prov-fq-snom-stato.out 'root.find("firmware").text')" \
    = "200 $fq_url_snom"
check "GET del file di 191 -> 200" test "$(kp_file fq-snom 000413aa1602.xml "$pv_ua_snom")" = "200"
check "update_policy auto_update, firmware_status = l'URL di snomD785-firmware.htm, nessuna chiave firmware" \
    test "$(kp_xml /root/prov-fq-snom.out '(root.find(".//update_policy").text, root.find(".//firmware_status").text, root.find(".//firmware"))')" \
    = "('auto_update', '${pv_url}snomD785-firmware.htm', None)"
check "il firmware Snom con il token: 200 e lo SHA-256 giusto" \
    test "$(fq_download fq-dl-snom "$fq_url_snom")" = "200 1048576 $fq_sha_snom"

echo "-- 8. stato del firmware dallo User-Agent: 96.85.0.5 da_aggiornare, 96.86.0.70 aggiornato"
ui_status=$(fq_choice fq-y-scelta "$tenant_slug" "$acme_cookie" yealink/T54W '{"type":"version","version":"96.86.0.70"}')
check "acme sceglie 96.86.0.70 per il T54W -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "richiesta di 190 da $SIPP_ALT_IP con User-Agent 96.85.0.5 -> 200" \
    test "$(pv_fetch alt fq-ua-vecchio "${pv_url}805ec0aa1609.cfg" "$fq_ua_t54w_old")" = "200"
ui_status=$(api fq-det-vecchio GET "/$tenant_slug/phones/805ec0aa1609" "$acme_cookie")
check "il dettaglio dice da_aggiornare: desiderata 96.86.0.70 del tenant, letta 96.85.0.5 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-det-vecchio.body '(d["firmware"]["status"], d["firmware"]["desired"], d["firmware"]["source"], d["firmware"]["current"])')" \
    = "200 ('da_aggiornare', '96.86.0.70', 'tenant', '96.85.0.5')"
check "richiesta di 190 da $SIPP_PHONE_IP con User-Agent 96.86.0.70 -> 200" \
    test "$(pv_fetch tel fq-ua-nuovo "${pv_url}805ec0aa1609.cfg" "$fq_ua_t54w_new")" = "200"
ui_status=$(api fq-det-nuovo GET "/$tenant_slug/phones/805ec0aa1609" "$acme_cookie")
check "il dettaglio dice aggiornato (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-det-nuovo.body '(d["firmware"]["status"], d["firmware"]["current"])')" = "200 ('aggiornato', '96.86.0.70')"

echo "-- 9. cancellazione: in uso 409 con la piattaforma e il tenant; tolti i riferimenti 204 e il file sparisce"
ui_status=$(api fq-del-uso DELETE "/platform/firmware/$fq_short_yealink" "$platform_cookie")
check "DELETE del firmware T54W in uso -> 409 (stato $ui_status: $(head -c 300 /root/ui-fq-del-uso.body))" test "$ui_status" = "409"
check "in_use_by nomina la piattaforma e il tenant acme per yealink/T54W" \
    test "$(json_get /root/ui-fq-del-uso.body 'sorted(d["in_use_by"])')" = "['piattaforma yealink/T54W', 'tenant acme (yealink/T54W)']"
check "il file è ancora sul disco" test -f "$fq_dir/$fq_sha_yealink.bin"
ui_status=$(fq_choice fq-y-platform "$tenant_slug" "$acme_cookie" yealink/T54W '{"type":"platform"}')
check "acme torna al predefinito per il T54W -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(fq_default fq-def-via yealink/T54W '{"version":null}')
check "predefinito del T54W tolto -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api fq-del DELETE "/platform/firmware/$fq_short_yealink" "$platform_cookie")
check "DELETE del firmware T54W senza riferimenti -> 204 (stato $ui_status: $(head -c 200 /root/ui-fq-del.body))" test "$ui_status" = "204"
check "il file $fq_sha_yealink.bin non c'è più; restano tre .bin" test ! -e "$fq_dir/$fq_sha_yealink.bin" -a "$(fq_bins)" = "3"
check "l'URL del firmware cancellato dà 404" test "$(fq_download fq-dl-cancellato "$fq_url_yealink" | cut -d' ' -f1)" = "404"
check "il file di 190 non ha più static.firmware.url" \
    test "$(kp_file fq-y190-senza 805ec0aa1609.cfg "$kp_ua_t54w") $(grep -c '^static\.firmware\.url' /root/prov-fq-y190-senza.out || true)" = "200 0"

echo "-- 10. file personalizzato «Aggiunte» Yealink T54W: le due righe in fondo; anteprima senza password; la password vera solo nel file scaricato"
# Il sottocomando nascosto del binario di release (musl statico): si limita
# con setrlimit, legge una richiesta JSON e risponde in JSON, codice 0 anche
# per una richiesta sbagliata.
fq_child_status=0
printf '{}' | timeout 10 "$tui_bin" render-template >/root/fq-figlio.out 2>/dev/null || fq_child_status=$?
check "yggdrasil render-template (binario di release) risponde in JSON a una richiesta non valida, codice 0 ($(head -c 200 /root/fq-figlio.out))" \
    test "$fq_child_status $(json_get /root/fq-figlio.out 'd["error"]["message"]')" = "0 richiesta di rendering non valida"
fq_src_y1=$'# sorgente16q-yealink-uno\nfeatures.dnd.enable = 1\nphone.label_extra = {{ lines[0].number }}-{{ phone.mac }}\n'
ui_status=$(fq_put_template fq-y-extra yealink/T54W extra "$fq_src_y1")
check "PUT /$tenant_slug/phone-files/yealink/T54W extra -> 200 (stato $ui_status: $(head -c 300 /root/ui-fq-y-extra.body))" \
    test "$ui_status" = "200"
check "la risposta: modo extra, nessun avviso, Cache-Control no-store" \
    test "$(json_get /root/ui-fq-y-extra.body '(d["template"]["mode"], d["warnings"])') $(header_values fq-y-extra cache-control)" = "('extra', []) no-store"
check "GET del file di 190 -> 200 (il processo figlio render-template del binario di release ha reso il template)" \
    test "$(kp_file fq-y190-extra 805ec0aa1609.cfg "$kp_ua_t54w")" = "200"
check "il file finisce con features.dnd.enable = 1 e phone.label_extra = 190-805ec0aa1609" \
    test "$(tail -n 2 /root/prov-fq-y190-extra.out | tr '\n' '|')" = "features.dnd.enable = 1|phone.label_extra = 190-805ec0aa1609|"
check "le righe del file generato ci sono ancora (account.1.user_name di 190)" \
    grep -qxF "account.1.user_name = $tenant_slug-190" /root/prov-fq-y190-extra.out
ui_status=$(api fq-anteprima-tel GET "/$tenant_slug/phones/805ec0aa1609/preview" "$acme_cookie")
check "anteprima del telefono di 190 -> 200 senza la password di 190 (stato $ui_status)" \
    test "$ui_status $(grep -cF -- "$pv_new_pass_190" /root/ui-fq-anteprima-tel.body || true)" = "200 0"
check "con Phones: Scrittura l'anteprima ha il template applicato (phone.label_extra in fondo)" \
    grep -qxF "phone.label_extra = 190-805ec0aa1609" /root/ui-fq-anteprima-tel.body
ui_status=$(api fq-anteprima-lettore GET "/$tenant_slug/phones/805ec0aa1609/preview" "$pv_reader_cookie")
check "con Phones: Lettura l'anteprima del telefono di 190 -> 200 senza il template: né phone.label_extra né il commento della sorgente (Ruling 14; stato $ui_status)" \
    test "$ui_status $(grep -c 'phone\.label_extra' /root/ui-fq-anteprima-lettore.body || true) $(grep -c sorgente16q /root/ui-fq-anteprima-lettore.body || true)" = "200 0 0"
check "l'anteprima per Lettura è il file generato, con la password mascherata" \
    grep -qxF "account.1.user_name = $tenant_slug-190" /root/ui-fq-anteprima-lettore.body
ui_status=$(ui_request fq-pagina-lettore -H "Cookie: $pv_reader_cookie" "$ui_base/$tenant_slug/admin/phones/805ec0aa1609")
check "la pagina del telefono di 190 con Phones: Lettura dice che l'anteprima è senza il template e non ha phone.label_extra (stato $ui_status)" \
    test "$ui_status $(body_has fq-pagina-lettore "richiede il permesso Scrittura sui telefoni" && echo nota) $(grep -c 'phone\.label_extra' /root/ui-fq-pagina-lettore.body || true)" = "200 nota 0"
fq_src_y2=$'# sorgente16q-yealink-due\nphone.label_secret = {{ lines[0].password }}\n'
ui_status=$(api_json fq-y-anteprima POST "/$tenant_slug/phone-files/yealink/T54W/preview" "$acme_cookie" \
    "$(python3 -c 'import json, sys; print(json.dumps({"mode": "extra", "source": sys.argv[1], "mac": "80:5e:c0:aa:16:09"}))' "$fq_src_y2")")
check "anteprima del template con {{ lines[0].password }} sul telefono di 190 -> 200 con ******** (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-y-anteprima.body '("phone.label_secret = ********" in d["text"].splitlines(), d["errors"])')" = "200 (True, [])"
check "l'anteprima non contiene la password di 190" not grep -qF -- "$pv_new_pass_190" /root/ui-fq-y-anteprima.body
ui_status=$(fq_put_template fq-y-segreto yealink/T54W extra "$fq_src_y2")
check "PUT del template con la password -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "il file scaricato con il token ha la password vera di 190 in phone.label_secret" \
    test "$(kp_file fq-y190-segreto 805ec0aa1609.cfg "$kp_ua_t54w") $(grep -cxF "phone.label_secret = $pv_new_pass_190" /root/prov-fq-y190-segreto.out || true)" = "200 1"
ui_status=$(ui_request fq-editor -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/phones/files/yealink/T54W")
check "pagina dell'editor /$tenant_slug/admin/phones/files/yealink/T54W -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "l'HTML dell'editor non contiene la password di 190" not grep -qF -- "$pv_new_pass_190" /root/ui-fq-editor.body

echo "-- 11. escape: un nome ostile con a capo resta su una riga nel Yealink; nel Snom l'XML resta ben formato"
fq_time=$(date +%s)
ui_status=$(api fq-ostile-190 PUT "/$tenant_slug/extensions/190" "$acme_cookie" 'display_name=Ostile%0Aaccount.1.password+%3D+x')
check "PUT /$tenant_slug/extensions/190 con il nome «Ostile\\naccount.1.password = x» -> 200 (stato $ui_status)" test "$ui_status" = "200"
fq_src_y3=$'# sorgente16q-yealink-tre\nphone.label_name = {{ lines[0].display_name }}\n'
ui_status=$(fq_put_template fq-y-nome yealink/T54W extra "$fq_src_y3")
check "PUT del template Yealink che stampa il nome -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "GET del file di 190 -> 200" test "$(kp_file fq-y190-ostile 805ec0aa1609.cfg "$kp_ua_t54w")" = "200"
check "una sola riga phone.label_name, senza a capo, e nessuna riga account.1.password = x" \
    test "$(grep -c '^phone\.label_name = ' /root/prov-fq-y190-ostile.out || true) $(grep -cxF 'phone.label_name = Ostileaccount.1.password = x' /root/prov-fq-y190-ostile.out || true) $(grep -cxF 'account.1.password = x' /root/prov-fq-y190-ostile.out || true)" \
    = "1 1 0"
ui_status=$(api fq-ostile-191 PUT "/$tenant_slug/extensions/191" "$acme_cookie" 'display_name=Ostile+%3Cx%3E+%26+%22y%22%0A%3C%2Fphone-settings%3E')
check "PUT /$tenant_slug/extensions/191 con un nome con <, &, \" e a capo -> 200 (stato $ui_status)" test "$ui_status" = "200"
fq_src_s1=$'<!-- sorgente16q-snom-uno -->\n<yggdrasil_prova16q perm="">{{ lines[0].display_name }}</yggdrasil_prova16q>\n'
ui_status=$(fq_put_template fq-s-nome snom/D785 extra "$fq_src_s1")
check "PUT /$tenant_slug/phone-files/snom/D785 extra che stampa il nome -> 200 (stato $ui_status: $(head -c 300 /root/ui-fq-s-nome.body))" test "$ui_status" = "200"
check "GET del file di 191 -> 200" test "$(kp_file fq-snom-ostile 000413aa1602.xml "$pv_ua_snom")" = "200"
check "XML ben formato (xml.etree) e il nome arriva intero, senza a capo, come testo" \
    test "$(kp_xml /root/prov-fq-snom-ostile.out 'root.find(".//yggdrasil_prova16q").text')" = 'Ostile <x> & "y"</phone-settings>'
fq_restore_names() {
    local s1 s2
    s1=$(api fq-nome-190 PUT "/$tenant_slug/extensions/190" "$acme_cookie" "display_name=$(python3 -c 'import sys, urllib.parse; print(urllib.parse.quote_plus(sys.argv[1]))' "$fq_name_190")")
    s2=$(api fq-nome-191 PUT "/$tenant_slug/extensions/191" "$acme_cookie" "display_name=$(python3 -c 'import sys, urllib.parse; print(urllib.parse.quote_plus(sys.argv[1]))' "$fq_name_191")")
    [ "$s1 $s2" = "200 200" ]
}
check "nomi di 190 e 191 rimessi come prima" fq_restore_names
check "reload riuscito dopo i nomi, entro 30 s" wait_for 30 reload_ok_since "$fq_time"

echo "-- 12. validazione: 422 con la riga; include, debug, variabile sconosciuta, cicli e raddoppi (processo figlio) senza fermare il servizio; XML e righe sbagliate"
# fq_invalid <nome> <produttore/modello> <modo> <sorgente>: PUT che deve dare
# 422 con almeno un errore; stampa «<stato> <riga del primo errore>».
fq_invalid() {
    local status
    status=$(fq_put_template "$1" "$2" "$3" "$4")
    printf '%s %s' "$status" "$(json_get "/root/ui-$1.body" 'd["errors"][0]["line"] if d["errors"] else "nessuno"')"
}
check "sintassi rotta alla riga 2 -> 422 con la riga 2" \
    test "$(fq_invalid fq-v-sintassi yealink/T54W extra $'features.dnd.enable = 1\n{% if %}\n')" = "422 2"
check "{% include 'x' %} -> 422" test "$(fq_invalid fq-v-include yealink/T54W extra "{% include 'x' %}" | cut -d' ' -f1)" = "422"
check "{{ debug() }} -> 422" test "$(fq_invalid fq-v-debug yealink/T54W extra $'phone.x = {{ debug() }}\n' | cut -d' ' -f1)" = "422"
check "{{ non_esiste }} -> 422" test "$(fq_invalid fq-v-sconosciuta yealink/T54W extra $'phone.x = {{ non_esiste }}\n' | cut -d' ' -f1)" = "422"
check "ciclo annidato range(100000) (fuel) -> 422" \
    test "$(fq_invalid fq-v-ciclo yealink/T54W extra '{% for i in range(100000) %}{% for j in range(100000) %}{% endfor %}{% endfor %}' | cut -d' ' -f1)" = "422"
fq_doubling="{% set a = 'xxxxxxxxxxxxxxxx' %}"
for _ in $(seq 40); do
    fq_doubling="$fq_doubling{% set a = a ~ a %}"
done
fq_doubling="${fq_doubling}phone.x = {{ a|length }}"
fq_pid_before=$(svc_pid)
# Millisecondi con python3: il date di busybox (Alpine) non ha %N.
fq_now_ms() {
    python3 -c 'import time; print(int(time.time() * 1000))'
}
fq_start=$(fq_now_ms)
fq_doubling_out=$(fq_invalid fq-v-raddoppio yealink/T54W extra "$fq_doubling")
fq_ms=$(($(fq_now_ms) - fq_start))
check "stringa che raddoppia quaranta volte -> 422 in $fq_ms ms (entro 5 s)" \
    test "$(cut -d' ' -f1 <<<"$fq_doubling_out")" = "422" -a "$fq_ms" -lt 5000
check "il servizio è vivo: stesso PID ($fq_pid_before) e /healthz 200" \
    test "$(svc_pid)" = "$fq_pid_before" -a "$(http_status "$health_url")" = "200"
check "Snom «File intero» con la radice sbagliata -> 422" \
    test "$(fq_invalid fq-v-radice snom/D785 replace '<?xml version="1.0"?><altro/>' | cut -d' ' -f1)" = "422"
check "Snom «Aggiunte» con un frammento XML malformato -> 422" \
    test "$(fq_invalid fq-v-frammento snom/D785 extra '<user_realname perm="">aperto' | cut -d' ' -f1)" = "422"
check "Yealink con una riga senza = alla riga 2 -> 422 con la riga 2" \
    test "$(fq_invalid fq-v-uguale yealink/T54W extra $'features.dnd.enable = 1\nriga senza uguale\n')" = "422 2"
check "i messaggi d'errore non contengono la password di 190" \
    test "$(cat /root/ui-fq-v-*.body | grep -cF -- "$pv_new_pass_190" || true)" = "0"
ui_status=$(api fq-y-dopo GET "/$tenant_slug/phone-files/yealink/T54W" "$acme_cookie")
check "il template salvato è ancora quello di prima (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-y-dopo.body '"sorgente16q-yealink-tre" in d["source"]')" = "200 True"

echo "-- 13. «File intero» Snom D785: {{ generated }} più un commento XML"
fq_src_s2=$'{{ generated }}\n<!-- sorgente16q-snom-due -->\n'
ui_status=$(fq_put_template fq-s-intero snom/D785 replace "$fq_src_s2")
check "PUT /$tenant_slug/phone-files/snom/D785 replace -> 200 (stato $ui_status: $(head -c 300 /root/ui-fq-s-intero.body))" test "$ui_status" = "200"
check "GET del file di 191 -> 200" test "$(kp_file fq-snom-intero 000413aa1602.xml "$pv_ua_snom")" = "200"
check "XML ben formato con radice settings, con il commento e l'account di 191" \
    test "$(kp_xml /root/prov-fq-snom-intero.out 'root.tag') $(grep -c 'sorgente16q-snom-due' /root/prov-fq-snom-intero.out || true) $(grep -cF "$tenant_slug-191" /root/prov-fq-snom-intero.out | sed 's/^[1-9][0-9]*$/si/')" \
    = "settings 1 si"

echo "-- 14. ripiego: un template Grandstream con lines[1] su un telefono con una linea serve il file generato"
fq_src_g1=$'<!-- sorgente16q-grandstream -->\n<P20000>{{ lines[1].number }}</P20000>\n'
ui_status=$(fq_put_template fq-g-ripiego grandstream/GRP2614 extra "$fq_src_g1")
check "PUT /$tenant_slug/phone-files/grandstream/GRP2614 -> 200 con l'avviso per il telefono di 192 (stato $ui_status: $(head -c 300 /root/ui-fq-g-ripiego.body))" \
    test "$ui_status $(json_get /root/ui-fq-g-ripiego.body 'any("00:0b:82:aa:16:11" in w for w in d["warnings"])')" = "200 True"
ui_status=$(api fq-det-gs-prima GET "/$tenant_slug/phones/000b82aa1611" "$acme_cookie")
check "prima che il telefono scarichi il file, il dettaglio di 192 non ha file_personalizzato_non_valido: l'avviso viene da last_error, il dettaglio non rende (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-det-gs-prima.body '"file_personalizzato_non_valido" in d["warnings"]')" = "200 False"
check "GET cfg000b82aa1611.xml -> 200, il file generato (nessun P20000, l'account di 192)" \
    test "$(kp_file fq-gs-ripiego cfg000b82aa1611.xml "$kp_ua_grandstream") $(grep -c 'P20000' /root/prov-fq-gs-ripiego.out || true) $(kp_xml /root/prov-fq-gs-ripiego.out 'root.find("config").find("P35").text')" \
    = "200 0 $tenant_slug-192"
ui_status=$(api fq-det-gs GET "/$tenant_slug/phones/000b82aa1611" "$acme_cookie")
check "il dettaglio del telefono di 192 ha file_personalizzato_non_valido (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-det-gs.body '("file_personalizzato_non_valido" in d["warnings"], d["file_template"])')" = "200 (True, 'extra')"
ui_status=$(api fq-g-errore GET "/$tenant_slug/phone-files/grandstream/GRP2614" "$acme_cookie")
check "il template ha last_error sul telefono di 192, senza la password (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-g-errore.body 'd["last_error"]["mac"]') $(grep -cF -- "$kp_pass_192" /root/ui-fq-g-errore.body || true)" = "200 00:0b:82:aa:16:11 0"
check "la password di 192 non è nel log del servizio" absent_from_logs "$kp_pass_192"
# L'avviso sparisce al primo scaricamento riuscito dello stesso telefono, con
# la stessa versione del template: un template che fallisce solo con
# l'etichetta «rotto» (revisione finale, I2).
fq_src_g2=$'<!-- sorgente16q-grandstream-due -->\n<P20000>{% if phone.label == "rotto" %}{{ lines[1].number }}{% else %}{{ lines[0].number }}{% endif %}</P20000>\n'
ui_status=$(pv_phone fq-gs-rotto PUT "/$tenant_slug/phones/000b82aa1611" '{"vendor":"grandstream","model":"GRP2614","extension":"192","label":"rotto"}')
check "etichetta «rotto» al telefono di 192 -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(fq_put_template fq-g-due grandstream/GRP2614 extra "$fq_src_g2")
check "PUT del template che fallisce solo con l'etichetta «rotto» -> 200 con l'avviso per 192 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-g-due.body 'any("00:0b:82:aa:16:11" in w for w in d["warnings"])')" = "200 True"
check "il telefono di 192 scarica il file generato (nessun P20000)" \
    test "$(kp_file fq-gs-rotto cfg000b82aa1611.xml "$kp_ua_grandstream") $(grep -c 'P20000' /root/prov-fq-gs-rotto.out || true)" = "200 0"
ui_status=$(api fq-det-gs-rotto GET "/$tenant_slug/phones/000b82aa1611" "$acme_cookie")
check "dopo lo scaricamento fallito il dettaglio di 192 ha file_personalizzato_non_valido (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-det-gs-rotto.body '"file_personalizzato_non_valido" in d["warnings"]')" = "200 True"
ui_status=$(pv_phone fq-gs-sano PUT "/$tenant_slug/phones/000b82aa1611" '{"vendor":"grandstream","model":"GRP2614","extension":"192"}')
check "etichetta tolta al telefono di 192 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "il telefono di 192 scarica il file con il template (P20000 = 192)" \
    test "$(kp_file fq-gs-sano cfg000b82aa1611.xml "$kp_ua_grandstream") $(kp_xml /root/prov-fq-gs-sano.out 'root.find(".//P20000").text')" = "200 192"
ui_status=$(api fq-det-gs-sano GET "/$tenant_slug/phones/000b82aa1611" "$acme_cookie")
check "dopo lo scaricamento riuscito l'avviso sparisce dal dettaglio di 192 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-det-gs-sano.body '"file_personalizzato_non_valido" in d["warnings"]')" = "200 False"
ui_status=$(api fq-g-pulito GET "/$tenant_slug/phone-files/grandstream/GRP2614" "$acme_cookie")
check "e il template non ha più last_error (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-g-pulito.body 'd["last_error"]')" = "200 None"
# Di nuovo il template del ripiego con l'errore su 192, per i casi seguenti.
ui_status=$(fq_put_template fq-g-ripiego-2 grandstream/GRP2614 extra "$fq_src_g1")
check "di nuovo il template del ripiego -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "il telefono di 192 lo scarica (file generato) e il template ha di nuovo last_error" \
    test "$(kp_file fq-gs-ripiego-2 cfg000b82aa1611.xml "$kp_ua_grandstream") $(api fq-g-errore-2 GET "/$tenant_slug/phone-files/grandstream/GRP2614" "$acme_cookie") $(json_get /root/ui-fq-g-errore-2.body 'd["last_error"]["mac"]')" \
    = "200 200 00:0b:82:aa:16:11"

echo "-- 20. backup manuale: phone_file_templates dentro, collezione firmware e cartella dei firmware fuori"
ui_status=$(bk_send fq-esegui POST /platform/backup/esegui)
check "POST /platform/backup/esegui -> 202 (stato $ui_status)" test "$ui_status" = "202"
fq_backup=$(json_get /root/ui-bk-fq-esegui.body 'd["nome"]')
check "il backup $fq_backup finisce entro 60 s ed è leggibile" \
    wait_for 60 bk_state_is "[(f['leggibile']) for f in d['file'] if f['nome'] == '$fq_backup'] + [(d['ultimo_esito'] or {}).get('riuscito')]" "[True, True]"
fq_age=$(bk_age_dir || true)
check "age disponibile per leggere il backup (${fq_age:-manca})" test -n "$fq_age"
grep '^AGE-SECRET-KEY-PQ-1' "$bk_keys" | head -n 1 >"$fq_tmp/identita.txt"
chmod 0600 "$fq_tmp/identita.txt"
check "decifratura del backup con l'identità della macchina" \
    "$fq_age/age" -d -i "$fq_tmp/identita.txt" -o "$fq_tmp/backup.tar.gz" "$bk_dir/$fq_backup"
tar -tzf "$fq_tmp/backup.tar.gz" >"$fq_tmp/backup.list" 2>/dev/null || true
rm -f "$fq_tmp/identita.txt"
check "il backup contiene mongo/tenant_acme/phone_file_templates.bson" grep -qxF mongo/tenant_acme/phone_file_templates.bson "$fq_tmp/backup.list"
check "il backup non contiene la collezione firmware né file della cartella dei firmware" \
    test "$(grep -cE '^mongo/yggdrasil_control/firmware\.bson$|(^|/)firmware/|\.bin$' "$fq_tmp/backup.list" || true)" = "0"
check "nessun firmware (per SHA-256) nel tar.gz" \
    test "$(grep -caF -e "$fq_sha_grandstream" -e "$fq_sha_poly" -e "$fq_sha_snom" "$fq_tmp/backup.list" || true)" = "0"
rm -f "$fq_tmp/backup.tar.gz"

echo "-- 16. permessi: Phones: Lettura vede l'elenco, 403 su sorgente, PUT, anteprima e scelta del firmware; il tenant non entra in /platform/firmware"
ui_status=$(api fq-l-elenco GET "/$tenant_slug/phone-files" "$pv_reader_cookie")
check "GET /$tenant_slug/phone-files con Phones: Lettura -> 200 con i tre template e senza sorgenti (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-fq-l-elenco.body 'sorted((r["vendor"], r["model"], r["mode"]) for r in d)') $(grep -c sorgente16q /root/ui-fq-l-elenco.body || true)" \
    = "200 [('grandstream', 'GRP2614', 'extra'), ('snom', 'D785', 'replace'), ('yealink', 'T54W', 'extra')] 0"
ui_status=$(api fq-l-firmware GET "/$tenant_slug/firmware" "$pv_reader_cookie")
check "GET /$tenant_slug/firmware con Phones: Lettura -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api fq-l-sorgente GET "/$tenant_slug/phone-files/yealink/T54W" "$pv_reader_cookie")
check "GET della sorgente con Phones: Lettura -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(api_json fq-l-put PUT "/$tenant_slug/phone-files/yealink/T54W" "$pv_reader_cookie" "$(fq_template_json extra 'phone.x = 1')")
check "PUT del template con Phones: Lettura -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(api_json fq-l-anteprima POST "/$tenant_slug/phone-files/yealink/T54W/preview" "$pv_reader_cookie" "$(fq_template_json extra 'phone.x = 1')")
check "anteprima del template con Phones: Lettura -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(fq_choice fq-l-scelta "$tenant_slug" "$pv_reader_cookie" yealink/T54W '{"type":"off"}')
check "PUT della scelta del firmware con Phones: Lettura -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(api fq-tenant-piattaforma GET /platform/firmware "$acme_cookie")
check "l'amministratore di acme su /platform/firmware -> 401 o 403 (stato $ui_status)" test "$ui_status" = "401" -o "$ui_status" = "403"

echo "-- 17. pannello: schede «File personalizzati» e «Firmware», pagina di piattaforma «Firmware»"
ui_status=$(ui_request fq-scheda-file -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/phones?scheda=file")
check "GET /$tenant_slug/admin/phones?scheda=file -> 200 con «File personalizzati» (stato $ui_status)" \
    test "$ui_status $(body_has fq-scheda-file 'File personalizzati' && echo scheda)" = "200 scheda"
ui_status=$(ui_request fq-scheda-fw -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/phones?scheda=firmware")
check "GET /$tenant_slug/admin/phones?scheda=firmware -> 200 con «Firmware» (stato $ui_status)" \
    test "$ui_status $(body_has fq-scheda-fw 'Firmware' && echo scheda)" = "200 scheda"
ui_status=$(ui_request fq-pagina-fw -H "Cookie: $platform_cookie" "$ui_base/platform/admin/firmware")
check "GET /platform/admin/firmware -> 200 con la libreria (stato $ui_status)" \
    test "$ui_status $(body_has fq-pagina-fw 'Libreria' '10.1.175.12' && echo libreria)" = "200 libreria"
for fq_page in scheda-file scheda-fw pagina-fw; do
    echo "   | $fq_page: token $(grep -cF -- "$pv_tok_3" "/root/ui-fq-$fq_page.body" || true), password 190 $(grep -cF -- "$pv_new_pass_190" "/root/ui-fq-$fq_page.body" || true), 191 $(grep -cF -- "$pv_pass_191" "/root/ui-fq-$fq_page.body" || true), 192 $(grep -cF -- "$kp_pass_192" "/root/ui-fq-$fq_page.body" || true), 194 $(grep -cF -- "$kp_pass_194" "/root/ui-fq-$fq_page.body" || true)"
done
check "nessuna password di 190-194 nelle tre pagine" \
    test "$(cat /root/ui-fq-scheda-file.body /root/ui-fq-scheda-fw.body /root/ui-fq-pagina-fw.body | grep -cF -e "$pv_new_pass_190" -e "$pv_pass_191" -e "$kp_pass_192" -e "$kp_pass_193" -e "$kp_pass_194" || true)" = "0"
# L'amministratore del tenant vede l'URL con il token (pezzo 1): il token si
# cerca solo nella pagina di piattaforma, che non lo deve avere.
check "il token di acme non compare nella pagina di piattaforma «Firmware»" \
    not grep -qF -- "$pv_tok_3" /root/ui-fq-pagina-fw.body

echo "-- 18. TUI: phone_files_list (acme) e firmware_library (piattaforma)"
tui_input fq-tui-file "$ca_tenant_login" '{"Call":{"id":1,"op":{"op":"phone_files_list"}}}'
check "tui --raw con phone_files_list: codice 0" test "$(tui_raw fq-tui-file "$tui_bin" tui --raw)" = "0"
check "i tre template, il Grandstream con l'errore" \
    test "$(tui_reply fq-tui-file 1 'sorted((x["vendor"], x["model"], x["mode"], x["error"]) for x in r["Ok"])')" \
    = "[('grandstream', 'GRP2614', 'extra', True), ('snom', 'D785', 'replace', False), ('yealink', 'T54W', 'extra', False)]"
tui_input fq-tui-fw "$platform_login" '{"Call":{"id":1,"op":{"op":"firmware_library"}}}'
check "tui --raw con firmware_library: codice 0" test "$(tui_raw fq-tui-fw "$tui_bin" tui --raw)" = "0"
check "tre voci (Grandstream, Poly, Snom) con le versioni e nessun predefinito" \
    test "$(tui_reply fq-tui-fw 1 '(sorted((e["vendor"], e["version"]) for e in r["Ok"]["entries"]), r["Ok"]["defaults"])')" \
    = "([('grandstream', '1.0.13.21'), ('poly', '6.4.6.2012'), ('snom', '10.1.175.12')], {})"

echo "-- 15. ritorno al predefinito: cancellati i template e tolte le scelte, i file sono quelli di prima"
for vm in yealink/T54W snom/D785 grandstream/GRP2614; do
    ui_status=$(api fq-t-del DELETE "/$tenant_slug/phone-files/$vm" "$acme_cookie")
    check "DELETE /$tenant_slug/phone-files/$vm -> 204 (stato $ui_status)" test "$ui_status" = "204"
done
for vm in grandstream/GRP2614 poly/VVX450 snom/D785; do
    ui_status=$(fq_choice fq-c-platform "$tenant_slug" "$acme_cookie" "$vm" '{"type":"platform"}')
    check "scelta di $vm tolta (platform) -> 200 (stato $ui_status)" test "$ui_status" = "200"
done
check "i file scaricati di nuovo (dopo)" fq_files_snapshot dopo
check "gli SHA-256 dei file sono quelli della preparazione" cmp -s "$fq_tmp/prima.sha" "$fq_tmp/dopo.sha"
check "snomD785-firmware.htm di nuovo 404" \
    test "$(pv_fetch tel fq-snom-stato-fine "${pv_url}snomD785-firmware.htm" "$pv_ua_snom")" = "404"

echo "-- 21. check-security: controllo 15 ok; con la cartella 0755 un avviso; ripristinata, ok"
fq_status=$(fq_check_security cs-1)
check "check-security (codice $fq_status): controllo 15 ok ($(fq_check15 /root/fq-cs-1.out))" \
    test "$(fq_check15 /root/fq-cs-1.out | cut -c1-8)" = "[ok] 15."
chmod 0755 "$fq_dir"
fq_status=$(fq_check_security cs-2)
check "con $fq_dir a 0755 (codice $fq_status) il controllo 15 è un avviso sul modo ($(fq_check15 /root/fq-cs-2.out))" \
    test "$(fq_check15 /root/fq-cs-2.out | cut -c1-12) $(fq_check15 /root/fq-cs-2.out | grep -c 'modo 0755' || true)" = "[avviso] 15. 1"
chmod 0700 "$fq_dir"
fq_status=$(fq_check_security cs-3)
check "ripristinata a 0700 (codice $fq_status): il controllo 15 torna ok ($(fq_check15 /root/fq-cs-3.out))" \
    test "$(fq_check15 /root/fq-cs-3.out | cut -c1-8)" = "[ok] 15."

echo "-- pulizia della 16q: i tre firmware rimasti"
for v in grandstream poly snom; do
    fq_short_var="fq_short_$v"
    ui_status=$(api fq-x DELETE "/platform/firmware/${!fq_short_var}" "$platform_cookie")
    check "DELETE del firmware $v -> 204 (stato $ui_status)" test "$ui_status" = "204"
done
check "la cartella dei firmware è vuota (resta, 0700)" \
    test "$(find "$fq_dir" -mindepth 1 | wc -l) $(stat -c %a "$fq_dir")" = "0 700"

echo "-- 19. segreti e audit: password di 190-194, token e sorgenti assenti da log e audit; le azioni ci sono"
check "audit_log di acme e platform_audit letti da MongoDB" mongo_rec prov-registri
for action in phone_file.set phone_file.delete firmware.choice; do
    check "audit_log di acme: $action" grep -q "^acme .*\"action\":\"$action\"" "$rec_relay_file"
done
for action in firmware.upload firmware.default firmware.delete; do
    check "platform_audit: $action" grep -q "^piattaforma .*\"action\":\"$action\"" "$rec_relay_file"
done
fq_private_labels=("password di 190" "password di 191" "password di 192" "password di 193" "password di 194"
    "token di acme" "token di beta" "sorgenti dei template")
fq_private_values=("$pv_new_pass_190" "$pv_pass_191" "$kp_pass_192" "$kp_pass_193" "$kp_pass_194"
    "$pv_tok_3" "$pv_tok_beta" sorgente16q)
for i in "${!fq_private_values[@]}"; do
    check "${fq_private_labels[$i]}: assente da audit_log e platform_audit" not grep -qF -- "${fq_private_values[$i]}" "$rec_relay_file"
    check "${fq_private_labels[$i]}: assente dal log del servizio" absent_from_logs "${fq_private_values[$i]}"
done
check "le sorgenti dei template non compaiono in /var/log/yggdrasil" not grep -rqF -- sorgente16q /var/log/yggdrasil
rm -rf "$fq_tmp"
rm -f /root/fq-*.out /root/tui-fq-*

else
    skip_section 16q
fi
if want 16r; then
echo "== 16r. SIP cifrato (TLS e SRTP): accensione, handshake, validazioni, interni obbligatoria, preferita e nessuna, file dei telefoni, HTTP in chiaro, ACL e reti, rilevamento, rinnovo del certificato, rinnovo rotto, trunk TLS, spegnimento con riavvio, permessi, pannello, TUI, check-security, backup, segreti"
# Spec del pezzo 4 della Fase 3, §21 (sezione scritta dal Task 10 del piano): gira
# dentro la 16o, dopo la pulizia della 16q e prima della «16p (seguito)»,
# perché riusa la configurazione direct_tls (HTTPS su 8443 con il certificato
# di $pv_dir, che è anche la fonte «panel» del SIP cifrato), la CA locale, le
# CA dei container SIPp (/work/ca.pem) e il provisioning di piattaforma. Interni
# nuovi 185 (obbligatoria), 186 (preferita), 187 (nessuna) e 188 (creato alla
# fine, chiuso a TLS spento); telefoni Yealink T54W 80:5e:c0:aa:17:01 -> 185,
# Snom D785 00:04:13:aa:17:02 -> 186, Grandstream GRP2614 00:0b:82:aa:17:03 ->
# 187 (numeri e MAC liberi: nessun'altra sezione li usa).
#
# Strumento: SIPp 3.6.1 non ha il TLS (Task 1, vincolo 12), quindi i telefoni
# sono packaging/test/sipp/tlsphone.py (python3: ssl e pylibsrtp), lanciato dal
# container dei telefoni con «run.sh py/pystart». L'SRTP si prova davvero: i
# pacchetti vanno cifrati a un telefono che li rimanda (--echo) e tornano
# decifrati con la chiave della risposta. Limite dichiarato: nessun telefono
# fisico; le parti [ASSUNZIONE] del Task 1 sui produttori restano da
# confermare su hardware.
#
# Scostamenti dalla spec (§21), scritti anche nel report del Task 10:
# - ordine: il caso 3 prima dell'accensione, poi 1, 2, 4-13, 15-19, poi il
#   14 (che spegne il TLS e riavvia Asterisk: i casi 15-19 vogliono il TLS
#   acceso e gli interni cifrati) e il 20;
# - caso 13: l'operatore TLS sta nel container «alt» (SIPP_ALT_IP) e non nel
#   container del provider: il trunk prov di acme ha già l'host
#   SIPP_PROVIDER_IP e due trunk dello stesso tenant non condividono l'host;
# - caso 9: con «Reti ammesse» senza la rete del test la REGISTER è rifiutata
#   con 401 o 403 (come in 16m), non per forza 403;
# - caso 4: «obbligatoria» non rifiuta la REGISTER in chiaro (Task 1,
#   vincolo 5): REGISTER UDP 200, INVITE UDP 488 dalla guardia;
# - controlli dei revisori: REFER da un interno obbligatoria, interno chiuso
#   (stato incoerente scritto in MongoDB), trunk TLS che non scende su UDP,
#   chiave 0600 letta da Asterisk, riavvio dimostrato dal PID.
tr_dir=$tls_dir/r16r
tr_tmp=/var/tmp/tr16r
tr_pjsip=/etc/yggdrasil/asterisk/pjsip.conf
tr_tlsdir=/etc/yggdrasil/asterisk/tls
tr_ua_yealink="Yealink SIP-T54W 96.86.0.100 80:5e:c0:aa:17:01"
tr_ua_snom="Mozilla/4.0 (compatible; snomD785-SIP 10.1.159.12)"
tr_ua_gs="Grandstream Model HW GRP2614 SW 1.0.5.15 DevId 000b82aa1703"
rm -rf "$tr_dir" "$tr_tmp"
mkdir -p "$tr_dir" "$tr_tmp"

# tp <tel|alt> <nome> <secondi> <argomenti di tlsphone.py…>: il telefono
# python3 in primo piano; l'output (senza segreti) in /root/tp-<nome>.txt e
# nel log. Stampa nulla su stdout oltre alle righe del telefono.
tp() {
    local cont=$1 name=$2 secs=$3 status=0
    shift 3
    sipp_relay "$cont" py "$secs" tlsphone.py "$@" >"/root/tp-$name.raw" || status=$?
    sed -n 's/^   | //p' "/root/tp-$name.raw" >"/root/tp-$name.txt"
    sed 's/^/   > /' "/root/tp-$name.txt"
    return "$status"
}
# tp_start <tel|alt> <nome> <argomenti…>: in background (run.sh pystart).
tp_start() {
    local cont=$1 name=$2
    shift 2
    sipp_relay "$cont" pystart "$name" tlsphone.py "$@"
}
# tp_end <tel|alt> <nome> <secondi>: aspetta la fine e raccoglie l'output.
tp_end() {
    local cont=$1 name=$2
    sipp_relay "$cont" wait "$name" "$3" >"/root/tp-$name.wait" || true
    sipp_relay "$cont" pyout "$name" | sed -n 's/^   | //p' >"/root/tp-$name.txt"
    sed 's/^/   > /' "/root/tp-$name.txt"
}
# tp_last <nome>: l'ultimo codice dell'ultima riga RISPOSTE.
tp_last() {
    sed -n 's/^RISPOSTE //p' "/root/tp-$1.txt" | tail -n 1 | awk '{n = split($NF, a, "="); print a[2]}'
}
# tp_has <nome> <regex>.
tp_has() {
    grep -qE -- "$2" "/root/tp-$1.txt"
}
# tp_count <nome> <regex>: quante righe.
tp_count() {
    grep -cE -- "$2" "/root/tp-$1.txt" || true
}
# tp_field <nome> <prefisso> <chiave>: il valore di chiave=valore sulla prima
# riga che comincia per <prefisso>.
tp_field() {
    sed -n "s/^$2 .*$3=\([^ ]*\).*/\1/p" "/root/tp-$1.txt" | head -n 1
}
# tp_ge <nome> <prefisso> <chiave> <minimo>.
tp_ge() {
    local value
    value=$(tp_field "$1" "$2" "$3")
    [ -n "$value" ] && [ "$value" -ge "$4" ]
}
# tr_has_contact <utente SIP>: l'AoR ha una registrazione in Asterisk.
tr_has_contact() {
    ast_cli "pjsip show contacts" 2>/dev/null | grep -q "Contact:  *$1/sip:"
}
# tr_answerer <nome> <interno> <attesa> [opzioni di tlsphone.py]: un telefono
# che risponde alla prima chiamata e rimanda i pacchetti media; torna quando
# l'interno è registrato in Asterisk.
tr_answerer() {
    local name=$1 number=$2 wait=$3 user pass
    shift 3
    user="tr_user_$number"
    pass="tr_pass_$number"
    tp_start tel "$name" --echo "$@" "$PBX_IP" answer "${!user}" "${!pass}" 30 "$wait" || return 1
    wait_for 20 tr_has_contact "${!user}"
}
# tr_fp <certificato>: SHA-256 del certificato in esadecimale minuscolo,
# senza i due punti (come active.fingerprint).
tr_fp() {
    openssl x509 -in "$1" -noout -fingerprint -sha256 | sed 's/.*=//; s/://g' | tr 'A-F' 'a-f'
}
# tr_hs <nome> [opzioni]: handshake verso 5061 dal container dei telefoni.
tr_hs() {
    local name=$1
    shift
    tp tel "hs-$name" 40 "$@" "$PBX_IP" handshake
}
tr_hs_fp() {
    tp_field "hs-$1" HANDSHAKE sha256
}
# tr_status: GET /platform/sip-tls in /root/ui-tr-p-stato.body.
tr_status() {
    api tr-p-stato GET /platform/sip-tls "$platform_cookie"
}
# tr_sv <espressione Python su d>: valore dallo stato.
tr_sv() {
    [ "$(tr_status)" = "200" ] || return 0
    json_get /root/ui-tr-p-stato.body "$1"
}
# tr_set_source <certificato> <chiave>: la fonte «panel» (file di direct_tls).
tr_set_source() {
    install -o root -g yggdrasil -m 0640 "$1" "$pv_dir/cert.pem" &&
        install -o root -g yggdrasil -m 0640 "$2" "$pv_dir/key.pem"
}
# tr_reload <nome>: POST /platform/sip-tls/reload; stampa il codice.
tr_reload() {
    api "tr-p-$1" POST /platform/sip-tls/reload "$platform_cookie"
}
# tr_tls_listening: 5061 è in ascolto.
tr_tls_listening() {
    ss -ltn 2>/dev/null | grep -qE ':5061[[:space:]]'
}
# tr_5061_owned_by <pid>: 5061 è in ascolto nel processo <pid>.
tr_5061_owned_by() {
    ss -ltnp 2>/dev/null | grep -E ':5061[[:space:]]' | grep -q "pid=$1,"
}
tr_transport_shown() {
    ast_cli "pjsip show transport transport-tls" 2>/dev/null | grep -q 'transport-tls'
}
# tr_contact_is_tls <utente SIP>: il contatto registrato è su TLS.
tr_contact_is_tls() {
    # «pjsip show contacts» tronca l'URI a «;transpo»: il TLS si riconosce dal
    # contatto e dalla connessione TCP stabilita sulla 5061 dal telefono.
    local line
    line=$(ast_cli "pjsip show contacts" 2>/dev/null | grep -E "Contact:  *$1/sip:" | head -n 1)
    [ -n "$line" ] && ss -tn state established '( sport = :5061 )' 2>/dev/null | grep -q "$SIPP_PHONE_IP"
}
# tr_srtp_ok <nome> <minimo>: almeno <minimo> pacchetti tornati e decifrati
# con la chiave della risposta, nessuno in chiaro.
tr_srtp_ok() {
    tp_ge "$1" MEDIA decifrati "$2" && [ "$(tp_field "$1" MEDIA chiaro)" = "0" ]
}
# tr_rtp_ok <nome> <minimo>: almeno <minimo> pacchetti in chiaro tornati,
# nessuno cifrato.
tr_rtp_ok() {
    tp_ge "$1" MEDIA chiaro "$2" && [ "$(tp_field "$1" MEDIA decifrati)" = "0" ]
}
tr_endpoint_loaded() {
    local user="tr_user_$1"
    ca_endpoint_loaded "${!user}"
}
# tr_ext <numero> [campi form…]: crea l'interno; utente e password SIP in
# tr_user_<numero> e tr_pass_<numero>.
tr_ext() {
    local status number=$1
    shift
    status=$(api "tr-int-$number" POST "/$tenant_slug/extensions" "$acme_cookie" "number=$number&display_name=Cifrato+$number${1:+&$1}")
    [ "$status" = "201" ] || { echo "   POST interno $number -> $status"; return 1; }
    printf -v "tr_user_$number" '%s' "$(json_get "/root/ui-tr-int-$number.body" 'd["sip_username"]')"
    printf -v "tr_pass_$number" '%s' "$(json_get "/root/ui-tr-int-$number.body" 'd["sip_password"]')"
}
# tr_encryption <numero> <valore>: PUT dell'interno con la cifratura; codice.
tr_encryption() {
    api "tr-enc-$1" PUT "/$tenant_slug/extensions/$1" "$acme_cookie" "display_name=Cifrato+$1&encryption=$2"
}
tr_enc_of() {
    api "tr-enc-letta-$1" GET "/$tenant_slug/extensions/$1" "$acme_cookie" >/dev/null
    json_get "/root/ui-tr-enc-letta-$1.body" 'd["encryption"]'
}
# tr_issue <nome> <SAN> <giorni> [CA] [chiave CA]: chiave EC e certificato
# in $tr_dir (firmato dalla CA della sezione 4, salvo diversa indicazione).
tr_issue() {
    local name=$1 san=$2 days=$3 ca=${4:-$tls_dir/ca.crt} cakey=${5:-$tls_dir/ca.key}
    cat >"$tr_dir/$name.ext" <<CNF
[v3]
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = serverAuth
subjectAltName = $san
CNF
    openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -subj "/CN=$name" \
        -keyout "$tr_dir/$name.key" -out "$tr_dir/$name.csr" 2>/dev/null &&
        openssl x509 -req -in "$tr_dir/$name.csr" -CA "$ca" -CAkey "$cakey" -CAcreateserial -days "$days" \
            -extfile "$tr_dir/$name.ext" -extensions v3 -out "$tr_dir/$name.crt" 2>/dev/null
}
# tr_b64 <file>: il file in base64 su una riga.
tr_b64() {
    base64 <"$1" | tr -d '\n'
}
# tr_tui <nome> <operazione JSON>: un'operazione del canale della TUI come
# amministratore di piattaforma; stampa il codice d'uscita.
tr_tui() {
    tui_input "tr-$1" "$platform_login" "{\"Call\":{\"id\":1,\"op\":$2}}"
    tui_raw "tr-$1" "$tui_bin" tui --raw
}
# tr_asterisk_start <pid>: l'istante d'avvio (campo 22 di /proc/<pid>/stat).
tr_asterisk_start() {
    awk '{print $22}' "/proc/$1/stat" 2>/dev/null
}

echo "-- 0. preparazione: interni 185, 186 e 187, tre telefoni, SHA-256 del file Grandstream, certificati di rinnovo, scaduto, con chiave sbagliata, a 10 giorni e dell'operatore"
tr_time=$(date +%s)
check "stato iniziale: SIP cifrato spento (il gestore ha già letto il certificato del pannello), nessun riferimento" \
    test "$(tr_sv '(d["enabled"], d["source"], d["active"] is not None, d["references"])')" = "(False, 'panel', True, [])"
for x in 185 186 187; do
    check "POST /$tenant_slug/extensions $x (senza cifratura: nessuna) -> 201" tr_ext "$x"
    check "l'interno $x nasce con cifratura nessuna" test "$(tr_enc_of "$x")" = "nessuna"
done
check "reload riuscito dopo gli interni, entro 30 s" wait_for 30 reload_ok_since "$tr_time"
for x in 185 186 187; do
    check "endpoint di $x caricato entro 30 s" wait_for 30 tr_endpoint_loaded "$x"
done
ui_status=$(pv_platform "$pv_platform_on")
check "provisioning di piattaforma acceso (public_url, host SIP $PBX_IP, HTTP in chiaro spento) -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api_json tr-reti PUT "/$tenant_slug/provisioning" "$acme_cookie" '{"sip_host":null,"resync_min":60,"language":"it","networks":[]}')
check "reti del provisioning di acme senza restrizioni -> 200 (stato $ui_status)" test "$ui_status" = "200"
tr_url=$(pv_url tr-url "$tenant_slug" "$acme_cookie")
tr_token=$(pv_token_of "$tr_url")
check "URL di provisioning di acme con un token di 32 caratteri" test "${#tr_token}" = "32"
ui_status=$(pv_phone tr-tel-1 POST "/$tenant_slug/phones" "$(pv_phone_json 80:5E:C0:AA:17:01 yealink T54W 185)")
check "POST /$tenant_slug/phones Yealink T54W 80:5E:C0:AA:17:01 -> 185: 201 (stato $ui_status: $(head -c 200 /root/ui-tr-tel-1.body))" test "$ui_status" = "201"
ui_status=$(pv_phone tr-tel-2 POST "/$tenant_slug/phones" "$(pv_phone_json 00:04:13:AA:17:02 snom D785 186)")
check "POST /$tenant_slug/phones Snom D785 00:04:13:AA:17:02 -> 186: 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(pv_phone tr-tel-3 POST "/$tenant_slug/phones" "$(pv_phone_json 00:0B:82:AA:17:03 grandstream GRP2614 187)")
check "POST /$tenant_slug/phones Grandstream GRP2614 00:0B:82:AA:17:03 -> 187: 201 (stato $ui_status)" test "$ui_status" = "201"
check "il file Grandstream di 187 (TLS spento) -> 200" test "$(pv_fetch tel tr-gs0 "${tr_url}cfg000b82aa1703.xml" "$tr_ua_gs")" = "200"
tr_sha_gs=$(pv_body tr-gs0 | sha256sum | cut -d' ' -f1)
check "SHA-256 del file Grandstream di 187 preso ($(echo "$tr_sha_gs" | cut -c1-12)…)" test "${#tr_sha_gs}" = "64"
check "il file Yealink di 185 (TLS spento) ha il trasporto 0 (UDP) e nessuna riga SRTP" \
    test "$(pv_fetch tel tr-y0 "${tr_url}805ec0aa1701.cfg" "$tr_ua_yealink") $(pv_body tr-y0 | grep -cxF 'account.1.sip_server.1.transport_type = 0' || true) $(pv_body tr-y0 | grep -c 'srtp_encryption' || true)" = "200 1 0"

# Certificati: la fonte originale (copia), il rinnovo, l'altro certificato (chiave
# sbagliata), quello a 10 giorni, lo scaduto e quelli dell'operatore TLS.
cp -p "$pv_dir/cert.pem" "$tr_dir/orig.crt"
cp -p "$pv_dir/key.pem" "$tr_dir/orig.key"
tr_san="IP:$PBX_IP, IP:127.0.0.1, DNS:localhost"
check "certificato di rinnovo per $PBX_IP (60 giorni) firmato dalla CA locale" tr_issue renew "$tr_san" 60
check "certificato con un'altra chiave (per la coppia sbagliata)" tr_issue altro "$tr_san" 60
check "certificato che scade fra 10 giorni" tr_issue dieci "$tr_san" 10
cat >"$tr_dir/ca-db.cnf" <<CNF
[ca]
default_ca = CA_default
[CA_default]
database = $tr_dir/ca-index.txt
new_certs_dir = $tr_dir
serial = $tr_dir/ca-serial
default_md = sha256
policy = policy_any
unique_subject = no
[policy_any]
commonName = supplied
CNF
: >"$tr_dir/ca-index.txt"
echo 01 >"$tr_dir/ca-serial"
check "certificato già scaduto (valido solo il 1 gennaio 2024)" \
    sh -c 'openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -subj /CN=scaduto -keyout "$1/scaduto.key" -out "$1/scaduto.csr" 2>/dev/null &&
        printf "[v3]\nbasicConstraints = critical, CA:FALSE\nkeyUsage = critical, digitalSignature\nextendedKeyUsage = serverAuth\nsubjectAltName = %s\n" "$3" >"$1/scaduto.ext" &&
        openssl ca -batch -config "$1/ca-db.cnf" -cert "$2/ca.crt" -keyfile "$2/ca.key" -startdate 20240101000000Z -enddate 20240102000000Z \
            -notext -in "$1/scaduto.csr" -out "$1/scaduto.crt" -extfile "$1/scaduto.ext" -extensions v3 >/dev/null 2>&1' sh "$tr_dir" "$tls_dir" "$tr_san"
check "la CA del test non firma il certificato scaduto con altre date (notAfter nel 2024)" \
    test "$(openssl x509 -in "$tr_dir/scaduto.crt" -noout -enddate | sed 's/.*=//' | grep -c 2024)" = "1"
check "un'altra CA (per il certificato dell'operatore che il PBX non deve accettare)" \
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -subj /CN=altra-ca -days 2 \
    -keyout "$tr_dir/ca2.key" -out "$tr_dir/ca2.crt"
check "certificato dell'operatore TLS per $SIPP_ALT_IP firmato dalla CA del test" tr_issue op "IP:$SIPP_ALT_IP" 2
check "certificato dell'operatore TLS per $SIPP_ALT_IP firmato da un'altra CA" tr_issue opbad "IP:$SIPP_ALT_IP" 2 "$tr_dir/ca2.crt" "$tr_dir/ca2.key"
tr_fp_orig=$(tr_fp "$tls_dir/prov16o.crt")
tr_fp_renew=$(tr_fp "$tr_dir/renew.crt")
check "impronte distinte: certificato del pannello, di rinnovo e a 10 giorni" \
    test "$tr_fp_orig" != "$tr_fp_renew" -a "$tr_fp_renew" != "$(tr_fp "$tr_dir/dieci.crt")"
tr_key_lines=$(grep -v -e '-----' "$tls_dir/prov16o.key" "$tr_dir/renew.key" | sed 's/^[^:]*://')
check "righe base64 delle chiavi per la prova dei segreti (almeno 4)" test "$(echo "$tr_key_lines" | wc -l)" -ge 4

echo "-- 3. validazioni prima dell'accensione: cifratura, trasporto TLS del telefono e del trunk con il TLS spento -> 422"
ui_status=$(tr_encryption 185 obbligatoria)
check "PUT /$tenant_slug/extensions/185 encryption=obbligatoria con il TLS spento -> 422 (stato $ui_status)" test "$ui_status" = "422"
check "il messaggio dice che il SIP cifrato non è attivo sulla piattaforma" grep -qF 'Il SIP cifrato non è attivo sulla piattaforma' /root/ui-tr-enc-185.body
check "la cifratura di 185 è ancora nessuna" test "$(tr_enc_of 185)" = "nessuna"
ui_status=$(tr_encryption 186 preferita)
check "PUT 186 encryption=preferita con il TLS spento -> 422 (stato $ui_status)" test "$ui_status" = "422"
ui_status=$(pv_phone tr-tls-spento PUT "/$tenant_slug/phones/000413aa1702" '{"vendor":"snom","model":"D785","extension":"186","transport":"tls"}')
check "PUT del telefono Snom con transport tls e TLS spento -> 422 (stato $ui_status)" test "$ui_status" = "422"
ui_status=$(api tr-trunk-spento POST "/$tenant_slug/trunks" "$acme_cookie" \
    "name=tlsprov&display_name=Operatore+TLS&host=$SIPP_ALT_IP&port=5071&auth_mode=ip&transport=tls")
check "POST trunk con transport=tls e TLS spento -> 422 (stato $ui_status)" test "$ui_status" = "422"
check "il trunk tlsprov non è stato creato (404)" test "$(api tr-trunk-assente GET "/$tenant_slug/trunks/tlsprov" "$acme_cookie")" = "404"
ui_status=$(api_json tr-spento-senza-fonte PUT /platform/sip-tls "$platform_cookie" '{"enabled":false}')
check "spegnere il TLS già spento: 200, nulla da fare (stato $ui_status)" test "$ui_status" = "200"

echo "-- 1. accensione: il certificato del pannello, impronta uguale a openssl, file 0600 in tls/ 0700, [transport-tls] in pjsip.conf"
tr_on_time=$(date +%s)
ui_status=$(api_json tr-p-accendi PUT /platform/sip-tls "$platform_cookie" '{"enabled":true}')
check "PUT /platform/sip-tls enabled=true -> 200 (stato $ui_status: $(head -c 200 /root/ui-tr-p-accendi.body))" test "$ui_status" = "200"
check "stato: acceso, fonte panel, certificato attivo con l'impronta SHA-256 di openssl ($(echo "$tr_fp_orig" | cut -c1-16)…)" \
    test "$(tr_sv '(d["enabled"], d["source"], d["active"]["source"], d["active"]["fingerprint"], d["active"]["short"])')" \
    = "(True, 'panel', 'panel', '$tr_fp_orig', '$(echo "$tr_fp_orig" | cut -c1-16)')"
check "stato: tre SAN (fra cui $PBX_IP), nessun errore, archivio delle CA presente, nessun riavvio da fare" \
    test "$(tr_sv '(len(d["active"]["sans"]), any("'"$PBX_IP"'" in s for s in d["active"]["sans"]), d["last_error"], d["ca_bundle"], d["restart_pending"])')" \
    = "(3, True, None, True, False)"
tr_short=$(echo "$tr_fp_orig" | cut -c1-16)
check "cartella $tr_tlsdir yggdrasil:yggdrasil 700" owner_mode_is "$tr_tlsdir" "yggdrasil:yggdrasil 700"
check "chiave sip-$tr_short.key yggdrasil:yggdrasil 600" owner_mode_is "$tr_tlsdir/sip-$tr_short.key" "yggdrasil:yggdrasil 600"
check "certificato sip-$tr_short.crt yggdrasil:yggdrasil 600" owner_mode_is "$tr_tlsdir/sip-$tr_short.crt" "yggdrasil:yggdrasil 600"
check "pjsip.conf ha [transport-tls] con bind 0.0.0.0:5061, method = sslv23 e verify_server = yes" \
    test "$(grep -cxF -e '[transport-tls]' -e 'bind = 0.0.0.0:5061' -e 'method = sslv23' -e 'verify_server = yes' "$tr_pjsip")" = "4"
check "reload riuscito dopo l'accensione, entro 30 s" wait_for 30 reload_ok_since "$tr_on_time"
check "5061 in ascolto entro 20 s" wait_for 20 tr_tls_listening
check "5061 è del processo Asterisk ($(asterisk_pid))" tr_5061_owned_by "$(asterisk_pid)"
check "Asterisk gira come yggdrasil e legge la chiave 0600 (utente del processo: $(stat -c %U "/proc/$(asterisk_pid)"))" \
    test "$(stat -c %U "/proc/$(asterisk_pid)")" = "yggdrasil"
check "pjsip show transport transport-tls elenca il trasporto TLS" tr_transport_shown

echo "-- 3 (seguito). validazioni a TLS acceso: encryption assente tiene il valore, trunk preferita su UDP -> 422"
ui_status=$(tr_encryption 185 obbligatoria)
check "PUT 185 encryption=obbligatoria -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(tr_encryption 186 preferita)
check "PUT 186 encryption=preferita -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "GET: 185 obbligatoria, 186 preferita, 187 nessuna" \
    test "$(tr_enc_of 185) $(tr_enc_of 186) $(tr_enc_of 187)" = "obbligatoria preferita nessuna"
ui_status=$(api tr-senza-cifratura PUT "/$tenant_slug/extensions/185" "$acme_cookie" 'display_name=Cifrato+185+bis')
check "PUT 185 senza il campo encryption -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "la cifratura di 185 resta obbligatoria" test "$(tr_enc_of 185)" = "obbligatoria"
ui_status=$(api tr-trunk-udp-preferita POST "/$tenant_slug/trunks" "$acme_cookie" \
    "name=tlsprov&display_name=Operatore+TLS&host=$SIPP_ALT_IP&port=5071&auth_mode=ip&transport=udp&encryption=preferita")
check "POST trunk con encryption=preferita su UDP -> 422 (stato $ui_status)" test "$ui_status" = "422"
check "il messaggio dice che la cifratura del trunk richiede il trasporto TLS" grep -qF 'richiede il trasporto TLS' /root/ui-tr-trunk-udp-preferita.body
for x in 185 186; do
    check "pjsip.conf: [$tenant_slug-$x] ha media_encryption = sdes" \
        wait_for 20 sh -c 'sed -n "/^\[$1-$2\]$/,/^$/p" "$3" | grep -qx "media_encryption = sdes"' sh "$tenant_slug" "$x" "$tr_pjsip"
done
check "pjsip.conf: l'endpoint di 185 ha transport = transport-tls e il context di guardia tenant-$tenant_slug-sys_secure" \
    test "$(sed -n "/^\[$tenant_slug-185\]$/,/^$/p" "$tr_pjsip" | grep -cxF -e 'transport = transport-tls' -e "context = tenant-$tenant_slug-sys_secure")" = "2"
check "pjsip.conf: l'endpoint di 186 ha l'SDES ottimistico, nessuna guardia" \
    test "$(sed -n "/^\[$tenant_slug-186\]$/,/^$/p" "$tr_pjsip" | grep -cxF -e 'media_encryption_optimistic = yes' -e 'transport = transport-tls')" = "1"
for x in 185 186 187; do
    check "endpoint di $x caricato entro 30 s" wait_for 30 tr_endpoint_loaded "$x"
done

echo "-- 2. handshake: la CA del test verifica il certificato; TLS 1.1 rifiutato, 1.2 e 1.3 accettati"
check "handshake dal container dei telefoni con la CA del test e il nome $PBX_IP: riuscito" tr_hs base
check "il certificato presentato è quello del pannello (SHA-256 uguale a quello di openssl)" \
    test "$(tr_hs_fp base)" = "$tr_fp_orig"
check "TLS 1.3 accettato" test "$(tr_hs v13 --min 1.3 --max 1.3 >/dev/null; tp_field hs-v13 HANDSHAKE versione)" = "TLSv1.3"
check "TLS 1.2 accettato" test "$(tr_hs v12 --min 1.2 --max 1.2 >/dev/null; tp_field hs-v12 HANDSHAKE versione)" = "TLSv1.2"
check "TLS 1.1 rifiutato dal server (stesso client, livello di sicurezza 0)" not tr_hs v11 --min 1.1 --max 1.1
check "il rifiuto di TLS 1.1 è dell'handshake e non del client (nessun «no protocols available»)" \
    test "$(grep -c '^HANDSHAKE fallito' /root/tp-hs-v11.txt) $(grep -c 'NO_PROTOCOLS_AVAILABLE' /root/tp-hs-v11.txt || true)" = "1 0"

echo "-- 4. 185 «obbligatoria»: REGISTER su TLS 200, chiamata con crypto in SRTP (media vero), senza crypto 488, in chiaro su UDP: REGISTER 200 e INVITE 488, nessuna chiamata verso un 185 registrato su UDP"
check "REGISTER di 185 su TLS -> 200 (la chiave 0600 è letta da Asterisk: l'handshake riesce)" \
    tp tel tr-reg185 40 --tls "$PBX_IP" register "$tr_user_185" "$tr_pass_185"
check "la risposta finale alla REGISTER su TLS è 200 (codice $(tp_last tr-reg185))" test "$(tp_last tr-reg185)" = "200"
tp_start tel tr-hold185 --tls --echo "$PBX_IP" answer "$tr_user_185" "$tr_pass_185" 30 8
check "185 resta registrato su TLS finché la connessione è aperta: contatto con transport=tls entro 20 s" \
    wait_for 20 tr_contact_is_tls "$tr_user_185"
tp_end tel tr-hold185 40
check "187 risponde (telefono su UDP che rimanda i pacchetti)" tr_answerer tr-a187 187 60
check "185 chiama 187 su TLS con a=crypto: la chiamata riesce" \
    tp tel tr-call185 60 --tls --crypto "$PBX_IP" call "$tr_user_185" "$tr_pass_185" 187 3 --media
check "risposta 200 alla chiamata da 185" test "$(tp_last tr-call185)" = "200"
check "la risposta ha m=RTP/SAVP e a=crypto" tp_has tr-call185 '^SDP m=RTP/SAVP crypto=si$'
check "SRTP vero: almeno 20 dei 50 pacchetti tornano e si decifrano con la chiave della risposta, nessuno in chiaro" \
    tr_srtp_ok tr-call185 20
tp_end tel tr-a187 60
check "187 ha ricevuto la chiamata in RTP (m=RTP/AVP, nessuna crypto) e ha rimandato i pacchetti" \
    test "$(tp_count tr-a187 '^INVITE_RICEVUTO m=RTP/AVP crypto=no$') $(tp_field tr-a187 ECO scartati)" = "1 0"
tp tel tr-nocrypto185 40 --tls "$PBX_IP" invite "$tr_user_185" "$tr_pass_185" 187 || true
check "185 chiama 187 su TLS senza a=crypto: 488 (SDES senza crypto; codice $(tp_last tr-nocrypto185))" test "$(tp_last tr-nocrypto185)" = "488"
check "REGISTER di 185 su UDP: accettata (200, Task 1 vincolo 5: nessun rifiuto nativo)" \
    tp tel tr-reg185u 40 "$PBX_IP" register "$tr_user_185" "$tr_pass_185"
check "INVITE di 185 su UDP con a=crypto: 488 dalla guardia (nessun canale su TLS)" \
    not tp tel tr-inv185u 40 --crypto "$PBX_IP" invite "$tr_user_185" "$tr_pass_185" 187
check "risposta 488 (codice $(tp_last tr-inv185u))" test "$(tp_last tr-inv185u)" = "488"
check "chiamata verso 185 registrato su UDP: 185 (python su UDP) ascolta" tp_start tel tr-u185 --echo "$PBX_IP" answer "$tr_user_185" "$tr_pass_185" 5 14
check "185 registrato su UDP in Asterisk" wait_for 20 tr_has_contact "$tr_user_185"
check "187 chiama 185 (registrato solo su UDP): non riesce" \
    not tp tel tr-to185 40 "$PBX_IP" invite "$tr_user_187" "$tr_pass_187" 185
tp_end tel tr-u185 40
check "185 su UDP: nessun INVITE ricevuto (NESSUN_INVITE) e nessuna chiamata arrivata in chiaro" \
    test "$(tp_count tr-u185 '^NESSUN_INVITE$') $(tp_count tr-u185 '^INVITE_RICEVUTO')" = "1 0"
check "la chiamata verso 185 ha avuto una risposta di errore (codice $(tp_last tr-to185))" \
    test "$(tp_last tr-to185)" -ge 400

echo "-- 5. 186 «preferita»: chiamata su UDP senza crypto in RTP, su TLS con crypto in SRTP"
check "187 risponde" tr_answerer tr-a187b 187 60
check "186 chiama 187 su UDP senza crypto: riesce in RTP (m=RTP/AVP, nessuna crypto)" \
    tp tel tr-call186u 60 "$PBX_IP" call "$tr_user_186" "$tr_pass_186" 187 3 --media
check "risposta 200 con m=RTP/AVP e nessuna crypto" \
    test "$(tp_last tr-call186u) $(tp_count tr-call186u '^SDP m=RTP/AVP crypto=no$')" = "200 1"
check "RTP vero: almeno 20 pacchetti in chiaro tornati, nessuno cifrato" tr_rtp_ok tr-call186u 20
tp_end tel tr-a187b 60
check "187 risponde (di nuovo)" tr_answerer tr-a187c 187 60
check "186 chiama 187 su TLS con crypto: riesce in SRTP (m=RTP/SAVP con a=crypto)" \
    tp tel tr-call186t 60 --tls --crypto "$PBX_IP" call "$tr_user_186" "$tr_pass_186" 187 3 --media
check "risposta 200 con m=RTP/SAVP e crypto" \
    test "$(tp_last tr-call186t) $(tp_count tr-call186t '^SDP m=RTP/SAVP crypto=si$')" = "200 1"
check "SRTP vero: almeno 20 pacchetti decifrati, nessuno in chiaro" tr_srtp_ok tr-call186t 20
tp_end tel tr-a187c 60

echo "-- 6. 187 «nessuna»: su TLS senza crypto riesce in RTP/AVP; il file del suo telefono non cambia"
check "186 risponde" tr_answerer tr-a186 186 60
check "187 chiama 186 su TLS senza crypto: riesce in RTP/AVP" \
    tp tel tr-call187 60 --tls "$PBX_IP" call "$tr_user_187" "$tr_pass_187" 186 3 --media
check "risposta 200 con m=RTP/AVP e nessuna crypto" \
    test "$(tp_last tr-call187) $(tp_count tr-call187 '^SDP m=RTP/AVP crypto=no$')" = "200 1"
check "RTP vero: almeno 20 pacchetti in chiaro, nessuno cifrato" tr_rtp_ok tr-call187 20
tp_end tel tr-a186 60
check "il file Grandstream di 187 (TLS acceso, interno nessuna) è identico a quello della preparazione (SHA-256)" \
    test "$(pv_fetch tel tr-gs1 "${tr_url}cfg000b82aa1703.xml" "$tr_ua_gs") $(pv_body tr-gs1 | sha256sum | cut -d' ' -f1)" = "200 $tr_sha_gs"

echo "-- 4 (REFER). trasferimento cieco da 185 (obbligatoria): 187 chiama 185, 185 trasferisce a 186; il trasferimento non finisce nella guardia"
check "186 (destinazione del trasferimento) risponde" tr_answerer tr-xfer-dest 186 40
tp_start tel tr-xfer --tls --crypto "$PBX_IP" refer "$tr_user_185" "$tr_pass_185" 186 40
check "185 registrato su TLS entro 20 s" wait_for 20 tr_has_contact "$tr_user_185"
check "187 chiama 185: risposta, trasferimento, la chiamata continua fino al BYE di 187" \
    tp tel tr-xfer-call 60 "$PBX_IP" call "$tr_user_187" "$tr_pass_187" 185 9
check "187 non è caduto (nessuna «CADUTA») e ha chiuso con il BYE" \
    test "$(tp_count tr-xfer-call '^CADUTA')" = "0" -a "$(tp_count tr-xfer-call '^BYE 200')" = "1"
tp_end tel tr-xfer 60
tp_end tel tr-xfer-dest 60
check "185 ha mandato la REFER e Asterisk ha risposto 202" tp_has tr-xfer '^REFER 202$'
check "l'avanzamento del trasferimento finisce con SIP/2.0 200 (terminated)" tp_has tr-xfer '^NOTIFY terminated SIP/2\.0 200'
check "186 ha ricevuto l'INVITE del trasferimento (non è finito nella guardia secure)" tp_has tr-xfer-dest '^INVITE_RICEVUTO'

echo "-- 7. file dei telefoni: Yealink di 185 (TLS, porta 5061, SRTP obbligatorio), Snom di 186 (;transport=tls, SRTP facoltativo), Grandstream di 187 invariato; le credenziali scaricate registrano su TLS"
check "il file Yealink di 185 -> 200" test "$(pv_fetch tel tr-y1 "${tr_url}805ec0aa1701.cfg" "$tr_ua_yealink")" = "200"
pv_body tr-y1 >/root/prov-tr-y1.cfg
check "Yealink: trasporto 2 (TLS), porta 5061, SRTP 2 (obbligatorio), verifica del certificato attiva" \
    test "$(grep -cxF -e 'account.1.sip_server.1.transport_type = 2' -e 'account.1.sip_server.1.port = 5061' -e 'account.1.srtp_encryption = 2' -e 'static.security.trust_certificates = 1' -e 'static.security.cn_validation = 1' /root/prov-tr-y1.cfg)" = "5"
check "il file Snom di 186 -> 200" test "$(pv_fetch tel tr-s1 "${tr_url}000413aa1702.xml" "$tr_ua_snom")" = "200"
check "Snom: ;transport=tls, SRTP acceso e facoltativo, verifica del server" \
    test "$(pv_body tr-s1 | grep -cE ';transport=tls|<user_srtp [^>]*>on<|<user_savp [^>]*>optional<|<tls_server_authentication [^>]*>on<')" -ge 4
tr_y_user=$(sed -n 's/^account\.1\.user_name = //p' /root/prov-tr-y1.cfg)
tr_y_pass=$(sed -n 's/^account\.1\.password = //p' /root/prov-tr-y1.cfg)
check "il file di 185 porta l'utente SIP e la password dell'interno (non stampate)" \
    test "$tr_y_user" = "$tr_user_185" -a "$tr_y_pass" = "$tr_pass_185"
check "le credenziali del file Yealink registrano 185 su TLS (200)" \
    tp tel tr-reg185y 40 --tls "$PBX_IP" register "$tr_y_user" "$tr_y_pass"
check "risposta finale 200" test "$(tp_last tr-reg185y)" = "200"
check "il file Grandstream di 187 è ancora quello della preparazione (SHA-256)" \
    test "$(pv_fetch tel tr-gs2 "${tr_url}cfg000b82aa1703.xml" "$tr_ua_gs") $(pv_body tr-gs2 | sha256sum | cut -d' ' -f1)" = "200 $tr_sha_gs"
ui_status=$(pv_phone tr-snom-tls PUT "/$tenant_slug/phones/000413aa1702" '{"vendor":"snom","model":"D785","extension":"186","transport":"tls"}')
check "PUT del telefono Snom di 186 con transport tls (TLS acceso) -> 200 (stato $ui_status: $(head -c 200 /root/ui-tr-snom-tls.body))" test "$ui_status" = "200"
ui_status=$(api tr-dettaglio-y GET "/$tenant_slug/phones/805ec0aa1701" "$acme_cookie")
check "dettaglio del telefono di 185: linea 1 su TLS, porta 5061, SRTP mandatory (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-tr-dettaglio-y.body '[(l["transport"], l["port"], l["srtp"]) for l in d["lines"]]')" = "200 [('tls', 5061, 'mandatory')]"

echo "-- 8. niente in chiaro: con allow_plain_http e $SIPP_PHONE_IP fidato il file cifrato riceve 403, quello di 187 200, nessun prov_scan"
tr_plain="$pv_plain/_prov/$tr_token"
ui_status=$(pv_platform "$pv_platform_plain")
check "PUT /platform/provisioning allow_plain_http true -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "POST /platform/security/networks $SIPP_PHONE_IP/32 fidata -> 201" sec_add_network "$SIPP_PHONE_IP/32" fidata
tr_plain_gs_ok() {
    [ "$(pv_fetch tel tr-gs-chiaro "$tr_plain/cfg000b82aa1703.xml" "$tr_ua_gs")" = "200" ]
}
check "il file di 187 (nessuna cifratura) in http:// -> 200 entro 15 s" wait_for 15 tr_plain_gs_ok
tr_scan_before=$(pv_events "$SIPP_PHONE_IP")
check "il file di 185 in http:// -> 403" test "$(pv_fetch tel tr-y-chiaro "$tr_plain/805ec0aa1701.cfg" "$tr_ua_yealink")" = "403"
check "il corpo è «Configurazione cifrata: solo in HTTPS»" test "$(pv_body tr-y-chiaro)" = "Configurazione cifrata: solo in HTTPS"
check "il file di 186 (Snom, TLS) in http:// -> 403" test "$(pv_fetch tel tr-s-chiaro "$tr_plain/000413aa1702.xml" "$tr_ua_snom")" = "403"
check "nessun evento prov_scan nuovo per $SIPP_PHONE_IP (prima $tr_scan_before)" test "$(pv_events "$SIPP_PHONE_IP")" = "$tr_scan_before"
ui_status=$(api tr-dettaglio-chiaro GET "/$tenant_slug/phones/805ec0aa1701" "$acme_cookie")
check "il dettaglio del telefono di 185 ha l'avviso cifrato_rifiutato_in_chiaro e l'ultimo rifiuto (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-tr-dettaglio-chiaro.body '("cifrato_rifiutato_in_chiaro" in d["warnings"], d["last_refused"] is not None)')" = "200 (True, True)"
ui_status=$(api tr-dettaglio-gs GET "/$tenant_slug/phones/000b82aa1703" "$acme_cookie")
check "il dettaglio del telefono di 187 non ha l'avviso (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-tr-dettaglio-gs.body '"cifrato_rifiutato_in_chiaro" in d["warnings"]')" = "200 False"
check "DELETE della rete fidata $SIPP_PHONE_IP/32 -> 204" sec_remove_network "$SIPP_PHONE_IP/32"
ui_status=$(pv_platform "$pv_platform_on")
check "allow_plain_http di nuovo spento -> 200 (stato $ui_status)" test "$ui_status" = "200"

echo "-- 9. ACL e reti su TLS: blocco manuale «sip» di $SIPP_PHONE_IP, «Reti ammesse» di 185 senza la rete del test"
ui_status=$(sec_send tr-ban POST /platform/security/bans "{\"ip\":\"$SIPP_PHONE_IP\",\"duration_s\":3600,\"scope\":\"sip\"}")
check "POST /platform/security/bans $SIPP_PHONE_IP sip -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "pjsip.conf: deny = $SIPP_PHONE_IP/32 entro 15 s" wait_for 15 sec_acl_has "deny = $SIPP_PHONE_IP/32"
tr_blocked_403() {
    tp tel tr-reg-bloccato 40 --tls "$PBX_IP" register "$tr_user_185" "$tr_pass_185" || true
    [ "$(tp_last tr-reg-bloccato)" = "403" ]
}
check "REGISTER di 185 su TLS dal $SIPP_PHONE_IP bloccato -> 403 entro 30 s" wait_for 30 tr_blocked_403
check "sblocco di $SIPP_PHONE_IP via REST (204)" sec_unban "$SIPP_PHONE_IP" manuale
check "pjsip.conf senza deny per $SIPP_PHONE_IP entro 15 s" wait_for 15 sec_acl_lacks "deny = $SIPP_PHONE_IP/32"
tr_register_ok() {
    tp tel tr-reg-sbloccato 40 --tls "$PBX_IP" register "$tr_user_185" "$tr_pass_185" || true
    [ "$(tp_last tr-reg-sbloccato)" = "200" ]
}
check "dopo lo sblocco REGISTER di 185 su TLS -> 200 entro 30 s" wait_for 30 tr_register_ok
ui_status=$(api tr-ammesse PUT "/$tenant_slug/extensions/185/options" "$acme_cookie" "allowed_networks=$SIPP_ALT_IP/32")
check "PUT /extensions/185/options allowed_networks=$SIPP_ALT_IP/32 -> 200 (stato $ui_status: $(head -c 200 /root/ui-tr-ammesse.body))" test "$ui_status" = "200"
check "pjsip.conf: l'endpoint di 185 ha permit = $SIPP_ALT_IP/32 entro 20 s" \
    wait_for 20 sh -c 'sed -n "/^\[$1-185\]$/,/^$/p" "$3" | grep -qxF "permit = $2/32"' sh "$tenant_slug" "$SIPP_ALT_IP" "$tr_pjsip"
tr_networks_refused() {
    tp tel tr-reg-reti 40 --tls "$PBX_IP" register "$tr_user_185" "$tr_pass_185" || true
    [ "$(tp_last tr-reg-reti)" = "403" -o "$(tp_last tr-reg-reti)" = "401" ]
}
check "REGISTER di 185 su TLS dalla rete non ammessa ($SIPP_PHONE_IP) con la password giusta: rifiutata (401 o 403) entro 30 s" \
    wait_for 30 tr_networks_refused
ui_status=$(api tr-ammesse-via PUT "/$tenant_slug/extensions/185/options" "$acme_cookie" "allowed_networks=")
check "reti ammesse di 185 ripristinate (vuote) -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "REGISTER di 185 su TLS -> 200 di nuovo entro 30 s" wait_for 30 tr_register_ok

echo "-- 10. rilevamento su TLS: cinque REGISTER con la password sbagliata dal container alt -> sip_password, blocco; poi sblocco"
tr_badpass=passwordsbagliata16r
tr_contati_prima=$(sec_events "$SIPP_ALT_IP" contato sip_password)
tr_blocchi_prima=$(sec_events "$SIPP_ALT_IP" blocco sip_password)
check "5 REGISTER di 185 su TLS da $SIPP_ALT_IP con la password sbagliata (rifiutate)" \
    not tp alt tr-badpass 90 --tls --repeat 5 "$PBX_IP" register "$tr_user_185" "$tr_badpass"
check "nessuna delle cinque ha avuto 200 (codici finali: $(sed -n 's/^RISPOSTE //p' /root/tp-tr-badpass.txt | awk '{n = split($NF, a, "="); printf "%s ", a[2]}'))" \
    test "$(sed -n 's/^RISPOSTE .*=200$/ok/p' /root/tp-tr-badpass.txt | wc -l)" = "0"
check "blocco sip_password di $SIPP_ALT_IP in security_bans entro 15 s" wait_for 15 sec_banned "$SIPP_ALT_IP" sip_password
check "eventi: almeno 4 contati e 1 blocco nuovi per $SIPP_ALT_IP (sip_password), con l'IP vero del mittente" \
    test "$(( $(sec_events "$SIPP_ALT_IP" contato sip_password) - tr_contati_prima ))" -ge 4 -a "$(( $(sec_events "$SIPP_ALT_IP" blocco sip_password) - tr_blocchi_prima ))" -ge 1
check "nessun evento di $SIPP_PHONE_IP: il rilevamento ha contato l'IP giusto" \
    test "$(sec_events "$SIPP_PHONE_IP" blocco sip_password)" = "0"
check "pjsip.conf: deny = $SIPP_ALT_IP/32 entro 15 s" wait_for 15 sec_acl_has "deny = $SIPP_ALT_IP/32"
check "sblocco di $SIPP_ALT_IP via REST (204)" sec_unban "$SIPP_ALT_IP" sip_password
check "pjsip.conf senza deny per $SIPP_ALT_IP entro 15 s" wait_for 15 sec_acl_lacks "deny = $SIPP_ALT_IP/32"

echo "-- 11. rinnovo: un certificato nuovo dalla stessa CA al posto della sorgente, «Ricarica ora»: handshake nuovo, active cambia, la chiamata UDP in corso non cade, 185 si registra di nuovo, il pannello HTTPS mostra il certificato nuovo"
tr_panel_fp() {
    echo | openssl s_client -connect 127.0.0.1:8443 -servername localhost 2>/dev/null | openssl x509 -noout -fingerprint -sha256 2>/dev/null |
        sed 's/.*=//; s/://g' | tr 'A-F' 'a-f'
}
check "prima del rinnovo l'handshake e il pannello HTTPS mostrano il certificato del pannello" \
    test "$(tr_hs pre >/dev/null; tr_hs_fp pre) $(tr_panel_fp)" = "$tr_fp_orig $tr_fp_orig"
check "186 risponde (UDP, la chiamata deve durare oltre la ricarica)" tr_answerer tr-a186r 186 60
tp_start tel tr-udp-call "$PBX_IP" call "$tr_user_187" "$tr_pass_187" 186 20
check "chiamata UDP 187 -> 186 in corso: 2 canali entro 15 s" \
    wait_for 15 calls_count_is /api/v1/calls/active "$acme_cookie" 2
check "il certificato di rinnovo è al posto della sorgente (root:yggdrasil 640)" tr_set_source "$tr_dir/renew.crt" "$tr_dir/renew.key"
ui_status=$(tr_reload ricarica)
check "POST /platform/sip-tls/reload -> 200 (stato $ui_status: $(head -c 200 /root/ui-tr-p-ricarica.body))" test "$ui_status" = "200"
check "active.fingerprint è quello del certificato di rinnovo, la fonte resta panel" \
    test "$(tr_sv '(d["active"]["fingerprint"], d["source"], d["last_error"])')" = "('$tr_fp_renew', 'panel', None)"
tr_hs_shows() {
    tr_hs "$1" >/dev/null 2>&1
    [ "$(tr_hs_fp "$1")" = "$2" ] || { echo "   handshake: $(tr_hs_fp "$1") (atteso $2)"; return 1; }
}
check "l'handshake mostra il certificato nuovo (SHA-256 diverso da prima) entro 30 s" \
    wait_for 30 tr_hs_shows post "$tr_fp_renew"
tr_short_renew=$(echo "$tr_fp_renew" | cut -c1-16)
check "chiave del certificato nuovo sip-$tr_short_renew.key yggdrasil:yggdrasil 600" owner_mode_is "$tr_tlsdir/sip-$tr_short_renew.key" "yggdrasil:yggdrasil 600"
check "il pannello HTTPS (8443) presenta il certificato nuovo" test "$(tr_panel_fp)" = "$tr_fp_renew"
check "la chiamata UDP è ancora in corso dopo la ricarica: 2 canali" calls_count_is /api/v1/calls/active "$acme_cookie" 2
tp_end tel tr-udp-call 60
tp_end tel tr-a186r 60
check "la chiamata UDP non è caduta: nessuna «CADUTA», chiusa dal suo BYE (200)" \
    test "$(tp_count tr-udp-call '^CADUTA')|$(tp_count tr-udp-call '^BYE 200')|$(tp_last tr-udp-call)" = "0|1|200"
check "185 si registra di nuovo su TLS con il certificato nuovo" tr_register_ok

echo "-- 12. rinnovo rotto: chiave di un altro certificato, poi certificato scaduto: 422, il certificato buono resta, last_error, check-security errore; ripristinato, ok"
tr_check16() {
    local status=0
    "$tui_bin" check-security --config "$config_file" >"/root/tr-cs-$1.out" 2>&1 || status=$?
    grep -E '^\[(ok|avviso|errore)\] 16\. ' "/root/tr-cs-$1.out" | head -n 1 || true
}
check "sorgente con il certificato «altro» e la chiave di rinnovo" tr_set_source "$tr_dir/altro.crt" "$tr_dir/renew.key"
ui_status=$(tr_reload chiave-sbagliata)
check "POST reload con la chiave sbagliata -> 422 (stato $ui_status)" test "$ui_status" = "422"
check "il messaggio è «La chiave non corrisponde al certificato»" grep -qF 'La chiave non corrisponde al certificato' /root/ui-tr-p-chiave-sbagliata.body
check "l'handshake mostra ancora il certificato buono (di rinnovo)" test "$(tr_hs rotto1 >/dev/null; tr_hs_fp rotto1)" = "$tr_fp_renew"
check "active è ancora il certificato di rinnovo e last_error ha il messaggio" \
    test "$(tr_sv '(d["active"]["fingerprint"], d["last_error"]["message"])')" = "('$tr_fp_renew', 'La chiave non corrisponde al certificato')"
check "check-security: il controllo 16 è un errore ($(tr_check16 chiave))" \
    test "$(tr_check16 chiave2 | cut -c1-10)" = "[errore] 1"
check "sorgente con il certificato scaduto e la sua chiave" tr_set_source "$tr_dir/scaduto.crt" "$tr_dir/scaduto.key"
ui_status=$(tr_reload scaduto)
check "POST reload con il certificato scaduto -> 422 (stato $ui_status)" test "$ui_status" = "422"
check "il messaggio dice «Certificato scaduto il 2 gennaio 2024» o simile (scaduto)" grep -qF 'Certificato scaduto il' /root/ui-tr-p-scaduto.body
check "l'handshake mostra ancora il certificato buono" test "$(tr_hs rotto2 >/dev/null; tr_hs_fp rotto2)" = "$tr_fp_renew"
check "last_error valorizzato" test "$(tr_sv 'd["last_error"] is not None')" = "True"
check "check-security: ancora un errore sul controllo 16 ($(tr_check16 scaduto))" \
    test "$(tr_check16 scaduto2 | cut -c1-10)" = "[errore] 1"
check "sorgente ripristinata (certificato e chiave di rinnovo)" tr_set_source "$tr_dir/renew.crt" "$tr_dir/renew.key"
ui_status=$(tr_reload ripristino)
check "POST reload con la coppia buona -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "last_error azzerato, active invariato" \
    test "$(tr_sv '(d["last_error"], d["active"]["fingerprint"])')" = "(None, '$tr_fp_renew')"
check "check-security: il controllo 16 torna ok ($(tr_check16 ok))" test "$(tr_check16 ok2 | cut -c1-6)" = "[ok] 1"

echo "-- 13. trunk TLS: l'operatore (python su TLS nel container alt) riceve la chiamata su TLS e non su UDP; con un certificato di un'altra CA la chiamata fallisce"
for f in op.crt op.key opbad.crt opbad.key; do
    check "$f arriva al container alt (/work/$f)" sipp_relay alt put-file "$f" "$(tr_b64 "$tr_dir/$f")"
done
check "operatore TLS in ascolto su $SIPP_ALT_IP:5071 con il certificato della CA del test" \
    tp_start alt tr-operatore uas 5071:/work/op.crt:/work/op.key
check "UAS SIPp su UDP 5071 (stessa porta): non deve ricevere nulla" sipp_relay alt start tr-udp-5071 -sf /sipp/uas.xml -p 5071 -m 1
ui_status=$(api tr-trunk POST "/$tenant_slug/trunks" "$acme_cookie" \
    "name=tlsprov&display_name=Operatore+TLS&host=$SIPP_ALT_IP&port=5071&auth_mode=ip&transport=tls&encryption=nessuna")
check "POST trunk tlsprov (ip, $SIPP_ALT_IP:5071, transport tls) -> 201 (stato $ui_status: $(head -c 200 /root/ui-tr-trunk.body))" test "$ui_status" = "201"
tr_approve_time=$(date +%s)
ui_status=$(ui_request tr-approva -X POST -H "Cookie: $platform_cookie" \
    -H 'Content-Type: application/x-www-form-urlencoded' -H "Origin: $ui_base" -H 'Sec-Fetch-Site: same-origin' \
    --data "tenant=$tenant_slug&name=tlsprov&host=$SIPP_ALT_IP&port=5071" "$ui_base/api/platform_trunk_approve")
check "la piattaforma approva tlsprov -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "GET /trunks/tlsprov: approved, transport tls, encryption nessuna" \
    test "$(api tr-trunk-letto GET "/$tenant_slug/trunks/tlsprov" "$acme_cookie") $(json_get /root/ui-tr-trunk-letto.body '(d["approval"], d["transport"], d["encryption"])')" = "200 ('approved', 'tls', 'nessuna')"
ui_status=$(api tr-rotta POST "/$tenant_slug/outbound-routes" "$acme_cookie" 'name=tls16r&priority=77&pattern=_7770X.&strip=4&trunk=tlsprov')
check "POST rotta in uscita _7770X. strip 4 -> tlsprov -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "reload riuscito dopo l'approvazione, entro 30 s" wait_for 30 reload_ok_since "$tr_approve_time"
check "pjsip.conf: l'endpoint del trunk ha transport = transport-tls" \
    wait_for 20 sh -c 'sed -n "/^\[$1-tlsprov\]$/,/^$/p" "$2" | grep -qxF "transport = transport-tls"' sh "$tenant_slug" "$tr_pjsip"
check "187 chiama 77701234: Asterisk sceglie la rotta del trunk TLS (risposta dell'operatore o errore, non 200)" \
    not tp tel tr-trunk-call 60 "$PBX_IP" invite "$tr_user_187" "$tr_pass_187" 77701234
sleep 1
tr_op_log() {
    sipp_relay alt pyout tr-operatore | sed -n 's/^   | //p' >/root/tp-tr-operatore.txt
    sed 's/^/   > /' /root/tp-tr-operatore.txt
}
tr_op_log
check "l'operatore ha fatto l'handshake TLS con il certificato della CA del test e ha ricevuto l'INVITE sip:1234@ su TLS" \
    test "$(grep -c 'handshake riuscito' /root/tp-tr-operatore.txt) $(grep -c 'ricevuto «INVITE sip:1234@' /root/tp-tr-operatore.txt)" = "1 1"
check "il trunk TLS non scende su UDP: il SIPp UDP sulla stessa porta non ha ricevuto nessun INVITE" \
    test "$(sipp_count alt tr-udp-5071 'INVITE sip:')" = "0"
check "operatore fermato" sipp_relay alt stop tr-operatore
check "operatore TLS con il certificato di un'altra CA in ascolto sulla stessa porta" \
    tp_start alt tr-operatore2 uas 5071:/work/opbad.crt:/work/opbad.key
check "187 chiama 77701234: con il certificato di un'altra CA la chiamata fallisce" \
    not tp tel tr-trunk-call2 60 "$PBX_IP" invite "$tr_user_187" "$tr_pass_187" 77701234
sleep 1
sipp_relay alt pyout tr-operatore2 | sed -n 's/^   | //p' >/root/tp-tr-operatore2.txt
sed 's/^/   > /' /root/tp-tr-operatore2.txt
check "Asterisk non si fida dell'operatore: nessun INVITE gli arriva (con TLS 1.3 l'handshake del server finisce prima, poi Asterisk chiude: lettura vuota) e la chiamata dà 503" \
    test "$(grep -c 'ricevuto «INVITE' /root/tp-tr-operatore2.txt || true) $(tp_last tr-trunk-call2)" = "0 503"
check "il SIPp UDP non ha ricevuto nulla neppure ora" test "$(sipp_count alt tr-udp-5071 'INVITE sip:')" = "0"
sipp_relay alt stop tr-operatore2 >/dev/null || true
sipp_relay alt stop tr-udp-5071 >/dev/null || true
echo "-- 13b. trunk TLS «obbligatoria»: un INVITE in entrata su UDP dall'IP dell'operatore (con a=crypto) riceve 488 dalla guardia del context del trunk"
tr_oblig_time=$(date +%s)
ui_status=$(api tr-trunk-obbl PUT "/$tenant_slug/trunks/tlsprov" "$acme_cookie" \
    "name=tlsprov&display_name=Operatore+TLS&host=$SIPP_ALT_IP&port=5071&auth_mode=ip&transport=tls&encryption=obbligatoria")
check "PUT trunk tlsprov encryption=obbligatoria -> 200 (stato $ui_status: $(head -c 200 /root/ui-tr-trunk-obbl.body))" test "$ui_status" = "200"
check "GET /trunks/tlsprov: ancora approved, transport tls, encryption obbligatoria" \
    test "$(api tr-trunk-obbl-letto GET "/$tenant_slug/trunks/tlsprov" "$acme_cookie") $(json_get /root/ui-tr-trunk-obbl-letto.body '(d["approval"], d["transport"], d["encryption"])')" = "200 ('approved', 'tls', 'obbligatoria')"
check "reload riuscito dopo il cambio di cifratura del trunk, entro 30 s" wait_for 30 reload_ok_since "$tr_oblig_time"
check "INVITE su UDP dall'IP dell'operatore ($SIPP_ALT_IP) con a=crypto: non ammesso" \
    not tp alt tr-trunk-udp-in 40 --crypto "$PBX_IP" invite operatore nessuna 0612345678
check "risposta 488 dalla guardia del trunk (codice $(tp_last tr-trunk-udp-in))" test "$(tp_last tr-trunk-udp-in)" = "488"

echo "-- 15. permessi: Extensions: Lettura non cambia la cifratura (403); un utente del tenant su /platform/sip-tls riceve 401 o 403"
check "ruolo solo-interni-lettura e utente lettore-interni (MongoDB)" mongo_rec ruolo-interni-lettura
check "ruolo creato ($(cat "$rec_relay_file"))" grep -qx 'ruolo-interni-lettura-creato' "$rec_relay_file"
tr_reader_cookie=$(rec_login tr-login-lettore "$tenant_slug" lettore-interni || true)
check "login di lettore-interni (Extensions: Lettura)" test -n "$tr_reader_cookie"
ui_status=$(api tr-lettore-get GET "/$tenant_slug/extensions/185" "$tr_reader_cookie")
check "GET /$tenant_slug/extensions/185 con Extensions: Lettura -> 200 con encryption obbligatoria (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-tr-lettore-get.body 'd["encryption"]')" = "200 obbligatoria"
ui_status=$(api tr-lettore-put PUT "/$tenant_slug/extensions/185" "$tr_reader_cookie" 'display_name=Cifrato+185&encryption=nessuna')
check "PUT 185 encryption=nessuna con Extensions: Lettura -> 403 (stato $ui_status)" test "$ui_status" = "403"
check "la cifratura di 185 è ancora obbligatoria" test "$(tr_enc_of 185)" = "obbligatoria"
ui_status=$(api tr-lettore-piattaforma GET /platform/sip-tls "$tr_reader_cookie")
check "GET /platform/sip-tls con la sessione di un utente del tenant -> 401 o 403 (stato $ui_status)" \
    test "$ui_status" = "401" -o "$ui_status" = "403"
ui_status=$(api tr-admin-piattaforma PUT /platform/sip-tls "$acme_cookie" '{"enabled":false}')
check "PUT /platform/sip-tls con la sessione dell'amministratore del tenant -> 401 o 403 (stato $ui_status)" \
    test "$ui_status" = "401" -o "$ui_status" = "403"
check "ancora acceso dopo i tentativi" test "$(tr_sv 'd["enabled"]')" = "True"

echo "-- 16. pannello: /platform/admin/sip-tls, il form dell'interno e del trunk con i testi attesi; nessuna chiave nell'HTML"
ui_status=$(ui_request tr-pagina -H "Cookie: $platform_cookie" "$ui_base/platform/admin/sip-tls")
check "GET /platform/admin/sip-tls -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "la pagina ha il titolo SIP cifrato, lo stato Attivo, il certificato attivo, i riferimenti e «Ricarica ora»" \
    body_has tr-pagina 'SIP cifrato' 'Attivo' 'Certificato attivo' 'Usato dai tenant' 'Ricarica ora'
check "nessuna chiave privata nell'HTML (né PEM né righe base64 della chiave)" \
    test "$(grep -c 'PRIVATE KEY' /root/ui-tr-pagina.body || true) $(echo "$tr_key_lines" | grep -cFf - /root/ui-tr-pagina.body || true)" = "0 0"
ui_status=$(ui_request tr-pagina-interno -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/extensions/new")
check "GET /$tenant_slug/admin/extensions/new -> 200 con «Cifratura», «Preferita» e «Obbligatoria» (stato $ui_status)" \
    test "$ui_status $(body_has tr-pagina-interno 'Cifratura' 'Preferita' 'Obbligatoria' && echo testi)" = "200 testi"
ui_status=$(ui_request tr-pagina-interno-185 -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/extensions/185")
check "GET /$tenant_slug/admin/extensions/185 -> 200 con «Cifratura» e «Obbligatoria» (stato $ui_status)" \
    test "$ui_status $(body_has tr-pagina-interno-185 'Cifratura' 'Obbligatoria' && echo testi)" = "200 testi"
ui_status=$(ui_request tr-pagina-trunk -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/trunks/new")
check "GET /$tenant_slug/admin/trunks/new -> 200 con «Trasporto», «TLS» e «Cifratura» (stato $ui_status)" \
    test "$ui_status $(body_has tr-pagina-trunk 'Trasporto' 'TLS' 'Cifratura' && echo testi)" = "200 testi"
ui_status=$(ui_request tr-pagina-trunk-dettaglio -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/trunks/tlsprov")
check "GET /$tenant_slug/admin/trunks/tlsprov -> 200 con «Trasporto» e «Cifratura» (stato $ui_status)" \
    test "$ui_status $(body_has tr-pagina-trunk-dettaglio 'Trasporto' 'Cifratura' && echo testi)" = "200 testi"
ui_status=$(ui_request tr-pagina-telefono -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/phones/805ec0aa1701")
check "GET /$tenant_slug/admin/phones/805ec0aa1701 -> 200 con il MAC (stato $ui_status)" \
    test "$ui_status $(body_has tr-pagina-telefono '80:5e:c0:aa:17:01' && echo mac)" = "200 mac"
check "nessuna password SIP di 185, 186 e 187 nelle pagine" \
    test "$(cat /root/ui-tr-pagina*.body | grep -cF -e "$tr_pass_185" -e "$tr_pass_186" -e "$tr_pass_187" || true)" = "0"

echo "-- 17. TUI: yggdrasil tui --raw con sip_tls_get dà lo stato atteso"
check "tui --raw con sip_tls_get: codice 0" test "$(tr_tui get '{"op":"sip_tls_get"}')" = "0"
check "stato: acceso, fonte panel, certificato attivo di rinnovo (impronta breve $tr_short_renew), nessun errore" \
    test "$(tui_reply tr-get 1 '(r["Ok"]["enabled"], r["Ok"]["source"], r["Ok"]["active"]["short"], r["Ok"]["last_error"], r["Ok"]["ca_bundle"])')" \
    = "(True, 'panel', '$tr_short_renew', None, True)"
check "i riferimenti della TUI: acme con 2 interni, 1 telefono e 1 trunk" \
    test "$(tui_reply tr-get 1 '[(u["tenant"], u["extensions"], u["phones"], u["trunks"]) for u in r["Ok"]["references"]]')" = "[('acme', 2, 1, 1)]"
check "nessuna chiave privata nell'uscita della TUI" \
    test "$(grep -c 'PRIVATE KEY' /root/tui-tr-get.out || true) $(echo "$tr_key_lines" | grep -cFf - /root/tui-tr-get.out || true)" = "0 0"

echo "-- 18. check-security: controllo 16 ok; con un certificato che scade fra 10 giorni un avviso; ripristinato, ok"
check "il controllo 16 è ok ($(tr_check16 18a))" test "$(tr_check16 18b | cut -c1-6)" = "[ok] 1"
check "sorgente con il certificato che scade fra 10 giorni" tr_set_source "$tr_dir/dieci.crt" "$tr_dir/dieci.key"
ui_status=$(tr_reload dieci)
check "POST reload -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "days_left del certificato attivo è 9 o 10" test "$(tr_sv 'd["active"]["days_left"] in (9, 10)')" = "True"
check "il controllo 16 è un avviso sulla scadenza ($(tr_check16 dieci))" \
    test "$(tr_check16 dieci2 | grep -c '^\[avviso\] 16\. .*scade' || true)" = "1"
check "sorgente ripristinata (certificato di rinnovo)" tr_set_source "$tr_dir/renew.crt" "$tr_dir/renew.key"
ui_status=$(tr_reload ripristino2)
check "POST reload -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "il controllo 16 torna ok ($(tr_check16 18c))" test "$(tr_check16 18d | cut -c1-6)" = "[ok] 1"

echo "-- 19. backup: contiene la cifratura degli interni e platform_config/sip_tls, non la cartella tls/ né la chiave"
ui_status=$(bk_send tr-esegui POST /platform/backup/esegui)
check "POST /platform/backup/esegui -> 202 (stato $ui_status)" test "$ui_status" = "202"
tr_backup=$(json_get /root/ui-bk-tr-esegui.body 'd["nome"]')
check "il backup $tr_backup finisce entro 60 s ed è leggibile" \
    wait_for 60 bk_state_is "[(f['leggibile']) for f in d['file'] if f['nome'] == '$tr_backup'] + [(d['ultimo_esito'] or {}).get('riuscito')]" "[True, True]"
tr_age=$(bk_age_dir || true)
check "age disponibile per leggere il backup (${tr_age:-manca})" test -n "$tr_age"
grep '^AGE-SECRET-KEY-PQ-1' "$bk_keys" | head -n 1 >"$tr_tmp/identita.txt"
chmod 0600 "$tr_tmp/identita.txt"
check "decifratura del backup con l'identità della macchina" \
    "$tr_age/age" -d -i "$tr_tmp/identita.txt" -o "$tr_tmp/backup.tar.gz" "$bk_dir/$tr_backup"
rm -f "$tr_tmp/identita.txt"
tar -tzf "$tr_tmp/backup.tar.gz" >"$tr_tmp/backup.list" 2>/dev/null || true
echo "$tr_key_lines" >"$tr_tmp/righe-chiavi.txt"
check "il backup contiene mongo/tenant_acme/extensions.bson e mongo/yggdrasil_control/platform_config.bson" \
    test "$(grep -cxF -e mongo/tenant_acme/extensions.bson -e mongo/yggdrasil_control/platform_config.bson "$tr_tmp/backup.list")" = "2"
check "extensions.bson ha il campo encryption con obbligatoria e preferita" \
    test "$(tar -xzOf "$tr_tmp/backup.tar.gz" mongo/tenant_acme/extensions.bson | grep -ac -e 'encryption' -e 'obbligatoria' -e 'preferita' | sed 's/^[1-9][0-9]*$/si/')" = "si"
check "platform_config.bson contiene il documento sip_tls (enabled, active e short $tr_short_renew)" \
    test "$(tar -xzOf "$tr_tmp/backup.tar.gz" mongo/yggdrasil_control/platform_config.bson | grep -acF -e sip_tls -e "$tr_short_renew" | sed 's/^[1-9][0-9]*$/si/')" = "si"
check "nessun file della cartella tls/ né coppia sip-<impronta>.key/.crt nell'elenco del backup" \
    test "$(grep -cE '(^|/)tls(/|$)|sip-[0-9a-f]{16}\.(key|crt)|\.key$|\.pem$' "$tr_tmp/backup.list" || true)" = "0"
check "nessuna riga della chiave privata (del pannello e di rinnovo) nel contenuto del backup" \
    test "$(tar -xzOf "$tr_tmp/backup.tar.gz" | grep -acFf "$tr_tmp/righe-chiavi.txt" || true)" = "0"
check "nessun certificato PEM né «PRIVATE KEY» nel contenuto del backup" \
    test "$(tar -xzOf "$tr_tmp/backup.tar.gz" | grep -acF -e 'PRIVATE KEY' -e 'BEGIN CERTIFICATE' || true)" = "0"
rm -f "$tr_tmp/backup.tar.gz"

echo "-- 14. spegnimento: 409 con i riferimenti; tolti tutti, senza restart 409, con restart 200 e Asterisk riavviato (PID cambiato), 5061 chiusa, nessun [transport-tls]"
ui_status=$(api_json tr-p-spegni-riferimenti PUT /platform/sip-tls "$platform_cookie" '{"enabled":false,"restart":true}')
check "PUT /platform/sip-tls enabled=false con 185, 186, il telefono tls e il trunk TLS -> 409 (stato $ui_status)" test "$ui_status" = "409"
check "il 409 elenca i riferimenti: acme con 2 interni, 1 telefono e 1 trunk" \
    test "$(json_get /root/ui-tr-p-spegni-riferimenti.body '[(r["tenant"], r["extensions"], r["phones"], r["trunks"]) for r in d["references"]]')" = "[('acme', 2, 1, 1)]"
check "il 409 porta il messaggio dei riferimenti" \
    grep -qF 'Il SIP cifrato è in uso' /root/ui-tr-p-spegni-riferimenti.body
# Il caso 18 ha appena cambiato e rimesso il certificato: la ricarica ricrea
# il trasporto TLS (spec §6.2) e la 5061 può essere chiusa per un attimo.
check "ancora acceso: 5061 in ascolto (entro 30 s)" wait_for 30 tr_tls_listening
ui_status=$(api tr-via-rotta DELETE "/$tenant_slug/outbound-routes/tls16r" "$acme_cookie")
check "DELETE rotta tls16r (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
ui_status=$(api tr-via-trunk DELETE "/$tenant_slug/trunks/tlsprov" "$acme_cookie")
check "DELETE trunk tlsprov (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
ui_status=$(tr_encryption 185 nessuna)
check "185 torna nessuna -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(tr_encryption 186 nessuna)
check "186 torna nessuna -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(pv_phone tr-snom-udp PUT "/$tenant_slug/phones/000413aa1702" '{"vendor":"snom","model":"D785","extension":"186","transport":"udp"}')
check "il telefono Snom torna su UDP -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "nessun riferimento rimasto" test "$(tr_sv 'd["references"]')" = "[]"
ui_status=$(api_json tr-p-spegni-senza PUT /platform/sip-tls "$platform_cookie" '{"enabled":false}')
check "spegnimento senza restart -> 409 «Serve il riavvio di Asterisk» (stato $ui_status)" \
    test "$ui_status $(grep -c 'Serve il riavvio di Asterisk' /root/ui-tr-p-spegni-senza.body || true)" = "409 1"
check "ancora acceso dopo il 409" test "$(tr_sv 'd["enabled"]')" = "True"
tr_ast_pid=$(asterisk_pid)
tr_ast_start=$(tr_asterisk_start "$tr_ast_pid")
check "Asterisk in esecuzione prima dello spegnimento (PID $tr_ast_pid, avvio $tr_ast_start)" test -n "$tr_ast_pid" -a -n "$tr_ast_start"
tr_disable_restart() {
    curl -s -o /root/ui-tr-p-spegni.body -w '%{http_code}' --max-time 170 -X PUT -H "Cookie: $platform_cookie" \
        -H 'Content-Type: application/json' --data '{"enabled":false,"restart":true}' "$ui_base/platform/sip-tls" || true
}
ui_status=$(tr_disable_restart)
check "PUT enabled=false restart=true -> 200 (stato $ui_status: $(head -c 200 /root/ui-tr-p-spegni.body))" test "$ui_status" = "200"
check "stato: spento, nessun riavvio da fare" test "$(tr_sv '(d["enabled"], d["restart_pending"])')" = "(False, False)"
check "Asterisk è stato riavviato: nuovo PID diverso da $tr_ast_pid entro 120 s" wait_for 120 new_asterisk_running "$tr_ast_pid"
tr_ast_pid_new=$(asterisk_pid)
check "il PID è cambiato ($tr_ast_pid -> $tr_ast_pid_new) e anche l'istante d'avvio del processo" \
    test "$tr_ast_pid_new" != "$tr_ast_pid" -a "$(tr_asterisk_start "$tr_ast_pid_new")" != "$tr_ast_start"
check "il vecchio processo Asterisk non esiste più" process_is_gone "$tr_ast_pid"
check "ARI risponde 200 entro 60 s" wait_for 60 ari_info_is_200
check "pjsip.conf senza [transport-tls]" not grep -qxF '[transport-tls]' "$tr_pjsip"
check "5061 chiusa: nessun ascolto" not tr_tls_listening
check "5061 chiusa: l'handshake fallisce" not tr_hs spento
check "la cartella tls/ resta (si rigenera dalla fonte)" test -d "$tr_tlsdir"
for x in 185 186 187; do
    check "endpoint di $x caricato dopo il riavvio entro 60 s" wait_for 60 tr_endpoint_loaded "$x"
done

echo "-- 14 (seguito). interno «obbligatoria» a TLS spento (stato incoerente): chiuso, REGISTER e INVITE rifiutati (401 o 403)"
check "POST interno 188 (nessuna)" tr_ext 188
check "188 diventa obbligatoria in MongoDB, fuori dal prodotto" mongo_rec cifratura-forza 188:obbligatoria
check "esito: interno 188 obbligatoria trovati=1" grep -qx 'interno 188 obbligatoria trovati=1' "$rec_relay_file"
tr_close_time=$(date +%s)
ui_status=$(api tr-rigenera PUT "/$tenant_slug/extensions/187" "$acme_cookie" 'display_name=Cifrato+187+rigenerato')
check "PUT 187 (rigenera la configurazione) -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo la modifica, entro 30 s" wait_for 30 reload_ok_since "$tr_close_time"
tr_closed_section() {
    sed -n "/^\[$tenant_slug-188\]$/,/^$/p" "$tr_pjsip"
}
check "pjsip.conf: l'endpoint di 188 è chiuso (nessun auth né aors, deny = 0.0.0.0/0.0.0.0) entro 20 s" \
    wait_for 20 sh -c 'test "$(sed -n "/^\[$1-188\]$/,/^$/p" "$2" | grep -c -e "^auth =" -e "^aors =" || true)" = "0" && sed -n "/^\[$1-188\]$/,/^$/p" "$2" | grep -qxF "deny = 0.0.0.0/0.0.0.0"' sh "$tenant_slug" "$tr_pjsip"
check "pjsip.conf: nessuna sezione auth né aor di 188 (nessuna password nel file)" \
    test "$(grep -cE "^\[$tenant_slug-188\]$" "$tr_pjsip")" = "1"
# tr_denied_code <codice>: 401 o 403 (Task 10: Asterisk sfida con 401 un
# endpoint senza oggetto auth e non lo ammette mai; la spec scriveva 403).
tr_denied_code() {
    [ "$1" = "401" ] || [ "$1" = "403" ]
}
tr_closed_loaded() {
    ast_cli "pjsip show endpoint $tenant_slug-188" 2>/dev/null | grep -E '^ *aors +:' | grep -qE ':[[:space:]]*$'
}
check "Asterisk ha ricaricato l'endpoint di 188 chiuso (nessun aors) entro 60 s" wait_for 60 tr_closed_loaded
check "REGISTER di 188 su UDP con la password giusta: rifiutata" \
    not tp tel tr-chiuso-reg 40 "$PBX_IP" register "$tr_user_188" "$tr_pass_188"
check "risposta 401 o 403, mai 200: senza auth né aor nessuna password è valida (codice $(tp_last tr-chiuso-reg))" \
    tr_denied_code "$(tp_last tr-chiuso-reg)"
check "INVITE da 188 (stesso utente): rifiutato" \
    not tp tel tr-chiuso-invite 40 "$PBX_IP" invite "$tr_user_188" "$tr_pass_188" 187
check "risposta 401 o 403, mai 200 (codice $(tp_last tr-chiuso-invite))" tr_denied_code "$(tp_last tr-chiuso-invite)"
check "INVITE verso 188 (da 187): non riesce, nessuna chiamata (codice $(not tp tel tr-verso-chiuso 40 "$PBX_IP" invite "$tr_user_187" "$tr_pass_187" 188 >/dev/null; tp_last tr-verso-chiuso))" \
    test "$(tp_last tr-verso-chiuso)" -ge 400
ui_status=$(api tr-via-188 DELETE "/$tenant_slug/extensions/188" "$acme_cookie")
check "DELETE interno 188 (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"

echo "-- 20. segreti e audit: nessuna riga della chiave né password di 185-187 in log, audit, REST; le azioni sip_tls.* ci sono"
check "audit_log di acme e platform_audit letti da MongoDB" mongo_rec prov-registri
for action in sip_tls.enable sip_tls.reload sip_tls.cert_changed sip_tls.disable; do
    check "platform_audit: $action" grep -q "^piattaforma .*\"action\":\"$action\"" "$rec_relay_file"
done
check "platform_audit: sip_tls.enable ha la fonte e l'impronta breve ($tr_short), mai la chiave" \
    grep -q "^piattaforma .*\"action\":\"sip_tls.enable\".*$tr_short" "$rec_relay_file"
tr_secret_labels=(
    "righe della chiave del pannello e di rinnovo"
    "password di 185" "password di 186" "password di 187"
)
check "le righe delle due chiavi sono assenti da audit_log e platform_audit" \
    test "$(grep -acFf "$tr_tmp/righe-chiavi.txt" "$rec_relay_file" || true)" = "0"
check "le righe delle due chiavi sono assenti dalle risposte REST della piattaforma" \
    test "$(cat /root/ui-tr-p-*.body | grep -acFf "$tr_tmp/righe-chiavi.txt" || true)" = "0"
check "le righe delle due chiavi sono assenti da asterisk.log" \
    test "$(grep -acFf "$tr_tmp/righe-chiavi.txt" /var/log/yggdrasil/asterisk.log || true)" = "0"
check "le righe delle due chiavi sono assenti da tutto /var/log/yggdrasil" \
    test "$(grep -rl -F -f "$tr_tmp/righe-chiavi.txt" /var/log/yggdrasil 2>/dev/null | wc -l)" = "0"
for x in 185 186 187; do
    tr_secret_var="tr_pass_$x"
    check "password di $x: assente da audit_log e platform_audit" not grep -qF -- "${!tr_secret_var}" "$rec_relay_file"
    check "password di $x: assente dal log del servizio" absent_from_logs "${!tr_secret_var}"
    check "password di $x: assente da asterisk.log" not grep -qF -- "${!tr_secret_var}" /var/log/yggdrasil/asterisk.log
done
check "nessuna password SIP nei risultati dei telefoni python (output senza segreti)" \
    test "$(cat /root/tp-*.txt | grep -cF -e "$tr_pass_185" -e "$tr_pass_186" -e "$tr_pass_187" || true)" = "0"
check "nessuna password SIP nel backup cifrato (come in 16n)" \
    not grep -qaF -- "$tr_pass_185" "$bk_dir/$tr_backup"

echo "-- pulizia della 16r: telefoni, interni, sorgente del certificato, file di prova"
for mac in 805ec0aa1701 000413aa1702 000b82aa1703; do
    ui_status=$(api tr-x DELETE "/$tenant_slug/phones/$mac" "$acme_cookie")
    check "DELETE /$tenant_slug/phones/$mac (stato $ui_status)" test "$ui_status" = "204"
done
tr_time=$(date +%s)
for x in 185 186 187; do
    ui_status=$(api tr-x DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$tr_time"
check "la sorgente del certificato torna quella della 16o (root:yggdrasil 640)" tr_set_source "$tr_dir/orig.crt" "$tr_dir/orig.key"
check "il SIP cifrato resta spento, senza riferimenti" \
    test "$(tr_sv '(d["enabled"], d["references"])')" = "(False, [])"
rm -rf "$tr_dir" "$tr_tmp"
rm -f /root/tp-* /root/ui-tr-* /root/tr-cs-* /root/prov-tr-* /root/tui-tr-* "$tls_dir"/ca.srl

else
    skip_section 16r
fi
if want 16s; then
echo "== 16s. TFTP integrato e guida DHCP: spento di default, accensione, file dei telefoni con tftp-hpa, curl, busybox e python3, opzioni, file comuni e Poly, rete non fidata, token e nomi, configurazione cifrata, sola lettura, firmware e semaforo, reti del tenant, porta e reindirizzamento della 69, permessi, pannello, TUI, check-security, backup, segreti e spegnimento"
# Spec del pezzo 5 della Fase 3, §20 (sezione scritta dal Task 7 del piano): gira
# dentro la 16o, dopo la 16r e prima della «16p (seguito)», perché riusa la
# configurazione direct_tls (HTTPS su 8443), la CA locale, le CA dei container
# SIPp (/work/ca.pem), il provisioning di piattaforma e i ruoli della 16o
# (l'utente tecnico con Phones: Lettura). Interni nuovi 198 (nessuna cifratura),
# 189 (poi obbligatoria) e 178; telefoni Yealink T54W 80:5e:c0:aa:18:01 -> 198,
# Snom D785 00:04:13:aa:18:02 -> 189 e Poly VVX450 64:16:7f:aa:18:03 -> 178
# (un interno ha un solo telefono registrabile, quindi il Poly ha il suo; numeri
# e MAC liberi: 188 è della 16r, 199 è l'interno inesistente della 16p e
# nessun'altra sezione usa 198, 189, 178 né il prefisso aa:18).
#
# Strumenti: tftp-hpa, curl e il tftp di busybox nei container SIPp (run.sh
# tftp-get) e packaging/test/sipp/tftpclient.py (run.sh py) per opzioni,
# opzione sconosciuta, WRQ e TID sbagliato. Il container dei telefoni è la rete
# fidata (rete fidata «/32» aggiunta in preparazione), quello alt no. Il
# container del sistema in prova gira già con --privileged (l'init lo vuole),
# quindi ha NET_ADMIN per la regola nftables del caso 12 senza altre opzioni;
# il servizio resta senza capability (caso 2).
#
# Scostamenti dalla spec (§20), scritti anche nel report del Task 7:
# - ordine: 1-7, 9-12, poi 15 (porta occupata), 13, 14, e per ultimi il caso 8
#   (accende il TLS di piattaforma e lo spegne con il riavvio di Asterisk, che
#   il resto non vuole), 16 e 17; l'avviso del controllo 17 per un telefono
#   cifrato (caso 15) si prova dentro il caso 8;
# - busybox è quello di Debian 12 (pacchetto busybox, 1.35) nel container SIPp,
#   non quello di Alpine: il client TFTP gira sempre dalla rete, qualunque sia
#   il sistema in prova;
# - caso 4: i client sono tftp-hpa (netascii, nessuna opzione), curl (blksize
#   1428), busybox (con e senza -b) e python3; tftp-hpa con -m binary per i
#   firmware (netascii cambierebbe i byte binari);
# - caso 10: il semaforo dei firmware si prova dal container del sistema, con
#   17 trasferimenti dai sorgenti 127.0.0.1-5 (il tetto è di 4 per IP, quindi
#   17 da un solo IP non arriverebbero al semaforo) e un piccolo script python3
#   scritto qui; un secondo firmware (Snom) prova la forma
#   <token>/snomD785/snomD785-firmware.htm con un file che esiste davvero;
# - il file Snom della 16r usa il nome <mac>.xml, come nella 16o.
ts_tmp=/var/tmp/ts16s
ts_port=6969
ts_pjsip=/etc/yggdrasil/asterisk/pjsip.conf
ts_fw_version=96.86.0.99
ts_fw_name=ts16s-t54w.rom
ts_sn_version=10.1.99.1
ts_sn_name=ts16s-d785.bin
ts_extra_mac=805ec0aa1899
rm -rf "$ts_tmp"
mkdir -p "$ts_tmp"

# ts_get <hpa|curl|busybox> <nome> <file remoto> [opzioni del client…]: run.sh
# tftp-get dal container ts_from (tel, se non è impostata) verso ts_host e
# ts_dport (il PBX e la porta TFTP, se non sono impostati); «rc», «size» e
# «sha256» in /root/tftp-<nome>.txt.
ts_get() {
    local out
    out=$(sipp_relay "${ts_from:-tel}" tftp-get "$2" "$1" "${ts_host:-$PBX_IP}" "${ts_dport:-$ts_port}" "$3" "${@:4}") || return 1
    sed -n 's/^   | //p' <<<"$out" >"/root/tftp-$2.txt"
}
# ts_line <nome> <campo>: «rc», «size» o «sha256» di ts_get.
ts_line() {
    sed -n "s/^$2 //p" "/root/tftp-$1.txt" | head -n 1
}
# ts_same <nome> <SHA-256 atteso>: scaricato (codice 0) e con quel SHA-256.
ts_same() {
    [ "$(ts_line "$1" rc)" = "0" ] && [ "$(ts_line "$1" sha256)" = "$2" ]
}
# ts_dl <client> <nome> <file> <SHA-256 atteso> [opzioni…]: scarica e confronta.
ts_dl() {
    local client=$1 name=$2 file=$3 sha=$4
    shift 4
    ts_get "$client" "$name" "$file" "$@" && ts_same "$name" "$sha"
}
# ts_py <tel|alt> <nome> <secondi> <argomenti di tftpclient.py…>: l'output (una
# riga per fatto) in /root/tc-<nome>.txt; torna 0 anche per ERROR e TIMEOUT del
# client, che si leggono dalle righe.
ts_py() {
    local cont=$1 name=$2 secs=$3
    shift 3
    sipp_relay "$cont" py "$secs" tftpclient.py "$@" >"/root/tc-$name.raw" || true
    sed -n 's/^   | //p' "/root/tc-$name.raw" >"/root/tc-$name.txt"
    sed 's/^/   > /' "/root/tc-$name.txt" >&2
}
# ts_py_has <nome> <regex>: una riga dell'output.
ts_py_has() {
    grep -qE -- "$2" "/root/tc-$1.txt"
}
# ts_py_field <nome> <prefisso> <chiave>: il valore di chiave=valore sulla prima
# riga che comincia per <prefisso>.
ts_py_field() {
    sed -n "s/^$2 .*$3=\([^ ]*\).*/\1/p" "/root/tc-$1.txt" | head -n 1
}
# ts_oack <nome>: le opzioni dell'OACK («blksize=1428 tsize=…»), vuote se non c'è.
ts_oack() {
    sed -n 's/^OACK *//p' "/root/tc-$1.txt" | head -n 1
}
# ts_expect <nome> <regex> <argomenti di ts_py…>: lancia dal container dei
# telefoni (20 s al massimo) e dice se l'output ha la riga.
ts_expect() {
    local name=$1 regex=$2
    shift 2
    ts_py tel "$name" 20 "$@" && ts_py_has "$name" "$regex"
}
# ts_stato: GET /platform/tftp in /root/ui-ts-stato.body.
ts_stato() {
    api ts-stato GET /platform/tftp "$platform_cookie"
}
# ts_sv <espressione Python su d>: valore dallo stato.
ts_sv() {
    [ "$(ts_stato)" = "200" ] || return 0
    json_get /root/ui-ts-stato.body "$1"
}
# ts_put <nome> <JSON>: PUT /platform/tftp; stampa il codice.
ts_put() {
    api_json "ts-$1" PUT /platform/tftp "$platform_cookie" "$2"
}
# ts_on_port <porta>: la porta UDP è in ascolto nel processo del servizio.
ts_on_port() {
    ss -lunp 2>/dev/null | grep -E ":$1[[:space:]]" | grep -q "pid=$(svc_pid),"
}
ts_port_open() {
    ss -lun 2>/dev/null | grep -qE ":$1[[:space:]]"
}
# ts_has_contact <utente SIP>: l'AoR ha una registrazione in Asterisk.
ts_has_contact() {
    ast_cli "pjsip show contacts" 2>/dev/null | grep -q "Contact:  *$1/sip:"
}
# ts_transfers_zero, ts_bind_error: stato di /platform/tftp.
ts_transfers_zero() {
    [ "$(ts_sv 'd["status"]["transfers"]')" = "0" ]
}
ts_bind_error() {
    [ "$(ts_sv '(d["status"]["listening"], d["status"]["error"] is not None)')" = "(False, True)" ]
}
# ts_ext <numero>: crea l'interno; utente e password SIP in ts_user_<numero> e
# ts_pass_<numero>.
ts_ext() {
    local status number=$1
    status=$(api "ts-int-$number" POST "/$tenant_slug/extensions" "$acme_cookie" "number=$number&display_name=TFTP+$number")
    [ "$status" = "201" ] || { echo "   POST interno $number -> $status"; return 1; }
    printf -v "ts_user_$number" '%s' "$(json_get "/root/ui-ts-int-$number.body" 'd["sip_username"]')"
    printf -v "ts_pass_$number" '%s' "$(json_get "/root/ui-ts-int-$number.body" 'd["sip_password"]')"
}
ts_endpoint_loaded() {
    local user="ts_user_$1"
    ca_endpoint_loaded "${!user}"
}
# ts_encryption <numero> <valore>: PUT dell'interno con la cifratura; codice.
ts_encryption() {
    api "ts-enc-$1" PUT "/$tenant_slug/extensions/$1" "$acme_cookie" "display_name=TFTP+$1&encryption=$2"
}
# ts_https <nome> <file> <user-agent>: run.sh prov-sum dal container alt (un IP
# diverso da quello del TFTP, così last_fetch si riscrive); stato 200 e, in
# /root/prov-ts-<nome>.txt, size e sha256 del file in HTTPS. Si chiede senza
# User-Agent, come il TFTP: alcuni file (stato del firmware, linea del
# firmware) dipendono dalla versione che il telefono dichiara.
ts_https() {
    local out
    out=$(sipp_relay alt prov-sum "ts-$1" GET "${ts_url}$2" "$3") || return 1
    sed -n 's/^   | //p' <<<"$out" >"/root/prov-ts-$1.txt"
    [ "$(sed -n 's/^status //p' "/root/prov-ts-$1.txt" | head -n 1)" = "200" ]
}
ts_https_sha() {
    sed -n 's/^sha256 //p' "/root/prov-ts-$1.txt" | head -n 1
}
ts_https_size() {
    sed -n 's/^size //p' "/root/prov-ts-$1.txt" | head -n 1
}
# ts_scan <ip>: eventi prov_scan «ignorato perché fidato» di <ip> in memoria.
ts_scan() {
    sec_events "$1" ignorato_fidato prov_scan
}
ts_scan_is() {
    [ "$(ts_scan "$1")" = "$2" ]
}
# ts_phone <nome> <mac a 12 cifre>: GET del dettaglio del telefono di acme.
ts_phone() {
    api "ts-ph-$1" GET "/$tenant_slug/phones/$2" "$acme_cookie"
}
# ts_check17 <nome>: check-security da root (il controllo 17 della CLI vede il
# documento e le reti, non il listener); la riga del controllo 17 su stdout.
ts_check17() {
    "$tui_bin" check-security --config "$config_file" >"/root/ts-cs-$1.out" 2>&1 || true
    grep -E '^\[(ok|avviso|errore)\] 17\. ' "/root/ts-cs-$1.out" | head -n 1 || true
}
# ts_rest17: il livello del controllo 17 dalla REST (che vede il listener).
ts_rest17() {
    [ "$(api ts-cs GET /platform/security/check "$platform_cookie")" = "200" ] || return 0
    json_get /root/ui-ts-cs.body 'next((c["level"] for c in d if c["id"] == 17), "")'
}
ts_rest17_is() {
    [ "$(ts_rest17)" = "$1" ]
}
# ts_tls_off: spegne il SIP cifrato con il riavvio di Asterisk (come la 16r).
ts_tls_off() {
    curl -s -o /root/ui-ts-tls-spegni.body -w '%{http_code}' --max-time 170 -X PUT -H "Cookie: $platform_cookie" \
        -H 'Content-Type: application/json' --data '{"enabled":false,"restart":true}' "$ui_base/platform/sip-tls" || true
}
ts_tls_listening() {
    ss -ltn 2>/dev/null | grep -qE ':5061[[:space:]]'
}
# ts_upload <nome> <file> <query>: POST /platform/firmware con il corpo grezzo; codice.
ts_upload() {
    ui_request "$1" -X POST -H "Cookie: $platform_cookie" -H 'Content-Type: application/octet-stream' \
        --data-binary "@$2" "$ui_base/platform/firmware?$3"
}

echo "-- 0. preparazione: provisioning di piattaforma, interni 198, 189 e 178, tre telefoni, firmware finti, rete fidata, SHA-256 dei file in HTTPS"
ts_time=$(date +%s)
check "stato iniziale del SIP cifrato: spento (la 16r l'ha lasciato spento), nessun riferimento" \
    test "$(api ts-tls-iniziale GET /platform/sip-tls "$platform_cookie") $(json_get /root/ui-ts-tls-iniziale.body '(d["enabled"], d["references"])')" = "200 (False, [])"
for x in 198 189 178; do
    check "POST /$tenant_slug/extensions $x -> 201" ts_ext "$x"
done
check "reload riuscito dopo gli interni, entro 30 s" wait_for 30 reload_ok_since "$ts_time"
for x in 198 189 178; do
    check "endpoint di $x caricato entro 30 s" wait_for 30 ts_endpoint_loaded "$x"
done
ui_status=$(pv_platform "$pv_platform_on")
check "provisioning di piattaforma acceso (public_url, host SIP $PBX_IP, HTTP in chiaro spento) -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api_json ts-reti PUT "/$tenant_slug/provisioning" "$acme_cookie" '{"sip_host":null,"resync_min":60,"language":"it","networks":[]}')
check "reti del provisioning di acme senza restrizioni -> 200 (stato $ui_status)" test "$ui_status" = "200"
ts_url=$(pv_url ts-url "$tenant_slug" "$acme_cookie")
ts_tok=$(pv_token_of "$ts_url")
check "URL di provisioning di acme con un token di 32 caratteri" test "${#ts_tok}" = "32"
ui_status=$(pv_phone ts-tel-1 POST "/$tenant_slug/phones" "$(pv_phone_json 80:5E:C0:AA:18:01 yealink T54W 198)")
check "POST /$tenant_slug/phones Yealink T54W 80:5E:C0:AA:18:01 -> 198: 201 (stato $ui_status: $(head -c 200 /root/ui-ts-tel-1.body))" test "$ui_status" = "201"
ui_status=$(pv_phone ts-tel-2 POST "/$tenant_slug/phones" "$(pv_phone_json 00:04:13:AA:18:02 snom D785 189)")
check "POST /$tenant_slug/phones Snom D785 00:04:13:AA:18:02 -> 189: 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(pv_phone ts-tel-3 POST "/$tenant_slug/phones" "$(pv_phone_json 64:16:7F:AA:18:03 poly VVX450 178)")
check "POST /$tenant_slug/phones Poly VVX450 64:16:7F:AA:18:03 -> 178: 201 (stato $ui_status)" test "$ui_status" = "201"
check "firmware finto da 3 MiB per il Yealink T54W (byte casuali)" \
    sh -c 'head -c 3145728 /dev/urandom >"$1/t54w.bin" && test "$(stat -c %s "$1/t54w.bin")" = 3145728' sh "$ts_tmp"
check "firmware finto da 1 MiB per lo Snom D785 (byte casuali)" \
    sh -c 'head -c 1048576 /dev/urandom >"$1/d785.bin" && test "$(stat -c %s "$1/d785.bin")" = 1048576' sh "$ts_tmp"
ts_fw_sha=$(sha256sum "$ts_tmp/t54w.bin" | cut -d' ' -f1)
ts_sn_sha=$(sha256sum "$ts_tmp/d785.bin" | cut -d' ' -f1)
ui_status=$(ts_upload ts-up-t54w "$ts_tmp/t54w.bin" "vendor=yealink&models=T54W&version=$ts_fw_version&file_name=$ts_fw_name&sha256=$ts_fw_sha")
check "POST /platform/firmware Yealink T54W $ts_fw_version (3 MiB) -> 201 (stato $ui_status: $(head -c 200 /root/ui-ts-up-t54w.body))" test "$ui_status" = "201"
ts_fw_short=$(json_get /root/ui-ts-up-t54w.body 'd["short_id"]')
ui_status=$(ts_upload ts-up-d785 "$ts_tmp/d785.bin" "vendor=snom&models=D785&version=$ts_sn_version&file_name=$ts_sn_name&sha256=$ts_sn_sha")
check "POST /platform/firmware Snom D785 $ts_sn_version (1 MiB) -> 201 (stato $ui_status: $(head -c 200 /root/ui-ts-up-d785.body))" test "$ui_status" = "201"
ts_sn_short=$(json_get /root/ui-ts-up-d785.body 'd["short_id"]')
ui_status=$(api_json ts-sc-t54w PUT "/$tenant_slug/firmware/yealink/T54W" "$acme_cookie" "{\"type\":\"version\",\"version\":\"$ts_fw_version\"}")
check "acme sceglie il firmware $ts_fw_version per il T54W -> 200 (stato $ui_status: $(head -c 200 /root/ui-ts-sc-t54w.body))" test "$ui_status" = "200"
ui_status=$(api_json ts-sc-d785 PUT "/$tenant_slug/firmware/snom/D785" "$acme_cookie" "{\"type\":\"version\",\"version\":\"$ts_sn_version\"}")
check "acme sceglie il firmware $ts_sn_version per lo Snom D785 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "POST /platform/security/networks $SIPP_PHONE_IP/32 fidata -> 201" sec_add_network "$SIPP_PHONE_IP/32" fidata
# I file di riferimento in HTTPS dal container alt: size e SHA-256 dei byte; le
# credenziali del Yealink dal corpo.
check "file Yealink di 198 in HTTPS (da alt) -> 200" ts_https y198 805ec0aa1801.cfg ""
check "file comune del T54W in HTTPS -> 200" ts_https ycomune y000000000096.cfg ""
check "file Snom di 189 in HTTPS -> 200" ts_https s189 000413aa1802.xml ""
check "master del VVX450 in HTTPS -> 200" ts_https pmaster 64167faa1803.cfg ""
check "file -yggdrasil.cfg del VVX450 in HTTPS -> 200" ts_https pyggdrasil 64167faa1803-yggdrasil.cfg ""
check "stato del firmware Snom (snomD785-firmware.htm) in HTTPS -> 200" ts_https sfw snomD785-firmware.htm ""
check "firmware T54W in HTTPS (fw-<short_id>-$ts_fw_name): lo stesso SHA-256 del file caricato" \
    test "$(ts_https tfw "fw-$ts_fw_short-$ts_fw_name" "" && ts_https_sha tfw)" = "$ts_fw_sha"
check "SHA-256 del file Yealink preso ($(ts_https_sha y198 | cut -c1-12)…, $(ts_https_size y198) byte)" test "$(ts_https_sha y198 | wc -c)" = "65"
pv_get alt ts-y198-corpo "${ts_url}805ec0aa1801.cfg" "" || true
pv_body ts-y198-corpo >/root/ts-y198.cfg
ts_cfg_user=$(sed -n 's/^account\.1\.auth_name = //p' /root/ts-y198.cfg)
ts_cfg_pass=$(sed -n 's/^account\.1\.password = //p' /root/ts-y198.cfg)
check "il file di 198 porta l'utente SIP e la password dell'interno (non stampate)" \
    test "$ts_cfg_user" = "$ts_user_198" -a "$ts_cfg_pass" = "$ts_pass_198"
ts_pjsip_sum() {
    sha256sum "$ts_pjsip" "$svc_file" | cut -d' ' -f1 | tr '\n' ' '
}
sleep 3
ts_files_before=$(ts_pjsip_sum)

echo "-- 1. spento di default: nessun socket sulla 6969, un RRQ va in timeout, controllo 17 ok"
check "GET /platform/tftp: spento, porta $ts_port, non in ascolto, nessun trasferimento" \
    test "$(ts_sv '(d["enabled"], d["port"], d["status"]["listening"], d["status"]["error"], d["status"]["transfers"])')" = "(False, $ts_port, False, None, 0)"
check "ss -lun: nessun socket sulla $ts_port" not ts_port_open "$ts_port"
check "un RRQ da $SIPP_PHONE_IP (fidata) a $PBX_IP:$ts_port va in timeout" ts_expect s1-spento '^TIMEOUT$' get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --wait 3
check "check-security: il controllo 17 è ok ($(ts_check17 s1))" test "$(ts_check17 s1 | cut -c1-4)" = "[ok]"

echo "-- 2. accensione: PUT /platform/tftp, 6969 del processo yggdrasil, CapEff zero, unità e pjsip.conf invariati"
ui_status=$(ts_put accendi '{"enabled":true}')
check "PUT /platform/tftp enabled=true -> 200 (stato $ui_status: $(head -c 200 /root/ui-ts-accendi.body))" test "$ui_status" = "200"
check "la risposta ha enabled, porta $ts_port e lo stato" \
    test "$(json_get /root/ui-ts-accendi.body '(d["enabled"], d["port"], sorted(d["status"]))')" \
    = "(True, $ts_port, ['error', 'listening', 'refused_untrusted', 'since', 'transfers'])"
check "la $ts_port UDP è in ascolto nel processo yggdrasil (PID $(svc_pid)) entro 20 s" wait_for 20 ts_on_port "$ts_port"
check "stato: in ascolto, nessun errore, since presente" \
    test "$(ts_sv '(d["status"]["listening"], d["status"]["error"], d["status"]["since"] is not None)')" = "(True, None, True)"
check "CapEff del servizio a zero (nessuna capability, nemmeno per la porta)" \
    test "$(awk '/^CapEff:/ {print $2}' "/proc/$(svc_pid)/status")" = "0000000000000000"
sleep 3
check "unità/script dell'init e pjsip.conf invariati dall'accensione" test "$(ts_pjsip_sum)" = "$ts_files_before"
check "check-security: il controllo 17 resta ok con la rete fidata ($(ts_check17 s2))" test "$(ts_check17 s2 | cut -c1-4)" = "[ok]"

echo "-- 3. file del telefono: tftp-hpa (netascii, nessuna opzione) da un IP fidato, lo stesso SHA-256 dell'HTTPS, last_fetch tftp, credenziali che registrano 198"
check "tftp-hpa: <token>/805ec0aa1801.cfg uguale al file in HTTPS ($(ts_https_size y198) byte)" \
    ts_dl hpa s3-hpa "$ts_tok/805ec0aa1801.cfg" "$(ts_https_sha y198)"
check "la dimensione è quella dell'HTTPS" test "$(ts_line s3-hpa size)" = "$(ts_https_size y198)"
ui_status=$(ts_phone y198 805ec0aa1801)
check "il telefono annota lo scaricamento: IP $SIPP_PHONE_IP, file, User-Agent vuoto, tftp (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ts-ph-y198.body '(d["last_fetch"]["ip"], d["last_fetch"]["file"], d["last_fetch"]["user_agent"], d["last_fetch"]["scheme"])')" \
    = "200 ('$SIPP_PHONE_IP', '805ec0aa1801.cfg', '', 'tftp')"
check "GET /platform/tftp: nessun trasferimento rimasto" test "$(ts_sv 'd["status"]["transfers"]')" = "0"
check "198 (credenziali dal file scaricato in TFTP) si registra da $SIPP_PHONE_IP su UDP: 200 OK" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$ts_cfg_user" -au "$ts_cfg_user" -ap "$ts_cfg_pass" \
    -key contact_port 5198 -p 5198 -m 1 "$pbx"
check "pjsip show contacts elenca $ts_user_198 (registrato con le credenziali del file TFTP)" wait_for 15 ts_has_contact "$ts_user_198"

echo "-- 4. client e opzioni: curl (blksize 1428), busybox (con e senza -b), python3 (blksize 1428 e 65464, tsize, timeout, opzione sconosciuta, modo mail), nome con «/» iniziale"
check "curl tftp:// con --tftp-blksize 1428: stessi byte" ts_dl curl s4-curl "$ts_tok/805ec0aa1801.cfg" "$(ts_https_sha y198)" --tftp-blksize 1428
check "curl senza opzioni di blksize (manda comunque tsize, blksize e timeout): stessi byte" ts_dl curl s4-curl2 "$ts_tok/805ec0aa1801.cfg" "$(ts_https_sha y198)"
check "busybox tftp -b 1428: stessi byte" ts_dl busybox s4-bb1 "$ts_tok/805ec0aa1801.cfg" "$(ts_https_sha y198)" -b 1428
check "busybox tftp senza -b (tsize, nessun blksize): stessi byte" ts_dl busybox s4-bb2 "$ts_tok/805ec0aa1801.cfg" "$(ts_https_sha y198)"
check "python3 con blksize 1428 e tsize: l'OACK ha solo blksize=1428 e tsize=$(ts_https_size y198)" \
    ts_expect s4-py1 "^OK bytes=$(ts_https_size y198) .*sha256=$(ts_https_sha y198)$" get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --blksize 1428 --tsize
check "l'OACK è «blksize=1428 tsize=$(ts_https_size y198)» e nient'altro" test "$(ts_oack s4-py1)" = "blksize=1428 tsize=$(ts_https_size y198)"
check "python3 con blksize 65464: l'OACK ha blksize=1428 (min(richiesta, 1428)) e gli stessi byte" \
    test "$(ts_expect s4-py2 "^OK bytes=$(ts_https_size y198) .*sha256=$(ts_https_sha y198)$" get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --blksize 65464 && ts_oack s4-py2)" = "blksize=1428"
check "python3 con timeout 5: l'OACK ripete timeout=5" \
    test "$(ts_expect s4-py3 '^OK ' get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --timeout 5 && ts_oack s4-py3)" = "timeout=5"
check "python3 con timeout 99 (fuori da 1-10): tolto, nessun OACK, il file arriva" \
    test "$(ts_expect s4-py4 '^OK ' get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --timeout 99 && ts_py_has s4-py4 '^NOOACK$' && echo noack)" = "noack"
check "python3 con windowsize (sconosciuta) e blksize 1428: l'OACK ha solo blksize=1428" \
    test "$(ts_expect s4-py5 '^OK ' get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --opt windowsize=4 --blksize 1428 && ts_oack s4-py5)" = "blksize=1428"
check "python3 con la sola opzione sconosciuta foo=bar: nessun OACK (DATA 1 subito), gli stessi byte" \
    test "$(ts_expect s4-py6 "^OK bytes=$(ts_https_size y198) .*sha256=$(ts_https_sha y198)$" get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --opt foo=bar && ts_py_has s4-py6 '^NOOACK$' && echo noack)" = "noack"
check "python3 con «/<token>/<file>»: gli stessi byte di «<token>/<file>»" \
    ts_expect s4-py7 "^OK bytes=$(ts_https_size y198) .*sha256=$(ts_https_sha y198)$" get "$PBX_IP" "$ts_port" "/$ts_tok/805ec0aa1801.cfg"
check "tftp-hpa con «/<token>/<file>» (il «/» iniziale arriva al server): stessi byte" \
    ts_dl hpa s4-hpa-slash "/$ts_tok/805ec0aa1801.cfg" "$(ts_https_sha y198)"
check "il modo «mail» riceve ERROR 0 (Unsupported mode)" \
    ts_expect s4-mail '^ERROR 0 Unsupported mode' get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --mode mail
check "il modo netascii di python3 è servito come octet: gli stessi byte" \
    ts_expect s4-netascii "^OK bytes=$(ts_https_size y198) .*sha256=$(ts_https_sha y198)$" get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --mode netascii

echo "-- 5. file comune e Poly: y000000000096.cfg (tftp-hpa), master del VVX450 (curl) e file -yggdrasil.cfg (busybox) uguali all'HTTPS"
check "y000000000096.cfg via TFTP = HTTPS" ts_dl hpa s5-comune "$ts_tok/y000000000096.cfg" "$(ts_https_sha ycomune)"
check "64167faa1803.cfg (master Poly) via TFTP = HTTPS" ts_dl curl s5-master "$ts_tok/64167faa1803.cfg" "$(ts_https_sha pmaster)"
check "64167faa1803-yggdrasil.cfg via TFTP = HTTPS" ts_dl busybox s5-yggdrasil "$ts_tok/64167faa1803-yggdrasil.cfg" "$(ts_https_sha pyggdrasil)"

echo "-- 6. rete non fidata: da $SIPP_ALT_IP un RRQ con il token giusto resta senza risposta, refused_untrusted cresce, nessun evento, nessun file"
ts_refused_before=$(ts_sv 'd["status"]["refused_untrusted"]')
ts_alt_events_before=$(pv_events "$SIPP_ALT_IP")
check "RRQ da $SIPP_ALT_IP: timeout, nessuna risposta" \
    test "$(ts_py alt s6-alt 20 get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --wait 3 && ts_py_has s6-alt '^TIMEOUT$' && ! ts_py_has s6-alt '^(OK|ERROR|OACK|NOOACK)' && echo muto)" = "muto"
check "refused_untrusted è cresciuto (prima $ts_refused_before)" \
    test "$(ts_sv 'd["status"]["refused_untrusted"]')" -gt "$ts_refused_before"
check "nessun evento prov_scan nuovo per $SIPP_ALT_IP" test "$(pv_events "$SIPP_ALT_IP")" = "$ts_alt_events_before"
check "nessun file scaricato da $SIPP_ALT_IP: last_fetch resta di $SIPP_PHONE_IP" \
    test "$(ts_phone y198 805ec0aa1801) $(json_get /root/ui-ts-ph-y198.body 'd["last_fetch"]["ip"]')" = "200 $SIPP_PHONE_IP"
check "da $SIPP_ALT_IP anche tftp-hpa non scarica nulla" \
    test "$(ts_from=alt ts_get hpa s6-hpa "$ts_tok/805ec0aa1801.cfg" && ts_line s6-hpa size)" = "-"

echo "-- 7. token e nomi: token sconosciuto ERROR 1 con prov_scan «ignorato perché fidato», percorsi con .., /etc/passwd, .boot, MAC sconosciuto, forma Snom con il segmento in più"
ts_scan_before=$(ts_scan "$SIPP_PHONE_IP")
check "token inventato: ERROR 1 (File not found)" ts_expect s7-token '^ERROR 1 File not found' get "$PBX_IP" "$ts_port" "$pv_fake_token/805ec0aa1801.cfg"
check "un evento prov_scan «ignorato perché fidato» in più per $SIPP_PHONE_IP entro 10 s" \
    wait_for 10 ts_scan_is "$SIPP_PHONE_IP" "$((ts_scan_before + 1))"
check "../etc/passwd: ERROR 1" ts_expect s7-dotdot '^ERROR 1 ' get "$PBX_IP" "$ts_port" "../etc/passwd"
check "/etc/passwd: ERROR 1" ts_expect s7-abs '^ERROR 1 ' get "$PBX_IP" "$ts_port" "/etc/passwd"
check "<token>/../x: ERROR 1" ts_expect s7-dotdot2 '^ERROR 1 ' get "$PBX_IP" "$ts_port" "$ts_tok/../x"
check "<token>/a/b (due livelli): ERROR 1" ts_expect s7-livelli '^ERROR 1 ' get "$PBX_IP" "$ts_port" "$ts_tok/a/805ec0aa1801.cfg"
sleep 1
ts_scan_mid=$(ts_scan "$SIPP_PHONE_IP")
check "<token>/805ec0aa1801.boot (nome noto ma non servito): ERROR 1" ts_expect s7-boot '^ERROR 1 ' get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.boot"
sleep 1
check "il .boot non produce nessun evento in più" test "$(ts_scan "$SIPP_PHONE_IP")" = "$ts_scan_mid"
check "MAC sconosciuto con il token giusto: ERROR 1" ts_expect s7-mac '^ERROR 1 ' get "$PBX_IP" "$ts_port" "$ts_tok/$ts_extra_mac.cfg"
ui_status=$(api ts-sconosciuti GET "/$tenant_slug/provisioning/unknown" "$acme_cookie")
check "il MAC 80:5e:c0:aa:18:99 è fra gli sconosciuti con IP $SIPP_PHONE_IP (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ts-sconosciuti.body "[u['ip'] for u in d if u['mac'] == '80:5e:c0:aa:18:99']")" = "200 ['$SIPP_PHONE_IP']"
check "snomD785/snomD785-firmware.htm (forma con il segmento in più) = snomD785-firmware.htm = HTTPS" \
    test "$(ts_dl busybox s7-snom-a "$ts_tok/snomD785-firmware.htm" "$(ts_https_sha sfw)" && ts_dl hpa s7-snom-b "$ts_tok/snomD785/snomD785-firmware.htm" "$(ts_https_sha sfw)" && echo uguali)" = "uguali"
check "snomD785/snomD999-firmware.htm (tipi diversi): ERROR 1" \
    ts_expect s7-snom-c '^ERROR 1 ' get "$PBX_IP" "$ts_port" "$ts_tok/snomD785/snomD999-firmware.htm"

echo "-- 9. sola lettura: WRQ riceve ERROR 2 e nessun file si crea; un pacchetto da un TID sbagliato riceve ERROR 5 e il trasferimento finisce bene"
check "WRQ di <token>/wrq16s.cfg: ERROR 2 (Access violation)" ts_expect s9-wrq '^ERROR 2 Access violation' wrq "$PBX_IP" "$ts_port" "$ts_tok/wrq16s.cfg"
check "nessun file wrq16s* sul sistema" \
    test "$(find /var /etc /tmp /root /srv /opt /home /run -name 'wrq16s*' 2>/dev/null | wc -l)" = "0"
check "pacchetto da un TID sbagliato in mezzo al trasferimento: ERROR 5 al mittente, il file arriva intero" \
    ts_expect s9-stray "^OK bytes=$(ts_https_size y198) .*sha256=$(ts_https_sha y198)$" stray "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg"
check "la risposta al pacchetto estraneo era ERROR 5" ts_py_has s9-stray '^STRAY error=5$'

echo "-- 10. firmware: 3 MiB via TFTP con blksize 512 (tftp-hpa) e 1428 (curl), SHA-256 uguale; 17 scaricamenti insieme: almeno uno riceve ERROR 0"
ts_fw_file="$ts_tok/fw-$ts_fw_short-$ts_fw_name"
check "tftp-hpa (modo binario, blksize 512, nessuna opzione): firmware di 3145728 byte, SHA-256 uguale" \
    test "$(ts_dl hpa s10-hpa "$ts_fw_file" "$ts_fw_sha" -m binary && ts_line s10-hpa size)" = "3145728"
check "curl --tftp-blksize 1428: SHA-256 uguale" ts_dl curl s10-curl "$ts_fw_file" "$ts_fw_sha" --tftp-blksize 1428
check "python3 con blksize 1428: SHA-256 uguale" \
    ts_expect s10-py "^OK bytes=3145728 .*sha256=$ts_fw_sha$" get "$PBX_IP" "$ts_port" "$ts_fw_file" --blksize 1428
check "il firmware Snom (1 MiB) via TFTP (busybox -b 1428): SHA-256 uguale" \
    ts_dl busybox s10-snom "$ts_tok/fw-$ts_sn_short-$ts_sn_name" "$ts_sn_sha" -b 1428
cat >"$ts_tmp/concorrenti.py" <<'PYEOF'
# 17 scaricamenti insieme dal sistema in prova (sorgenti 127.0.0.1-5: il tetto
# è di 4 trasferimenti per IP). Ognuno tiene il blocco 1 senza ACK per <attesa>
# secondi (timeout negoziato di 8 s: il server non ritrasmette), così i permessi
# dei firmware restano occupati. Stampa «ok=N busy=N altri=N sha_ok=N».
import hashlib, socket, struct, sys, threading, time

name, expected, count, hold = sys.argv[1], sys.argv[2], int(sys.argv[3]), float(sys.argv[4])
results = []
lock = threading.Lock()


def one(i):
    out = ("altri", "")
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        s.bind(("127.0.0.%d" % (1 + i % 5), 0))
        s.settimeout(30)
        s.sendto(struct.pack("!H", 1) + name.encode() + b"\0octet\0blksize\x001428\0timeout\x008\0", ("127.0.0.1", 6969))
        server, want, block, digest = None, 1, 512, hashlib.sha256()
        while True:
            data, addr = s.recvfrom(70000)
            if server is None:
                server = addr
            elif addr != server:
                continue
            op = struct.unpack("!H", data[:2])[0]
            if op == 5:
                out = ("busy" if struct.unpack("!H", data[2:4])[0] == 0 else "altri", "")
                break
            if op == 6:
                block = 1428
                s.sendto(struct.pack("!HH", 4, 0), server)
                continue
            if op != 3 or struct.unpack("!H", data[2:4])[0] != want & 0xFFFF:
                continue
            if want == 1:
                time.sleep(hold)
            digest.update(data[4:])
            s.sendto(struct.pack("!HH", 4, want & 0xFFFF), server)
            want += 1
            if len(data) - 4 < block:
                out = ("ok", digest.hexdigest())
                break
    except Exception as error:
        out = ("altri", repr(error))
    with lock:
        results.append(out)


threads = [threading.Thread(target=one, args=(i,)) for i in range(count)]
for t in threads:
    t.start()
for t in threads:
    t.join()
print("ok=%d busy=%d altri=%d sha_ok=%d" % (
    sum(r[0] == "ok" for r in results), sum(r[0] == "busy" for r in results),
    sum(r[0] == "altri" for r in results), sum(r[0] == "ok" and r[1] == expected for r in results)))
PYEOF
python3 -I "$ts_tmp/concorrenti.py" "$ts_fw_file" "$ts_fw_sha" 17 4 >"$ts_tmp/concorrenti.out" 2>&1 || true
sed 's/^/   | /' "$ts_tmp/concorrenti.out"
check "17 scaricamenti insieme (semaforo dei firmware da 16 condiviso): almeno uno riceve ERROR 0, nessun altro esito, i completati hanno lo SHA-256 giusto" \
    test "$(sed -n 's/^ok=\([0-9]*\) busy=\([0-9]*\) altri=\([0-9]*\) sha_ok=\([0-9]*\)$/\1 \2 \3 \4/p' "$ts_tmp/concorrenti.out" | awk '{ print ($2 >= 1 && $3 == 0 && $1 + $2 == 17 && $4 == $1) ? "si" : "no" }')" = "si"
check "nessun trasferimento rimasto entro 20 s" wait_for 20 ts_transfers_zero

echo "-- 11. reti del tenant: networks senza la rete del container dei telefoni -> ERROR 1 e last_refused; ripristinate, servito"
ts_scan_before=$(ts_scan "$SIPP_PHONE_IP")
ui_status=$(api_json ts-reti-fuori PUT "/$tenant_slug/provisioning" "$acme_cookie" \
    "{\"sip_host\":null,\"resync_min\":60,\"language\":\"it\",\"networks\":[\"$SIPP_ALT_IP/32\"]}")
check "PUT /$tenant_slug/provisioning networks [$SIPP_ALT_IP/32] -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "da $SIPP_PHONE_IP il file di 198: ERROR 1" ts_expect s11-fuori '^ERROR 1 ' get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg"
check "il telefono registra lo scaricamento rifiutato da $SIPP_PHONE_IP (last_refused)" \
    test "$(ts_phone y198-rifiuto 805ec0aa1801) $(json_get /root/ui-ts-ph-y198-rifiuto.body 'd["last_refused"]["ip"]')" = "200 $SIPP_PHONE_IP"
sleep 1
check "nessun evento prov_scan in più per $SIPP_PHONE_IP" test "$(ts_scan "$SIPP_PHONE_IP")" = "$ts_scan_before"
ui_status=$(api_json ts-reti-dentro PUT "/$tenant_slug/provisioning" "$acme_cookie" '{"sip_host":null,"resync_min":60,"language":"it","networks":[]}')
check "reti del tenant di nuovo vuote -> 200 (stato $ui_status)" test "$ui_status" = "200"
ts_served_again() {
    ts_dl hpa s11-dentro "$ts_tok/805ec0aa1801.cfg" "$(ts_https_sha y198)"
}
check "ripristinate, il file di 198 è servito di nuovo entro 10 s" wait_for 10 ts_served_again

echo "-- 12. porta e reindirizzamento: 6970 apre e 6969 chiude; 69 e 5060 -> 422; ritorno a 6969; tabella inet ygg_tftp con udp dport 69 redirect to :6969"
ui_status=$(ts_put porta '{"enabled":true,"port":6970}')
check "PUT /platform/tftp port 6970 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "6970 in ascolto nel processo yggdrasil entro 20 s" wait_for 20 ts_on_port 6970
check "6969 chiusa" wait_for 10 not ts_port_open "$ts_port"
check "il file scaricato dalla 6970: SHA-256 uguale" \
    ts_expect s12-6970 "^OK bytes=$(ts_https_size y198) .*sha256=$(ts_https_sha y198)$" get "$PBX_IP" 6970 "$ts_tok/805ec0aa1801.cfg"
check "un RRQ alla 6969 chiusa va in timeout" ts_expect s12-6969 '^TIMEOUT$' get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --wait 3
for bad in 69 5060 5061 1023; do
    ui_status=$(ts_put porta-$bad "{\"enabled\":true,\"port\":$bad}")
    check "PUT port $bad -> 422 (stato $ui_status)" test "$ui_status" = "422"
done
check "la porta resta 6970 dopo i rifiuti" test "$(ts_sv 'd["port"]')" = "6970"
ui_status=$(ts_put porta-ritorno "{\"enabled\":true,\"port\":$ts_port}")
check "PUT port $ts_port -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "6969 in ascolto entro 20 s" wait_for 20 ts_on_port "$ts_port"
check "6970 chiusa" wait_for 10 not ts_port_open 6970
check "tabella nftables inet ygg_tftp (prerouting nat dstnat, udp dport 69 redirect to :6969) creata" \
    sh -c 'nft add table inet ygg_tftp && nft add chain inet ygg_tftp prerouting "{ type nat hook prerouting priority dstnat; }" && nft add rule inet ygg_tftp prerouting udp dport 69 redirect to :6969'
check "nft list table: la regola udp dport 69 redirect to :6969" \
    test "$(nft list table inet ygg_tftp | grep -c 'udp dport 69 redirect to :6969')" = "1"
check "tftp-hpa sulla porta 69: stesso file" test "$(ts_dport=69 ts_dl hpa s12-69-hpa "$ts_tok/805ec0aa1801.cfg" "$(ts_https_sha y198)" && echo uguale)" = "uguale"
check "busybox sulla porta 69: stesso file" test "$(ts_dport=69 ts_dl busybox s12-69-bb "$ts_tok/805ec0aa1801.cfg" "$(ts_https_sha y198)" && echo uguale)" = "uguale"
check "tabella inet ygg_tftp tolta" nft delete table inet ygg_tftp
check "nessuna tabella ygg_tftp rimasta" test "$(nft list tables | grep -c ygg_tftp || true)" = "0"
check "senza la regola la 69 non risponde (timeout)" ts_expect s12-69-spento '^TIMEOUT$' get "$PBX_IP" 69 "$ts_tok/805ec0aa1801.cfg" --wait 3

echo "-- 15. check-security: controllo 17 ok; con la 6970 occupata e il TFTP spostato lì errore (dalla REST, che vede il listener); ripristinato ok"
check "REST /platform/security/check: controllo 17 ok" test "$(ts_rest17)" = "ok"
python3 -c 'import socket, time; s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind(("0.0.0.0", 6970)); time.sleep(90)' &
ts_blocker_pid=$!
check "un processo di prova occupa la 6970 UDP" wait_for 10 ts_port_open 6970
ui_status=$(ts_put occupata '{"enabled":true,"port":6970}')
check "PUT port 6970 occupata -> 200 (il servizio non si ferma, stato $ui_status)" test "$ui_status" = "200"
check "lo stato ha l'errore del bind e non ascolta, entro 20 s" \
    wait_for 20 ts_bind_error
check "REST /platform/security/check: controllo 17 errore entro 20 s" wait_for 20 ts_rest17_is errore
ui_status=$(ts_put ripristino "{\"enabled\":true,\"port\":$ts_port}")
check "PUT port $ts_port -> 200 (stato $ui_status)" test "$ui_status" = "200"
kill "$ts_blocker_pid" 2>/dev/null || true
wait "$ts_blocker_pid" 2>/dev/null || true
check "6969 in ascolto di nuovo entro 20 s" wait_for 20 ts_on_port "$ts_port"
check "REST /platform/security/check: controllo 17 torna ok entro 20 s" wait_for 20 ts_rest17_is ok
check "CLI check-security: controllo 17 ok ($(ts_check17 s15))" test "$(ts_check17 s15 | cut -c1-4)" = "[ok]"

echo "-- 13. permessi: un utente del tenant su /platform/tftp 401 o 403; Phones: Lettura vede tftp_url e la guida con il token mascherato, Scrittura in chiaro"
ui_status=$(api ts-perm-get GET /platform/tftp "$acme_cookie")
check "GET /platform/tftp con la sessione dell'amministratore di acme -> 401 o 403 (stato $ui_status)" test "$ui_status" = "401" -o "$ui_status" = "403"
ui_status=$(api ts-perm-put PUT /platform/tftp "$acme_cookie" '{"enabled":false}')
check "PUT /platform/tftp con la sessione dell'amministratore di acme -> 401 o 403 (stato $ui_status)" test "$ui_status" = "401" -o "$ui_status" = "403"
ui_status=$(api ts-perm-lettore GET /platform/tftp "$pv_reader_cookie")
check "GET /platform/tftp con Phones: Lettura (utente del tenant) -> 401 o 403 (stato $ui_status)" test "$ui_status" = "401" -o "$ui_status" = "403"
check "il TFTP è ancora acceso dopo i tentativi" test "$(ts_sv 'd["enabled"]')" = "True"
ui_status=$(api ts-prov-scrittura GET "/$tenant_slug/provisioning" "$acme_cookie")
check "GET /$tenant_slug/provisioning con Phones: Scrittura: tftp_url in chiaro e guida con il token (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ts-prov-scrittura.body "(d['tftp_url'] == 'tftp://$PBX_IP:$ts_port/$ts_tok/', len(d['dhcp']) > 0, any('tftp://$PBX_IP:$ts_port/$ts_tok/' in h['value'] for h in d['dhcp']), any('$ts_tok' in h['value'] for h in d['dhcp']))")" \
    = "200 (True, True, True, True)"
ui_status=$(api ts-prov-lettura GET "/$tenant_slug/provisioning" "$pv_reader_cookie")
check "GET /$tenant_slug/provisioning con Phones: Lettura: tftp_url con il token mascherato (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ts-prov-lettura.body "d['tftp_url'] == 'tftp://$PBX_IP:$ts_port/********/'")" = "200 True"
check "la risposta in lettura (tftp_url e guida) non contiene il token" not grep -qF -- "$ts_tok" /root/ui-ts-prov-lettura.body
check "la guida in lettura ha le righe del TFTP con il token mascherato" \
    test "$(json_get /root/ui-ts-prov-lettura.body "any('tftp://$PBX_IP:$ts_port/********/' in h['value'] for h in d['dhcp'])")" = "True"

echo "-- 14. pannello e TUI: scheda «TFTP» della pagina di piattaforma, Card «Rete locale» con la guida DHCP, tui --raw con tftp_get"
ui_status=$(ui_request ts-pagina-tftp -H "Cookie: $platform_cookie" "$ui_base/platform/admin/provisioning?scheda=tftp")
check "GET /platform/admin/provisioning?scheda=tftp -> 200 con «TFTP integrato», «In ascolto» e la guida della 69 (stato $ui_status)" \
    test "$ui_status $(body_has ts-pagina-tftp 'TFTP integrato' 'In ascolto' 'Reindirizzare la porta 69' 'nft add table inet ygg_tftp' 'udp dport 69 redirect to :6969' && echo testi)" = "200 testi"
ui_status=$(ui_request ts-pagina-rete -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/phones?scheda=impostazioni")
check "GET /$tenant_slug/admin/phones?scheda=impostazioni -> 200 con la Card «Rete locale», «Guida DHCP» e l'URL TFTP (stato $ui_status)" \
    test "$ui_status $(body_has ts-pagina-rete 'Rete locale' 'Guida DHCP' "tftp://$PBX_IP:$ts_port/" && echo testi)" = "200 testi"
check "nessuna password SIP di 198, 189 e 178 nelle due pagine" \
    test "$(cat /root/ui-ts-pagina-tftp.body /root/ui-ts-pagina-rete.body | grep -cF -e "$ts_pass_198" -e "$ts_pass_189" -e "$ts_pass_178" || true)" = "0"
check "il token non compare nella pagina di piattaforma" not grep -qF -- "$ts_tok" /root/ui-ts-pagina-tftp.body
tui_input ts-tui "$platform_login" '{"Call":{"id":1,"op":{"op":"tftp_get"}}}'
check "tui --raw con tftp_get: codice 0" test "$(tui_raw ts-tui "$tui_bin" tui --raw)" = "0"
check "tftp_get: acceso, porta $ts_port, in ascolto, since_unix presente, nessun errore" \
    test "$(tui_reply ts-tui 1 '(r["Ok"]["enabled"], r["Ok"]["port"], r["Ok"]["status"]["listening"], isinstance(r["Ok"]["status"]["since_unix"], int), r["Ok"]["status"]["error"])')" \
    = "(True, $ts_port, True, True, None)"
tui_input ts-tui-tenant "$ca_tenant_login" '{"Call":{"id":1,"op":{"op":"tftp_get"}}}'
ts_tui_tenant_status=$(tui_raw ts-tui-tenant "$tui_bin" tui --raw)
check "tftp_get con la sessione di un utente del tenant: negata, nessun Ok (uscita $ts_tui_tenant_status)" \
    test "$(tui_reply ts-tui-tenant 1 '"Ok" in r')" = "False"

echo "-- 8. configurazione cifrata: con il TLS di piattaforma il file di 189 «obbligatoria» via TFTP riceve ERROR 2; 198 «preferita» idem; tornata «nessuna» è servita (e il controllo 17 avvisa per il telefono cifrato)"
ts_tls_time=$(date +%s)
ui_status=$(api_json ts-tls-on PUT /platform/sip-tls "$platform_cookie" '{"enabled":true}')
check "PUT /platform/sip-tls enabled=true -> 200 (stato $ui_status: $(head -c 200 /root/ui-ts-tls-on.body))" test "$ui_status" = "200"
check "5061 in ascolto entro 20 s" wait_for 20 ts_tls_listening
check "reload riuscito dopo l'accensione del TLS, entro 30 s" wait_for 30 reload_ok_since "$ts_tls_time"
ui_status=$(ts_encryption 189 obbligatoria)
check "PUT 189 encryption=obbligatoria -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "il file Snom di 189 via TFTP: ERROR 2 (Access violation)" ts_expect s8-snom '^ERROR 2 Access violation' get "$PBX_IP" "$ts_port" "$ts_tok/000413aa1802.xml"
ui_status=$(ts_phone s189 000413aa1802)
check "dettaglio del telefono di 189: last_refused secure_config_over_tftp da $SIPP_PHONE_IP e avviso cifrato_rifiutato_in_chiaro (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ts-ph-s189.body '(d["last_refused"]["reason"], d["last_refused"]["ip"], "cifrato_rifiutato_in_chiaro" in d["warnings"])')" \
    = "200 ('secure_config_over_tftp', '$SIPP_PHONE_IP', True)"
check "il rifiuto è nel log del servizio con tenant e telefono, senza token" \
    wait_for 10 grep -q 'TFTP: configurazione cifrata del telefono' /var/log/yggdrasil/yggdrasil.log
check "CLI check-security: il controllo 17 è un avviso per i telefoni cifrati ($(ts_check17 s8))" \
    test "$(grep -cE '^\[avviso\] 17\. ' /root/ts-cs-s8.out || true)" = "1"
ui_status=$(ts_encryption 198 preferita)
check "PUT 198 encryption=preferita -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "il file Yealink di 198 «preferita» via TFTP: ERROR 2" wait_for 10 ts_expect s8-pref '^ERROR 2 Access violation' get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg"
check "il file comune del T54W (senza password) via TFTP è servito comunque" ts_dl hpa s8-comune "$ts_tok/y000000000096.cfg" "$(ts_https_sha ycomune)"
ui_status=$(ts_encryption 198 nessuna)
check "PUT 198 encryption=nessuna -> 200 (stato $ui_status)" test "$ui_status" = "200"
ts_served_nessuna() {
    ts_dl hpa s8-nessuna "$ts_tok/805ec0aa1801.cfg" "$(ts_https_sha y198)"
}
check "tornata «nessuna», il file di 198 è servito di nuovo entro 10 s (stesso SHA-256 della preparazione)" wait_for 10 ts_served_nessuna
ui_status=$(ts_encryption 189 nessuna)
check "PUT 189 encryption=nessuna -> 200 (stato $ui_status)" test "$ui_status" = "200"
ts_served_snom() {
    ts_dl hpa s8-snom-di-nuovo "$ts_tok/000413aa1802.xml" "$(ts_https_sha s189)"
}
check "anche il file Snom di 189 è servito di nuovo, uguale a quello della preparazione" wait_for 10 ts_served_snom
check "CLI check-security: il controllo 17 torna ok ($(ts_check17 s8b))" test "$(ts_check17 s8b | cut -c1-4)" = "[ok]"
ts_ast_pid=$(asterisk_pid)
ui_status=$(ts_tls_off)
check "PUT /platform/sip-tls enabled=false restart=true -> 200 (stato $ui_status: $(head -c 200 /root/ui-ts-tls-spegni.body))" test "$ui_status" = "200"
check "Asterisk è stato riavviato: nuovo PID diverso da $ts_ast_pid entro 120 s" wait_for 120 new_asterisk_running "$ts_ast_pid"
check "ARI risponde 200 entro 60 s" wait_for 60 ari_info_is_200
check "5061 chiusa" not ts_tls_listening
for x in 198 189 178; do
    check "endpoint di $x caricato dopo il riavvio entro 60 s" wait_for 60 ts_endpoint_loaded "$x"
done

echo "-- 16. backup: un backup manuale contiene platform_config con il documento tftp e nessuna collezione nuova"
ui_status=$(bk_send ts-esegui POST /platform/backup/esegui)
check "POST /platform/backup/esegui -> 202 (stato $ui_status)" test "$ui_status" = "202"
ts_backup=$(json_get /root/ui-bk-ts-esegui.body 'd["nome"]')
check "il backup $ts_backup finisce entro 60 s ed è leggibile" \
    wait_for 60 bk_state_is "[(f['leggibile']) for f in d['file'] if f['nome'] == '$ts_backup'] + [(d['ultimo_esito'] or {}).get('riuscito')]" "[True, True]"
ts_age=$(bk_age_dir || true)
check "age disponibile per leggere il backup (${ts_age:-manca})" test -n "$ts_age"
grep '^AGE-SECRET-KEY-PQ-1' "$bk_keys" | head -n 1 >"$ts_tmp/identita.txt"
chmod 0600 "$ts_tmp/identita.txt"
check "decifratura del backup con l'identità della macchina" \
    "$ts_age/age" -d -i "$ts_tmp/identita.txt" -o "$ts_tmp/backup.tar.gz" "$bk_dir/$ts_backup"
rm -f "$ts_tmp/identita.txt"
tar -tzf "$ts_tmp/backup.tar.gz" >"$ts_tmp/backup.list" 2>/dev/null || true
check "il backup contiene mongo/yggdrasil_control/platform_config.bson" \
    test "$(grep -cxF mongo/yggdrasil_control/platform_config.bson "$ts_tmp/backup.list")" = "1"
check "platform_config.bson contiene il documento tftp (campo enabled e port)" \
    test "$(tar -xzOf "$ts_tmp/backup.tar.gz" mongo/yggdrasil_control/platform_config.bson | grep -acF tftp | sed 's/^[1-9][0-9]*$/si/')" = "si"
check "nessuna collezione nuova: nessun file del backup ha «tftp» nel nome" test "$(grep -ci tftp "$ts_tmp/backup.list" || true)" = "0"
check "il token e le password SIP non sono in chiaro nel file cifrato del backup (come in 16n e 16r)" \
    test "$(grep -acF -e "$ts_tok" -e "$ts_pass_198" -e "$ts_pass_189" -e "$ts_pass_178" "$bk_dir/$ts_backup" || true)" = "0"
rm -f "$ts_tmp/backup.tar.gz"

echo "-- 17. spegnimento, segreti e audit: spento il TFTP il socket si chiude; token e password assenti da log, eventi e audit; le azioni tftp.settings.set ci sono"
ui_status=$(ts_put spegni '{"enabled":false}')
check "PUT /platform/tftp enabled=false -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "il socket $ts_port si chiude entro 20 s" wait_for 20 not ts_port_open "$ts_port"
check "stato: spento, la porta resta $ts_port, non in ascolto" \
    test "$(ts_sv '(d["enabled"], d["port"], d["status"]["listening"])')" = "(False, $ts_port, False)"
check "un RRQ da $SIPP_PHONE_IP dopo lo spegnimento va in timeout" ts_expect s17-spento '^TIMEOUT$' get "$PBX_IP" "$ts_port" "$ts_tok/805ec0aa1801.cfg" --wait 3
check "check-security: il controllo 17 è ok ($(ts_check17 s17))" test "$(ts_check17 s17 | cut -c1-4)" = "[ok]"
check "audit_log di acme e platform_audit letti da MongoDB" mongo_rec prov-registri
for subject in "acceso, porta $ts_port" "acceso, porta 6970" "spento"; do
    check "platform_audit: tftp.settings.set con il soggetto «$subject»" \
        grep -q "^piattaforma .*\"action\":\"tftp.settings.set\".*\"subject\":\"$subject\"" "$rec_relay_file"
done
ts_secret_labels=("token di acme" "password di 198" "password di 189" "password di 178")
ts_secret_values=("$ts_tok" "$ts_pass_198" "$ts_pass_189" "$ts_pass_178")
check "eventi di sicurezza letti" test "$(sec_get ts-eventi /platform/security/events)" = "200"
for i in "${!ts_secret_values[@]}"; do
    check "${ts_secret_labels[$i]}: assente da audit_log e platform_audit" not grep -qF -- "${ts_secret_values[$i]}" "$rec_relay_file"
    check "${ts_secret_labels[$i]}: assente dal log del servizio" absent_from_logs "${ts_secret_values[$i]}"
    check "${ts_secret_labels[$i]}: assente da asterisk.log" not grep -qF -- "${ts_secret_values[$i]}" /var/log/yggdrasil/asterisk.log
    check "${ts_secret_labels[$i]}: assente dagli eventi di sicurezza" not grep -qF -- "${ts_secret_values[$i]}" /root/ui-sec-ts-eventi.body
done
echo "-- pulizia della 16s: telefoni, interni, firmware, scelte, rete fidata, file di prova"
for mac in 805ec0aa1801 000413aa1802 64167faa1803; do
    ui_status=$(api ts-x DELETE "/$tenant_slug/phones/$mac" "$acme_cookie")
    check "DELETE /$tenant_slug/phones/$mac (stato $ui_status)" test "$ui_status" = "204"
done
ts_time=$(date +%s)
for x in 198 189 178; do
    ui_status=$(api ts-x DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$ts_time"
for vm in yealink/T54W snom/D785; do
    ui_status=$(api_json ts-x PUT "/$tenant_slug/firmware/$vm" "$acme_cookie" '{"type":"platform"}')
    check "scelta di $vm tolta (platform) -> 200 (stato $ui_status)" test "$ui_status" = "200"
done
for short in "$ts_fw_short" "$ts_sn_short"; do
    ui_status=$(api ts-x DELETE "/platform/firmware/$short" "$platform_cookie")
    check "DELETE del firmware $short -> 204 (stato $ui_status)" test "$ui_status" = "204"
done
check "DELETE della rete fidata $SIPP_PHONE_IP/32 -> 204" sec_remove_network "$SIPP_PHONE_IP/32"
check "nessun firmware di prova rimasto in /var/lib/yggdrasil/firmware" \
    test "$(find /var/lib/yggdrasil/firmware -mindepth 1 -name "$ts_fw_sha.bin" -o -mindepth 1 -name "$ts_sn_sha.bin" | wc -l)" = "0"
rm -rf "$ts_tmp"
rm -f /root/tftp-* /root/tc-* /root/ui-ts-* /root/ui-sec-ts-* /root/ui-bk-ts-* /root/prov-ts-* /root/tui-ts-* /root/ts-cs-* /root/ts-y198.cfg

else
    skip_section 16s
fi
if want 16p; then
echo "== 16p (seguito). pulizia e segreti della 16p, dopo la 16q che ne usa i telefoni"
echo "-- pulizia della 16p: modello dei tasti, telefoni, interni, lotto"
ui_status=$(api kp-modello-del DELETE "/$tenant_slug/phone-templates/yealink/T54W" "$acme_cookie")
check "DELETE /$tenant_slug/phone-templates/yealink/T54W -> 204 (stato $ui_status)" test "$ui_status" = "204"
check "senza modello il file di 190 non ha più linekey" \
    test "$(kp_file kp-t54w-fine 805ec0aa1609.cfg "$kp_ua_t54w") $(grep -c '^linekey' /root/prov-kp-t54w-fine.out || true)" = "200 0"
for mac in 000b82aa1611 0c383eaa1612 64167faa1613 482567aa1614 805ec0aa1615 7c2f80aa1616; do
    ui_status=$(api kp-x DELETE "/$tenant_slug/phones/$mac" "$acme_cookie")
    check "DELETE /$tenant_slug/phones/$mac (stato $ui_status)" test "$ui_status" = "204"
done
kp_time=$(date +%s)
for x in 192 193 194 195 196; do
    ui_status=$(api kp-x DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
ui_status=$(api kp-x DELETE "/$tenant_slug/parking-lots/p16p" "$acme_cookie")
check "DELETE /$tenant_slug/parking-lots/p16p (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$kp_time"

echo "-- 18. segreti e audit: password di 192-196 assenti da log e audit; phone.keys, phone_template.set e phone_template.delete presenti"
check "audit_log di acme e platform_audit letti da MongoDB" mongo_rec prov-registri
for action in phone.keys phone_template.set phone_template.delete; do
    check "audit_log di acme: $action" grep -q "^acme .*\"action\":\"$action\"" "$rec_relay_file"
done
for x in 192 193 194 195 196; do
    kp_secret_var="kp_pass_$x"
    check "password di $x: assente da audit_log e platform_audit" not grep -qF -- "${!kp_secret_var}" "$rec_relay_file"
    check "password di $x: assente dal log del servizio" absent_from_logs "${!kp_secret_var}"
    check "password di $x: assente da asterisk.log" not grep -qF -- "${!kp_secret_var}" /var/log/yggdrasil/asterisk.log
done

else
    skip_section "16p (seguito)"
fi
if want 16o; then
echo "== 16o (fine). ritorno della configurazione"
echo "-- pulizia: telefoni, interni, provisioning di piattaforma, config.toml di nuovo direct_http su 127.0.0.1"
for mac in 805ec0aa1609 000413aa1602; do
    ui_status=$(api pv-x DELETE "/$tenant_slug/phones/$mac" "$acme_cookie")
    check "DELETE /$tenant_slug/phones/$mac (stato $ui_status)" test "$ui_status" = "204"
done
ui_status=$(api pv-x DELETE /beta/phones/805ec0aa1603 "$beta_cookie")
check "DELETE /beta/phones/805ec0aa1603 (stato $ui_status)" test "$ui_status" = "204"
pv_time=$(date +%s)
for x in 190 191; do
    ui_status=$(api pv-x DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
ui_status=$(api pv-x DELETE /beta/extensions/290 "$beta_cookie")
check "DELETE interno 290 di beta (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$pv_time"
ui_status=$(pv_platform '{"public_url":null,"sip_host":null,"allow_plain_http":false}')
check "provisioning di piattaforma di nuovo spento (stato $ui_status)" test "$ui_status" = "200"
cat /root/config.toml.16o >"$config_file"
check "config.toml di nuovo identico (direct_http su 127.0.0.1), root:yggdrasil 640" \
    test "$(cmp -s "$config_file" /root/config.toml.16o && echo identico) $(stat -c '%U:%G %a' "$config_file")" = "identico root:yggdrasil 640"
rm -f /root/config.toml.16o
restore_on_exit=""
ui_base="$pv_ui_base_saved"
health_url="$pv_health_saved"
pv_restart direct_http
check "l'HTTPS non ascolta più su $PBX_IP:8443" test "$(http_status "$pv_https/healthz")" = "000"
rm -rf "$pv_dir"
rm -f "$tls_dir"/prov16o.* /root/prov-*
# Il servizio è stato riavviato: le sezioni successive confrontano con
# questi PID.
main_pid=$(svc_pid)
pid_before=$(asterisk_pid)

else
    skip_section "16o (fine)"
fi
if want 16t; then
echo "== 16t. rubrica condivisa: seed e permessi, CRUD, ricerca, CSV (anteprima, aggiungi, esportazione e ritorno, sostituisci, limiti), nome del chiamante in entrata (forma nazionale e internazionale, regola d'orario, opzioni, sconosciuto, duplicati, caratteri, guasto), listener, configurazione invariata, registro, Paese, isolamento, pannello e TUI, backup, riservatezza"
# Spec del pezzo 6 della Fase 3 (rubrica condivisa), §19 (sezione scritta dal
# Task 8 del piano): gira dopo la «16o (fine)» e prima dei controlli finali,
# indipendente da TLS e provisioning; chiede solo la 16c (tenant acme e beta,
# trunk prov approvato, telefoni SIPp, sessioni). Gli aiuti delle altre
# sezioni che usa (ca_phone e ca_did della 16i, cdr_fetch della 16f, rec_login
# della 16l, bk_* della 16n, ca_tenant_login della 16k) sono funzioni e
# assegnazioni letterali: le definisce anche skip_section.
#
# Interni nuovi 176 (porta 5176) e 177 (porta 5177) con le rotte in entrata
# ct16t (DID 0612000176 -> 176) e ct16t2 (DID 0612000177 -> 177) e la rotta in
# uscita ct16tu (_3331234567, prepend 39, trunk prov). Numeri, DID, porte e nomi
# verificati liberi nell'intero script: 178 e il prefisso aa:18 sono della 16s,
# 188 della 16r, 199 della 16p, e nessun'altra sezione usa 176, 177, i DID
# 0612000176 e 0612000177, le porte 5176 e 5177, le rotte ct16t, ct16t2 e
# ct16tu né le porte 18176, 18177 e 18199 di questa sezione. Il «provider» è il
# container SIPp prov (sipp/contacts16t/call-from.xml: numero e nome del
# From a scelta); il telefono è un UAS SIPp (uas.xml) che registra
# l'INVITE ricevuto (run.sh invite-from e invite-time).
#
# Dalla Fase 4 (pezzo 2) la rubrica si prova sull'API v1 con la sessione
# (/api/v1/contacts: limit e cursor, PATCH, bulk-delete, errori nel corpo
# unico, import_rejected con error.rows); il ritorno del caso 6 resta sulle
# rotte interne del pannello (/$tenant_slug/contacts/export e
# /$tenant_slug/contacts/import) e il file si confronta con l'export della v1.
#
# Scostamenti dalla spec (§19), scritti anche nel report del Task 8:
# - ordine: 1, 2, 1 (permessi, serve un contatto con email e note), 3 con i
#   contatti di prova, 4-8 (CSV), 9-15, 16, 18, 19, 20, 21, 22 e per ultimi la
#   configurazione invariata (17) e la riservatezza (23);
# - caso 9: la regola d'orario porta il DID a 177; il listener vero non mostra
#   la richiesta, quindi per un solo giro di chiamata YGG_LOOKUP punta a un
#   piccolo inoltratore python3 (sul 127.0.0.1 del container, porta 18176) che
#   registra percorso e numero di intestazioni X-Ygg-Key e inoltra al listener
#   vero con la chiave ricevuta; la riscrittura ogni 30 s del servizio può
#   rimettere l'indirizzo vero a metà prova: la chiamata si ripete (al massimo
#   3 volte) finché l'inoltratore non vede la richiesta. I contatori di
#   «Impostazioni» (hits) devono salire di uno;
# - caso 11: la risposta 404 con corpo viene da un ascoltatore di prova
#   (stesso script, modo «wrong», porta 18177) su cui punta YGG_LOOKUP;
# - caso 20: beta non ha trunk (16c punto 9): niente chiamata SIP verso un DID
#   di beta; l'isolamento si prova con i contatti di beta e acme (stessi numeri,
#   nomi diversi), con `lookup` dei due tenant e con richieste dirette al
#   listener (chiave vera letta da Asterisk via ARI) per /cnam/acme, /cnam/beta
#   e uno slug sconosciuto;
# - caso 15: la porta chiusa è la 18199 e la riscrittura del servizio si aspetta
#   fino a 40 s;
# - caso 14: il comando di prova del contatto ostile scrive in
#   /var/lib/yggdrasil/ct16t-pwn (il servizio ha PrivateTmp, /tmp del test non
#   sarebbe quello di Asterisk).
ct_tmp=/var/tmp/ct16t
ct_did1=0612000176
ct_did2=0612000177
ct_port1=5176
ct_port2=5177
ct_proxy_port=18176
ct_wrong_port=18177
ct_dead_port=18199
ct_num_rossi=021234567
ct_provider_name="Centralino ACME"
ct_pwn=/var/lib/yggdrasil/ct16t-pwn
ct_import_dir=/srv/yggdrasil-import/$tenant_slug
rm -rf "$ct_tmp"
mkdir -p "$ct_tmp"
rm -f "$ct_pwn"

# ct_json <nome> <cognome> <azienda> <email> <note> [tipo:numero…]: il JSON di un
# contatto (ASCII, con le sequenze \u).
ct_json() {
    python3 -c '
import json, sys
first, last, company, email, notes = sys.argv[1:6]
numbers = []
for item in sys.argv[6:]:
    kind, number = item.split(":", 1)
    numbers.append({"type": kind, "number": number})
print(json.dumps({"first_name": first, "last_name": last, "company": company,
                  "email": email, "notes": notes, "numbers": numbers}))
' "$@"
}
# ct_post <nome> <JSON>: POST /api/v1/contacts come mrossi; stampa il codice
# HTTP.
ct_post() {
    v1 "$1" POST /api/v1/contacts "$acme_cookie" "$2"
}
# ct_id <nome>: l'id del contatto nella risposta di ct_post.
ct_id() {
    json_get "/root/ui-$1.body" 'd["id"]'
}
# ct_search <nome> <q già codificato> [altri parametri]: GET /api/v1/contacts
# come mrossi.
ct_search() {
    v1 "$1" GET "/api/v1/contacts?q=$2${3:+&$3}" "$acme_cookie"
}
# v1_count <nome> <percorso> <cookie>: le voci di una collezione v1, contate
# seguendo next_cursor a pagine da 200; nulla se una pagina non è 200.
v1_count() {
    local name=$1 path=$2 cookie=$3 total=0 n cursor="" sep="?"
    case "$path" in *\?*) sep="&" ;; esac
    while :; do
        [ "$(v1 "$name" GET "$path${sep}limit=200${cursor:+&cursor=$cursor}" "$cookie")" = "200" ] || return 0
        n=$(json_get "/root/ui-$name.body" 'len(d["items"])')
        total=$((total + n))
        cursor=$(json_get "/root/ui-$name.body" 'd["next_cursor"] or ""')
        [ -n "$cursor" ] || break
    done
    echo "$total"
}
# ct_total: il numero di contatti di acme (GET /api/v1/contacts, tutte le
# pagine).
ct_total() {
    v1_count ct-totale /api/v1/contacts "$acme_cookie"
}
# ct_import <nome> <modo> <dry_run: true|false> <file>: POST
# /api/v1/contacts/import (corpo text/csv) come mrossi; con
# ct_import_path=/$tenant_slug/contacts/import usa la rotta interna del
# pannello. Stampa il codice HTTP, corpo in /root/ui-<nome>.body.
ct_import_path=/api/v1/contacts/import
ct_import() {
    ui_request "$1" -X POST -H "Cookie: $acme_cookie" -H 'Content-Type: text/csv' \
        --data-binary "@$4" "$ui_base$ct_import_path?mode=$2&dry_run=$3"
    head -c 300 "/root/ui-$1.body" | sed "s/^/   | $1: /" >&2 || true
    echo >&2
}
# ct_import_errors <nome>: le coppie (riga, colonna) degli errori di
# un'importazione: error.rows di import_rejected (422) o errors del rapporto
# in anteprima.
ct_import_errors() {
    json_get "/root/ui-$1.body" '[(e["row"], e["column"]) for e in (d["error"]["rows"] if "error" in d else d["errors"])]'
}
# ct_mode <sempre|se_manca|mai>: PUT /api/v1/contacts/settings; stampa il
# codice HTTP.
ct_mode() {
    v1 ct-modo PUT /api/v1/contacts/settings "$acme_cookie" "{\"caller_name\":\"$1\"}"
}
# ct_hits: le ricerche riuscite del listener (scheda «Impostazioni»).
ct_hits() {
    v1 ct-impostazioni GET /api/v1/contacts/settings "$acme_cookie" >/dev/null
    json_get /root/ui-ct-impostazioni.body 'd["lookup"]["hits"]'
}
# ct_delete_all <cookie>: cancella tutti i contatti del tenant del cookie a
# gruppi di 200 (POST /api/v1/contacts/bulk-delete).
ct_delete_all() {
    local cookie=$1 ids
    while :; do
        v1 ct-tutti GET "/api/v1/contacts?limit=200" "$cookie" >/dev/null
        [ "$(json_get /root/ui-ct-tutti.body 'len(d["items"])')" != "0" ] || return 0
        ids=$(json_get /root/ui-ct-tutti.body 'json.dumps({"ids": [i["id"] for i in d["items"]]})')
        [ -n "$ids" ] || return 1
        [ "$(v1 ct-tutti-del POST /api/v1/contacts/bulk-delete "$cookie" "$ids")" = "200" ] || return 1
    done
}
# Estensione di acme in extensions.conf.
ct_conf=/etc/yggdrasil/asterisk/extensions.conf
# ct_conf_sha: SHA-256 di extensions.conf senza la riga con la data di generazione.
ct_conf_sha() {
    grep -v '^; yggdrasil: generato il ' "$ct_conf" | sha256sum | cut -d' ' -f1
}
ct_conf_has_cnam() {
    grep -qxF "[tenant-$tenant_slug-cnam]" "$ct_conf"
}
ct_conf_lacks_cnam() {
    ! grep -qF "tenant-$tenant_slug-cnam" "$ct_conf"
}
# Globali di Asterisk via ARI (ari_curl: credenziali sullo stdin).
ct_var_get() {
    ari_curl -G --data-urlencode "variable=$1" "$ari_url/asterisk/variable" |
        python3 -c 'import json, sys; print(json.load(sys.stdin).get("value", ""))' 2>/dev/null || true
}
ct_var_set() {
    [ "$(ari_curl -o /dev/null -w '%{http_code}' -X POST -G --data-urlencode "variable=$1" \
        --data-urlencode "value=$2" "$ari_url/asterisk/variable" || true)" = "204" ]
}
ct_lookup_published() {
    [ -n "$(ct_var_get YGG_LOOKUP)" ] && [ -n "$(ct_var_get YGG_LOOKUP_KEY)" ]
}
ct_lookup_is() {
    [ "$(ct_var_get YGG_LOOKUP)" = "$1" ]
}
# ct_direct <nome> <percorso e query> [buona|sbagliata|nessuna]: GET diretto al
# listener vero (ct_real); stampa il codice HTTP; corpo e intestazioni in
# /root/ct-<nome>.body e .headers. La chiave passa a curl sullo stdin.
ct_direct() {
    local name=$1 path=$2 mode=${3:-buona} key=""
    case "$mode" in
    buona) key=$(ct_var_get YGG_LOOKUP_KEY) ;;
    sbagliata) key=00000000000000000000000000000000 ;;
    esac
    if [ -n "$key" ]; then
        printf 'header = "X-Ygg-Key: %s"\n' "$key" |
            curl -s -o "/root/ct-$name.body" -D "/root/ct-$name.headers" -w '%{http_code}' --max-time 5 \
                -K - "$ct_real$path" || true
    else
        curl -s -o "/root/ct-$name.body" -D "/root/ct-$name.headers" -w '%{http_code}' --max-time 5 \
            "$ct_real$path" || true
    fi
}
ct_port_listening() {
    ss -ltnH "sport = :$1" 2>/dev/null | grep -q .
}
# ct_proxy_start <porta> <proxy|wrong>: l'inoltratore (o l'ascoltatore
# sbagliato) in background; log in $ct_tmp/proxy-<porta>.log.
ct_proxy_start() {
    : >"$ct_tmp/proxy-$1.log"
    python3 /root/ct-proxy.py "$1" "$2" "$ct_real" "$ct_tmp/proxy-$1.log" >"$ct_tmp/proxy-$1.out" 2>&1 &
    echo "$!" >"$ct_tmp/proxy-$1.pid"
    wait_for 10 ct_port_listening "$1"
}
ct_proxy_stop() {
    local pid
    pid=$(cat "$ct_tmp/proxy-$1.pid" 2>/dev/null || true)
    [ -n "$pid" ] || return 0
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
}
# ct_proxy_seen <porta>: «n=<richieste> d=<destinazione> keys=<intestazioni>…».
ct_proxy_seen() {
    python3 -c '
import json, sys, urllib.parse
rows = [json.loads(line) for line in open(sys.argv[1]) if line.strip()]
parts = []
for r in rows:
    query = urllib.parse.parse_qs(urllib.parse.urlsplit(r["path"]).query)
    parts.append("d=%s keys=%d" % (",".join(query.get("d", [])), r["keys"]))
print("n=%d %s" % (len(rows), " ".join(parts)))
' "$ct_tmp/proxy-$1.log"
}
# ct_call <DID> <numero> <nome del provider|-> <porta dell'UAS>: il provider
# chiama il DID con quel numero e quel nome nel From (nessun nome con «-»),
# il telefono con l'UAS sulla porta risponde. Stampa il nome visto dal telefono
# nel From (vuoto se non c'è) o CHIAMATA-FALLITA; il dettaglio in
# /root/ct-call.log (stampato su stderr se fallisce).
ct_call() {
    local did=$1 number=$2 name=$3 port=$4 display=' ' status=0
    [ "$name" = "-" ] || display="\"$name\" "
    {
        sipp_relay tel start ct-uas -sf /sipp/uas.xml -p "$port" -m 1 &&
            sipp_relay prov start ct-prov -sf /sipp/contacts16t/call-from.xml -s "$did" \
                -key caller "$number" -key fromname "$display" -d 1000 -m 1 "$pbx" &&
            sipp_relay prov wait ct-prov 30 &&
            sipp_relay tel wait ct-uas 15
    } >/root/ct-call.log 2>&1 || status=$?
    if [ "$status" != 0 ]; then
        sed 's/^/   /' /root/ct-call.log >&2
        sipp_relay tel stop ct-uas >/dev/null 2>&1 || true
        sipp_relay prov stop ct-prov >/dev/null 2>&1 || true
        echo CHIAMATA-FALLITA
        return 0
    fi
    sipp_relay tel invite-from ct-uas 2>/dev/null | sed -n 's/^   | From: *"\(.*\)" *<.*/\1/p' | head -n 1 || true
}
# ct_name_is <nome atteso> <argomenti di ct_call>: ct_call dà quel nome.
ct_name_is() {
    local expected=$1
    shift
    [ "$(ct_call "$@")" = "$expected" ]
}
# ct_delay: millisecondi fra l'INVITE del provider e quello ricevuto dal
# telefono, nell'ultima chiamata di ct_call (-1 se non si leggono).
ct_delay() {
    local sent received
    sent=$(sipp_relay prov invite-time ct-prov | sed -n 's/^   | //p' | head -n 1 || true)
    received=$(sipp_relay tel invite-time ct-uas | sed -n 's/^   | //p' | head -n 1 || true)
    python3 -c '
import sys
from datetime import datetime
fmt = "%Y-%m-%d %H:%M:%S.%f"
a, b = datetime.strptime(sys.argv[1], fmt), datetime.strptime(sys.argv[2], fmt)
print(int((b - a).total_seconds() * 1000))
' "$sent" "$received" 2>/dev/null || echo -1
}
# ct_proxied_call <porta> <proxy|wrong> <argomenti di ct_call>: ct_call con
# YGG_LOOKUP che punta all'inoltratore sulla porta (avviato dal chiamante);
# riprova fino a 3 volte se la riscrittura del servizio ha rimesso l'indirizzo
# vero (il log dell'inoltratore resta vuoto). Il nome in ct_name; poi
# YGG_LOOKUP torna all'indirizzo vero.
ct_proxied_call() {
    local port=$1 attempt
    shift 2
    ct_name=""
    for attempt in 1 2 3; do
        : >"$ct_tmp/proxy-$port.log"
        ct_var_set YGG_LOOKUP "http://127.0.0.1:$port" || true
        ct_name=$(ct_call "$@")
        [ -s "$ct_tmp/proxy-$port.log" ] && break
    done
    ct_var_set YGG_LOOKUP "$ct_real" || true
}
# ct_cdr_fetch <nome> <cookie> <numero>: la prima pagina del registro filtrata
# per numero (cdr_search); stampa il codice HTTP.
ct_cdr_fetch() {
    fn_call "$1" "$2" "$ui_base" cdr_search \
        "tenant=$tenant_slug&number=&from=&to=&direction=&outcome=&page=0"
}
ct_cdr_check() {
    python3 /root/ct-cdr.py "$@"
}
ct_cdr_in_once() {
    [ "$(ct_cdr_fetch ct-cdr "$ct_reg_cookie" "$ct_did1")" = "200" ] && ct_cdr_check /root/ui-ct-cdr.body in "$@" >/root/ct-cdr.out
}
ct_cdr_out_once() {
    [ "$(ct_cdr_fetch ct-cdr "$ct_reg_cookie" 176)" = "200" ] && ct_cdr_check /root/ui-ct-cdr.body out "$@" >/root/ct-cdr.out
}
# ct_cdr_wait <in|out> <argomenti>: aspetta il record (20 s); se manca stampa
# i record visti.
ct_cdr_wait() {
    local kind=$1
    shift
    wait_for 20 "ct_cdr_${kind}_once" "$@" || { cat /root/ct-cdr.out; head -c 1500 /root/ui-ct-cdr.body; echo; return 1; }
}
# ct_tui <nome> <JSON dell'operazione> <espressione Python su r["Ok"]>: una
# chiamata nel canale come mrossi; stampa il valore o il testo dell'errore.
ct_tui() {
    tui_input "$1" "$ca_tenant_login" "{\"Call\":{\"id\":1,\"op\":$2}}"
    [ "$(tui_raw "$1" "$tui_bin" tui --raw)" = "0" ] || { echo "canale non riuscito"; return 0; }
    tui_reply "$1" 1 "(lambda r: $3 if \"Ok\" in r else json.dumps(r[\"Err\"], ensure_ascii=False))(r)"
}
# ct_country <codice>: cambia il Paese predefinito del tenant (le altre
# impostazioni restano); stampa il codice HTTP.
ct_country() {
    local retention mask=""
    fn_call ct-imp-lettura "$acme_cookie" "$ui_base" tenant_settings_get "tenant=$tenant_slug" >/dev/null
    retention=$(json_get /root/ui-ct-imp-lettura.body 'd["retention_months"]')
    [ "$(json_get /root/ui-ct-imp-lettura.body 'd["mask_external_names"]')" = "True" ] && mask="&mask_external_names=on"
    fn_call ct-imp-scrittura "$acme_cookie" "$ui_base" tenant_settings_update \
        "tenant=$tenant_slug&retention_months=$retention$mask&default_country=$1"
}
# ct_lookup <nome> <numero codificato> [cookie]: GET
# /api/v1/contacts/lookup (tenant dal cookie); stampa il codice HTTP.
ct_lookup() {
    v1 "$1" GET "/api/v1/contacts/lookup?number=$2" "${3:-$acme_cookie}"
}
# ct_lookup_label <nome>: l'etichetta del contatto trovato o «nessuno».
ct_lookup_label() {
    json_get "/root/ui-$1.body" 'd["match"]["label"] if d["match"] else "nessuno"'
}

# L'inoltratore e l'ascoltatore sbagliato (casi 9, 11): un solo script python3.
cat >/root/ct-proxy.py <<'PYEOF'
import http.server
import json
import sys
import urllib.error
import urllib.request

port, mode, target, log = int(sys.argv[1]), sys.argv[2], sys.argv[3], sys.argv[4]


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        keys = self.headers.get_all("X-Ygg-Key") or []
        with open(log, "a") as f:
            f.write(json.dumps({"path": self.path, "keys": len(keys)}) + "\n")
        if mode == "wrong":
            code, body = 404, b"ERRORE-DEL-LISTENER"
        else:
            request = urllib.request.Request(target + self.path)
            if keys:
                request.add_header("X-Ygg-Key", keys[0])
            try:
                with urllib.request.urlopen(request, timeout=2) as answer:
                    code, body = answer.status, answer.read()
            except urllib.error.HTTPError as error:
                code, body = error.code, error.read()
        self.send_response(code)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()
PYEOF
# I file CSV di prova (casi 4-8).
cat >/root/ct-gen.py <<'PYEOF'
import csv
import sys

mode, out = sys.argv[1], sys.argv[2]
if mode == "anteprima":
    # BOM e «;»: la riga 3 senza nome né azienda, la riga 7 con un numero non valido.
    rows = [["Nome", "Cognome", "Azienda", "Email", "Ufficio"],
            ["Anna", "Prova4", "", "", "06 7000001"],
            ["", "", "", "", "06 7000002"],
            ["Bruno", "Prova4", "", "", "06 7000003"],
            ["Carla", "Prova4", "", "", "06 7000004"],
            ["Dario", "Prova4", "", "", "06 7000005"],
            ["Elisa", "Prova4", "", "", "12a"],
            ["Franco", "Prova4", "", "", "06 7000007"]]
    with open(out, "w", encoding="utf-8-sig", newline="") as f:
        csv.writer(f, delimiter=";").writerows(rows)
elif mode == "cp1252":
    # Windows-1252 con «,»: 120 contatti, il primo con accenti.
    rows = [["Nome", "Cognome", "Azienda", "Email", "Cellulare"]]
    for i in range(1, 121):
        first = "José" if i == 1 else "Cliente%03d" % i
        last = "Müller" if i == 1 else "Ñandú%03d" % i
        rows.append([first, last, "Società Òmega", "c%d@example.test" % i, "+39 070 %d" % (100000 + i)])
    with open(out, "w", encoding="cp1252", newline="") as f:
        csv.writer(f, delimiter=",").writerows(rows)
elif mode == "id":
    # ID <id> <nome> <cognome> <azienda>: una riga che aggiorna un contatto.
    ident, first, last, company = sys.argv[3:7]
    with open(out, "w", encoding="utf-8", newline="") as f:
        csv.writer(f, delimiter=";").writerows([["ID", "Nome", "Cognome", "Azienda"], [ident, first, last, company]])
elif mode == "grande":
    # Poco oltre 5 MiB.
    with open(out, "w", encoding="utf-8", newline="") as f:
        f.write("Nome;Cognome\n")
        size = 0
        while size < 5 * 1024 * 1024 + 2048:
            line = "Grande;Contatto%08d\n" % size
            f.write(line)
            size += len(line)
elif mode == "intestazione":
    with open(out, "w", encoding="utf-8", newline="") as f:
        f.write("Nome;Cognome;Azienda\n")
elif mode == "sostituisci":
    # sostituisci <esportato> <file>: tre contatti con ID (dal file esportato) e sette nuovi.
    src = sys.argv[3]
    with open(src, encoding="utf-8-sig", newline="") as f:
        table = list(csv.reader(f, delimiter=";"))
    header, body = table[0], table[1:]
    keep = {("Mario", "Rossi"), ("Nicolò", "D'Amico"), ("Luca", "Rossi")}
    rows = [header] + [r for r in body if (r[1], r[2]) in keep]
    assert len(rows) == 4, len(rows)
    for i in range(1, 8):
        rows.append(["", "Nuovo%d" % i, "Sostituisci", "", "", "06 71%05d" % i] + [""] * (len(header) - 6))
    with open(out, "w", encoding="utf-8-sig", newline="") as f:
        csv.writer(f, delimiter=";").writerows(rows)
elif mode == "tui":
    with open(out, "w", encoding="utf-8", newline="") as f:
        csv.writer(f, delimiter=";").writerows([["Nome", "Cognome", "Ufficio"], ["Tui", "Uno", "06 7300001"], ["Tui", "Due", "06 7300002"]])
PYEOF
# Controlli sul registro (casi 9 e 18).
cat >/root/ct-cdr.py <<'PYEOF'
import json
import sys

path, mode = sys.argv[1], sys.argv[2]
rows = json.load(open(path))["rows"]
if mode == "in":
    # in <DID> <nome> <id del contatto|->: una chiamata in entrata con quel nome e quel contatto.
    did, name, contact = sys.argv[3:6]
    wanted = None if contact == "-" else contact
    found = [r for r in rows if r["direction"] == "Entrata" and r["callee"]["number"] == did
             and r["caller"]["name"] == name and r["caller"].get("contact") == wanted]
elif mode == "out":
    # out <interno> <nome> <id del contatto>: una chiamata in uscita con il chiamato noto.
    number, name, contact = sys.argv[3:6]
    found = [r for r in rows if r["direction"] == "Uscita" and r["caller"]["number"] == number
             and r["callee"]["external"] and r["callee"]["name"] == name
             and r["callee"].get("contact") == contact]
elif mode == "censurato":
    # censurato <DID> <nome da non vedere>…: i record in entrata al DID ci sono, senza quei nomi e senza contatto.
    did, names = sys.argv[3], sys.argv[4:]
    seen = [r for r in rows if r["direction"] == "Entrata" and r["callee"]["number"] == did]
    bad = [r for r in seen if r["caller"].get("contact") is not None or (r["caller"]["name"] or "") in names]
    found = seen if not bad else []
else:
    sys.exit(2)
if not found:
    print("   nessun record adatto; ultimi:", [(r["direction"], r["caller"]["number"], r["caller"]["name"],
          r["caller"].get("contact"), r["callee"]["number"], r["callee"]["name"], r["callee"].get("contact"))
          for r in rows[:8]])
    sys.exit(1)
PYEOF

echo "-- 0. preparazione: ruoli e utenti della rubrica, interni 176 e 177, rotte ct16t, ct16t2 e ct16tu, moduli di Asterisk"
ct_time=$(date +%s)
check "ruoli e utenti della rubrica creati in MongoDB (solo-rubrica-elenco, senza-rubrica, registro-rubrica)" mongo_rec rubrica-ruoli
check "esito: ruoli creati, senza-rubrica senza grant di Contacts" grep -qx 'ruoli-rubrica-creati senza-rubrica-contacts=0' "$rec_relay_file"
ct_elenco_cookie=$(rec_login ct-login-elenco "$tenant_slug" rubrica-elenco || true)
check "login di rubrica-elenco (Contacts: Elenco)" test -n "$ct_elenco_cookie"
ct_senza_cookie=$(rec_login ct-login-senza "$tenant_slug" senza-rubrica || true)
check "login di senza-rubrica (senza il modulo)" test -n "$ct_senza_cookie"
ct_reg_cookie=$(rec_login ct-login-registro "$tenant_slug" rubrica-registro || true)
check "login di rubrica-registro (Cdr, PersonalData e Contacts: Lettura)" test -n "$ct_reg_cookie"
for module in func_curl.so res_curl.so func_uri.so; do
    check "modulo $module in stato Running (la 16t non carica moduli assenti)" module_is_running "$module"
done
check "interno 176 creato e registrato (porta $ct_port1)" ca_phone 176 "$ct_port1"
check "interno 177 creato e registrato (porta $ct_port2)" ca_phone 177 "$ct_port2"
check "rotta ct16t: DID $ct_did1 -> 176" ca_did ct16t "$ct_did1" extension 176
check "rotta ct16t2: DID $ct_did2 -> 177" ca_did ct16t2 "$ct_did2" extension 177
ui_status=$(api ct-rotta-uscita POST "/$tenant_slug/outbound-routes" "$acme_cookie" \
    'name=ct16tu&priority=40&pattern=_3331234567&strip=0&prepend=39&trunk=prov')
check "POST /$tenant_slug/outbound-routes ct16tu (_3331234567, prepend 39, trunk prov) -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
check "reload riuscito dopo la preparazione, entro 30 s" wait_for 30 reload_ok_since "$ct_time"
check "il servizio ha scritto YGG_LOOKUP e YGG_LOOKUP_KEY in Asterisk via ARI (entro 60 s)" wait_for 60 ct_lookup_published
ct_real=$(ct_var_get YGG_LOOKUP)
check "YGG_LOOKUP è http://127.0.0.1:<porta>, senza barra finale" grep -qE '^http://127\.0\.0\.1:[0-9]+$' <<<"$ct_real"
ct_lport=${ct_real##*:}
sleep 2
ct_sha_before=$(ct_conf_sha)
# Copia per il diff della diagnosi se il caso 17 trova un file diverso.
grep -v '^; yggdrasil: generato il ' "$ct_conf" > "$ct_tmp/extensions-prima.conf"
check "extensions.conf letto prima del primo contatto (senza la riga della data: ${ct_sha_before:0:12})" test -n "$ct_sha_before"
check "prima del primo contatto extensions.conf non ha né il context tenant-$tenant_slug-cnam né un Gosub" ct_conf_lacks_cnam

echo "-- 1. seed: tenant-admin Contacts Scrittura, privacy-admin Nessuno, versioni 8, 9 e 10 del seed, migrazione 18 e indici"
check "grant, versioni di migrazione e indici letti da MongoDB" mongo_rec rubrica-seed
sed 's/^/   | /' "$rec_relay_file"
check "tenant-admin ha Contacts: Scrittura" grep -qx 'grant tenant-admin Contacts:Scrittura' "$rec_relay_file"
check "privacy-admin ha Contacts: Nessuno" grep -qx 'grant privacy-admin Contacts:Nessuno' "$rec_relay_file"
check "seed ACL con la versione 8 (poi la 9 e la 10, moduli Users e Applications della Fase 4)" grep -qE '^migrazioni yggdrasil-acl (.*,)?8,9,10$' "$rec_relay_file"
check "migrazioni della telefonia fino alla 18" grep -qE '^migrazioni yggdrasil-telephony (.*,)?18(,.*)?$' "$rec_relay_file"
check "indici di contacts: numbers.key e sort_key" \
    test "$(grep -c '^indici-contacts .*numbers\.key.*sort_key' "$rec_relay_file")" = "1"

echo "-- 2. CRUD: creazione di Mario Rossi con e164 calcolati, PATCH parziale, rifiuti 422, DELETE 204 poi 404, cancellazione multipla"
ct_rossi=$(ct_json Mario Rossi Acme mario.rossi@example.test $'Cliente storico\nnota riservata' \
    ufficio:"02 1234567" cellulare:"+39 333 1234567")
ct_t=$(date +%s)
ui_status=$(ct_post ct-rossi "$ct_rossi")
check "POST /api/v1/contacts Mario Rossi (ufficio 02 1234567, cellulare +39 333 1234567) -> 201 (stato $ui_status)" \
    test "$ui_status" = "201"
ct_id_rossi=$(ct_id ct-rossi)
check "l'id è di 24 cifre esadecimali" grep -qE '^[0-9a-f]{24}$' <<<"$ct_id_rossi"
check "e164 calcolati (+39021234567 e +393331234567) e nessun duplicato" \
    test "$(json_get /root/ui-ct-rossi.body '[n["e164"] for n in d["numbers"]], d["duplicates"]')" = "(['+39021234567', '+393331234567'], [])"
check "il primo contatto rigenera: extensions.conf ha il context tenant-$tenant_slug-cnam entro 30 s" wait_for 30 ct_conf_has_cnam
check "reload riuscito dopo il primo contatto, entro 30 s" wait_for 30 reload_ok_since "$ct_t"
check "extensions.conf: un Gosub verso tenant-$tenant_slug-cnam con extension:176 (rotta ct16t)" \
    grep -qF "Gosub(tenant-$tenant_slug-cnam,s,1(extension:176))" "$ct_conf"
check "extensions.conf: un Gosub con extension:177 (rotta ct16t2)" \
    grep -qF "Gosub(tenant-$tenant_slug-cnam,s,1(extension:177))" "$ct_conf"
check "la subroutine ha i timeout di 1 s, failurecodes e la chiave solo nell'intestazione" \
    test "$(sed -n "/^\[tenant-$tenant_slug-cnam\]/,/^$/p" "$ct_conf" | grep -cE 'conntimeout\)=1|httptimeout\)=1|failurecodes\)=400,401,403,404,500,502,503|httpheader\)=X-Ygg-Key: \$\{YGG_LOOKUP_KEY\}')" = "4"
ct_sha_first=$(ct_conf_sha)
check "con un contatto extensions.conf è diverso da prima" test "$ct_sha_first" != "$ct_sha_before"
ui_status=$(v1 ct-put-note PATCH "/api/v1/contacts/$ct_id_rossi" "$acme_cookie" \
    '{"notes":"Nota aggiornata\nsu due righe"}')
check "PATCH con il solo notes -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(v1 ct-rossi-dopo GET "/api/v1/contacts/$ct_id_rossi" "$acme_cookie")
check "dopo il PATCH parziale i numeri restano (2), l'email anche e le note sono cambiate" \
    test "$ui_status $(json_get /root/ui-ct-rossi-dopo.body '(len(d["numbers"]), d["email"], d["notes"].replace(chr(10), "|"))')" \
    = "200 (2, 'mario.rossi@example.test', 'Nota aggiornata|su due righe')"
ct_rossi_dati=$(json_get /root/ui-ct-rossi-dopo.body '(d["email"], d["notes"], [n["number"] for n in d["numbers"]])')
ui_status=$(ct_post ct-422-vuoto '{"email":"a@example.test","numbers":[]}')
check "POST senza nome, cognome né azienda -> 422 sul campo first_name (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-422-vuoto.body 'd["error"]["field"]')" = "422 first_name"
ui_status=$(ct_post ct-422-numero '{"first_name":"Prova","numbers":[{"type":"ufficio","number":"12a"}]}')
check "POST con il numero 12a -> 422 sul campo numbers (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-422-numero.body 'd["error"]["field"]')" = "422 numbers"
ct_nove=$(python3 -c 'import json; print(json.dumps({"first_name": "Prova", "numbers": [{"type": "altro", "number": "+390600%04d" % i} for i in range(9)]}))')
ui_status=$(ct_post ct-422-nove "$ct_nove")
check "POST con 9 numeri -> 422 sul campo numbers (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-422-nove.body 'd["error"]["field"]')" = "422 numbers"
ui_status=$(ct_post ct-422-email '{"first_name":"Prova","email":"senza-chiocciola"}')
check "POST con un'email senza @ -> 422 sul campo email (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-422-email.body 'd["error"]["field"]')" = "422 email"
ui_status=$(ct_post ct-422-ctrl '{"first_name":"Pro\u0007va"}')
check "POST con un carattere di controllo nel nome -> 422 sul campo first_name (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-422-ctrl.body 'd["error"]["field"]')" = "422 first_name"
check "i rifiuti non hanno scritto nulla: un solo contatto" test "$(ct_total)" = "1"
ui_status=$(ct_post ct-temp "$(ct_json Da Cancellare "" "" "" ufficio:"06 7000090")")
check "POST di un contatto da cancellare -> 201 (stato $ui_status)" test "$ui_status" = "201"
ct_id_temp=$(ct_id ct-temp)
ui_status=$(v1 ct-del1 DELETE "/api/v1/contacts/$ct_id_temp" "$acme_cookie")
check "DELETE del contatto -> 204 (stato $ui_status)" test "$ui_status" = "204"
ui_status=$(v1 ct-del2 DELETE "/api/v1/contacts/$ct_id_temp" "$acme_cookie")
check "DELETE dello stesso contatto di nuovo -> 404 (stato $ui_status)" test "$ui_status" = "404"
ui_status=$(v1 ct-del3 GET "/api/v1/contacts/$ct_id_temp" "$acme_cookie")
check "GET del contatto cancellato -> 404 (stato $ui_status)" test "$ui_status" = "404"
ui_status=$(v1 ct-del4 GET /api/v1/contacts/non-un-id "$acme_cookie")
check "GET di un id non valido -> 404 (stato $ui_status)" test "$ui_status" = "404"
ui_status=$(ct_post ct-multi1 "$(ct_json Multi Uno "" "" "" ufficio:"06 7000091")")
ct_id_m1=$(ct_id ct-multi1)
ui_status=$(ct_post ct-multi2 "$(ct_json Multi Due "" "" "" ufficio:"06 7000092")")
ct_id_m2=$(ct_id ct-multi2)
ui_status=$(v1 ct-multi POST /api/v1/contacts/bulk-delete "$acme_cookie" "{\"ids\":[\"$ct_id_m1\",\"$ct_id_m2\"]}")
check "POST /api/v1/contacts/bulk-delete con 2 id -> 200, deleted 2 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-multi.body 'd["deleted"]')" = "200 2"
check "resta solo Mario Rossi" test "$(ct_total)" = "1"

echo "-- 1 (seguito). permessi: Elenco vede l'elenco senza email né note, dettaglio e POST 403; senza il modulo 403 anche sull'elenco"
ui_status=$(v1 ct-p-elenco GET /api/v1/contacts "$ct_elenco_cookie")
check "rubrica-elenco: GET /api/v1/contacts -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "l'elenco ha Mario Rossi con i numeri e senza email né note" \
    test "$(json_get /root/ui-ct-p-elenco.body '(d["items"][0]["label"], "email" in d["items"][0], "notes" in d["items"][0], len(d["items"][0]["numbers"]))')" \
    = "('Mario Rossi', False, False, 2)"
ui_status=$(v1 ct-p-dettaglio GET "/api/v1/contacts/$ct_id_rossi" "$ct_elenco_cookie")
check "rubrica-elenco: GET /api/v1/contacts/{id} -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(v1 ct-p-post POST /api/v1/contacts "$ct_elenco_cookie" '{"first_name":"Intruso"}')
check "rubrica-elenco: POST /api/v1/contacts -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(v1 ct-p-impostazioni GET /api/v1/contacts/settings "$ct_elenco_cookie")
check "rubrica-elenco: GET /api/v1/contacts/settings -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(ct_lookup ct-p-lookup "%2B39021234567" "$ct_elenco_cookie")
check "rubrica-elenco: GET /api/v1/contacts/lookup -> 200 con Mario Rossi (stato $ui_status)" \
    test "$ui_status $(ct_lookup_label ct-p-lookup)" = "200 Mario Rossi"
ui_status=$(v1 ct-p-senza GET /api/v1/contacts "$ct_senza_cookie")
check "senza-rubrica: GET /api/v1/contacts -> 403 anche per l'elenco (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(v1 ct-p-admin GET "/api/v1/contacts/$ct_id_rossi" "$acme_cookie")
check "mrossi (Scrittura): GET /api/v1/contacts/{id} -> 200 con email e note (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-p-admin.body 'd["email"]')" = "200 mario.rossi@example.test"

echo "-- 3. ricerca: nicolo trova Nicolò D'Amico, acme rossi (AND), per cifre, metacaratteri letterali, limiti"
ui_status=$(ct_post ct-damico "$(ct_json "Nicolò" "D'Amico" "" "" "" ufficio:"06 5550103")")
check "POST di Nicolò D'Amico (06 5550103) -> 201 (stato $ui_status)" test "$ui_status" = "201"
ct_id_damico=$(ct_id ct-damico)
ui_status=$(ct_post ct-luca "$(ct_json Luca Rossi Beta "" "" ufficio:"06 5550105")")
check "POST di Luca Rossi (Beta, 06 5550105) -> 201 (stato $ui_status)" test "$ui_status" = "201"
ct_id_luca=$(ct_id ct-luca)
ui_status=$(ct_search ct-q1 nicolo)
check "q=nicolo -> 1 risultato: Nicolò D'Amico (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-q1.body '(len(d["items"]), d["items"][0]["label"])')" = "200 (1, \"Nicolò D'Amico\")"
ui_status=$(ct_search ct-q2 damico)
check "q=damico -> 0 risultati (l'apostrofo resta) (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-q2.body 'len(d["items"])')" = "200 0"
ui_status=$(ct_search ct-q3 "d%27amico")
check "q=d'amico -> 1 risultato (stato $ui_status)" test "$ui_status $(json_get /root/ui-ct-q3.body 'len(d["items"])')" = "200 1"
ui_status=$(ct_search ct-q4 "acme%20rossi")
check "q=acme rossi (AND) -> solo Mario Rossi (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-q4.body '(len(d["items"]), d["items"][0]["label"])')" = "200 (1, 'Mario Rossi')"
ui_status=$(ct_search ct-q5 rossi)
check "q=rossi -> Mario e Luca Rossi (stato $ui_status)" test "$ui_status $(json_get /root/ui-ct-q5.body 'len(d["items"])')" = "200 2"
ui_status=$(ct_search ct-q6 1234567)
check "q=1234567 trova per cifre: solo Mario Rossi (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-q6.body '(len(d["items"]), d["items"][0]["label"])')" = "200 (1, 'Mario Rossi')"
ui_status=$(ct_search ct-q7 "%2E%2A")
check "q=.* (metacaratteri) cerca il testo letterale: 0 risultati (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-q7.body 'len(d["items"])')" = "200 0"
ui_status=$(ct_search ct-q8 "%28")
check "q=( non dà errore: 0 risultati (stato $ui_status)" test "$ui_status $(json_get /root/ui-ct-q8.body 'len(d["items"])')" = "200 0"
ct_long=$(python3 -c 'print("a" * 101)')
ui_status=$(ct_search ct-q9 "$ct_long")
check "q di 101 caratteri -> 422 sul campo q (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-q9.body 'd["error"]["field"]')" = "422 q"
ui_status=$(ct_search ct-q10 "" limit=201)
check "limit=201 -> 400 validation sul campo limit (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-q10.body '(d["error"]["code"], d["error"]["field"])')" = "400 ('validation', 'limit')"

echo "-- 4. anteprima e tutto o niente: file con BOM e «;», riga 3 senza nome e riga 7 con un numero non valido"
python3 /root/ct-gen.py anteprima "$ct_tmp/anteprima.csv"
ui_status=$(ct_import ct-imp-4 aggiungi false "$ct_tmp/anteprima.csv")
check "import vero con errori -> 422 (stato $ui_status)" test "$ui_status" = "422"
check "errori (import_rejected, error.rows): riga 3 colonna Nome e riga 7 colonna Ufficio" \
    test "$(json_get /root/ui-ct-imp-4.body 'd["error"]["code"]') $(ct_import_errors ct-imp-4)" = "import_rejected [(3, 'Nome'), (7, 'Ufficio')]"
check "nessun contatto scritto: ancora 3" test "$(ct_total)" = "3"
check "il messaggio d'errore non contiene il valore (12a)" not grep -qF 12a /root/ui-ct-imp-4.body
ui_status=$(ct_import ct-imp-4d aggiungi true "$ct_tmp/anteprima.csv")
check "lo stesso file con dry_run -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "dry_run: gli stessi errori (righe 3 e 7)" \
    test "$(ct_import_errors ct-imp-4d)" = "[(3, 'Nome'), (7, 'Ufficio')]"
check "dopo l'anteprima ancora 3 contatti" test "$(ct_total)" = "3"

echo "-- 5. importazione «aggiungi»: Windows-1252 con «,» e accenti (120), aggiornamento per ID, ID sconosciuto; pagine"
python3 /root/ct-gen.py cp1252 "$ct_tmp/cp1252.csv"
ui_status=$(ct_import ct-imp-5 aggiungi false "$ct_tmp/cp1252.csv")
check "import di 120 contatti Windows-1252 -> 200, 120 creati (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-imp-5.body '(d["created"], d["updated"], d["deleted"], d["errors"])')" = "200 (120, 0, 0, [])"
check "avviso di codifica (Windows-1252)" \
    test "$(json_get /root/ui-ct-imp-5.body 'any("Windows-1252" in w for w in d["warnings"])')" = "True"
ui_status=$(ct_search ct-q11 jose)
check "q=jose trova José Müller (stato $ui_status)" test "$ui_status $(json_get /root/ui-ct-q11.body 'len(d["items"])')" = "200 1"
ct_id_jose=$(json_get /root/ui-ct-q11.body 'd["items"][0]["id"]')
ui_status=$(v1 ct-jose GET "/api/v1/contacts/$ct_id_jose" "$acme_cookie")
check "nel dettaglio i nomi accentati sono corretti (José Müller, Società Òmega)" \
    test "$ui_status $(json_get /root/ui-ct-jose.body '(d["first_name"] == "José", d["last_name"] == "Müller", d["company"] == "Società Òmega")')" \
    = "200 (True, True, True)"
check "il totale è 123 (3 + 120)" test "$(ct_total)" = "123"
ui_status=$(ct_search ct-p0 "")
check "prima pagina (limit predefinito 50): 50 contatti e next_cursor (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-p0.body '(len(d["items"]), d["next_cursor"] is not None)')" = "200 (50, True)"
ui_status=$(ct_search ct-p1 "" "cursor=$(json_get /root/ui-ct-p0.body 'd["next_cursor"]')")
ui_status=$(ct_search ct-p2 "" "cursor=$(json_get /root/ui-ct-p1.body 'd["next_cursor"]')")
check "terza pagina seguendo next_cursor: 23 contatti (stato $ui_status)" test "$ui_status $(json_get /root/ui-ct-p2.body 'len(d["items"])')" = "200 23"
check "la terza pagina è l'ultima: next_cursor null, nessun id ripetuto nelle tre pagine" \
    test "$(json_get /root/ui-ct-p2.body 'd["next_cursor"]') $(python3 -c 'import json, sys; print(len({i["id"] for f in sys.argv[1:] for i in json.load(open(f))["items"]}))' /root/ui-ct-p0.body /root/ui-ct-p1.body /root/ui-ct-p2.body)" = "None 123"
python3 /root/ct-gen.py id "$ct_tmp/id.csv" "$ct_id_luca" Luca Rossi "Beta Srl"
ui_status=$(ct_import ct-imp-5b aggiungi false "$ct_tmp/id.csv")
check "una riga con l'ID di Luca Rossi lo aggiorna: 1 aggiornato, 0 creati (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-imp-5b.body '(d["created"], d["updated"])')" = "200 (0, 1)"
ui_status=$(v1 ct-luca2 GET "/api/v1/contacts/$ct_id_luca" "$acme_cookie")
check "Luca Rossi ora ha l'azienda Beta Srl (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-luca2.body 'd["company"]')" = "200 Beta Srl"
python3 /root/ct-gen.py id "$ct_tmp/id-ignoto.csv" ffffffffffffffffffffffff Zeno Ignoto ""
ui_status=$(ct_import ct-imp-5c aggiungi false "$ct_tmp/id-ignoto.csv")
check "un ID sconosciuto è un errore di riga 2 sulla colonna ID -> 422 (stato $ui_status)" \
    test "$ui_status $(ct_import_errors ct-imp-5c)" = "422 [(2, 'ID')]"
check "dopo gli errori il totale è ancora 123" test "$(ct_total)" = "123"

echo "-- 6. esportazione e ritorno: CSV con BOM, «;», '+39… e '=…; «sostituisci» in dry_run (0 creati, 0 tolti, 0 errori) e poi vero, contatti identici"
ui_status=$(ct_post ct-formula "$(ct_json Formula Prova '=HYPERLINK("http://example.test","clic")' "" "" ufficio:"06 7000099")")
check "POST di un contatto con l'azienda =HYPERLINK(…) -> 201 (stato $ui_status)" test "$ui_status" = "201"
ct_t6=$(ct_total)
ui_status=$(api ct-export GET "/$tenant_slug/contacts/export" "$acme_cookie")
check "GET /$tenant_slug/contacts/export (link del pannello) -> 200 text/csv (stato $ui_status)" \
    test "$ui_status $(header_values ct-export content-type | cut -d';' -f1)" = "200 text/csv"
check "Content-Disposition: attachment, rubrica-$tenant_slug-AAAAMMGG.csv" \
    grep -qiE "^attachment; filename=\"rubrica-$tenant_slug-[0-9]{8}\.csv\"$" < <(header_values ct-export content-disposition | tr -d '\r')
cp /root/ui-ct-export.body "$ct_tmp/export1.csv"
check "il CSV comincia con il BOM UTF-8 e l'intestazione ID;Nome;…;Note" \
    test "$(head -c 3 "$ct_tmp/export1.csv" | od -An -tx1 | tr -d ' ') $(head -n 1 "$ct_tmp/export1.csv" | tail -c +4 | tr -d '\r')" \
    = "efbbbf ID;Nome;Cognome;Azienda;Email;Ufficio;Cellulare;Casa;Fax;Altro;Note"
check "fine riga CRLF" test "$(head -n 1 "$ct_tmp/export1.csv" | tail -c 2 | od -An -tx1 | tr -d ' ')" = "0d0a"
check "il numero +39 333 1234567 esce con l'apostrofo" grep -qF "'+39 333 1234567" "$ct_tmp/export1.csv"
check "l'azienda =HYPERLINK(…) esce con l'apostrofo" grep -qF "'=HYPERLINK(" "$ct_tmp/export1.csv"
check "le note di Mario Rossi mantengono l'a capo (due righe fra virgolette)" grep -qF 'Nota aggiornata' "$ct_tmp/export1.csv"
# Il ritorno passa dal caricamento del pannello (rotta interna); l'export
# della v1 deve dare lo stesso file.
ct_import_path=/$tenant_slug/contacts/import
ui_status=$(ct_import ct-imp-6d sostituisci true "$ct_tmp/export1.csv")
check "import «sostituisci» del file esportato in dry_run -> 200, 0 creati, 0 tolti, 0 errori, $ct_t6 aggiornati (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-imp-6d.body '(d["created"], d["deleted"], d["errors"], d["updated"])')" = "200 (0, 0, [], $ct_t6)"
ui_status=$(ct_import ct-imp-6 sostituisci false "$ct_tmp/export1.csv")
check "import «sostituisci» vero del file esportato -> 200, 0 creati e 0 tolti (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-imp-6.body '(d["created"], d["deleted"], d["errors"])')" = "200 (0, 0, [])"
ct_import_path=/api/v1/contacts/import
ui_status=$(v1 ct-export2 GET /api/v1/contacts/export "$acme_cookie")
check "esportando di nuovo da GET /api/v1/contacts/export il file è identico byte per byte (stato $ui_status)" cmp -s /root/ui-ct-export2.body "$ct_tmp/export1.csv"
v1 ct-rossi-ritorno GET "/api/v1/contacts/$ct_id_rossi" "$acme_cookie" >/dev/null
check "Mario Rossi è identico: email, note con l'a capo e numeri" \
    test "$(json_get /root/ui-ct-rossi-ritorno.body '(d["email"], d["notes"], [n["number"] for n in d["numbers"]])')" = "$ct_rossi_dati"

echo "-- 7. «sostituisci»: 10 contatti (3 con ID esistenti): 3 aggiornati, 7 creati, gli altri tolti; audit contacts.import"
python3 /root/ct-gen.py sostituisci "$ct_tmp/sostituisci.csv" "$ct_tmp/export1.csv"
ct_t7=$(ct_total)
ui_status=$(ct_import ct-imp-7 sostituisci false "$ct_tmp/sostituisci.csv")
check "import «sostituisci» di 10 contatti -> 200: 3 aggiornati, 7 creati, $((ct_t7 - 3)) tolti (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-imp-7.body '(d["updated"], d["created"], d["deleted"], d["errors"])')" = "200 (3, 7, $((ct_t7 - 3)), [])"
check "dopo l'importazione ci sono 10 contatti" test "$(ct_total)" = "10"
ui_status=$(v1 ct-rossi7 GET "/api/v1/contacts/$ct_id_rossi" "$acme_cookie")
check "Mario Rossi ha lo stesso id e i suoi dati (aggiornato dal file)" \
    test "$ui_status $(json_get /root/ui-ct-rossi7.body '(d["email"], len(d["numbers"]))')" = "200 ('mario.rossi@example.test', 2)"
check "audit_log di acme letto da MongoDB" mongo_rec prov-registri
check "audit contacts.import: «sostituisci: 7 nuovi, 3 aggiornati, $((ct_t7 - 3)) tolti»" \
    grep -q "^acme .*\"action\":\"contacts.import\".*\"subject\":\"sostituisci: 7 nuovi, 3 aggiornati, $((ct_t7 - 3)) tolti\"" "$rec_relay_file"

echo "-- 8. limiti: oltre 5 MiB -> 413; la sola intestazione -> 422"
python3 /root/ct-gen.py grande "$ct_tmp/grande.csv"
check "il file di prova supera i 5 MiB ($(stat -c %s "$ct_tmp/grande.csv") byte)" test "$(stat -c %s "$ct_tmp/grande.csv")" -gt 5242880
ui_status=$(ct_import ct-imp-8 aggiungi true "$ct_tmp/grande.csv")
check "import di un file oltre 5 MiB -> 413 (stato $ui_status)" test "$ui_status" = "413"
rm -f "$ct_tmp/grande.csv"
python3 /root/ct-gen.py intestazione "$ct_tmp/intestazione.csv"
ui_status=$(ct_import ct-imp-8b aggiungi false "$ct_tmp/intestazione.csv")
check "import di un file con la sola intestazione -> 422 «Il file non contiene contatti» (stato $ui_status)" \
    test "$ui_status $(grep -cF 'Il file non contiene contatti' /root/ui-ct-imp-8b.body)" = "422 1"
check "nessuno dei due rifiuti ha scritto: ancora 10 contatti" test "$(ct_total)" = "10"

echo "-- 9. nome in entrata, forma nazionale: il provider chiama $ct_did1 da $ct_num_rossi senza nome"
ct_h0=$(ct_hits)
check "il provider chiama il DID da $ct_num_rossi senza nome: l'INVITE a 176 ha From: \"Mario Rossi\"" \
    test "$(ct_call "$ct_did1" "$ct_num_rossi" - "$ct_port1")" = "Mario Rossi"
ct_d=$(ct_delay)
check "fra l'INVITE al PBX e quello a 176 passa meno di 1 s ($ct_d ms)" test "$ct_d" -ge 0 -a "$ct_d" -lt 1000
check "la ricerca riuscita è contata dal listener (hits +1)" test "$(ct_hits)" = "$((ct_h0 + 1))"
ct_t=$(date +%s)
ui_status=$(api_json ct-orario POST "/$tenant_slug/schedules" "$acme_cookie" \
    '{"name":"ct16tsempre","rules":[{"months":[1,2,3,4,5,6,7,8,9,10,11,12]}]}')
check "POST /schedules ct16tsempre (tutti i mesi) -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api_json ct-regole PUT "/$tenant_slug/inbound-routes/ct16t/rules" "$acme_cookie" \
    '{"rules":[{"schedule":"ct16tsempre","destination":{"kind":"extension","number":"177"}}]}')
check "PUT /inbound-routes/ct16t/rules: ct16tsempre -> 177 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo la regola, entro 30 s" wait_for 30 reload_ok_since "$ct_t"
check "extensions.conf: il Gosub della regola ha la destinazione extension:177" \
    test "$(grep -cF "Gosub(tenant-$tenant_slug-cnam,s,1(extension:177))" "$ct_conf")" -ge 2
check "il telefono di 176 è in ascolto (non deve ricevere INVITE)" sipp_relay tel start ct-uas176 -sf /sipp/uas.xml -p "$ct_port1" -m 1
check "l'inoltratore del listener è in ascolto sulla porta $ct_proxy_port" ct_proxy_start "$ct_proxy_port" proxy
ct_h0=$(ct_hits)
ct_proxied_call "$ct_proxy_port" proxy "$ct_did1" "$ct_num_rossi" - "$ct_port2"
check "con la regola d'orario attiva il nome arriva a 177: From: \"Mario Rossi\"" test "$ct_name" = "Mario Rossi"
check "il listener vede una sola richiesta, con d=extension:177 e una sola intestazione X-Ygg-Key ($(ct_proxy_seen "$ct_proxy_port"))" \
    test "$(ct_proxy_seen "$ct_proxy_port")" = "n=1 d=extension:177 keys=1"
check "i contatori del listener: una sola ricerca riuscita in più (hits +1)" test "$(ct_hits)" = "$((ct_h0 + 1))"
ct_proxy_stop "$ct_proxy_port"
sleep 1
check "176 non ha ricevuto nessun INVITE (ricevuti: $(sipp_count tel ct-uas176 'INVITE sip:'))" \
    test "$(sipp_count tel ct-uas176 'INVITE sip:')" = "0"
check "telefono di 176 fermato" sipp_relay tel stop ct-uas176
ct_t=$(date +%s)
ui_status=$(api_json ct-regole2 PUT "/$tenant_slug/inbound-routes/ct16t/rules" "$acme_cookie" '{"rules":[]}')
check "PUT /inbound-routes/ct16t/rules senza regole -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api ct-orario-del DELETE "/$tenant_slug/schedules/ct16tsempre" "$acme_cookie")
check "DELETE dell'orario ct16tsempre -> 204 (stato $ui_status)" test "$ui_status" = "204"
check "reload riuscito dopo la pulizia della regola, entro 30 s" wait_for 30 reload_ok_since "$ct_t"

echo "-- 10. forme internazionali: +39021234567, 0039021234567 e 39021234567 danno lo stesso nome"
for ct_forma in +39021234567 0039021234567 39021234567; do
    check "il provider chiama da $ct_forma: From: \"Mario Rossi\"" \
        test "$(ct_call "$ct_did1" "$ct_forma" - "$ct_port1")" = "Mario Rossi"
done

echo "-- 11. opzione: il provider manda «$ct_provider_name»: sempre, se_manca (con e senza nome), mai; 404 con corpo da un ascoltatore sbagliato"
check "sempre: arriva «Mario Rossi»" \
    test "$(ct_call "$ct_did1" "$ct_num_rossi" "$ct_provider_name" "$ct_port1")" = "Mario Rossi"
ui_status=$(ct_mode se_manca)
check "PUT /api/v1/contacts/settings se_manca -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "se_manca con il nome del provider: arriva «$ct_provider_name»" \
    test "$(ct_call "$ct_did1" "$ct_num_rossi" "$ct_provider_name" "$ct_port1")" = "$ct_provider_name"
check "se_manca senza il nome del provider: arriva «Mario Rossi»" \
    test "$(ct_call "$ct_did1" "$ct_num_rossi" - "$ct_port1")" = "Mario Rossi"
ct_t=$(date +%s)
ui_status=$(ct_mode mai)
check "PUT /api/v1/contacts/settings mai -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "con mai extensions.conf non ha più tenant-$tenant_slug-cnam, entro 30 s" wait_for 30 ct_conf_lacks_cnam
check "reload riuscito dopo il passaggio a mai, entro 30 s" wait_for 30 reload_ok_since "$ct_t"
check "mai: arriva «$ct_provider_name»" \
    test "$(ct_call "$ct_did1" "$ct_num_rossi" "$ct_provider_name" "$ct_port1")" = "$ct_provider_name"
ct_t=$(date +%s)
ui_status=$(ct_mode sempre)
check "PUT /api/v1/contacts/settings sempre -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "tornati a sempre il context tenant-$tenant_slug-cnam c'è di nuovo, entro 30 s" wait_for 30 ct_conf_has_cnam
check "reload riuscito dopo il ritorno a sempre, entro 30 s" wait_for 30 reload_ok_since "$ct_t"
check "l'ascoltatore sbagliato (404 con corpo) è in ascolto sulla porta $ct_wrong_port" ct_proxy_start "$ct_wrong_port" wrong
ct_proxied_call "$ct_wrong_port" wrong "$ct_did1" "$ct_num_rossi" "$ct_provider_name" "$ct_port1"
check "una risposta 404 con corpo non diventa il nome: arriva «$ct_provider_name» (failurecodes estesi)" \
    test "$ct_name" = "$ct_provider_name"
check "l'ascoltatore sbagliato ha ricevuto la richiesta ($(ct_proxy_seen "$ct_wrong_port" | cut -d' ' -f1))" \
    test "$(ct_proxy_seen "$ct_wrong_port" | cut -d' ' -f1)" = "n=1"
ct_proxy_stop "$ct_wrong_port"

echo "-- 12. numero sconosciuto: arriva il nome del provider"
check "da un numero non in rubrica (0699000111) arriva «$ct_provider_name»" \
    test "$(ct_call "$ct_did1" 0699000111 "$ct_provider_name" "$ct_port1")" = "$ct_provider_name"
ct_name=$(ct_call "$ct_did1" 0699000111 - "$ct_port1")
check "da un numero non in rubrica e senza nome del provider il From non ha un nome della rubrica («${ct_name:-nessuno}»)" \
    test "$ct_name" = "" -o "$ct_name" = "0699000111"

echo "-- 13. duplicati: stessa azienda e stesso numero -> l'azienda; aziende diverse -> il contatto creato per primo; duplicates nel POST"
ui_status=$(ct_post ct-dup-a "$(ct_json Anna Bianchi "Acme Spa" "" "" ufficio:"06 5550101")")
check "POST di Anna Bianchi (Acme Spa, 06 5550101) -> 201 senza duplicati (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-dup-a.body 'd["duplicates"]')" = "201 []"
ui_status=$(ct_post ct-dup-b "$(ct_json Bruno Gialli "Acme Spa" "" "" ufficio:"06 5550101")")
check "POST di Bruno Gialli (Acme Spa, stesso numero) -> 201 con duplicates: Anna Bianchi (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-dup-b.body '[x["label"] for x in d["duplicates"]]')" = "201 ['Anna Bianchi']"
check "da 065550101 arriva «Acme Spa»" test "$(ct_call "$ct_did1" 065550101 - "$ct_port1")" = "Acme Spa"
ui_status=$(ct_post ct-dup-c "$(ct_json Carla Verdi "Beta Srl" "" "" ufficio:"06 5550102")")
check "POST di Carla Verdi (Beta Srl, 06 5550102) -> 201 (stato $ui_status)" test "$ui_status" = "201"
sleep 1
ui_status=$(ct_post ct-dup-d "$(ct_json Dario Neri "Gamma Srl" "" "" ufficio:"06 5550102")")
check "POST di Dario Neri (Gamma Srl, stesso numero) -> 201 con duplicates: Carla Verdi (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-dup-d.body '[x["label"] for x in d["duplicates"]]')" = "201 ['Carla Verdi']"
check "da 065550102 arriva il contatto creato per primo: «Carla Verdi»" \
    test "$(ct_call "$ct_did1" 065550102 - "$ct_port1")" = "Carla Verdi"

echo "-- 14. caratteri: Nicolò D'Amico arriva intatto in UTF-8; un nome ostile arriva ripulito e nessun comando gira"
check "da 065550103 arriva «Nicolò D'Amico» (UTF-8 intatto)" \
    test "$(ct_call "$ct_did1" 065550103 - "$ct_port1")" = "Nicolò D'Amico"
ct_ostile='${SHELL(touch '"$ct_pwn"')}"; <x>'
ui_status=$(ct_post ct-ostile "$(ct_json "$ct_ostile" "" "" "" "" ufficio:"06 5550104")")
check "POST del contatto con il nome \${SHELL(…)}\"; <x> -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "da 065550104 arriva il nome ripulito «SHELL(touch $ct_pwn) x»" \
    test "$(ct_call "$ct_did1" 065550104 - "$ct_port1")" = "SHELL(touch $ct_pwn) x"
check "nessun comando è girato: $ct_pwn non esiste" test ! -e "$ct_pwn"

echo "-- 15. guasto: YGG_LOOKUP su una porta chiusa -> la chiamata arriva con il nome del provider entro 2 s; entro 30 s il servizio riscrive e il nome torna"
# La riscrittura ogni 30 s del servizio può rimettere l'indirizzo vero fra
# l'impostazione e la chiamata: fino a 3 tentativi, ognuno riparte dalla porta chiusa.
ct_dead_call() {
    local attempt
    ct_name=""
    for attempt in 1 2 3; do
        ct_var_set YGG_LOOKUP "http://127.0.0.1:$ct_dead_port" || return 1
        ct_name=$(ct_call "$ct_did1" "$ct_num_rossi" "$ct_provider_name" "$ct_port1")
        [ "$ct_name" = "$ct_provider_name" ] && return 0
    done
    return 1
}
check "YGG_LOOKUP su http://127.0.0.1:$ct_dead_port (porta chiusa): la chiamata arriva a 176 con il nome del provider «$ct_provider_name»" \
    ct_dead_call
ct_d=$(ct_delay)
check "fra l'INVITE al PBX e quello a 176 passano meno di 2 s ($ct_d ms)" test "$ct_d" -ge 0 -a "$ct_d" -lt 2000
check "entro 40 s il servizio riscrive YGG_LOOKUP con l'indirizzo vero" wait_for 40 ct_lookup_is "$ct_real"
check "dopo la riscrittura il nome torna: «Mario Rossi»" \
    test "$(ct_call "$ct_did1" "$ct_num_rossi" "$ct_provider_name" "$ct_port1")" = "Mario Rossi"

echo "-- 16. listener: solo su 127.0.0.1; senza chiave o con la chiave sbagliata 403 a corpo vuoto"
check "ss -ltn: il listener (porta $ct_lport) ascolta una sola volta e solo su 127.0.0.1" \
    test "$(ss -ltnH "sport = :$ct_lport" | awk '{print $4}' | tr '\n' ' ')" = "127.0.0.1:$ct_lport "
ui_status=$(ct_direct ct-l1 "/cnam/$tenant_slug?n=%2B39021234567&c=&d=extension%3A176" nessuna)
check "richiesta senza chiave -> 403 a corpo vuoto (stato $ui_status)" \
    test "$ui_status $(stat -c %s /root/ct-ct-l1.body)" = "403 0"
ui_status=$(ct_direct ct-l2 "/cnam/$tenant_slug?n=%2B39021234567&c=&d=extension%3A176" sbagliata)
check "richiesta con la chiave sbagliata -> 403 a corpo vuoto (stato $ui_status)" \
    test "$ui_status $(stat -c %s /root/ct-ct-l2.body)" = "403 0"
ui_status=$(ct_direct ct-l3 "/cnam/$tenant_slug?n=%2B39021234567&c=&d=extension%3A176")
check "richiesta con la chiave vera -> 200 text/plain; charset=utf-8, corpo «Mario Rossi» (stato $ui_status)" \
    test "$ui_status $(cat /root/ct-ct-l3.body) $(grep -ci '^content-type: text/plain; charset=utf-8' /root/ct-ct-l3.headers)" = "200 Mario Rossi 1"
check "la risposta ha Content-Length (una sola scrittura)" grep -qi '^content-length: 11' /root/ct-ct-l3.headers
ui_status=$(v1 ct-impostazioni2 GET /api/v1/contacts/settings "$acme_cookie")
check "la scheda delle impostazioni conta le richieste rifiutate (refused >= 2) e il listener attivo (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-impostazioni2.body '(d["lookup"]["active"], d["lookup"]["refused"] >= 2, d["lookup"]["hits"] > 0)')" = "200 (True, True, True)"

echo "-- 18. registro chiamate: nome e contatto della chiamata del caso 9, chiamata in uscita, censura senza PersonalData, CSV"
check "il record del caso 9 ha caller.name «Mario Rossi» e caller.contact (entro 20 s)" \
    ct_cdr_wait in "$ct_did1" "Mario Rossi" "$ct_id_rossi"
check "il provider finto risponde alla chiamata in uscita" sipp_relay prov start ct-out-prov -sf /sipp/uas.xml -p 5060 -m 1
check "176 chiama 3331234567, il cellulare di Mario Rossi (SIPp di 176: codice 0)" \
    sipp_relay tel run 40 -sf /sipp/call-auth.xml -s 3331234567 \
    -key caller "$ca_user_176" -au "$ca_user_176" -ap "$ca_pass_176" -d 1500 -m 1 "$pbx"
check "il provider ha risposto e ha ricevuto il BYE (SIPp del provider: codice 0)" sipp_relay prov wait ct-out-prov 15
check "il record in uscita da 176 ha callee.name «Mario Rossi» e callee.contact (entro 20 s)" \
    ct_cdr_wait out 176 "Mario Rossi" "$ct_id_rossi"
ui_status=$(ct_cdr_fetch ct-cdr-admin "$acme_cookie" "$ct_did1")
check "mrossi (senza PersonalData): il registro -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "mrossi: nome e contact censurati nei record in entrata al DID (nessun «Mario Rossi», nessun contact)" \
    ct_cdr_check /root/ui-ct-cdr-admin.body censurato "$ct_did1" "Mario Rossi" "$ct_provider_name"
ct_ieri=$(date -d "@$(($(date +%s) - 86400))" +%F)
ct_domani=$(date -d "@$(($(date +%s) + 86400))" +%F)
ui_status=$(api ct-csv-reg GET "/$tenant_slug/cdr/export?from=$ct_ieri&to=$ct_domani" "$ct_reg_cookie")
check "rubrica-registro: GET /cdr/export -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "l'esportazione CSV del registro ha il nome «Mario Rossi»" grep -qF 'Mario Rossi' /root/ui-ct-csv-reg.body
ui_status=$(api ct-csv-admin GET "/$tenant_slug/cdr/export?from=$ct_ieri&to=$ct_domani" "$acme_cookie")
check "mrossi: GET /cdr/export -> 200 senza il nome del contatto (stato $ui_status)" \
    test "$ui_status $(grep -cF 'Mario Rossi' /root/ui-ct-csv-admin.body || true)" = "200 0"

echo "-- 19. Paese del tenant: con CH il numero d'ufficio di Rossi cambia chiave; riportato a IT torna"
ui_status=$(ct_lookup ct-pa1 "%2B39021234567")
check "con IT: lookup di +39021234567 trova Mario Rossi (stato $ui_status)" \
    test "$ui_status $(ct_lookup_label ct-pa1)" = "200 Mario Rossi"
ui_status=$(ct_country CH)
check "il Paese predefinito passa a CH (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(ct_lookup ct-pa2 "%2B39021234567")
check "con CH: lookup di +39021234567 non trova più Mario Rossi (stato $ui_status)" \
    test "$ui_status $(ct_lookup_label ct-pa2)" = "200 nessuno"
ui_status=$(ct_lookup ct-pa3 "%2B4121234567")
check "con CH: lookup di +4121234567 trova Mario Rossi (stato $ui_status)" \
    test "$ui_status $(ct_lookup_label ct-pa3)" = "200 Mario Rossi"
ui_status=$(ct_country IT)
check "il Paese predefinito torna a IT (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(ct_lookup ct-pa4 "%2B39021234567")
check "con IT di nuovo: lookup di +39021234567 trova Mario Rossi (stato $ui_status)" \
    test "$ui_status $(ct_lookup_label ct-pa4)" = "200 Mario Rossi"
ui_status=$(ct_lookup ct-pa5 "021234567")
check "con IT: lookup di 021234567 (forma nazionale) trova Mario Rossi (stato $ui_status)" \
    test "$ui_status $(ct_lookup_label ct-pa5)" = "200 Mario Rossi"

echo "-- 20. isolamento: beta ha i suoi contatti (stesso numero, nome diverso); lookup e listener non mescolano i tenant"
ui_status=$(v1 ct-beta-post POST /api/v1/contacts "$beta_cookie" \
    "$(ct_json Cliente Beta "" "" "" ufficio:"02 1234567" cellulare:"06 9876543")")
check "POST /api/v1/contacts con il cookie di beta: Cliente Beta (stesso numero d'ufficio di Mario Rossi) -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(ct_lookup ct-is1 "%2B39021234567" "$beta_cookie")
check "lookup di beta per +39021234567: Cliente Beta (stato $ui_status)" test "$ui_status $(ct_lookup_label ct-is1)" = "200 Cliente Beta"
ui_status=$(ct_lookup ct-is2 "%2B393331234567" "$beta_cookie")
check "lookup di beta per il cellulare di Rossi: nessuno (stato $ui_status)" test "$ui_status $(ct_lookup_label ct-is2)" = "200 nessuno"
ui_status=$(ct_lookup ct-is3 "%2B39021234567")
check "lookup di acme per +39021234567: Mario Rossi, non Cliente Beta (stato $ui_status)" \
    test "$ui_status $(ct_lookup_label ct-is3)" = "200 Mario Rossi"
ui_status=$(v1 ct-is4 GET /api/v1/contacts "$beta_cookie")
check "beta vede un solo contatto, Cliente Beta (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-is4.body '(len(d["items"]), d["items"][0]["label"])')" = "200 (1, 'Cliente Beta')"
ui_status=$(ct_direct ct-is5 "/cnam/beta?n=%2B39021234567&c=&d=extension%3A100")
check "listener: /cnam/beta per +39021234567 -> «Cliente Beta» (stato $ui_status)" \
    test "$ui_status $(cat /root/ct-ct-is5.body)" = "200 Cliente Beta"
ui_status=$(ct_direct ct-is6 "/cnam/$tenant_slug?n=%2B39021234567&c=&d=extension%3A176")
check "listener: /cnam/$tenant_slug per lo stesso numero -> «Mario Rossi» (stato $ui_status)" \
    test "$ui_status $(cat /root/ct-ct-is6.body)" = "200 Mario Rossi"
ui_status=$(ct_direct ct-is7 "/cnam/beta?n=%2B393331234567&c=&d=extension%3A100")
check "listener: /cnam/beta per il cellulare di Rossi -> risposta vuota (stato $ui_status)" \
    test "$ui_status $(stat -c %s /root/ct-ct-is7.body)" = "200 0"
ui_status=$(ct_direct ct-is8 "/cnam/nonesiste?n=%2B39021234567&c=&d=extension%3A100")
check "listener: uno slug sconosciuto -> risposta vuota come «nessun contatto» (stato $ui_status)" \
    test "$ui_status $(stat -c %s /root/ct-ct-is8.body)" = "200 0"
check "extensions.conf: beta ha il suo context cnam e acme il proprio, ognuno chiamato solo dalle proprie rotte" \
    wait_for 30 grep -qxF "[tenant-beta-cnam]" "$ct_conf"
check "nessun Gosub verso tenant-beta-cnam nei context di acme" \
    test "$(grep -c 'Gosub(tenant-beta-cnam' "$ct_conf")" = "0"

echo "-- 21. pannello e TUI: pagine 200 con i testi, 403 senza il modulo; yggdrasil tui --raw con contacts_list, anteprima da cartella, esportazione 0600 in /var/lib/yggdrasil/exports"
ct_total_now=$(ct_total)
for ct_pagina in "/$tenant_slug/admin/contacts|Rubrica" "/$tenant_slug/admin/contacts/new|Nuovo contatto" "/$tenant_slug/admin/contacts/$ct_id_rossi|Contatto"; do
    ct_path=${ct_pagina%%|*}
    ct_title=${ct_pagina#*|}
    ct_nome="ct-pag-${ct_path//\//-}"
    ui_status=$(ui_request "$ct_nome" -H "Cookie: $acme_cookie" "$ui_base$ct_path")
    check "GET $ct_path (mrossi) -> 200 con «$ct_title» e il foglio di stile del tema (stato $ui_status)" \
        test "$ui_status $(body_has "$ct_nome" "$ct_title" /pkg/yggdrasil.css && echo trovato)" = "200 trovato"
    ui_status=$(ui_request "$ct_nome-negata" -H "Cookie: $ct_senza_cookie" "$ui_base$ct_path")
    check "GET $ct_path (senza-rubrica) -> 403 «Accesso negato» (stato $ui_status)" \
        test "$ui_status $(body_has "$ct_nome-negata" 'Accesso negato' && echo negato)" = "403 negato"
done
check "la pagina della rubrica è raggiungibile anche con il solo Elenco (200)" \
    test "$(ui_request ct-pag-elenco -H "Cookie: $ct_elenco_cookie" "$ui_base/$tenant_slug/admin/contacts")" = "200"
check "contacts_list nel canale locale: il totale è quello della v1 ($ct_total_now)" \
    test "$(ct_tui ct-tui-lista '{"op":"contacts_list","q":"","page":0}' 'r["Ok"]["total"]')" = "$ct_total_now"
ct_import_dir_creata=0
if [ ! -d "$ct_import_dir" ]; then
    install -d -o root -g yggdrasil -m 0750 "$ct_import_dir"
    ct_import_dir_creata=1
fi
python3 /root/ct-gen.py tui "$ct_tmp/rubrica-16t.csv"
install -o root -g yggdrasil -m 0640 "$ct_tmp/rubrica-16t.csv" "$ct_import_dir/rubrica-16t.csv"
check "contacts_import_path in anteprima (dry_run): 2 da creare, nulla scritto" \
    test "$(ct_tui ct-tui-anteprima '{"op":"contacts_import_path","file":"rubrica-16t.csv","mode":"aggiungi","dry_run":true}' '(r["Ok"]["created"], r["Ok"]["errors"])')" = "(2, [])"
check "dopo l'anteprima i contatti sono ancora $ct_total_now" test "$(ct_total)" = "$ct_total_now"
check "un nome con percorso è rifiutato come un file mancante" \
    grep -q 'File non disponibile' < <(ct_tui ct-tui-percorso '{"op":"contacts_import_path","file":"../rubrica-16t.csv","mode":"aggiungi","dry_run":true}' 'r')
# L'esportazione scrive nella cartella dei dati del servizio
# (/var/lib/yggdrasil/exports/<slug>/, cartelle 0700 create dal servizio),
# scrivibile con systemd (ReadWritePaths) e con OpenRC; la cartella di
# importazione resta in sola lettura per il servizio. La risposta porta il
# percorso completo; il file si toglie nella pulizia della 16t.
ct_export_dir=/var/lib/yggdrasil/exports
ct_export=$(ct_tui ct-tui-esporta '{"op":"contacts_export_path","q":""}' 'r["Ok"]["path"]')
check "contacts_export_path: l'esportazione riesce in $ct_export_dir/$tenant_slug/rubrica-AAAAMMGG-hhmmss.csv ($ct_export)" \
    grep -qE "^$ct_export_dir/$tenant_slug/rubrica-[0-9]{8}-[0-9]{6}(-[0-9]+)?\.csv$" <<<"$ct_export"
check "il file esportato è yggdrasil:yggdrasil 600" owner_mode_is "$ct_export" "yggdrasil:yggdrasil 600"
check "cartella delle esportazioni yggdrasil:yggdrasil 700" owner_mode_is "$ct_export_dir" "yggdrasil:yggdrasil 700"
check "cartella delle esportazioni di $tenant_slug yggdrasil:yggdrasil 700" \
    owner_mode_is "$ct_export_dir/$tenant_slug" "yggdrasil:yggdrasil 700"
check "il file esportato comincia con il BOM UTF-8 e l'intestazione ID;Nome;…;Note" \
    test "$(head -c 3 "$ct_export" 2>/dev/null | od -An -tx1 | tr -d ' ') $(head -n 1 "$ct_export" 2>/dev/null | tail -c +4 | tr -d '\r')" \
    = "efbbbf ID;Nome;Cognome;Azienda;Email;Ufficio;Cellulare;Casa;Fax;Altro;Note"
check "il file esportato ha una riga per contatto ($ct_total_now, le note su più righe contano una volta)" \
    test "$(python3 -c 'import csv,sys; print(sum(1 for _ in csv.reader(open(sys.argv[1], encoding="utf-8-sig", newline=""), delimiter=";")) - 1)' "$ct_export" 2>/dev/null)" = "$ct_total_now"
check "nessun file rubrica-*.csv scritto nella cartella di importazione" \
    test "$(find "$ct_import_dir" -name 'rubrica-????????-??????*.csv' 2>/dev/null | wc -l)" = "0"
rm -f "$ct_import_dir/rubrica-16t.csv"
if [ "$ct_import_dir_creata" = 1 ]; then
    rmdir "$ct_import_dir"
fi

echo "-- 22. backup: un backup manuale contiene contacts e il documento contacts di tenant_settings; il ripristino del tenant riporta contatti e impostazioni, e il nome torna"
ui_status=$(ct_mode se_manca)
check "prima del backup: caller_name se_manca (stato $ui_status)" test "$ui_status" = "200"
ct_total_backup=$(ct_total)
ui_status=$(bk_send ct-esegui POST /platform/backup/esegui)
check "POST /platform/backup/esegui -> 202 (stato $ui_status)" test "$ui_status" = "202"
ct_backup=$(json_get /root/ui-bk-ct-esegui.body 'd["nome"]')
check "il backup $ct_backup finisce entro 60 s ed è leggibile" \
    wait_for 60 bk_state_is "[(f['leggibile']) for f in d['file'] if f['nome'] == '$ct_backup'] + [(d['ultimo_esito'] or {}).get('riuscito')]" "[True, True]"
ct_age=$(bk_age_dir || true)
check "age disponibile per leggere il backup (${ct_age:-manca})" test -n "$ct_age"
grep '^AGE-SECRET-KEY-PQ-1' "$bk_keys" | head -n 1 >"$ct_tmp/identita.txt"
chmod 0600 "$ct_tmp/identita.txt"
check "decifratura del backup con l'identità della macchina" \
    "$ct_age/age" -d -i "$ct_tmp/identita.txt" -o "$ct_tmp/backup.tar.gz" "$bk_dir/$ct_backup"
rm -f "$ct_tmp/identita.txt"
tar -tzf "$ct_tmp/backup.tar.gz" >"$ct_tmp/backup.list" 2>/dev/null || true
check "il backup contiene mongo/tenant_$tenant_slug/contacts.bson" \
    test "$(grep -cxF "mongo/tenant_$tenant_slug/contacts.bson" "$ct_tmp/backup.list")" = "1"
check "contacts.bson ha i contatti (Rossi)" \
    test "$(tar -xzOf "$ct_tmp/backup.tar.gz" "mongo/tenant_$tenant_slug/contacts.bson" | grep -acF Rossi | sed 's/^[1-9][0-9]*$/si/')" = "si"
check "tenant_settings.bson ha il documento contacts con caller_name se_manca" \
    test "$(tar -xzOf "$ct_tmp/backup.tar.gz" "mongo/tenant_$tenant_slug/tenant_settings.bson" | grep -acF se_manca | sed 's/^[1-9][0-9]*$/si/')" = "si"
rm -f "$ct_tmp/backup.tar.gz"
check "si cancellano tutti i contatti di acme" ct_delete_all "$acme_cookie"
check "senza contatti il context tenant-$tenant_slug-cnam sparisce, entro 30 s" wait_for 30 ct_conf_lacks_cnam
ui_status=$(ct_mode mai)
check "caller_name portato a mai prima del ripristino (stato $ui_status)" test "$ui_status" = "200"
ct_t=$(date +%s)
ui_status=$(bk_send ct-ripristina POST "/platform/backup/file/$ct_backup/ripristina" '{"tenant":"acme"}')
check "POST /platform/backup/file/$ct_backup/ripristina {\"tenant\":\"acme\"} -> 200 (stato $ui_status: $(head -c 300 /root/ui-bk-ct-ripristina.body))" \
    test "$ui_status" = "200"
ct_admin_ok() {
    bk_login_admin && [ "$(v1 ct-ripr-lista GET /api/v1/contacts "$acme_cookie")" = "200" ]
}
check "il tenant torna attivo e l'amministratore entra entro 60 s" wait_for 60 ct_admin_ok
check "reload riuscito dopo il ripristino, entro 60 s" wait_for 60 reload_ok_since "$ct_t"
check "dopo il ripristino i contatti sono di nuovo $ct_total_backup" test "$(ct_total)" = "$ct_total_backup"
v1 ct-ripr-rossi GET "/api/v1/contacts/$ct_id_rossi" "$acme_cookie" >/dev/null
check "Mario Rossi è tornato con lo stesso id, l'email e le note" \
    test "$(json_get /root/ui-ct-ripr-rossi.body '(d["email"], d["notes"], [n["number"] for n in d["numbers"]])')" = "$ct_rossi_dati"
ui_status=$(v1 ct-ripr-imp GET /api/v1/contacts/settings "$acme_cookie")
check "caller_name è tornato se_manca (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-ct-ripr-imp.body 'd["caller_name"]')" = "200 se_manca"
check "il context tenant-$tenant_slug-cnam segue i contatti ripristinati, entro 60 s" wait_for 60 ct_conf_has_cnam
check "il telefono di 176 si registra di nuovo" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$ca_user_176" -au "$ca_user_176" -ap "$ca_pass_176" \
    -key contact_port "$ct_port1" -p "$ct_port1" -m 1 "$pbx"
check "dopo il ripristino il nome arriva ancora: da $ct_num_rossi senza nome «Mario Rossi» (se_manca), entro 60 s" \
    wait_for 60 ct_name_is "Mario Rossi" "$ct_did1" "$ct_num_rossi" - "$ct_port1"
ui_status=$(ct_mode sempre)
check "caller_name riportato a sempre (stato $ui_status)" test "$ui_status" = "200"

echo "-- 17. configurazione invariata: tolti tutti i contatti (anche quelli di beta) extensions.conf torna identico a prima del primo contatto"
check "si cancellano tutti i contatti di beta" ct_delete_all "$beta_cookie"
check "si cancellano tutti i contatti di acme" ct_delete_all "$acme_cookie"
ct_t=$(date +%s)
check "senza contatti extensions.conf non ha più nessun context cnam, entro 30 s" wait_for 30 ct_conf_lacks_cnam
check "e nemmeno quello di beta" wait_for 30 not grep -qF "tenant-beta-cnam" "$ct_conf"
check "reload riuscito dopo l'ultima cancellazione, entro 60 s" wait_for 60 reload_ok_since "$ct_t"
sleep 2
ct_sha_after=$(ct_conf_sha)
if [ "$ct_sha_after" != "$ct_sha_before" ]; then
    echo "diff di extensions.conf fra prima del primo contatto e adesso:"
    grep -v '^; yggdrasil: generato il ' "$ct_conf" | diff "$ct_tmp/extensions-prima.conf" - | head -60
fi
check "extensions.conf (senza la riga della data) ha lo stesso SHA-256 di prima del primo contatto (${ct_sha_after:0:12})" \
    test "$ct_sha_after" = "$ct_sha_before"
check "dopo l'ultimo contatto cancellato la chiamata dal numero di Rossi tiene il nome del provider" \
    test "$(ct_call "$ct_did1" "$ct_num_rossi" "$ct_provider_name" "$ct_port1")" = "$ct_provider_name"

echo "-- 23. riservatezza: nomi, numeri, email e chiave del listener assenti dal log del servizio, da audit_log e dal log di Asterisk; azioni di audit presenti"
ct_key=$(ct_var_get YGG_LOOKUP_KEY)
check "la chiave del listener è letta da Asterisk (32 byte in esadecimale)" grep -qE '^[0-9a-f]{64}$' <<<"$ct_key"
check "audit_log di acme e platform_audit letti da MongoDB" mongo_rec prov-registri
for ct_azione in contact.create contact.update contact.delete contacts.delete contacts.import contacts.export contacts.settings; do
    check "audit_log di acme: $ct_azione" grep -q "^acme .*\"action\":\"$ct_azione\"" "$rec_relay_file"
done
ct_segreti=("Mario Rossi" "D'Amico" "Nicolò" "Acme Spa" "Carla Verdi" "Cliente Beta" "mario.rossi@example.test" "02 1234567" "+39 333 1234567" "$ct_key")
ct_etichette=("il nome Mario Rossi" "il cognome D'Amico" "il nome Nicolò" "l'azienda Acme Spa" "il nome Carla Verdi" "il nome Cliente Beta" "l'email di Rossi" "il numero 02 1234567" "il cellulare +39 333 1234567" "la chiave del listener")
for i in "${!ct_segreti[@]}"; do
    check "${ct_etichette[$i]}: assente da audit_log e platform_audit" not grep -qF -- "${ct_segreti[$i]}" "$rec_relay_file"
    check "${ct_etichette[$i]}: assente dal log del servizio" absent_from_logs "${ct_segreti[$i]}"
    check "${ct_etichette[$i]}: assente da asterisk.log (verbosità predefinita)" not grep -qF -- "${ct_segreti[$i]}" /var/log/yggdrasil/asterisk.log
done
check "nessun URL del listener nel log di Asterisk contiene un nome o una chiave" \
    test "$(grep -F '/cnam/' /var/log/yggdrasil/asterisk.log | grep -cE 'Rossi|Amico|Nicol|Acme%20Spa|Verdi|Cliente|X-Ygg-Key' || true)" = "0"

echo "-- pulizia della 16t: rotte, interni, file di prova"
ct_t=$(date +%s)
ui_status=$(api ct-x1 DELETE "/$tenant_slug/outbound-routes/ct16tu" "$acme_cookie")
check "DELETE rotta in uscita ct16tu (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
for ct_rotta in ct16t ct16t2; do
    ui_status=$(api ct-x2 DELETE "/$tenant_slug/inbound-routes/$ct_rotta" "$acme_cookie")
    check "DELETE rotta in entrata $ct_rotta (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
for x in 176 177; do
    ui_status=$(api ct-x3 DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$ct_t"
check "nessun file di prova rimasto in $ct_import_dir" test "$(find "$ct_import_dir" -name 'rubrica-*' 2>/dev/null | wc -l)" = "0"
case "$ct_export" in
    "$ct_export_dir/$tenant_slug/rubrica-"*.csv) rm -f -- "$ct_export" ;;
esac
check "nessun file esportato rimasto in $ct_export_dir/$tenant_slug" \
    test "$(find "$ct_export_dir/$tenant_slug" -name 'rubrica-*' 2>/dev/null | wc -l)" = "0"
rm -rf "$ct_tmp" "$ct_pwn"
rm -f /root/ct-* /root/ui-ct-* /root/ui-bk-ct-* /root/tui-ct-*

else
    skip_section 16t
fi
if want 16u; then
echo "== 16u. contatti personali: migrazione 19, accesso senza moduli, legame utente-interno, CRUD e isolamento fra utenti, l'amministratore non legge, nome personale prima di quello condiviso (solo personale, scelta spenta, ring group, regola d'orario, opzioni), registro e chiamate attive, configurazione invariata, limiti, CSV, cancella tutti, interno cancellato, utente rimosso, backup, pannello e TUI, isolamento fra tenant, riservatezza"
# Spec dei contatti personali (Fase 3, pezzo 7), §18 (sezione scritta dal
# Task 7 del piano): gira dopo la 16t e prima dei controlli finali; chiede
# solo la 16c (tenant acme e beta, trunk prov approvato, telefoni SIPp,
# sessioni). Usa gli aiuti della 16t (ct_call, ct_json, ct_mode, ct_tui,
# ct_conf_sha, ct_var_get…) e quelli delle sezioni 16d, 16e, 16i, 16l e 16n
# che usa anche la 16t (fn_call, tui_*, ca_phone, ca_did, rec_login, bk_*):
# sono funzioni e assegnazioni letterali, le definisce anche skip_section.
# Gli script python3 e i file CSV sono generati qui (il container del sistema
# non vede packaging/test/sipp, montato solo nei container SIPp).
#
# Interni 178 (porta 5178), 179 (porta 5179), 180 (postazione, senza
# telefono) e 181 (senza rotte, creato e cancellato nel caso 18); ring group
# rg16u (178 e 179, tutti insieme); rotte in entrata ct16u (DID 0612000178 ->
# 178), ct16u2 (DID 0612000179 -> 179, con la regola dell'orario pc16usempre
# verso 178 accesa e spenta nel caso 11) e ct16u3 (DID 0612000180 -> rg16u);
# utenti pc178 e pc179 senza ruoli e pc16u-registro (Cdr, PersonalData e
# ActiveCalls: Lettura, per leggere i nomi nel registro e nelle chiamate
# attive) creati con mongosh (mongo_rec personali-utenti). Verificati liberi
# nell'intero script: 178 è della 16s e 180 e 181 della 16n, che li
# cancellano nella loro pulizia; nessun'altra sezione usa 179, le porte
# 5178-5181, i DID 0612000178-0612000180, rg16u, ct16u, ct16u2, ct16u3,
# pc16usempre, pc178, pc179, pc16u-registro né il prefisso pc_ delle
# variabili e dei file di questa sezione.
#
# Scostamenti dalla spec (§18):
# - ordine: 1-12, 14, 13 (la configurazione invariata vuole zero contatti
#   condivisi: il contatto condiviso dei casi 7-14 si cancella prima), 15-23;
# - caso 14: le chiamate attive si leggono durante una chiamata uguale a
#   quella del caso 7, lunga 8 s;
# - caso 19: dopo il riavvio i telefoni di 178 e 179 si registrano di nuovo
#   e l'amministratore e pc178 rientrano;
# - caso 22: beta non ha trunk (16c punto 9): niente chiamata SIP verso un
#   DID di beta; l'isolamento del nome si prova con richieste dirette al
#   listener (chiave vera letta da Asterisk via ARI) per /cnam/beta con le
#   destinazioni extension:178 ed extension:100 di beta.
pc_tmp=/var/tmp/pc16u
pc_did1=0612000178
pc_did2=0612000179
pc_did3=0612000180
pc_port178=5178
pc_port179=5179
pc_num=027654321
pc_num_only=065432178
pc_num179=065432179
pc_provider="Provider SRL"
pc_studio="Studio Bianchi"
pc_shared="Centralino Bianchi"
pc_ditta="Ditta Personale"
pc_verdini="Fornitore Verdini"
pc_email=studio.bianchi@example.test
rm -rf "$pc_tmp"
mkdir -p "$pc_tmp"

# pc_total <cookie>: il numero dei propri contatti personali (GET
# /api/v1/me/contacts, tutte le pagine).
pc_total() {
    v1_count pc-totale /api/v1/me/contacts "$1"
}
# pc_post <nome> <cookie> <JSON>: POST /api/v1/me/contacts; stampa il codice
# HTTP.
pc_post() {
    v1 "$1" POST /api/v1/me/contacts "$2" "$3"
}
# pc_id <nome>: l'id del contatto nella risposta di pc_post.
pc_id() {
    json_get "/root/ui-$1.body" 'd["id"]'
}
# pc_labels <cookie>: le etichette dei propri contatti (prima pagina), una per riga.
pc_labels() {
    v1 pc-etichette GET /api/v1/me/contacts "$1" >/dev/null
    json_get /root/ui-pc-etichette.body '"\n".join(i["label"] for i in d["items"])'
}
# pc_import <nome> <cookie> <modo> <dry_run> <file>: POST
# /api/v1/me/contacts/import (corpo text/csv); con
# pc_import_path=/$tenant_slug/me/contacts/import usa la rotta interna del
# pannello. Stampa il codice HTTP, corpo in /root/ui-<nome>.body.
pc_import_path=/api/v1/me/contacts/import
pc_import() {
    ui_request "$1" -X POST -H "Cookie: $2" -H 'Content-Type: text/csv' \
        --data-binary "@$5" "$ui_base$pc_import_path?mode=$3&dry_run=$4"
    head -c 300 "/root/ui-$1.body" | sed "s/^/   | $1: /" >&2 || true
    echo >&2
}
# pc_link <nome> <interno> <id dell'utente|null> [cookie]: PUT
# /extensions/<interno>/user (di default come mrossi); stampa il codice HTTP.
pc_link() {
    local body='{"user_id":null}'
    [ "$3" = null ] || body="{\"user_id\":\"$3\"}"
    api_json "$1" PUT "/$tenant_slug/extensions/$2/user" "${4:-$acme_cookie}" "$body"
}
# pc_ext_user <interno>: lo username legato nel dettaglio dell'interno, o «nessuno».
pc_ext_user() {
    api pc-dettaglio GET "/$tenant_slug/extensions/$1" "$acme_cookie" >/dev/null
    json_get /root/ui-pc-dettaglio.body 'd["user"]["username"] if d.get("user") else "nessuno"'
}
# pc_me_ext <cookie>: il numero dell'interno in GET /api/v1/me, o «nessuno».
pc_me_ext() {
    v1 pc-me GET /api/v1/me "$1" >/dev/null
    json_get /root/ui-pc-me.body 'd["extension"] or "nessuno"'
}
# pc_choice <cookie> <true|false>: PATCH /api/v1/me/settings; stampa il
# codice HTTP.
pc_choice() {
    v1 pc-scelta PATCH /api/v1/me/settings "$1" "{\"caller_name\":$2}"
}
# pc_lookups: le ricerche del listener finite con un nome o senza (hits + misses).
pc_lookups() {
    v1 pc-contatori GET /api/v1/contacts/settings "$acme_cookie" >/dev/null
    json_get /root/ui-pc-contatori.body 'd["lookup"]["hits"] + d["lookup"]["misses"]'
}
# pc_page <nome> <percorso> <cookie>: una pagina del pannello (Accept:
# text/html, come il browser); stampa il codice HTTP.
pc_page() {
    ui_request "$1" -H "Cookie: $3" -H 'Accept: text/html,application/xhtml+xml' "$ui_base$2"
}
# pc_login <nome> <utente>: login con la password di mrossi; stampa il cookie.
pc_login() {
    rec_login "$1" "$tenant_slug" "$2"
}
# pc_from <nome del sipp>: il nome nel From dell'INVITE ricevuto dal telefono.
pc_from() {
    sipp_relay tel invite-from "$1" 2>/dev/null | sed -n 's/^   | From: *"\(.*\)" *<.*/\1/p' | head -n 1 || true
}
# pc_rg_call <numero>: il provider chiama $pc_did3 (ring group rg16u) senza
# nome; 178 risponde, 179 squilla e riceve il CANCEL. Stampa
# «<nome visto da 178>|<nome visto da 179>» o CHIAMATA-FALLITA.
pc_rg_call() {
    local status=0
    {
        sipp_relay tel start pc-uas178 -sf /sipp/uas.xml -p "$pc_port178" -m 1 &&
            sipp_relay tel start pc-uas179 -sf /sipp/uas-ring.xml -p "$pc_port179" -m 1 &&
            sipp_relay prov start pc-prov -sf /sipp/contacts16t/call-from.xml -s "$pc_did3" \
                -key caller "$1" -key fromname ' ' -d 1000 -m 1 "$pbx" &&
            sipp_relay prov wait pc-prov 30 &&
            sipp_relay tel wait pc-uas178 15 &&
            sipp_relay tel wait pc-uas179 15
    } >/root/pc-call.log 2>&1 || status=$?
    if [ "$status" != 0 ]; then
        sed 's/^/   /' /root/pc-call.log >&2
        for x in pc-uas178 pc-uas179; do sipp_relay tel stop "$x" >/dev/null 2>&1 || true; done
        sipp_relay prov stop pc-prov >/dev/null 2>&1 || true
        echo CHIAMATA-FALLITA
        return 0
    fi
    echo "$(pc_from pc-uas178)|$(pc_from pc-uas179)"
}
# pc_direct <nome> <percorso e query>: GET diretto al listener vero con la
# chiave giusta (passata a curl sullo stdin); stampa il codice HTTP, corpo in
# /root/pc-<nome>.body.
pc_direct() {
    printf 'header = "X-Ygg-Key: %s"\n' "$(ct_var_get YGG_LOOKUP_KEY)" |
        curl -s -o "/root/pc-$1.body" -w '%{http_code}' --max-time 5 -K - "$pc_real$2" || true
}
# pc_tui_raw <nome> <JSON dell'operazione>: una chiamata nel canale come
# mrossi; l'output resta in /root/tui-<nome>.out.
pc_tui_raw() {
    tui_input "$1" "$ca_tenant_login" "{\"Call\":{\"id\":1,\"op\":$2}}"
    tui_raw "$1" "$tui_bin" tui --raw >/dev/null
}
# pc_cdr <nome>: la prima pagina del registro letta da pc16u-registro (Cdr e
# PersonalData); stampa il codice HTTP.
pc_cdr() {
    ct_cdr_fetch "$1" "$pc_reg_cookie" ""
}
pc_cdr_in_once() {
    [ "$(pc_cdr pc-cdr)" = "200" ] && python3 /root/pc-cdr.py /root/ui-pc-cdr.body "$@" >/root/pc-cdr.out
}
# pc_cdr_wait <DID> <nome> <id del contatto condiviso|->: aspetta il record
# in entrata (20 s); se manca stampa i record visti.
pc_cdr_wait() {
    wait_for 20 pc_cdr_in_once "$@" || { cat /root/pc-cdr.out; return 1; }
}
# pc_state <id>: contatti personali, scelte e legami dell'utente in MongoDB.
pc_state() {
    mongo_rec personali-stato "$1" && cat "$rec_relay_file"
}
pc_reregister() {
    local user="ca_user_$1" pass="ca_pass_$1" port="pc_port$1"
    sipp_relay tel run 30 -sf /sipp/register.xml -s "${!user}" -au "${!user}" -ap "${!pass}" \
        -key contact_port "${!port}" -p "${!port}" -m 1 "$pbx"
}

# I file CSV di prova (casi 5, 15 e 16), UTF-8 con BOM e «;».
cat >/root/pc-gen.py <<'PYEOF'
import csv
import sys

mode, out = sys.argv[1], sys.argv[2]
if mode == "id":
    # id <id>: una riga che aggiorna il contatto con quell'ID.
    rows = [["ID", "Nome", "Cognome"], [sys.argv[3], "Altrui", "Sedici"]]
elif mode == "righe":
    # righe <n>: n contatti senza numeri.
    rows = [["Nome", "Cognome"]] + [["Riga", "Contatto%05d" % i] for i in range(int(sys.argv[3]))]
elif mode == "grande":
    # Poco oltre 1 MiB.
    with open(out, "w", encoding="utf-8-sig", newline="") as f:
        f.write("Nome;Cognome;Note\n")
        size, i = 0, 0
        while size < 1024 * 1024 + 2048:
            line = "Grande;Contatto%07d;%s\n" % (i, "x" * 200)
            f.write(line)
            size += len(line)
            i += 1
    sys.exit(0)
else:
    sys.exit(2)
with open(out, "w", encoding="utf-8-sig", newline="") as f:
    csv.writer(f, delimiter=";").writerows(rows)
PYEOF
# Controlli sul registro (caso 14).
cat >/root/pc-cdr.py <<'PYEOF'
import json
import sys

# <file> <DID> <nome> <id del contatto|->: una chiamata in entrata al DID con
# quel nome e quel contatto.
path, did, name, contact = sys.argv[1:5]
rows = json.load(open(path))["rows"]
wanted = None if contact == "-" else contact
found = [r for r in rows if r["direction"] == "Entrata" and r["callee"]["number"] == did
         and r["caller"]["name"] == name and r["caller"].get("contact") == wanted]
if not found:
    print("   nessun record adatto; ultimi:", [(r["direction"], r["caller"]["number"], r["caller"]["name"],
          r["caller"].get("contact"), r["callee"]["number"]) for r in rows[:8]])
    sys.exit(1)
PYEOF

echo "-- 0. preparazione: utenti pc178, pc179 e pc16u-registro, interni 178, 179 e 180 (postazione), orario, ring group rg16u, rotte ct16u, ct16u2 e ct16u3, SHA-256 di extensions.conf prima del primo legame"
pc_time=$(date +%s)
check "utenti pc178 e pc179 (senza ruoli) e pc16u-registro creati in MongoDB" mongo_rec personali-utenti
sed 's/^/   | /' "$rec_relay_file"
pc_id178=$(sed -n 's/^personali-utenti-creati pc178=\([^ ]*\) .*/\1/p' "$rec_relay_file")
pc_id179=$(sed -n 's/^personali-utenti-creati .* pc179=\([^ ]*\)$/\1/p' "$rec_relay_file")
check "id di pc178 e pc179 letti" test -n "$pc_id178" -a -n "$pc_id179"
pc_reg_cookie=$(pc_login pc-login-registro pc16u-registro || true)
check "login di pc16u-registro (Cdr, PersonalData, ActiveCalls e Contacts: Lettura)" test -n "$pc_reg_cookie"
check "nessun contatto condiviso in acme (la 16t li cancella tutti)" test "$(ct_total)" = "0"
check "interno 178 creato e registrato (porta $pc_port178)" ca_phone 178 "$pc_port178"
check "interno 179 creato e registrato (porta $pc_port179)" ca_phone 179 "$pc_port179"
ui_status=$(api pc-int-180 POST "/$tenant_slug/extensions" "$acme_cookie" 'number=180&display_name=Postazione+16u')
check "POST interno 180 -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api pc-opz-180 PUT "/$tenant_slug/extensions/180/options" "$acme_cookie" 'hot_desk=true&max_devices=1')
check "PUT /extensions/180/options hot_desk=true -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api_json pc-orario POST "/$tenant_slug/schedules" "$acme_cookie" \
    '{"name":"pc16usempre","rules":[{"months":[1,2,3,4,5,6,7,8,9,10,11,12]}]}')
check "POST /schedules pc16usempre (tutti i mesi) -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api_json pc-rg POST "/$tenant_slug/ring-groups" "$acme_cookie" \
    '{"name":"rg16u","strategy":"all","members":[{"extension":"178"},{"extension":"179"}],"ring_s":15,"no_answer":{"kind":"hangup","number":""}}')
check "POST /ring-groups rg16u (178 e 179 tutti insieme) -> 201 (stato $ui_status: $(head -c 200 /root/ui-pc-rg.body))" \
    test "$ui_status" = "201"
check "rotta ct16u: DID $pc_did1 -> 178" ca_did ct16u "$pc_did1" extension 178
check "rotta ct16u2: DID $pc_did2 -> 179" ca_did ct16u2 "$pc_did2" extension 179
check "rotta ct16u3: DID $pc_did3 -> ring group rg16u" ca_did ct16u3 "$pc_did3" ring_group rg16u
check "reload riuscito dopo la preparazione, entro 30 s" wait_for 30 reload_ok_since "$pc_time"
check "il servizio ha scritto YGG_LOOKUP e YGG_LOOKUP_KEY in Asterisk via ARI (entro 60 s)" wait_for 60 ct_lookup_published
pc_real=$(ct_var_get YGG_LOOKUP)
check "YGG_LOOKUP è http://127.0.0.1:<porta>" grep -qE '^http://127\.0\.0\.1:[0-9]+$' <<<"$pc_real"
check "senza contatti condivisi né legami extensions.conf non ha tenant-$tenant_slug-cnam" ct_conf_lacks_cnam
sleep 2
pc_sha0=$(ct_conf_sha)
grep -v '^; yggdrasil: generato il ' "$ct_conf" > /root/extensions-prima-16u.conf
check "SHA-256 di extensions.conf prima del primo legame (senza la riga della data: ${pc_sha0:0:12})" test -n "$pc_sha0"

echo "-- 1. migrazione 19: indici di personal_contacts ed extensions, seed delle ACL ancora alla versione 8 (più la 9 e la 10 della Fase 4)"
check "versioni di migrazione e indici letti da MongoDB" mongo_rec personali-seed
sed 's/^/   | /' "$rec_relay_file"
check "migrazioni della telefonia fino alla 19" grep -qE '^migrazioni yggdrasil-telephony (.*,)?19(,.*)?$' "$rec_relay_file"
check "seed ACL ancora alla versione 8 più la 9 e la 10 (moduli Users e Applications della Fase 4)" grep -qE '^migrazioni yggdrasil-acl (.*,)?8,9,10$' "$rec_relay_file"
check "indice di personal_contacts { owner, numbers.key }" \
    grep -qF 'indice personal_contacts {"owner":1,"numbers.key":1} ' "$rec_relay_file"
check "indice di personal_contacts { owner, sort_key, _id }" \
    grep -qF 'indice personal_contacts {"owner":1,"sort_key":1,"_id":1} ' "$rec_relay_file"
check "indice di extensions { user_id } unico e parziale (solo stringhe)" \
    grep -qxF 'indice extensions {"user_id":1} unique=true partial={"user_id":{"$type":"string"}}' "$rec_relay_file"

echo "-- 2. accesso senza moduli: pc178 atterra su «I miei contatti», /me senza interno, 403 su rubrica e interni, 401 senza sessione"
pc_cookie178=$(pc_login pc-login-178 pc178 || true)
check "login di pc178 (nessun ruolo) -> 303 con il cookie" test -n "$pc_cookie178"
check "il login di pc178 porta a /$tenant_slug/admin/me/contacts ($(header_values pc-login-178 location))" \
    test "$(header_values pc-login-178 location)" = "/$tenant_slug/admin/me/contacts"
pc_cookie179=$(pc_login pc-login-179 pc179 || true)
check "login di pc179 (nessun ruolo)" test -n "$pc_cookie179"
ui_status=$(pc_page pc-pagina-178 "/$tenant_slug/admin/me/contacts" "$pc_cookie178")
check "pagina /$tenant_slug/admin/me/contacts di pc178 -> 200 con «I miei contatti», «Nessun interno collegato» e la nota di riservatezza (stato $ui_status)" \
    test "$ui_status $(body_has pc-pagina-178 'I miei contatti' 'Nessun interno collegato' 'Questi contatti li vedi solo tu.' /pkg/yggdrasil.css && echo trovato)" = "200 trovato"
ui_status=$(v1 pc-me178 GET /api/v1/me "$pc_cookie178")
pc_status2=$(v1 pc-me178-scelte GET /api/v1/me/settings "$pc_cookie178")
check "GET /api/v1/me e /api/v1/me/settings di pc178 -> 200: username pc178, extension null, caller_name true (stati $ui_status e $pc_status2)" \
    test "$ui_status $pc_status2 $(json_get /root/ui-pc-me178.body '(d["id"] == "'"$pc_id178"'", d["username"], d["extension"])') $(json_get /root/ui-pc-me178-scelte.body 'd["caller_name"]')" \
    = "200 200 (True, 'pc178', None) True"
ui_status=$(v1 pc-lista0 GET /api/v1/me/contacts "$pc_cookie178")
check "GET /api/v1/me/contacts di pc178 -> 200 vuoto (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-lista0.body '(d["items"], d["next_cursor"])')" = "200 ([], None)"
ui_status=$(v1 pc-rubrica178 GET /api/v1/contacts "$pc_cookie178")
check "pc178: GET /api/v1/contacts -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(api pc-interni178 GET "/$tenant_slug/extensions" "$pc_cookie178")
check "pc178: GET /$tenant_slug/extensions -> 403 (stato $ui_status)" test "$ui_status" = "403"
for pc_rotta in "GET /me" "PATCH /me/settings" "GET /me/contacts" "POST /me/contacts" \
    "GET /me/contacts/ffffffffffffffffffffffff" "PATCH /me/contacts/ffffffffffffffffffffffff" \
    "DELETE /me/contacts/ffffffffffffffffffffffff" "POST /me/contacts/bulk-delete" "POST /me/contacts/delete-all" \
    "GET /me/contacts/lookup?number=027654321" "GET /me/contacts/export" "POST /me/contacts/import?mode=aggiungi&dry_run=true"; do
    pc_metodo=${pc_rotta%% *}
    pc_dati=()
    case "$pc_metodo" in POST | PATCH) pc_dati=(--data '{}') ;; esac
    ui_status=$(ui_request pc-anonimo -X "$pc_metodo" -H 'Content-Type: application/json' \
        "${pc_dati[@]}" "$ui_base/api/v1${pc_rotta#* }")
    check "senza sessione: ${pc_rotta%% *} /api/v1${pc_rotta#* } -> 401 (stato $ui_status)" test "$ui_status" = "401"
done

echo "-- 3. legame: l'amministratore lega pc178 a 178; 409 per pc178 su 179 e per pc179 su 178, 422 per la postazione e l'utente inesistente, 403 senza Extensions; nome e opzioni di 178 non toccano il legame"
pc_t=$(date +%s)
ui_status=$(pc_link pc-lega178 178 "$pc_id178")
check "PUT /extensions/178/user pc178 -> 200 con il legame (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-lega178.body '(d["number"], d["user"]["username"])')" = "200 ('178', 'pc178')"
check "GET /me di pc178 mostra l'interno 178" test "$(pc_me_ext "$pc_cookie178")" = "178"
check "il dettaglio di 178 mostra pc178 (username e display_name)" \
    test "$(pc_ext_user 178) $(json_get /root/ui-pc-dettaglio.body 'd["user"]["display_name"]')" = "pc178 Paola Conti"
check "il legame rigenera: extensions.conf ha tenant-$tenant_slug-cnam entro 30 s" wait_for 30 ct_conf_has_cnam
check "reload riuscito dopo il legame, entro 30 s" wait_for 30 reload_ok_since "$pc_t"
check "extensions.conf: un Gosub con extension:178 (rotta ct16u)" \
    grep -qF "Gosub(tenant-$tenant_slug-cnam,s,1(extension:178))" "$ct_conf"
check "extensions.conf: un Gosub con ring_group:rg16u (rotta ct16u3)" \
    grep -qF "Gosub(tenant-$tenant_slug-cnam,s,1(ring_group:rg16u))" "$ct_conf"
check "la subroutine ha la guardia YGG_CNAM" \
    grep -qF 'YGG_CNAM' < <(sed -n "/^\[tenant-$tenant_slug-cnam\]/,/^$/p" "$ct_conf")
ui_status=$(pc_link pc-lega-doppio 179 "$pc_id178")
check "PUT /extensions/179/user pc178 (già su 178) -> 409 «Utente già legato all'interno 178» (stato $ui_status)" \
    test "$ui_status $(cat /root/ui-pc-lega-doppio.body)" = "409 Utente già legato all'interno 178"
ui_status=$(pc_link pc-lega-occupato 178 "$pc_id179")
check "PUT /extensions/178/user pc179 (178 già legato a pc178) -> 409 «Interno già legato a un altro utente» (stato $ui_status: $(head -c 200 /root/ui-pc-lega-occupato.body))" \
    test "$ui_status $(cat /root/ui-pc-lega-occupato.body)" = "409 Interno già legato a un altro utente"
check "178 resta legato a pc178" test "$(pc_ext_user 178)" = "pc178"
ui_status=$(pc_link pc-lega-postazione 180 "$pc_id179")
check "PUT /extensions/180/user (postazione) -> 422 «Una postazione condivisa non si lega a un utente» (stato $ui_status)" \
    test "$ui_status $(cat /root/ui-pc-lega-postazione.body)" = "422 Una postazione condivisa non si lega a un utente"
ui_status=$(pc_link pc-lega-ignoto 179 inesistente-16u)
check "PUT /extensions/179/user con un utente inesistente -> 422 «Utente inesistente» (stato $ui_status)" \
    test "$ui_status $(cat /root/ui-pc-lega-ignoto.body)" = "422 Utente inesistente"
ui_status=$(pc_link pc-lega-interno-ignoto 999 "$pc_id179")
check "PUT /extensions/999/user (interno inesistente) -> 404 (stato $ui_status)" test "$ui_status" = "404"
ui_status=$(pc_link pc-lega-se 179 "$pc_id179" "$pc_cookie179")
check "pc179 (senza Extensions) prova a legarsi a 179 -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(api pc-legabili-179 GET "/$tenant_slug/extensions/linkable-users" "$pc_cookie179")
check "pc179: GET /extensions/linkable-users -> 403 (stato $ui_status)" test "$ui_status" = "403"
check "179 non ha un utente legato" test "$(pc_ext_user 179)" = "nessuno"
ui_status=$(api pc-legabili GET "/$tenant_slug/extensions/linkable-users" "$acme_cookie")
check "GET /extensions/linkable-users -> 200: pc178 su 178, pc179 libero, solo id, username, display_name ed extension (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-legabili.body '([(u["username"], u["extension"]) for u in d if u["username"] in ("pc178", "pc179")], sorted(set(k for u in d for k in u)))')" \
    = "200 ([('pc178', '178'), ('pc179', None)], ['display_name', 'extension', 'id', 'username'])"
pc_t=$(date +%s)
ui_status=$(api pc-nome178 PUT "/$tenant_slug/extensions/178" "$acme_cookie" 'display_name=Paola+Conti+16u')
check "PUT /extensions/178 (nome) -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api pc-opz178 PUT "/$tenant_slug/extensions/178/options" "$acme_cookie" \
    'class_of_service=&max_devices=2&hot_desk=false&can_record_sounds=false')
check "PUT /extensions/178/options -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "dopo nome e opzioni 178 è ancora legato a pc178" test "$(pc_ext_user 178)" = "pc178"
check "reload riuscito dopo le modifiche di 178, entro 30 s" wait_for 30 reload_ok_since "$pc_t"

echo "-- 4. CRUD personale: «$pc_studio» con +39 02 7654321, PATCH con le sole note, rifiuti 422; i contatti personali non cambiano extensions.conf"
pc_sha_link=$(ct_conf_sha)
ui_status=$(pc_post pc-studio "$pc_cookie178" "$(ct_json Studio Bianchi "" "$pc_email" "Nota personale 16u" ufficio:"+39 02 7654321")")
check "POST /api/v1/me/contacts «$pc_studio» (+39 02 7654321) -> 201 senza duplicati (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-studio.body '([n["e164"] for n in d["numbers"]], d["duplicates"])')" = "201 (['+39027654321'], [])"
pc_id_studio=$(pc_id pc-studio)
check "l'id è di 24 cifre esadecimali" grep -qE '^[0-9a-f]{24}$' <<<"$pc_id_studio"
ui_status=$(v1 pc-note PATCH "/api/v1/me/contacts/$pc_id_studio" "$pc_cookie178" '{"notes":"Nota personale 16u aggiornata"}')
check "PATCH con le sole note -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(v1 pc-studio-dopo GET "/api/v1/me/contacts/$pc_id_studio" "$pc_cookie178")
check "dopo il PATCH parziale numero ed email restano, le note cambiano" \
    test "$ui_status $(json_get /root/ui-pc-studio-dopo.body '([n["number"] for n in d["numbers"]], d["email"], d["notes"])')" \
    = "200 (['+39 02 7654321'], '$pc_email', 'Nota personale 16u aggiornata')"
ui_status=$(pc_post pc-422-vuoto "$pc_cookie178" '{"email":"a@example.test","numbers":[]}')
check "POST senza nome, cognome né azienda -> 422 sul campo first_name (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-422-vuoto.body 'd["error"]["field"]')" = "422 first_name"
ui_status=$(pc_post pc-422-numero "$pc_cookie178" '{"first_name":"Prova","numbers":[{"type":"ufficio","number":"12a"}]}')
check "POST con il numero 12a -> 422 sul campo numbers (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-422-numero.body 'd["error"]["field"]')" = "422 numbers"
pc_nove=$(python3 -c 'import json; print(json.dumps({"first_name": "Prova", "numbers": [{"type": "altro", "number": "+390600%04d" % i} for i in range(9)]}))')
ui_status=$(pc_post pc-422-nove "$pc_cookie178" "$pc_nove")
check "POST con 9 numeri -> 422 sul campo numbers (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-422-nove.body 'd["error"]["field"]')" = "422 numbers"
ui_status=$(pc_post pc-422-email "$pc_cookie178" '{"first_name":"Prova","email":"senza-chiocciola"}')
check "POST con un'email senza @ -> 422 sul campo email (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-422-email.body 'd["error"]["field"]')" = "422 email"
ui_status=$(pc_post pc-422-ctrl "$pc_cookie178" '{"first_name":"Pro\u0007va"}')
check "POST con un carattere di controllo nel nome -> 422 sul campo first_name (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-422-ctrl.body 'd["error"]["field"]')" = "422 first_name"
check "i rifiuti non hanno scritto nulla: pc178 ha un solo contatto" test "$(pc_total "$pc_cookie178")" = "1"
sleep 3
check "creare un contatto personale non cambia extensions.conf (SHA-256 uguale a dopo il legame)" \
    test "$(ct_conf_sha)" = "$pc_sha_link"

echo "-- 5. isolamento fra utenti: pc179 con l'id di pc178 ha lo stesso 404 di un id inesistente; cancellazione multipla 0; elenco, esportazione e CSV"
pc_ignoto=ffffffffffffffffffffffff
for pc_metodo in GET PATCH DELETE; do
    if [ "$pc_metodo" = PATCH ]; then
        s1=$(v1 pc-altrui PATCH "/api/v1/me/contacts/$pc_id_studio" "$pc_cookie179" '{"notes":"intruso"}')
        s2=$(v1 pc-ignoto PATCH "/api/v1/me/contacts/$pc_ignoto" "$pc_cookie179" '{"notes":"intruso"}')
    else
        s1=$(v1 pc-altrui "$pc_metodo" "/api/v1/me/contacts/$pc_id_studio" "$pc_cookie179")
        s2=$(v1 pc-ignoto "$pc_metodo" "/api/v1/me/contacts/$pc_ignoto" "$pc_cookie179")
    fi
    check "pc179: $pc_metodo dell'id di pc178 -> 404 con lo stesso corpo di un id inesistente (stati $s1 e $s2)" \
        test "$s1 $s2 $(cmp -s /root/ui-pc-altrui.body /root/ui-pc-ignoto.body && echo uguale)" = "404 404 uguale"
done
ui_status=$(v1 pc-multi-altrui POST /api/v1/me/contacts/bulk-delete "$pc_cookie179" "{\"ids\":[\"$pc_id_studio\"]}")
check "pc179: POST /api/v1/me/contacts/bulk-delete con l'id di pc178 -> 200, deleted 0 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-multi-altrui.body 'd["deleted"]')" = "200 0"
# Un'importazione vera e una cancellazione multipla che toglie davvero
# qualcosa (per gli audit personal_contacts.import e personal_contacts.delete
# del caso 23): pc179 importa un contatto e lo toglie.
python3 /root/pc-gen.py righe "$pc_tmp/uno.csv" 1
ui_status=$(pc_import pc-imp-uno "$pc_cookie179" aggiungi false "$pc_tmp/uno.csv")
check "pc179: importazione vera di un contatto -> 200, 1 creato (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-imp-uno.body 'd["created"]')" = "200 1"
v1 pc-multi-elenco GET /api/v1/me/contacts "$pc_cookie179" >/dev/null
pc_id_multi=$(json_get /root/ui-pc-multi-elenco.body 'd["items"][0]["id"]')
ui_status=$(v1 pc-multi-propri POST /api/v1/me/contacts/bulk-delete "$pc_cookie179" "{\"ids\":[\"$pc_id_multi\"]}")
check "pc179: POST /api/v1/me/contacts/bulk-delete con il proprio id -> 200, deleted 1 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-multi-propri.body 'd["deleted"]')" = "200 1"
ui_status=$(v1 pc-studio-intatto GET "/api/v1/me/contacts/$pc_id_studio" "$pc_cookie178")
check "il contatto di pc178 è intatto (note non cambiate)" \
    test "$ui_status $(json_get /root/ui-pc-studio-intatto.body 'd["notes"]')" = "200 Nota personale 16u aggiornata"
check "l'elenco di pc179 è vuoto" test "$(pc_total "$pc_cookie179")" = "0"
ui_status=$(v1 pc-export179 GET /api/v1/me/contacts/export "$pc_cookie179")
check "l'esportazione di pc179 -> 200 senza «$pc_studio» (stato $ui_status)" \
    test "$ui_status $(grep -cF "$pc_studio" /root/ui-pc-export179.body || true)" = "200 0"
ui_status=$(v1 pc-lookup179 GET "/api/v1/me/contacts/lookup?number=%2B39027654321" "$pc_cookie179")
check "lookup personale di pc179 per +39027654321: nessuno (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-lookup179.body 'd["match"]')" = "200 None"
python3 /root/pc-gen.py id "$pc_tmp/altrui.csv" "$pc_id_studio"
python3 /root/pc-gen.py id "$pc_tmp/ignoto.csv" "$pc_ignoto"
s1=$(pc_import pc-imp-altrui "$pc_cookie179" aggiungi false "$pc_tmp/altrui.csv")
s2=$(pc_import pc-imp-ignoto "$pc_cookie179" aggiungi false "$pc_tmp/ignoto.csv")
check "pc179: un CSV con l'ID di pc178 -> 422, errore di riga 2 sulla colonna ID (stato $s1)" \
    test "$s1 $(ct_import_errors pc-imp-altrui)" = "422 [(2, 'ID')]"
check "lo stesso errore di un ID sconosciuto (stato $s2, messaggi uguali)" \
    test "$s2 $(json_get /root/ui-pc-imp-altrui.body 'd["error"]["rows"]')" = "422 $(json_get /root/ui-pc-imp-ignoto.body 'd["error"]["rows"]')"
check "il CSV non ha scritto nulla: pc179 ha ancora 0 contatti" test "$(pc_total "$pc_cookie179")" = "0"

echo "-- 6. l'amministratore non legge: /me/contacts di mrossi vuoto; rubrica condivisa (elenco, ricerca, esportazione, lookup) senza «$pc_studio»; owner nel corpo o nella query ignorato"
ui_status=$(v1 pc-admin-me GET "/api/v1/me/contacts?owner=$pc_id178" "$acme_cookie")
check "mrossi: GET /api/v1/me/contacts?owner=<id di pc178> -> 200 vuoto (solo i suoi) (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-admin-me.body 'len(d["items"])')" = "200 0"
ui_status=$(v1 pc-admin-rubrica GET /api/v1/contacts "$acme_cookie")
check "mrossi: GET /api/v1/contacts -> 200 senza «$pc_studio» (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-admin-rubrica.body 'len(d["items"])') $(grep -cF "$pc_studio" /root/ui-pc-admin-rubrica.body || true)" = "200 0 0"
ui_status=$(ct_search pc-admin-cifre 7654321)
check "mrossi: GET /api/v1/contacts?q=7654321 -> nessun risultato (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-admin-cifre.body 'len(d["items"])')" = "200 0"
ui_status=$(api pc-admin-export GET "/$tenant_slug/contacts/export" "$acme_cookie")
check "mrossi: GET /$tenant_slug/contacts/export (link del pannello) -> 200 senza «$pc_studio» (stato $ui_status)" \
    test "$ui_status $(grep -cF "$pc_studio" /root/ui-pc-admin-export.body || true)" = "200 0"
ui_status=$(ct_lookup pc-admin-lookup "%2B39027654321")
check "mrossi: GET /api/v1/contacts/lookup di +39027654321 -> nessuno (stato $ui_status)" \
    test "$ui_status $(ct_lookup_label pc-admin-lookup)" = "200 nessuno"
ui_status=$(pc_post pc-admin-owner "$acme_cookie" "{\"first_name\":\"Intruso\",\"last_name\":\"Sedici\",\"owner\":\"$pc_id178\"}")
check "mrossi: POST /api/v1/me/contacts con owner di pc178 nel corpo -> 201 (stato $ui_status)" test "$ui_status" = "201"
pc_id_intruso=$(pc_id pc-admin-owner)
ui_status=$(v1 pc-intruso178 GET "/api/v1/me/contacts/$pc_id_intruso" "$pc_cookie178")
check "il contatto creato da mrossi non è di pc178 (GET -> 404, stato $ui_status)" test "$ui_status" = "404"
check "pc178 ha ancora un solo contatto" test "$(pc_total "$pc_cookie178")" = "1"
ui_status=$(v1 pc-intruso-admin GET "/api/v1/me/contacts/$pc_id_intruso" "$acme_cookie")
check "il contatto è di mrossi (GET -> 200, stato $ui_status)" test "$ui_status" = "200"
ui_status=$(v1 pc-intruso-del DELETE "/api/v1/me/contacts/$pc_id_intruso" "$acme_cookie")
check "mrossi cancella il suo contatto -> 204 (stato $ui_status)" test "$ui_status" = "204"

echo "-- 7. nome personale prima di quello condiviso: «$pc_shared» nella rubrica, «$pc_studio» nei contatti di pc178"
ui_status=$(ct_post pc-condiviso "$(ct_json Centralino Bianchi "" "" "" ufficio:"02 7654321")")
check "POST /api/v1/contacts «$pc_shared» (02 7654321) -> 201 (stato $ui_status)" test "$ui_status" = "201"
pc_id_shared=$(ct_id pc-condiviso)
check "il provider chiama $pc_did1 da $pc_num senza nome: l'INVITE a 178 ha From: \"$pc_studio\"" \
    test "$(ct_call "$pc_did1" "$pc_num" - "$pc_port178")" = "$pc_studio"
check "il provider chiama $pc_did2 dallo stesso numero: l'INVITE a 179 ha From: \"$pc_shared\"" \
    test "$(ct_call "$pc_did2" "$pc_num" - "$pc_port179")" = "$pc_shared"

echo "-- 8. solo personale: «$pc_ditta» ($pc_num_only) solo nei contatti di pc178"
ui_status=$(pc_post pc-ditta "$pc_cookie178" "$(ct_json Ditta Personale "" "" "" ufficio:"06 5432178")")
check "POST /api/v1/me/contacts «$pc_ditta» (06 5432178) -> 201 (stato $ui_status)" test "$ui_status" = "201"
pc_id_ditta=$(pc_id pc-ditta)
check "verso 178 (il provider manda «$pc_provider») arriva il nome personale «$pc_ditta»" \
    test "$(ct_call "$pc_did1" "$pc_num_only" "$pc_provider" "$pc_port178")" = "$pc_ditta"
check "verso 179 arriva il nome del provider «$pc_provider»" \
    test "$(ct_call "$pc_did2" "$pc_num_only" "$pc_provider" "$pc_port179")" = "$pc_provider"

echo "-- 9. scelta personale: spenta arriva «$pc_shared», riaccesa «$pc_studio»"
ui_status=$(pc_choice "$pc_cookie178" false)
check "PATCH /api/v1/me/settings caller_name false -> 200 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-scelta.body 'd["caller_name"]')" = "200 False"
check "GET /api/v1/me/settings di pc178: caller_name false" \
    test "$(v1 pc-me-scelta GET /api/v1/me/settings "$pc_cookie178") $(json_get /root/ui-pc-me-scelta.body 'd["caller_name"]')" = "200 False"
check "con la scelta spenta verso 178 arriva «$pc_shared»" \
    test "$(ct_call "$pc_did1" "$pc_num" - "$pc_port178")" = "$pc_shared"
ui_status=$(pc_choice "$pc_cookie178" true)
check "PATCH /api/v1/me/settings caller_name true -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "con la scelta riaccesa verso 178 arriva «$pc_studio»" \
    test "$(ct_call "$pc_did1" "$pc_num" - "$pc_port178")" = "$pc_studio"

echo "-- 10. ring group: $pc_did3 -> rg16u (178 e 179): entrambi ricevono «$pc_shared»"
check "178 e 179 ricevono entrambi From: \"$pc_shared\" (non il nome personale)" \
    test "$(pc_rg_call "$pc_num")" = "$pc_shared|$pc_shared"

echo "-- 11. regola d'orario: $pc_did2 con la regola verso 178 -> «$pc_studio»; spenta, 179 -> «$pc_shared»; una sola ricerca per chiamata"
pc_t=$(date +%s)
ui_status=$(api_json pc-regole PUT "/$tenant_slug/inbound-routes/ct16u2/rules" "$acme_cookie" \
    '{"rules":[{"schedule":"pc16usempre","destination":{"kind":"extension","number":"178"}}]}')
check "PUT /inbound-routes/ct16u2/rules: pc16usempre -> 178 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo la regola, entro 30 s" wait_for 30 reload_ok_since "$pc_t"
check "extensions.conf: il ramo della regola ha il suo Gosub con extension:178" \
    test "$(grep -cF "Gosub(tenant-$tenant_slug-cnam,s,1(extension:178))" "$ct_conf")" -ge 2
pc_n0=$(pc_lookups)
check "con la regola accesa 178 riceve «$pc_studio»" \
    test "$(ct_call "$pc_did2" "$pc_num" - "$pc_port178")" = "$pc_studio"
check "le ricerche del listener (hits + misses) crescono di uno: una sola richiesta cnam" \
    test "$(pc_lookups)" = "$((pc_n0 + 1))"
pc_t=$(date +%s)
ui_status=$(api_json pc-regole2 PUT "/$tenant_slug/inbound-routes/ct16u2/rules" "$acme_cookie" '{"rules":[]}')
check "PUT /inbound-routes/ct16u2/rules senza regole -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo la regola spenta, entro 30 s" wait_for 30 reload_ok_since "$pc_t"
pc_n0=$(pc_lookups)
check "con la regola spenta 179 riceve «$pc_shared»" \
    test "$(ct_call "$pc_did2" "$pc_num" - "$pc_port179")" = "$pc_shared"
check "le ricerche del listener crescono di uno anche qui" test "$(pc_lookups)" = "$((pc_n0 + 1))"

echo "-- 12. opzioni del tenant: se_manca con «$pc_provider» dal provider; mai senza context né nome personale"
ui_status=$(ct_mode se_manca)
check "PUT /api/v1/contacts/settings se_manca -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "se_manca con il nome del provider: verso 178 arriva «$pc_provider»" \
    test "$(ct_call "$pc_did1" "$pc_num" "$pc_provider" "$pc_port178")" = "$pc_provider"
check "se_manca senza il nome del provider: verso 178 arriva «$pc_studio»" \
    test "$(ct_call "$pc_did1" "$pc_num" - "$pc_port178")" = "$pc_studio"
pc_t=$(date +%s)
ui_status=$(ct_mode mai)
check "PUT /api/v1/contacts/settings mai -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "con mai extensions.conf non ha tenant-$tenant_slug-cnam (anche con il legame), entro 30 s" wait_for 30 ct_conf_lacks_cnam
check "reload riuscito dopo il passaggio a mai, entro 30 s" wait_for 30 reload_ok_since "$pc_t"
pc_name=$(ct_call "$pc_did1" "$pc_num" - "$pc_port178")
check "mai: verso 178 nessun nome personale né condiviso («${pc_name:-nessuno}»)" \
    test "$pc_name" = "" -o "$pc_name" = "$pc_num"
pc_t=$(date +%s)
ui_status=$(ct_mode sempre)
check "PUT /api/v1/contacts/settings sempre -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "tornati a sempre il context c'è di nuovo, entro 30 s" wait_for 30 ct_conf_has_cnam
check "reload riuscito dopo il ritorno a sempre, entro 30 s" wait_for 30 reload_ok_since "$pc_t"

echo "-- 14. registro e chiamate attive: nome condiviso o del provider, mai «$pc_studio» né id personali"
check "il record del caso 7 ha caller.name «$pc_shared» e il contatto condiviso (entro 20 s)" \
    pc_cdr_wait "$pc_did1" "$pc_shared" "$pc_id_shared"
check "il record del caso 8 ha caller.name «$pc_provider» e nessun contatto" \
    pc_cdr_wait "$pc_did1" "$pc_provider" -
check "il registro (prima pagina, pc16u-registro con PersonalData) non contiene «$pc_studio», «$pc_ditta» né gli id personali" \
    test "$(grep -cF -e "$pc_studio" -e "$pc_ditta" -e "$pc_id_studio" -e "$pc_id_ditta" /root/ui-pc-cdr.body || true)" = "0"
check "178 risponde alla chiamata lunga" sipp_relay tel start pc-uas-lunga -sf /sipp/uas.xml -p "$pc_port178" -m 1
check "il provider chiama $pc_did1 da $pc_num per 8 s" sipp_relay prov start pc-prov-lunga -sf /sipp/contacts16t/call-from.xml \
    -s "$pc_did1" -key caller "$pc_num" -key fromname ' ' -d 8000 -m 1 "$pbx"
pc_active() {
    [ "$(v1 pc-attive GET /api/v1/calls/active "$pc_reg_cookie")" = "200" ] &&
        [ "$(json_get /root/ui-pc-attive.body 'len(d["items"]) if d["available"] else 0')" -ge 1 ]
}
check "chiamate attive (pc16u-registro): la chiamata compare entro 6 s" wait_for 6 pc_active
check "le chiamate attive non mostrano «$pc_studio» né l'id del contatto personale" \
    test "$(grep -cF -e "$pc_studio" -e "$pc_id_studio" /root/ui-pc-attive.body || true)" = "0"
check "la chiamata lunga finisce (SIPp del provider: codice 0)" sipp_relay prov wait pc-prov-lunga 30
check "178 ha risposto e ricevuto il BYE" sipp_relay tel wait pc-uas-lunga 15
check "la chiamata lunga a 178 aveva comunque il nome personale «$pc_studio»" test "$(pc_from pc-uas-lunga)" = "$pc_studio"

echo "-- 13. configurazione invariata: senza contatti condivisi, scollegato 178 lo SHA-256 torna quello di prima del legame; i contatti personali non lo cambiano"
pc_t=$(date +%s)
ui_status=$(v1 pc-condiviso-del DELETE "/api/v1/contacts/$pc_id_shared" "$acme_cookie")
check "DELETE del contatto condiviso «$pc_shared» -> 204 (stato $ui_status)" test "$ui_status" = "204"
check "nessun contatto condiviso in acme" test "$(ct_total)" = "0"
check "reload riuscito dopo la cancellazione, entro 30 s" wait_for 30 reload_ok_since "$pc_t"
check "con il solo legame il context tenant-$tenant_slug-cnam resta" ct_conf_has_cnam
sleep 2
pc_sha_link=$(ct_conf_sha)
ui_status=$(pc_post pc-temp "$pc_cookie178" "$(ct_json Temporaneo Sedici "" "" "" ufficio:"06 5432199")")
check "pc178 crea un contatto temporaneo -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(v1 pc-temp-del DELETE "/api/v1/me/contacts/$(pc_id pc-temp)" "$pc_cookie178")
check "e lo cancella -> 204 (stato $ui_status)" test "$ui_status" = "204"
sleep 3
check "creazione e cancellazione di contatti personali non cambiano extensions.conf" test "$(ct_conf_sha)" = "$pc_sha_link"
# Nome e opzioni di 178 tornano come alla creazione (ca_phone): il nome è nel
# dialplan (CALLERID(name)) e max_devices nei passi di YGG_DIAL, e il confronto
# finale con lo SHA-256 di prima del legame vale solo per il context cnam.
ui_status=$(api pc-nome178-orig PUT "/$tenant_slug/extensions/178" "$acme_cookie" 'display_name=Prova+178')
check "PUT /extensions/178 (nome di nuovo «Prova 178») -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api pc-opz178-orig PUT "/$tenant_slug/extensions/178/options" "$acme_cookie" \
    'class_of_service=&max_devices=1&hot_desk=false&can_record_sounds=false')
check "PUT /extensions/178/options (max_devices di nuovo 1) -> 200 (stato $ui_status)" test "$ui_status" = "200"
pc_t=$(date +%s)
ui_status=$(pc_link pc-scollega178 178 null)
check "PUT /extensions/178/user null (scollegamento) -> 200, nessun utente (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-scollega178.body 'd["user"]')" = "200 None"
check "senza legami né contatti condivisi il context sparisce, entro 30 s" wait_for 30 ct_conf_lacks_cnam
check "reload riuscito dopo lo scollegamento, entro 30 s" wait_for 30 reload_ok_since "$pc_t"
sleep 2
pc_sha_after=$(ct_conf_sha)
if [ "$pc_sha_after" != "$pc_sha0" ]; then
    echo "diff di extensions.conf fra prima del primo legame e adesso:"
    grep -v '^; yggdrasil: generato il ' "$ct_conf" | diff /root/extensions-prima-16u.conf - | head -60
fi
check "extensions.conf ha di nuovo lo SHA-256 di prima del legame (${pc_sha_after:0:12})" test "$pc_sha_after" = "$pc_sha0"
check "GET /api/v1/me di pc178: nessun interno" test "$(pc_me_ext "$pc_cookie178")" = "nessuno"
pc_t=$(date +%s)
ui_status=$(pc_link pc-rilega178 178 "$pc_id178")
check "pc178 legato di nuovo a 178 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "il context tenant-$tenant_slug-cnam torna, entro 30 s" wait_for 30 ct_conf_has_cnam
check "reload riuscito dopo il nuovo legame, entro 30 s" wait_for 30 reload_ok_since "$pc_t"

echo "-- 15. limiti: oltre 1 MiB -> 413; oltre 2000 righe -> 422; oltre 2000 contatti -> 422 e nulla scritto"
pc_count178=$(pc_total "$pc_cookie178")
python3 /root/pc-gen.py grande "$pc_tmp/grande.csv"
check "il file di prova supera 1 MiB ($(stat -c %s "$pc_tmp/grande.csv") byte)" test "$(stat -c %s "$pc_tmp/grande.csv")" -gt 1048576
ui_status=$(pc_import pc-imp-grande "$pc_cookie178" aggiungi true "$pc_tmp/grande.csv")
check "import di un file oltre 1 MiB -> 413 (stato $ui_status)" test "$ui_status" = "413"
rm -f "$pc_tmp/grande.csv"
python3 /root/pc-gen.py righe "$pc_tmp/righe.csv" 2001
ui_status=$(pc_import pc-imp-righe "$pc_cookie178" aggiungi false "$pc_tmp/righe.csv")
check "import di 2001 righe -> 422 «Il file supera le 2000 righe di contatti» (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-imp-righe.body 'd["error"]["message"]')" = "422 Il file supera le 2000 righe di contatti"
python3 /root/pc-gen.py righe "$pc_tmp/pieno.csv" "$((2001 - pc_count178))"
ui_status=$(pc_import pc-imp-pieno "$pc_cookie178" aggiungi false "$pc_tmp/pieno.csv")
check "import di $((2001 - pc_count178)) contatti con $pc_count178 già salvati (2001 in tutto) -> 422 «Contatti personali pieni» (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-imp-pieno.body 'd["error"]["rows"][0]["message"]')" = "422 Contatti personali pieni: al massimo 2000 contatti"
check "nulla scritto: pc178 ha ancora $pc_count178 contatti" test "$(pc_total "$pc_cookie178")" = "$pc_count178"
rm -f "$pc_tmp/righe.csv" "$pc_tmp/pieno.csv"

echo "-- 16. CSV: esportazione personale con BOM, «;» e '+39…; reimportata in «sostituisci» con dry_run: 0 creati, 0 tolti, 0 errori"
ui_status=$(api pc-export GET "/$tenant_slug/me/contacts/export" "$pc_cookie178")
check "GET /$tenant_slug/me/contacts/export (link del pannello) -> 200 text/csv (stato $ui_status)" \
    test "$ui_status $(header_values pc-export content-type | cut -d';' -f1)" = "200 text/csv"
check "Content-Disposition: attachment, contatti-personali-AAAAMMGG.csv" \
    grep -qE '^attachment; filename="contatti-personali-[0-9]{8}\.csv"$' < <(header_values pc-export content-disposition | tr -d '\r')
cp /root/ui-pc-export.body "$pc_tmp/export.csv"
check "il CSV comincia con il BOM UTF-8 e l'intestazione ID;Nome;…;Note" \
    test "$(head -c 3 "$pc_tmp/export.csv" | od -An -tx1 | tr -d ' ') $(head -n 1 "$pc_tmp/export.csv" | tail -c +4 | tr -d '\r')" \
    = "efbbbf ID;Nome;Cognome;Azienda;Email;Ufficio;Cellulare;Casa;Fax;Altro;Note"
check "il numero +39 02 7654321 esce con l'apostrofo" grep -qF "'+39 02 7654321" "$pc_tmp/export.csv"
check "l'esportazione ha solo i contatti di pc178 ($pc_count178 righe dopo l'intestazione)" \
    test "$(python3 -c 'import csv, sys; print(len(list(csv.reader(open(sys.argv[1], encoding="utf-8-sig"), delimiter=";"))) - 1)' "$pc_tmp/export.csv")" = "$pc_count178"
# Il ritorno passa dal caricamento del pannello (rotta interna).
pc_import_path=/$tenant_slug/me/contacts/import
ui_status=$(pc_import pc-imp-ritorno "$pc_cookie178" sostituisci true "$pc_tmp/export.csv")
pc_import_path=/api/v1/me/contacts/import
check "import «sostituisci» del file esportato in dry_run -> 200, 0 creati, 0 tolti, 0 errori (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-imp-ritorno.body '(d["created"], d["deleted"], d["errors"])')" = "200 (0, 0, [])"

echo "-- 17. cancella tutti: pc179 crea 3 contatti e li cancella con delete-all; quelli di pc178 restano"
for i in 1 2 3; do
    ui_status=$(pc_post pc-tre-$i "$pc_cookie179" "$(ct_json Tre "Sedici$i" "" "" "" ufficio:"06 543226$i")")
    check "pc179 crea il contatto $i di 3 -> 201 (stato $ui_status)" test "$ui_status" = "201"
done
ui_status=$(v1 pc-tutti-no POST /api/v1/me/contacts/delete-all "$pc_cookie179" '{}')
check "delete-all senza confirm -> 422 sul campo confirm (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-tutti-no.body 'd["error"]["field"]')" = "422 confirm"
ui_status=$(v1 pc-tutti POST /api/v1/me/contacts/delete-all "$pc_cookie179" '{"confirm":true}')
check "delete-all di pc179 -> 200, deleted 3 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-tutti.body 'd["deleted"]')" = "200 3"
check "pc179 non ha più contatti" test "$(pc_total "$pc_cookie179")" = "0"
check "pc178 ha ancora i suoi $pc_count178 contatti" test "$(pc_total "$pc_cookie178")" = "$pc_count178"

echo "-- 18. interno cancellato: 181 legato a pc179 e poi cancellato; i contatti di pc179 restano e pc179 si lega di nuovo"
ui_status=$(pc_post pc-verdini "$pc_cookie179" "$(ct_json Fornitore Verdini "" "" "" ufficio:"06 5432179")")
check "pc179 crea «$pc_verdini» (06 5432179) -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api pc-int-181 POST "/$tenant_slug/extensions" "$acme_cookie" 'number=181&display_name=Interno+16u+181')
check "POST interno 181 (senza rotte) -> 201 (stato $ui_status)" test "$ui_status" = "201"
pc_t=$(date +%s)
ui_status=$(pc_link pc-lega181 181 "$pc_id179")
check "PUT /extensions/181/user pc179 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "GET /api/v1/me di pc179 mostra 181" test "$(pc_me_ext "$pc_cookie179")" = "181"
ui_status=$(api pc-del181 DELETE "/$tenant_slug/extensions/181" "$acme_cookie")
check "DELETE interno 181 -> 204 (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
check "GET /api/v1/me di pc179: extension null" test "$(pc_me_ext "$pc_cookie179")" = "nessuno"
check "i contatti personali di pc179 restano (1)" test "$(pc_total "$pc_cookie179")" = "1"
ui_status=$(pc_link pc-lega179 179 "$pc_id179")
check "pc179 si lega di nuovo, a 179 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo i legami di pc179, entro 30 s" wait_for 30 reload_ok_since "$pc_t"

echo "-- 19. utente rimosso: pc179 (3 contatti, personal_settings, legato a 179) tolto da users; legame orfano senza nomi; al riavvio la pulizia cancella dati e legame"
ui_status=$(pc_post pc-secondo "$pc_cookie179" "$(ct_json Secondo Verdini "" "" "" ufficio:"06 5432180")")
check "pc179 crea «Secondo Verdini» -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(pc_post pc-terzo "$pc_cookie179" "$(ct_json Terzo Verdini "" "" "" ufficio:"06 5432181")")
check "pc179 crea «Terzo Verdini» -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "pc179 spegne la scelta personale" test "$(pc_choice "$pc_cookie179" false)" = "200"
check "pc179 riaccende la scelta personale" test "$(pc_choice "$pc_cookie179" true)" = "200"
check "in MongoDB pc179 ha 3 contatti, personal_settings e il legame con 179" \
    test "$(pc_state "$pc_id179")" = "contatti=3 impostazioni=1 interni=179"
check "con pc179 presente verso 179 arriva il suo nome personale «$pc_verdini»" \
    test "$(ct_call "$pc_did2" "$pc_num179" "$pc_provider" "$pc_port179")" = "$pc_verdini"
check "pc179 tolto da users con mongosh" mongo_rec personali-togli pc179
check "esito: un utente tolto" grep -qx 'tolto pc179 utenti=1' "$rec_relay_file"
check "prima del riavvio il legame orfano non dà nomi: verso 179 arriva «$pc_provider»" \
    test "$(ct_call "$pc_did2" "$pc_num179" "$pc_provider" "$pc_port179")" = "$pc_provider"
ui_status=$(v1 pc-orfano-me GET /api/v1/me "$pc_cookie179")
check "la sessione di pc179 non apre più /api/v1/me (stato $ui_status)" test "$ui_status" != "200"
old_main_pid=$(svc_pid)
old_asterisk_pid=$(asterisk_pid)
check "riavvio del servizio ($init_system): la pulizia gira all'avvio" svc_restart
check "nuovo processo principale e /healthz a 200 entro 60 s" wait_for 60 restarted_and_healthy "$old_main_pid"
check "nuovo Asterisk in esecuzione entro 120 s" wait_for 120 new_asterisk_running "$old_asterisk_pid"
main_pid=$(svc_pid)
pid_before=$(asterisk_pid)
check "GET /ari/asterisk/info -> 200 entro 60 s" wait_for 60 ari_info_is_200
check "l'amministratore entra di nuovo" wait_for 30 bk_login_admin
check "chiamate attive di acme disponibili (client ARI collegato) entro 60 s" \
    wait_for 60 calls_count_is /api/v1/calls/active "$acme_cookie" 0
check "YGG_LOOKUP e YGG_LOOKUP_KEY di nuovo in Asterisk, entro 60 s" wait_for 60 ct_lookup_published
pc_real=$(ct_var_get YGG_LOOKUP)
pc_cookie178=$(pc_login pc-login-178b pc178 || true)
check "pc178 entra di nuovo" test -n "$pc_cookie178"
pc_reg_cookie=$(pc_login pc-login-registro2 pc16u-registro || true)
check "pc16u-registro entra di nuovo" test -n "$pc_reg_cookie"
check "dopo il riavvio i contatti e personal_settings di pc179 non ci sono più e 179 non è legato" \
    test "$(pc_state "$pc_id179")" = "contatti=0 impostazioni=0 interni=-"
check "il dettaglio di 179 non ha un utente" test "$(pc_ext_user 179)" = "nessuno"
check "178 è ancora legato a pc178" test "$(pc_ext_user 178)" = "pc178"
check "audit_log di acme letto da MongoDB" mongo_rec prov-registri
check "audit personal_contacts.purge dell'attore sistema con l'id di pc179 e 3 contatti" \
    grep -q "^acme .*\"action\":\"personal_contacts.purge\".*\"subject\":\"$pc_id179: 3 contatti\"" "$rec_relay_file"
check "il telefono di 178 si registra di nuovo" pc_reregister 178
check "il telefono di 179 si registra di nuovo" pc_reregister 179
check "dopo la pulizia verso 179 arriva ancora il nome del provider" \
    wait_for 60 ct_name_is "$pc_provider" "$pc_did2" "$pc_num179" "$pc_provider" "$pc_port179"

echo "-- 20. backup: personal_contacts e personal_settings nel backup; il ripristino del tenant riporta contatti e legame di pc178, e il nome personale torna"
pc_count178=$(pc_total "$pc_cookie178")
ui_status=$(bk_send pc-esegui POST /platform/backup/esegui)
check "POST /platform/backup/esegui -> 202 (stato $ui_status)" test "$ui_status" = "202"
pc_backup=$(json_get /root/ui-bk-pc-esegui.body 'd["nome"]')
check "il backup $pc_backup finisce entro 60 s ed è leggibile" \
    wait_for 60 bk_state_is "[(f['leggibile']) for f in d['file'] if f['nome'] == '$pc_backup'] + [(d['ultimo_esito'] or {}).get('riuscito')]" "[True, True]"
pc_age=$(bk_age_dir || true)
check "age disponibile per leggere il backup (${pc_age:-manca})" test -n "$pc_age"
grep '^AGE-SECRET-KEY-PQ-1' "$bk_keys" | head -n 1 >"$pc_tmp/identita.txt"
chmod 0600 "$pc_tmp/identita.txt"
check "decifratura del backup con l'identità della macchina" \
    "$pc_age/age" -d -i "$pc_tmp/identita.txt" -o "$pc_tmp/backup.tar.gz" "$bk_dir/$pc_backup"
rm -f "$pc_tmp/identita.txt"
tar -tzf "$pc_tmp/backup.tar.gz" >"$pc_tmp/backup.list" 2>/dev/null || true
for pc_coll in personal_contacts personal_settings; do
    check "il backup contiene mongo/tenant_$tenant_slug/$pc_coll.bson" \
        test "$(grep -cxF "mongo/tenant_$tenant_slug/$pc_coll.bson" "$pc_tmp/backup.list")" = "1"
done
# Nome e cognome sono due campi del documento: nel BSON si cercano separati,
# insieme all'email del contatto.
tar -xzOf "$pc_tmp/backup.tar.gz" "mongo/tenant_$tenant_slug/personal_contacts.bson" >"$pc_tmp/personal_contacts.bson"
check "personal_contacts.bson ha i contatti di pc178 («$pc_studio»: nome, cognome ed email)" \
    test "$(for pc_s in Studio Bianchi "$pc_email"; do grep -qaF "$pc_s" "$pc_tmp/personal_contacts.bson" && echo si; done | wc -l)" = "3"
rm -f "$pc_tmp/personal_contacts.bson"
rm -f "$pc_tmp/backup.tar.gz"
ui_status=$(v1 pc-tutti178 POST /api/v1/me/contacts/delete-all "$pc_cookie178" '{"confirm":true}')
check "pc178 cancella tutti i suoi contatti dopo il backup -> 200, deleted $pc_count178 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-tutti178.body 'd["deleted"]')" = "200 $pc_count178"
ui_status=$(pc_link pc-scollega-backup 178 null)
check "178 scollegato dopo il backup -> 200 (stato $ui_status)" test "$ui_status" = "200"
pc_t=$(date +%s)
ui_status=$(bk_send pc-ripristina POST "/platform/backup/file/$pc_backup/ripristina" '{"tenant":"acme"}')
check "POST /platform/backup/file/$pc_backup/ripristina {\"tenant\":\"acme\"} -> 200 (stato $ui_status: $(head -c 300 /root/ui-bk-pc-ripristina.body))" \
    test "$ui_status" = "200"
pc_admin_ok() {
    bk_login_admin && [ "$(api pc-ripr GET "/$tenant_slug/extensions/178" "$acme_cookie")" = "200" ]
}
check "il tenant torna attivo e l'amministratore entra entro 60 s" wait_for 60 pc_admin_ok
check "reload riuscito dopo il ripristino, entro 60 s" wait_for 60 reload_ok_since "$pc_t"
pc_login178_ok() {
    pc_cookie178=$(pc_login pc-login-178c pc178 || true)
    [ -n "$pc_cookie178" ]
}
check "pc178 entra dopo il ripristino, entro 30 s" wait_for 30 pc_login178_ok
check "dopo il ripristino pc178 ha di nuovo $pc_count178 contatti" test "$(pc_total "$pc_cookie178")" = "$pc_count178"
check "«$pc_studio» è tornato con lo stesso id" test "$(v1 pc-ripr-studio GET "/api/v1/me/contacts/$pc_id_studio" "$pc_cookie178")" = "200"
check "178 è di nuovo legato a pc178" test "$(pc_ext_user 178)" = "pc178"
check "il context tenant-$tenant_slug-cnam c'è, entro 60 s" wait_for 60 ct_conf_has_cnam
check "il telefono di 178 si registra di nuovo" pc_reregister 178
check "dopo il ripristino verso 178 arriva ancora «$pc_studio», entro 60 s" \
    wait_for 60 ct_name_is "$pc_studio" "$pc_did1" "$pc_num" - "$pc_port178"

echo "-- 21. pannello e TUI: barra di pc178 con il solo gruppo «Personale», «Utente collegato» nel form di 178, extension_linkable_users ed extension_link_set, nessuna operazione sui contatti personali"
ui_status=$(pc_page pc-pagina-barra "/$tenant_slug/admin/me/contacts" "$pc_cookie178")
check "pagina di pc178 -> 200 con il gruppo «Personale» e la voce «I miei contatti» (stato $ui_status)" \
    test "$ui_status $(body_has pc-pagina-barra Personale "href=\"/$tenant_slug/admin/me/contacts\"" && echo trovato)" = "200 trovato"
check "la barra di pc178 non ha voci di gestione (nessun link a /$tenant_slug/admin/ fuori da /$tenant_slug/admin/me/)" \
    test "$(grep -oE "href=\"/$tenant_slug/admin/[^\"]*\"" /root/ui-pc-pagina-barra.body | grep -vcF "href=\"/$tenant_slug/admin/me/" || true)" = "0"
check "la pagina di pc178 mostra l'interno 178 e i suoi contatti" body_has pc-pagina-barra 178 "$pc_studio"
check "la pagina di pc178 non mostra contatti di altri (nessun «$pc_verdini»)" not body_has pc-pagina-barra "$pc_verdini"
ui_status=$(pc_page pc-form178 "/$tenant_slug/admin/extensions/178" "$acme_cookie")
check "form dell'interno 178 (mrossi) -> 200 con «Utente collegato» (stato $ui_status)" \
    test "$ui_status $(body_has pc-form178 'Utente collegato' && echo trovato)" = "200 trovato"
check "extension_linkable_users: pc178 su 178, pc179 assente (tolto)" \
    test "$(ct_tui pc-tui-legabili '{"op":"extension_linkable_users"}' '[(u["username"], u["extension"]) for u in r["Ok"] if u["username"] in ("pc178", "pc179")]')" = "[('pc178', '178')]"
check "extension_link_set di pc178 su 179: errore «Utente già legato all'interno 178»" \
    grep -qF "Utente già legato all'interno 178" < <(ct_tui pc-tui-doppio "{\"op\":\"extension_link_set\",\"number\":\"179\",\"user_id\":\"$pc_id178\"}" 'r')
pc_t=$(date +%s)
check "extension_link_set 178 senza utente: Ok null" \
    test "$(ct_tui pc-tui-scollega '{"op":"extension_link_set","number":"178","user_id":null}' 'r["Ok"]')" = "None"
check "178 scollegato dalla TUI" test "$(pc_ext_user 178)" = "nessuno"
check "extension_link_set 178 con pc178: Ok null" \
    test "$(ct_tui pc-tui-lega "{\"op\":\"extension_link_set\",\"number\":\"178\",\"user_id\":\"$pc_id178\"}" 'r["Ok"]')" = "None"
check "178 di nuovo legato a pc178 dalla TUI" test "$(pc_ext_user 178)" = "pc178"
check "reload riuscito dopo i legami dalla TUI, entro 30 s" wait_for 30 reload_ok_since "$pc_t"
pc_tui_raw pc-tui-ignota '{"op":"personal_contacts_list","q":"","page":0}'
check "un'operazione personal_contacts_list non esiste: il canale chiude con «messaggio malformato»" \
    grep -qF 'messaggio malformato' /root/tui-pc-tui-ignota.out
check "e non c'è nessuna risposta all'operazione" not grep -qF '"Reply"' /root/tui-pc-tui-ignota.out

echo "-- 22. isolamento fra tenant: la sessione di pc178 con Yggdrasil-Tenant: beta 403 tenant_mismatch; il listener per beta non dà nomi personali di acme"
v1_tenant_header=beta
ui_status=$(v1 pc-beta GET /api/v1/me/contacts "$pc_cookie178")
ui_status2=$(v1 pc-beta-me GET /api/v1/me "$pc_cookie178")
v1_tenant_header=
echo "   | pc-beta: $ui_status $(head -c 200 /root/ui-pc-beta.body)"
echo "   | pc-beta-me: $ui_status2 $(head -c 200 /root/ui-pc-beta-me.body)"
check "pc178 su GET /api/v1/me/contacts con Yggdrasil-Tenant: beta -> 403 tenant_mismatch (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-pc-beta.body 'd["error"]["code"]')" = "403 tenant_mismatch"
check "pc178 su GET /api/v1/me con Yggdrasil-Tenant: beta -> 403 tenant_mismatch (stato $ui_status2)" \
    test "$ui_status2 $(json_get /root/ui-pc-beta-me.body 'd["error"]["code"]')" = "403 tenant_mismatch"
ui_status=$(pc_direct pc-l-acme "/cnam/$tenant_slug?n=%2B39027654321&c=&d=extension%3A178")
check "listener: /cnam/$tenant_slug con extension:178 -> «$pc_studio» (stato $ui_status)" \
    test "$ui_status $(cat /root/pc-pc-l-acme.body)" = "200 $pc_studio"
for pc_d in extension%3A178 extension%3A100; do
    ui_status=$(pc_direct pc-l-beta "/cnam/beta?n=%2B39027654321&c=&d=$pc_d")
    check "listener: /cnam/beta con d=${pc_d/\%3A/:} -> risposta vuota (stato $ui_status)" \
        test "$ui_status $(stat -c %s /root/pc-pc-l-beta.body)" = "200 0"
done

echo "-- 23. riservatezza: nomi, numeri, email e note dei contatti personali assenti dal log del servizio, da audit_log e dal log di Asterisk; azioni di audit presenti"
check "audit_log di acme letto da MongoDB" mongo_rec prov-registri
for pc_azione in extension.user_link extension.user_unlink personal_contact.create personal_contact.update \
    personal_contact.delete personal_contacts.delete personal_contacts.delete_all personal_contacts.import \
    personal_contacts.export personal_settings.update personal_contacts.purge; do
    check "audit_log di acme: $pc_azione" grep -q "^acme .*\"action\":\"$pc_azione\"" "$rec_relay_file"
done
pc_segreti=("$pc_studio" "$pc_ditta" "$pc_verdini" "Secondo Verdini" "$pc_email" "Nota personale 16u" "+39 02 7654321" "06 5432178" "06 5432179")
for pc_s in "${pc_segreti[@]}"; do
    check "«$pc_s»: assente da audit_log e platform_audit" not grep -qF -- "$pc_s" "$rec_relay_file"
    check "«$pc_s»: assente dal log del servizio" absent_from_logs "$pc_s"
    check "«$pc_s»: assente da asterisk.log (verbosità predefinita)" not grep -qF -- "$pc_s" /var/log/yggdrasil/asterisk.log
done
check "nessun URL del listener nel log di Asterisk contiene un nome personale" \
    test "$(grep -F '/cnam/' /var/log/yggdrasil/asterisk.log | grep -cE 'Studio|Ditta|Verdini' || true)" = "0"

echo "-- pulizia della 16u: legami, contatti personali, utenti, rotte, ring group, orario, interni, file di prova"
pc_t=$(date +%s)
ui_status=$(v1 pc-x0 POST /api/v1/me/contacts/delete-all "$pc_cookie178" '{"confirm":true}')
check "pc178 cancella i suoi contatti (stato $ui_status)" test "$ui_status" = "200"
for x in 178 179; do
    ui_status=$(pc_link pc-x1 "$x" null)
    check "scollegamento di $x (stato $ui_status)" test "$ui_status" = "200"
done
for pc_rotta in ct16u ct16u2 ct16u3; do
    ui_status=$(api pc-x2 DELETE "/$tenant_slug/inbound-routes/$pc_rotta" "$acme_cookie")
    check "DELETE rotta in entrata $pc_rotta (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
ui_status=$(api pc-x3 DELETE "/$tenant_slug/ring-groups/rg16u" "$acme_cookie")
check "DELETE ring group rg16u (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
ui_status=$(api pc-x4 DELETE "/$tenant_slug/schedules/pc16usempre" "$acme_cookie")
check "DELETE orario pc16usempre (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
for x in 178 179 180; do
    ui_status=$(api pc-x5 DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
check "utenti, ruolo, contatti personali e scelte della 16u tolti da MongoDB" mongo_rec personali-pulizia "$pc_id179"
sed 's/^/   | /' "$rec_relay_file"
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$pc_t"
check "dopo la pulizia extensions.conf non ha tenant-$tenant_slug-cnam" wait_for 30 ct_conf_lacks_cnam
rm -rf "$pc_tmp"
rm -f /root/pc-* /root/ui-pc-* /root/ui-bk-pc-* /root/tui-pc-* /root/ct-call.log /root/ui-ct-*

else
    skip_section 16u
fi
if want 16v; then
echo "== 16v. directory per i telefoni: migrazione 20 e predefiniti, spenta nulla cambia, accensione, interni e nome ostile, rubrica e numero da comporre, ricerca, personali con il consenso, limite e taglio, Snom, Grandstream e Fanvil, Poly, JSON, produttore sbagliato, token e MAC, postazione, HTTP in chiaro, canale sicuro, TFTP, elenchi del tenant, ETag, tasto e template, accesso registrato, limiti di risorse, pannello e TUI, backup, spegnimento, riservatezza"
# Spec della directory per i telefoni (Fase 3, pezzo 8), §19 (sezione scritta
# dal Task 8 del piano): gira dopo la 16u e prima dei controlli finali; chiede
# solo la 16c (tenant acme e beta, sessioni, telefoni SIPp). La 16o (fine)
# rimette direct_http, quindi qui si rifà quello che la 16o prepara: un
# certificato per $PBX_IP e 127.0.0.1 firmato dalla CA della sezione 4, la CA
# ai container SIPp, direct_tls su 0.0.0.0 (HTTPS 8443) e il provisioning di
# piattaforma; il ripristino rimette config.toml e direct_http. La 16t e la
# 16u cancellano la loro rubrica e il loro utente pc178: qui contatti e
# utenti sono propri. Usa gli aiuti delle sezioni 16e (desk_occupant), 16m
# (sec_*), 16n (bk_*), 16o (pv_*), 16p (kp_xml), 16q (fq_sum,
# fq_put_template), 16s (ts_*), 16t (ct_*) e 16u (pc_*): funzioni e
# assegnazioni letterali, che skip_section lascia definite.
#
# Interni 161 (Paola Diretti, legato a pd161, Telefoni registrabili 2), 162
# (nome ostile della spec: virgolette, <, &, Unicode; Telefoni registrabili
# 3) e 163 (postazione, registrata dalla porta 5163); utenti pd161 (senza
# ruoli) e dv16v-tecnico (Phones: Lettura) creati con mongosh (mongo_rec
# directory-utenti); telefoni Yealink T54W 80:5e:c0:aa:19:61 e Snom D785
# 00:04:13:aa:19:62 su 161, Grandstream GRP2614 00:0b:82:aa:19:63, Fanvil X4U
# 0c:38:3e:aa:19:64 e Poly VVX450 64:16:7f:aa:19:65 su 162, Yealink T46U
# 80:5e:c0:aa:19:66 sulla postazione 163; MAC sconosciuto 80:5e:c0:aa:19:99.
# Rubrica: «Centralino Bianchi» (02 7654321), «Bureau Dupont» (+33 1
# 23456789) e, dal caso 8, 60 contatti «Prova16v NN»; contatto personale di
# pd161 «Studio Verdi» (+39 333 7161161). Verificati liberi nell'intero
# script: nessun'altra sezione usa 161-163, la porta 5163, il prefisso aa:19
# dei MAC, pd161, dv16v-tecnico, dv16v-lettura, «Prova16v», «Studio Verdi»,
# «Bureau Dupont» né il prefisso dv_ delle variabili e dei file; «Centralino
# Bianchi» della 16u è già cancellato dalla sua pulizia.
# I file XML e JSON si validano nel container SIPp che li ha scaricati con
# packaging/test/sipp/directory16v.py (XML ben formato come con xmllint, la
# struttura degli esempi del Task 1, copiati in packaging/test/sipp/
# directory16v/). last_directory si scrive al più una volta al minuto con IP
# e formato uguali: dove il caso lo legge, una richiesta dal container alt
# (dv_flip) precede quella dal container dei telefoni.
#
# Scostamenti dalla spec (§19), dai vincoli del Task 1 e dall'ordine:
# - caso 2: non c'è un binario del pezzo 7 da confrontare; lo SHA-256 dei sei
#   file si prende senza il documento delle impostazioni e si confronta con
#   la directory salvata spenta (e nel caso 27);
# - caso 3: il Fanvil non ha chiavi della rubrica nel <sysConf> (vincolo 13
#   del Task 1): il suo file resta uguale anche con la directory accesa; il
#   Poly ha feature.directory.enabled e dir.local.readonly;
# - caso 6: Yealink non fa ricerche remote (vincolo 1 del Task 1: q ignorato
#   su yealink-*.xml); la ricerca si prova sul minibrowser Snom e sul JSON;
# - caso 9: la maschera di ricerca Snom ha InputToken __X__ nell'URL, non
#   QueryStringParam (vincolo del Task 1);
# - ordine: 1-14, 18 (prima del riavvio di Asterisk del caso 16), 15, 16 e 17
#   (con la rete fidata dei telefoni), 19-23, 25-27 e per ultimo il 24, che
#   cerca nel log tutto quello che la sezione ha fatto.
dv_tmp=/var/tmp/dv16v
dv_dir=/etc/yggdrasil/prova-16v
dv_hostile='Ostile "16v" <x> & Nicolò'
dv_name161='Paola Diretti'
dv_mac_y=805ec0aa1961
dv_mac_s=000413aa1962
dv_mac_g=000b82aa1963
dv_mac_f=0c383eaa1964
dv_mac_p=64167faa1965
dv_mac_d=805ec0aa1966
dv_mac_unknown=805ec0aa1999
dv_port163=5163
dv_pin=61839275
dv_personal_dial=3337161161
dv_fake_token=inventatoinventatoinventato16v01
dv_tecnico_login='{"Login":{"tenant":"acme","username":"dv16v-tecnico","password":"password123"}}'
rm -rf "$dv_tmp"
mkdir -p "$dv_tmp"

# dv_q <testo>: il testo codificato per un form o una query.
dv_q() {
    python3 -c 'import sys, urllib.parse; print(urllib.parse.quote(sys.argv[1], safe=""))' "$1"
}
# dv_fetch <tel|alt> <nome> <url>: GET (run.sh prov-get, senza User-Agent);
# stampa lo stato, corpo in /root/dv-<nome>.body (e /work/dv-<nome>.body nel
# container), intestazioni con dv_header <nome>.
dv_fetch() {
    pv_get "$1" "dv-$2" "$3" "" || { echo errore; return 0; }
    pv_body "dv-$2" >"/root/dv-$2.body"
    pv_status "dv-$2"
}
# dv_header <nome> <intestazione in minuscolo>: i valori della risposta di dv_fetch.
dv_header() {
    pv_header "dv-$1" "$2"
}
# dv_get <tel|alt> <nome> <mac> <file e query>: un file della directory in HTTPS.
dv_get() {
    dv_fetch "$1" "$2" "${dv_url}dir/$3/$4"
}
# dv_plain <tel|alt> <nome> <mac> <file e query>: lo stesso in HTTP in chiaro.
dv_plain() {
    dv_fetch "$1" "$2" "$pv_plain/_prov/$dv_tok/dir/$3/$4"
}
# dv_conf <nome> <file>: un file di configurazione in HTTPS dal container dei telefoni.
dv_conf() {
    dv_fetch tel "$1" "${dv_url}$2"
}
# dv_flip <mac> <file>: la stessa richiesta dal container alt, così quella
# seguente dal container dei telefoni (IP diverso) si annota in last_directory.
dv_flip() {
    pv_get alt dv-flip "${dv_url}dir/$1/$2" "" >/dev/null 2>&1 || true
}
# dv_valid <tel|alt> <nome> <esempio>: il corpo scaricato nel container è
# XML (o JSON) ben formato con la struttura dell'esempio del Task 1.
dv_valid() {
    sipp_relay "$1" py 20 directory16v.py "$3" "/work/dv-$2.body"
}
# dv_xml <nome> <espressione Python su root>: valore dal corpo XML di dv_fetch.
dv_xml() {
    kp_xml "/root/dv-$1.body" "$2"
}
# dv_entries <nome>: le voci DirectoryEntry del corpo.
dv_entries() {
    dv_xml "$1" 'len(list(root.iter("DirectoryEntry")))'
}
# dv_json <nome> <espressione Python su d>: valore dal corpo JSON di dv_fetch.
dv_json() {
    json_get "/root/dv-$1.body" "$2"
}
# dv_sha <file>: SHA-256 dei byte del file di configurazione in HTTPS (dal
# container dei telefoni), o nulla se non è un 200.
dv_sha() {
    fq_sum tel dv-sha GET "${dv_url}$1" "" >/dev/null 2>&1 || return 0
    [ "$(fq_sum_line dv-sha status)" = "200" ] || return 0
    fq_sum_line dv-sha sha256
}
# dv_settings [chiave=valore…]: il JSON delle impostazioni della directory,
# accesa con i tre elenchi, 1000 voci, 60 minuti e nessun prefisso, salvo le
# coppie (valori JSON; outside_prefix testo).
dv_settings() {
    python3 -c '
import json, sys
d = {"enabled": True, "extensions": True, "shared": True, "personal": True,
     "max_entries": 1000, "refresh_min": 60, "outside_prefix": ""}
for pair in sys.argv[1:]:
    key, value = pair.split("=", 1)
    d[key] = value if key == "outside_prefix" else json.loads(value)
print(json.dumps(d))
' "$@"
}
# dv_put <nome> [chiave=valore…]: PUT /provisioning/directory (sostituisce
# tutti i campi) con dv_settings; stampa il codice HTTP.
dv_put() {
    local name=$1
    shift
    api_json "$name" PUT "/$tenant_slug/provisioning/directory" "$acme_cookie" "$(dv_settings "$@")"
}
# dv_detail <nome> <mac>: GET del dettaglio del telefono; stampa il codice.
dv_detail() {
    api "dv-$1" GET "/$tenant_slug/phones/$2" "$acme_cookie"
}
# dv_yl_names <nome>: i nomi delle rubriche remote del file Yealink, «|» fra l'uno e l'altro.
dv_yl_names() {
    sed -n 's/^remote_phonebook\.data\.[0-9]*\.name = //p' "/root/dv-$1.body" | paste -sd '|' -
}
# dv_networks <nome> <JSON delle reti>: PUT /provisioning del tenant con le
# altre impostazioni lette da GET (fuso, formato dell'ora e suoneria assenti:
# restano); stampa il codice.
dv_networks() {
    api dv-prov-lettura GET "/$tenant_slug/provisioning" "$acme_cookie" >/dev/null
    api_json "$1" PUT "/$tenant_slug/provisioning" "$acme_cookie" \
        "$(json_get /root/ui-dv-prov-lettura.body 'json.dumps({"sip_host": d["sip_host"], "resync_min": d["resync_min"], "language": d["language"], "networks": '"$2"'})')"
}
# dv_me <nome> <cookie> <espressione Python su d>: GET /api/v1/me/settings
# (scelte personali e phone_directory_last); stampa il valore.
dv_me() {
    v1 "$1" GET /api/v1/me/settings "$2" >/dev/null
    json_get "/root/ui-$1.body" "$3"
}
# dv_events: gli eventi prov_scan del container dei telefoni.
dv_events() {
    pv_events "$SIPP_PHONE_IP"
}
restore_16v_config() {
    if [ -f /root/config.toml.16v ]; then
        cat /root/config.toml.16v >"$config_file" && rm -f /root/config.toml.16v
    fi
}

echo "-- 0. preparazione: utenti pd161 e dv16v-tecnico, certificato, CA ai container SIPp, direct_tls, provisioning di piattaforma, interni 161-163, sei telefoni, rubrica, SHA-256 dei file con la directory mai salvata"
check "utenti pd161 (senza ruoli) e dv16v-tecnico (Phones: Lettura) creati in MongoDB" mongo_rec directory-utenti
sed 's/^/   | /' "$rec_relay_file"
dv_id_pd161=$(sed -n 's/^directory-utenti-creati pd161=\([^ ]*\)$/\1/p' "$rec_relay_file")
check "id di pd161 letto" test -n "$dv_id_pd161"
check "nessun contatto condiviso in acme (la 16t li cancella tutti)" test "$(ct_total)" = "0"
fn_call dv-paese "$acme_cookie" "$ui_base" tenant_settings_get "tenant=$tenant_slug" >/dev/null
check "Paese predefinito di acme: IT (numero da comporre nazionale)" \
    test "$(json_get /root/ui-dv-paese.body 'd["default_country"]')" = "IT"
cat >"$tls_dir/prov16v.ext" <<CNF
basicConstraints = critical, CA:FALSE
keyUsage = critical, digitalSignature
extendedKeyUsage = serverAuth
subjectAltName = IP:$PBX_IP, IP:127.0.0.1, DNS:localhost
CNF
check "richiesta di certificato per $PBX_IP" openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -subj "/CN=$PBX_IP" -keyout "$tls_dir/prov16v.key" -out "$tls_dir/prov16v.csr"
check "certificato per $PBX_IP e 127.0.0.1 firmato dalla CA locale" openssl x509 -req -in "$tls_dir/prov16v.csr" \
    -CA "$tls_dir/ca.crt" -CAkey "$tls_dir/ca.key" -CAcreateserial -days 2 \
    -extfile "$tls_dir/prov16v.ext" -out "$tls_dir/prov16v.crt"
install -d -o root -g yggdrasil -m 0750 "$dv_dir"
install -o root -g yggdrasil -m 0640 "$tls_dir/prov16v.crt" "$dv_dir/cert.pem"
install -o root -g yggdrasil -m 0640 "$tls_dir/prov16v.key" "$dv_dir/key.pem"
dv_ca_b64=$(base64 <"$tls_dir/ca.crt" | tr -d '\n')
check "la CA arriva al container dei telefoni (/work/ca.pem)" sipp_relay tel prov-ca "$dv_ca_b64"
check "la CA arriva al container alt (/work/ca.pem)" sipp_relay alt prov-ca "$dv_ca_b64"
cp -p "$config_file" /root/config.toml.16v
restore_on_exit=restore_16v_config
python3 - "$config_file" "$dv_dir" <<'PYEOF'
import sys
path, cert_dir = sys.argv[1], sys.argv[2]
text = open(path).read()
text = text.replace('mode = "direct_http"', 'mode = "direct_tls"', 1)
text = text.replace('bind_addr = "127.0.0.1"', 'bind_addr = "0.0.0.0"', 1)
text = text.replace('http_port = 8080', 'http_port = 8080\nhttps_port = 8443\ncert_path = "%s/cert.pem"\nkey_path = "%s/key.pem"' % (cert_dir, cert_dir), 1)
# Stesso file (stesso inode, proprietario e modo): solo il contenuto cambia.
with open(path, "w") as f:
    f.write(text)
PYEOF
check "config.toml in direct_tls su 0.0.0.0, HTTPS 8443 con il certificato di prova" \
    test "$(grep -cxE 'mode = "direct_tls"|bind_addr = "0.0.0.0"|https_port = 8443|cert_path = "'"$dv_dir"'/cert.pem"|key_path = "'"$dv_dir"'/key.pem"' "$config_file")" = "5"
dv_ui_base_saved="$ui_base"
dv_health_saved="$health_url"
ui_base=https://127.0.0.1:8443
health_url=$ui_base/healthz
pv_restart direct_tls
dv_platform_on="{\"public_url\":\"$pv_https\",\"sip_host\":\"$PBX_IP\",\"allow_plain_http\":false}"
dv_platform_plain="{\"public_url\":\"$pv_https\",\"sip_host\":\"$PBX_IP\",\"allow_plain_http\":true}"
ui_status=$(pv_platform "$dv_platform_on")
check "PUT /platform/provisioning public_url $pv_https, host SIP $PBX_IP, HTTP in chiaro spento -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(dv_networks dv-reti '[]')
check "reti del provisioning di acme senza restrizioni -> 200 (stato $ui_status)" test "$ui_status" = "200"
dv_url=$(pv_url dv-url "$tenant_slug" "$acme_cookie")
dv_tok=$(pv_token_of "$dv_url")
check "URL di provisioning di acme: $pv_https/_prov/<token>/ con un token di 32 caratteri" \
    test "${dv_url%/_prov/*}|${#dv_tok}" = "$pv_https|32"
dv_url_beta=$(pv_url dv-url-beta beta "$beta_cookie")
dv_tok_beta=$(pv_token_of "$dv_url_beta")
check "token di beta letto, diverso da quello di acme" test "${#dv_tok_beta}" = "32" -a "$dv_tok_beta" != "$dv_tok"
dv_time=$(date +%s)
ui_status=$(api dv-int-161 POST "/$tenant_slug/extensions" "$acme_cookie" "number=161&display_name=$(dv_q "$dv_name161")")
check "POST interno 161 «$dv_name161» -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(api dv-int-162 POST "/$tenant_slug/extensions" "$acme_cookie" "number=162&display_name=$(dv_q "$dv_hostile")")
check "POST interno 162 con il nome ostile «$dv_hostile» -> 201 (stato $ui_status: $(head -c 200 /root/ui-dv-int-162.body))" test "$ui_status" = "201"
ui_status=$(api dv-int-163 POST "/$tenant_slug/extensions" "$acme_cookie" 'number=163&display_name=Postazione+16v')
check "POST interno 163 -> 201 (stato $ui_status)" test "$ui_status" = "201"
dv_user163=$(json_get /root/ui-dv-int-163.body 'd["sip_username"]')
dv_pass163=$(json_get /root/ui-dv-int-163.body 'd["sip_password"]')
check "utente SIP di 163 e password presenti" test "$dv_user163" = "$tenant_slug-163" -a -n "$dv_pass163"
ui_status=$(api dv-opz-161 PUT "/$tenant_slug/extensions/161/options" "$acme_cookie" 'max_devices=2')
check "PUT /extensions/161/options max_devices=2 -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api dv-opz-162 PUT "/$tenant_slug/extensions/162/options" "$acme_cookie" 'max_devices=3')
check "PUT /extensions/162/options max_devices=3 -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api dv-opz-163 PUT "/$tenant_slug/extensions/163/options" "$acme_cookie" 'hot_desk=true')
check "PUT /extensions/163/options hot_desk=true -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo gli interni, entro 30 s" wait_for 30 reload_ok_since "$dv_time"
for dv_pair in "80:5E:C0:AA:19:61 yealink T54W 161" "00:04:13:AA:19:62 snom D785 161" \
    "00:0B:82:AA:19:63 grandstream GRP2614 162" "0C:38:3E:AA:19:64 fanvil X4U 162" \
    "64:16:7F:AA:19:65 poly VVX450 162" "80:5E:C0:AA:19:66 yealink T46U 163"; do
    read -r dv_m dv_v dv_mo dv_x <<<"$dv_pair"
    ui_status=$(pv_phone dv-tel POST "/$tenant_slug/phones" "$(pv_phone_json "$dv_m" "$dv_v" "$dv_mo" "$dv_x")")
    check "POST /$tenant_slug/phones $dv_v $dv_mo $dv_m -> $dv_x: 201 (stato $ui_status: $(head -c 200 /root/ui-dv-tel.body))" test "$ui_status" = "201"
done
ui_status=$(ct_post dv-bianchi "$(ct_json Centralino Bianchi "" "" "" ufficio:"02 7654321")")
check "POST /api/v1/contacts «Centralino Bianchi» (02 7654321) -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(ct_post dv-dupont "$(ct_json Bureau Dupont "" "" "" ufficio:"+33 1 23456789")")
check "POST /api/v1/contacts «Bureau Dupont» (+33 1 23456789) -> 201 (stato $ui_status)" test "$ui_status" = "201"
dv_files=("$dv_mac_y.cfg" "$dv_mac_s.xml" "cfg$dv_mac_g.xml" "$dv_mac_f.cfg" "$dv_mac_p-yggdrasil.cfg" "$dv_mac_d.cfg")
declare -A dv_sha0=()
for dv_f in "${dv_files[@]}"; do
    dv_sha0[$dv_f]=$(dv_sha "$dv_f")
    check "SHA-256 di $dv_f con la directory mai salvata (${dv_sha0[$dv_f]:0:12})" test "${#dv_sha0[$dv_f]}" = "64"
done
check "GET di $dv_mac_y.cfg -> 200" test "$(dv_conf y0 "$dv_mac_y.cfg")" = "200"
check "il file Yealink non ha righe remote_phonebook (directory spenta)" \
    test "$(grep -c '^remote_phonebook\.\|^features\.remote_phonebook' /root/dv-y0.body || true)" = "0"

echo "-- 1. migrazione 20 e predefiniti: seed ACL ancora 8 (più la 9 e la 10 della Fase 4); GET /provisioning/directory spenta con i valori di §10.1; URL d'esempio con il token solo per Scrittura; valori fuori dai limiti -> 422"
check "versioni di migrazione lette da MongoDB" mongo_rec personali-seed
check "migrazioni della telefonia fino alla 20" grep -qE '^migrazioni yggdrasil-telephony (.*,)?20(,.*)?$' "$rec_relay_file"
check "seed ACL ancora alla versione 8 più la 9 e la 10 (moduli Users e Applications della Fase 4)" grep -qE '^migrazioni yggdrasil-acl (.*,)?8,9,10$' "$rec_relay_file"
ui_status=$(api dv-predefiniti GET "/$tenant_slug/provisioning/directory" "$acme_cookie")
check "GET /$tenant_slug/provisioning/directory -> 200: spenta, tre elenchi, 1000 voci, 60 minuti, nessun prefisso, mai salvata (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-predefiniti.body '(d["enabled"], d["extensions"], d["shared"], d["personal"], d["max_entries"], d["refresh_min"], d["outside_prefix"], d["updated_at"], d["url_masked"], d["plain_http"])')" \
    = "200 (False, True, True, True, 1000, 60, '', None, False, False)"
check "json_url_example con il token per l'amministratore: ${pv_https}/_prov/<token>/dir/<mac>/directory.json" \
    test "$(json_get /root/ui-dv-predefiniti.body 'd["json_url_example"]')" = "${dv_url}dir/<mac>/directory.json"
check "nove URL d'esempio: tre Yealink, due Snom, Grandstream, Fanvil, Poly e il JSON" \
    test "$(json_get /root/ui-dv-predefiniti.body '[f["vendor"] for f in d["formats"]]')" \
    = "['yealink', 'yealink', 'yealink', 'snom', 'snom', 'grandstream', 'fanvil', 'poly', None]"
check "Cache-Control no-store" test "$(header_values dv-predefiniti cache-control)" = "no-store"
dv_tecnico_cookie=$(rec_login dv-login-tecnico "$tenant_slug" dv16v-tecnico || true)
check "login di dv16v-tecnico (Phones: Lettura)" test -n "$dv_tecnico_cookie"
ui_status=$(api dv-lettura GET "/$tenant_slug/provisioning/directory" "$dv_tecnico_cookie")
check "con Phones: Lettura: 200, url_masked e <token> negli URL d'esempio (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-lettura.body '(d["url_masked"], d["json_url_example"].count("/_prov/<token>/"), all("/_prov/<token>/" in f["url"] for f in d["formats"]))')" \
    = "200 (True, 1, True)"
check "la risposta in lettura non contiene il token" not grep -qF -- "$dv_tok" /root/ui-dv-lettura.body
ui_status=$(api_json dv-lettura-put PUT "/$tenant_slug/provisioning/directory" "$dv_tecnico_cookie" "$(dv_settings)")
check "con Phones: Lettura il PUT è negato (403, stato $ui_status)" test "$ui_status" = "403"
for dv_bad in "max_entries=20|max_entries|Le voci vanno da 50 a 5000" "max_entries=5001|max_entries|Le voci vanno da 50 a 5000" \
    "refresh_min=10|refresh_min|L'intervallo va da 15 a 1440 minuti" "outside_prefix=12345|outside_prefix|Il prefisso per l'esterno ha al massimo 4 cifre" \
    "outside_prefix=0a|outside_prefix|Il prefisso per l'esterno ha al massimo 4 cifre"; do
    IFS='|' read -r dv_pair dv_field dv_msg <<<"$dv_bad"
    ui_status=$(dv_put dv-422 "$dv_pair")
    check "PUT con $dv_pair -> 422 sul campo $dv_field «$dv_msg» (stato $ui_status)" \
        test "$ui_status $(json_get /root/ui-dv-422.body 'd["field"] + "|" + d["message"]')" = "422 $dv_field|$dv_msg"
done
check "i rifiuti non hanno salvato nulla: ancora spenta e mai salvata" \
    test "$(api dv-dopo-422 GET "/$tenant_slug/provisioning/directory" "$acme_cookie") $(json_get /root/ui-dv-dopo-422.body '(d["enabled"], d["updated_at"])')" = "200 (False, None)"

echo "-- 2. spenta: salvata spenta, i sei file hanno lo SHA-256 di prima; dir/<mac>/yealink-interni.xml -> 404 vuoto, senza evento"
ui_status=$(dv_put dv-spenta enabled=false)
check "PUT /provisioning/directory enabled=false -> 200 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-spenta.body '(d["enabled"], d["updated_at"] is not None)')" = "200 (False, True)"
for dv_f in "${dv_files[@]}"; do
    check "$dv_f con la directory spenta: SHA-256 uguale a prima" test "$(dv_sha "$dv_f")" = "${dv_sha0[$dv_f]}"
done
dv_ev0=$(dv_events)
check "directory spenta: yealink-interni.xml -> 404" test "$(dv_get tel spenta "$dv_mac_y" yealink-interni.xml)" = "404"
check "il 404 ha il corpo vuoto" test ! -s /root/dv-spenta.body
check "directory spenta: directory.json -> 404" test "$(dv_get tel spenta-json "$dv_mac_y" directory.json)" = "404"
check "directory spenta: $dv_mac_p-directory.xml di Poly -> 404" test "$(dv_fetch tel spenta-poly "${dv_url}$dv_mac_p-directory.xml")" = "404"
check "nessun evento prov_scan per $SIPP_PHONE_IP" test "$(dv_events)" = "$dv_ev0"

echo "-- 3. accensione: audit provisioning.directory.set; Yealink con le rubriche remote 1 e 2 e flash_time 3600, Snom con setting-files e dkey_directory, Grandstream P330-P332, Poly con la directory, Fanvil invariato (Task 1)"
ui_status=$(dv_put dv-accesa)
check "PUT /provisioning/directory enabled=true -> 200 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-accesa.body '(d["enabled"], d["updated_by"] is not None)')" = "200 (True, True)"
check "audit_log di acme letto da MongoDB" mongo_rec prov-registri
check "audit provisioning.directory.set «attiva: enabled»" \
    grep -q '^acme .*"action":"provisioning.directory.set".*"subject":"attiva: enabled"' "$rec_relay_file"
check "GET di $dv_mac_y.cfg -> 200" test "$(dv_conf y-accesa "$dv_mac_y.cfg")" = "200"
check "Yealink: remote_phonebook.data.1 = yealink-interni.xml «Interni»" \
    test "$(grep -cxF -e "remote_phonebook.data.1.url = ${dv_url}dir/$dv_mac_y/yealink-interni.xml" -e 'remote_phonebook.data.1.name = Interni' /root/dv-y-accesa.body)" = "2"
check "Yealink: remote_phonebook.data.2 = yealink-rubrica.xml «Rubrica»" \
    test "$(grep -cxF -e "remote_phonebook.data.2.url = ${dv_url}dir/$dv_mac_y/yealink-rubrica.xml" -e 'remote_phonebook.data.2.name = Rubrica' /root/dv-y-accesa.body)" = "2"
check "Yealink: nessuna riga 3 (161 non è legato a un utente)" \
    test "$(grep -c '^remote_phonebook\.data\.3\.' /root/dv-y-accesa.body || true)" = "0"
check "Yealink: ricerca del nome spenta e flash_time 3600" \
    test "$(grep -cxF -e 'features.remote_phonebook.enable = 0' -e 'features.remote_phonebook.flash_time = 3600' /root/dv-y-accesa.body)" = "2"
check "GET di $dv_mac_s.xml -> 200" test "$(dv_conf s-accesa "$dv_mac_s.xml")" = "200"
check "Snom: setting-files con snom-tbook.xml" \
    test "$(dv_xml s-accesa 'root.find("setting-files/file").get("url")')" = "${dv_url}dir/$dv_mac_s/snom-tbook.xml"
check "Snom: dkey_directory apre snom-menu.xml" \
    test "$(dv_xml s-accesa 'root.find(".//dkey_directory").text')" = "url ${dv_url}dir/$dv_mac_s/snom-menu.xml"
check "GET di cfg$dv_mac_g.xml -> 200" test "$(dv_conf g-accesa "cfg$dv_mac_g.xml")" = "200"
check "Grandstream: P330 3 (HTTPS), P331 con il MAC senza schema, P332 60" \
    test "$(dv_xml g-accesa '"|".join(next(root.iter(p)).text for p in ("P330", "P331", "P332"))')" = "3|$PBX_IP:8443/_prov/$dv_tok/dir/$dv_mac_g|60"
check "GET di $dv_mac_p-yggdrasil.cfg -> 200" test "$(dv_conf p-accesa "$dv_mac_p-yggdrasil.cfg")" = "200"
check "Poly: feature.directory.enabled 1 e dir.local.readonly 1" \
    test "$(dv_xml p-accesa '"|".join(e.get(k) for k in ("feature.directory.enabled", "dir.local.readonly") for e in root.iter() if k in e.attrib)')" = "1|1"
# last_fetch si annota al massimo una volta al minuto per IP e file: la
# richiesta dal container alt (IP diverso) annota lo scaricamento dopo
# l'accensione, che serve all'avviso rubrica_mai_scaricata più sotto.
pv_get alt dv-flip-f "${dv_url}$dv_mac_f.cfg" "" >/dev/null 2>&1 || true
check "Fanvil: il file di configurazione resta uguale (nessuna chiave della rubrica, vincolo 13 del Task 1)" \
    test "$(dv_sha "$dv_mac_f.cfg")" = "${dv_sha0[$dv_mac_f.cfg]}"
check "GET di $dv_mac_d.cfg (postazione) -> 200" test "$(dv_conf d-accesa "$dv_mac_d.cfg")" = "200"
check "Yealink della postazione: rubriche «Interni|Rubrica», nessun «I miei contatti»" test "$(dv_yl_names d-accesa)" = "Interni|Rubrica"
ui_status=$(dv_detail det-f "$dv_mac_f")
check "il Fanvil ha scaricato la configurazione ma non la rubrica: avviso rubrica_mai_scaricata (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-det-f.body '("rubrica_mai_scaricata" in d["warnings"], d["last_directory"])')" = "200 (True, None)"
ui_status=$(dv_detail det-y "$dv_mac_y")
check "dettaglio del Yealink: directory.formats con yealink-interni, yealink-rubrica e directory.json, token mascherato (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-det-y.body '([f["name"] for f in d["directory"]["formats"]], all("/_prov/<token>/" in f["url"] for f in d["directory"]["formats"]))')" \
    = "200 (['yealink-interni.xml', 'yealink-rubrica.xml', 'directory.json'], True)"
check "il dettaglio non contiene il token" not grep -qF -- "$dv_tok" /root/ui-dv-det-y.body

echo "-- 4. interni Yealink: XML valido (esempio del Task 1), intestazioni, nome ostile con l'escape giusto, numeri degli interni"
check "yealink-interni.xml -> 200" test "$(dv_get tel yi "$dv_mac_y" yealink-interni.xml)" = "200"
check "struttura dell'esempio yealink.xml del Task 1" dv_valid tel yi yealink.xml
check "intestazioni: text/xml; charset=utf-8, private, no-cache, nosniff, nessun Set-Cookie" \
    test "$(dv_header yi content-type)|$(dv_header yi cache-control)|$(dv_header yi x-content-type-options)|$(dv_header yi set-cookie | wc -l)" \
    = "text/xml; charset=utf-8|private, no-cache|nosniff|0"
check "ETag forte di 16 cifre esadecimali ($(dv_header yi etag))" grep -qxE '"[0-9a-f]{16}"' <<<"$(dv_header yi etag)"
check "titolo «Interni»" test "$(dv_xml yi 'root.find("Title").text')" = "Interni"
check "162 ha il nome ostile intatto dopo il parsing: «$dv_hostile»" \
    test "$(dv_xml yi 'next(e.find("Name").text for e in root.iter("DirectoryEntry") if e.find("Telephone").text == "162")')" = "$dv_hostile"
check "nel corpo il nome ostile è con l'escape (&lt;x&gt; e &amp;), mai <x> crudo" \
    test "$(grep -cF '&lt;x&gt; &amp; Nicolò' /root/dv-yi.body) $(grep -cF '<x>' /root/dv-yi.body || true)" = "1 0"
check "161, 162 e 163 con etichetta «Interno» e il numero dell'interno" \
    test "$(dv_xml yi 'sorted(t.text for t in root.iter("Telephone") if t.get("label") == "Interno" and t.text in ("161", "162", "163"))')" = "['161', '162', '163']"
check "161 si chiama «$dv_name161»" \
    test "$(dv_xml yi 'next(e.find("Name").text for e in root.iter("DirectoryEntry") if e.find("Telephone").text == "161")')" = "$dv_name161"

echo "-- 5. rubrica Yealink e numero da comporre: 027654321 (non +39…), 0033… per la Francia; con outside_prefix 0 i numeri esterni hanno lo 0, gli interni no"
check "yealink-rubrica.xml -> 200" test "$(dv_get tel yr "$dv_mac_y" yealink-rubrica.xml)" = "200"
check "struttura dell'esempio yealink.xml" dv_valid tel yr yealink.xml
dv_dial() {
    dv_xml "$1" 'next(t.text for e in root.iter("DirectoryEntry") if e.find("Name").text == "'"$2"'" for t in e.iter("Telephone"))'
}
check "«Centralino Bianchi»: 027654321 con l'etichetta Ufficio" \
    test "$(dv_dial yr 'Centralino Bianchi') $(dv_xml yr 'next(t.get("label") for e in root.iter("DirectoryEntry") if e.find("Name").text == "Centralino Bianchi" for t in e.iter("Telephone"))')" = "027654321 Ufficio"
check "«Bureau Dupont»: 0033123456789" test "$(dv_dial yr 'Bureau Dupont')" = "0033123456789"
check "nessun numero con il + nella rubrica" test "$(grep -c '>+' /root/dv-yr.body || true)" = "0"
ui_status=$(dv_put dv-prefisso outside_prefix=0)
check "PUT outside_prefix 0 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "yealink-rubrica.xml con il prefisso -> 200" test "$(dv_get tel yr0 "$dv_mac_y" yealink-rubrica.xml)" = "200"
check "con il prefisso: 0027654321 e 00033123456789" test "$(dv_dial yr0 'Centralino Bianchi') $(dv_dial yr0 'Bureau Dupont')" = "0027654321 00033123456789"
check "yealink-interni.xml con il prefisso -> 200" test "$(dv_get tel yi0 "$dv_mac_y" yealink-interni.xml)" = "200"
check "gli interni restano senza prefisso (161)" test "$(dv_dial yi0 "$dv_name161")" = "161"
ui_status=$(dv_put dv-prefisso-via)
check "PUT senza prefisso -> 200 (stato $ui_status)" test "$ui_status" = "200"

echo "-- 6. ricerca: Yealink la ignora (Task 1); minibrowser Snom e JSON per nome (bianchi) e per cifre (7654321); q vuoto dà tutto; q di 101 caratteri dà un elenco vuoto"
check "Yealink: yealink-rubrica.xml?q=bianchi -> 200" test "$(dv_get tel yr-q "$dv_mac_y" 'yealink-rubrica.xml?q=bianchi')" = "200"
check "Yealink: q ignorato, le stesse voci di yealink-rubrica.xml senza query" \
    test "$(dv_entries yr-q)" = "$(dv_entries yr)" -a "$(dv_entries yr)" = "2"
check "Snom: snom-dir-rubrica.xml?q=bianchi -> 200" test "$(dv_get tel sq-nome "$dv_mac_s" 'snom-dir-rubrica.xml?q=bianchi')" = "200"
check "struttura dell'esempio snom-directory.xml" dv_valid tel sq-nome snom-directory.xml
check "q=bianchi: solo «Centralino Bianchi (Ufficio)»" \
    test "$(dv_xml sq-nome '[e.find("Name").text for e in root.iter("DirectoryEntry")]')" = "['Centralino Bianchi (Ufficio)']"
check "Snom: snom-dir-rubrica.xml?q=7654321 -> 200" test "$(dv_get tel sq-cifre "$dv_mac_s" 'snom-dir-rubrica.xml?q=7654321')" = "200"
check "q=7654321 (per cifre): solo Bianchi con 027654321" \
    test "$(dv_xml sq-cifre '[(e.find("Name").text, e.find("Telephone").text) for e in root.iter("DirectoryEntry")]')" = "[('Centralino Bianchi (Ufficio)', '027654321')]"
check "Snom: snom-dir-rubrica.xml?q= -> 200" test "$(dv_get tel sq-vuoto "$dv_mac_s" 'snom-dir-rubrica.xml?q=')" = "200"
check "q vuoto: tutta la rubrica (2 voci)" test "$(dv_entries sq-vuoto)" = "2"
dv_q101=$(python3 -c 'print("a" * 101)')
check "Snom: q di 101 caratteri -> 200" test "$(dv_get tel sq-lungo "$dv_mac_s" "snom-dir-rubrica.xml?q=$dv_q101")" = "200"
check "q di 101 caratteri: nessuna voce" test "$(dv_entries sq-lungo)" = "0"
check "JSON: directory.json?list=rubrica&q=bianchi -> 200" test "$(dv_get tel jq "$dv_mac_s" 'directory.json?list=rubrica&q=bianchi')" = "200"
check "JSON con q=bianchi: total 1, «Centralino Bianchi»" test "$(dv_json jq '(d["total"], [e["name"] for e in d["entries"]])')" = "(1, ['Centralino Bianchi'])"
check "JSON con q di 101 caratteri -> 200 con total 0" \
    test "$(dv_get tel jq-lungo "$dv_mac_s" "directory.json?q=$dv_q101") $(dv_json jq-lungo 'd["total"]')" = "200 0"

echo "-- 7. personali: pd161 crea «Studio Verdi»; 161 legato a pd161: riga «I miei contatti» nel file; elenco vuoto con la scelta spenta, «Studio Verdi» accesa; la scelta non cambia il file"
dv_cookie_pd=$(pc_login dv-login-pd pd161 || true)
check "login di pd161" test -n "$dv_cookie_pd"
ui_status=$(pc_post dv-verdi "$dv_cookie_pd" "$(ct_json Studio Verdi "" "" "" cellulare:"+39 333 7161161")")
check "pd161: POST /api/v1/me/contacts «Studio Verdi» (+39 333 7161161) -> 201 (stato $ui_status)" test "$ui_status" = "201"
dv_id_verdi=$(pc_id dv-verdi)
check "GET /api/v1/me/settings di pd161: scelta phone_directory spenta di predefinito" test "$(dv_me dv-me0 "$dv_cookie_pd" 'd["phone_directory"]')" = "False"
ui_status=$(pc_link dv-lega 161 "$dv_id_pd161")
check "PUT /extensions/161/user pd161 -> 200 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-lega.body 'd["user"]["username"]')" = "200 pd161"
check "GET di $dv_mac_y.cfg -> 200" test "$(dv_conf y-legato "$dv_mac_y.cfg")" = "200"
check "Yealink: rubriche «Interni|Rubrica|I miei contatti», la 3 è yealink-personali.xml" \
    test "$(dv_yl_names y-legato) $(grep -cxF "remote_phonebook.data.3.url = ${dv_url}dir/$dv_mac_y/yealink-personali.xml" /root/dv-y-legato.body)" = "Interni|Rubrica|I miei contatti 1"
dv_sha_legato=$(dv_sha "$dv_mac_y.cfg")
check "yealink-personali.xml con la scelta spenta -> 200" test "$(dv_get tel yp0 "$dv_mac_y" yealink-personali.xml)" = "200"
check "scelta spenta: nessuna voce, titolo «I miei contatti»" test "$(dv_entries yp0) $(dv_xml yp0 'root.find("Title").text')" = "0 I miei contatti"
ui_status=$(v1 dv-scelta PATCH /api/v1/me/settings "$dv_cookie_pd" '{"phone_directory":true}')
check "pd161: PATCH /api/v1/me/settings phone_directory true -> 200 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-scelta.body 'd["phone_directory"]')" = "200 True"
check "GET /api/v1/me/settings di pd161: phone_directory true, caller_name ancora true (campo assente resta)" \
    test "$(dv_me dv-me1 "$dv_cookie_pd" '(d["phone_directory"], d["caller_name"])')" = "(True, True)"
check "yealink-personali.xml con la scelta accesa -> 200" test "$(dv_get tel yp1 "$dv_mac_y" yealink-personali.xml)" = "200"
check "struttura dell'esempio yealink.xml" dv_valid tel yp1 yealink.xml
check "scelta accesa: «Studio Verdi» con $dv_personal_dial (Cellulare)" \
    test "$(dv_xml yp1 '[(e.find("Name").text, t.get("label"), t.text) for e in root.iter("DirectoryEntry") for t in e.iter("Telephone")]')" \
    = "[('Studio Verdi', 'Cellulare', '$dv_personal_dial')]"
check "la scelta non cambia il file Yealink (SHA-256 uguale a prima della scelta)" test "$(dv_sha "$dv_mac_y.cfg")" = "$dv_sha_legato"

echo "-- 8. limite: 60 contatti Prova16v, max_entries 50: rubrica Yealink di 50 voci, last_directory.truncated e rubrica_tagliata; tbook Snom di 50 item con prima gli interni e i personali"
dv_fail=0
for i in $(seq -w 1 60); do
    [ "$(ct_post dv-prova "$(ct_json Prova16v "$i" "" "" "" ufficio:"06 55516$i")")" = "201" ] || dv_fail=$((dv_fail + 1))
done
check "60 contatti «Prova16v NN» creati (rifiutati: $dv_fail)" test "$dv_fail" = "0"
check "rubrica di acme: 62 contatti" test "$(ct_total)" = "62"
check "JSON degli interni del T54W -> 200" test "$(dv_get tel j-interni "$dv_mac_y" 'directory.json?list=interni')" = "200"
dv_interni=$(dv_json j-interni '" ".join(e["numbers"][0]["dial"] for e in d["entries"])')
dv_n_interni=$(dv_json j-interni 'd["total"]')
check "interni di acme: $dv_n_interni, ognuno con un numero, meno di 49" \
    test "$(dv_json j-interni 'all(len(e["numbers"]) == 1 for e in d["entries"])')" = "True" -a "$dv_n_interni" -lt 49
ui_status=$(dv_put dv-50 max_entries=50)
check "PUT max_entries 50 -> 200 (stato $ui_status)" test "$ui_status" = "200"
dv_flip "$dv_mac_y" yealink-rubrica.xml
check "yealink-rubrica.xml -> 200" test "$(dv_get tel yr50 "$dv_mac_y" yealink-rubrica.xml)" = "200"
check "la rubrica Yealink ha 50 voci" test "$(dv_entries yr50)" = "50"
ui_status=$(dv_detail det-taglio "$dv_mac_y")
check "dettaglio: last_directory yealink da $SIPP_PHONE_IP tagliato, avviso rubrica_tagliata (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-det-taglio.body '(d["last_directory"]["format"], d["last_directory"]["ip"], d["last_directory"]["truncated"], d["last_directory"]["entries"], "rubrica_tagliata" in d["warnings"])')" \
    = "200 ('yealink', '$SIPP_PHONE_IP', True, 50, True)"
check "snom-tbook.xml -> 200" test "$(dv_get tel tb50 "$dv_mac_s" snom-tbook.xml)" = "200"
check "struttura dell'esempio snom-tbook.xml" dv_valid tel tb50 snom-tbook.xml
check "il tbook ha 50 item" test "$(dv_xml tb50 'len(list(root.iter("item")))')" = "50"
check "prima gli interni ($dv_n_interni, in ordine), poi il personale $dv_personal_dial" \
    test "$(dv_xml tb50 '" ".join(i.find("number").text for i in list(root.iter("item"))[:'"$((dv_n_interni + 1))"'])')" = "$dv_interni $dv_personal_dial"
ui_status=$(dv_put dv-1000)
check "PUT max_entries 1000 -> 200 (stato $ui_status)" test "$ui_status" = "200"

echo "-- 9. Snom: tbook valido con complete=\"true\" e un item per numero con i tipi mappati; menu con gli elenchi del telefono e «Cerca nella rubrica»; pagine di 20 voci con «Avanti»; maschera di ricerca"
check "snom-tbook.xml -> 200" test "$(dv_get tel tb "$dv_mac_s" snom-tbook.xml)" = "200"
check "struttura dell'esempio snom-tbook.xml" dv_valid tel tb snom-tbook.xml
check "tbook complete=\"true\"" test "$(dv_xml tb 'root.find("tbook").get("complete")')" = "true"
check "un item per numero: $dv_n_interni interni, 1 personale, 62 della rubrica; index da 0 consecutivi" \
    test "$(dv_xml tb '(len(list(root.iter("item"))), [i.get("index") for i in root.iter("item")] == [str(n) for n in range(len(list(root.iter("item"))))])')" \
    = "($((dv_n_interni + 63)), True)"
dv_type() {
    dv_xml tb 'next(i.find("number_type").text for i in root.iter("item") if i.find("number").text == "'"$1"'")'
}
check "tipi mappati: interno business, cellulare mobile, ufficio business" \
    test "$(dv_type 161) $(dv_type "$dv_personal_dial") $(dv_type 027654321)" = "business mobile business"
check "snom-menu.xml -> 200" test "$(dv_get tel menu "$dv_mac_s" snom-menu.xml)" = "200"
check "struttura dell'esempio snom-menu.xml" dv_valid tel menu snom-menu.xml
check "voci del menu: Interni, Rubrica, I miei contatti, Cerca nella rubrica" \
    test "$(dv_xml menu '"|".join(m.get("name") for m in root.iter("MenuItem"))')" = "Interni|Rubrica|I miei contatti|Cerca nella rubrica"
check "la voce Rubrica apre snom-dir-rubrica.xml" \
    test "$(dv_xml menu 'next(m.find("URL").text for m in root.iter("MenuItem") if m.get("name") == "Rubrica")')" = "${dv_url}dir/$dv_mac_s/snom-dir-rubrica.xml"
check "JSON della rubrica dello Snom -> 200" test "$(dv_get tel j-rubrica "$dv_mac_s" 'directory.json?list=rubrica')" = "200"
dv_rows=$(dv_json j-rubrica 'sum(len(e["numbers"]) for e in d["entries"])')
dv_last_page=$(((dv_rows - 1) / 20))
check "righe della rubrica: 62 (un numero per contatto)" test "$dv_rows" = "62"
check "snom-dir-rubrica.xml?page=0 -> 200" test "$(dv_get tel p0 "$dv_mac_s" 'snom-dir-rubrica.xml?page=0')" = "200"
check "struttura dell'esempio snom-directory.xml" dv_valid tel p0 snom-directory.xml
check "pagina 0: 20 voci e «Avanti» (F4) verso page=1" \
    test "$(dv_entries p0) $(dv_xml p0 '(root.find("SoftKeyItem/Name").text, root.find("SoftKeyItem/Label").text, root.find("SoftKeyItem/URL").text)')" \
    = "20 ('F4', 'Avanti', '${dv_url}dir/$dv_mac_s/snom-dir-rubrica.xml?page=1')"
check "snom-dir-rubrica.xml?page=$dv_last_page (ultima) -> 200" test "$(dv_get tel pu "$dv_mac_s" "snom-dir-rubrica.xml?page=$dv_last_page")" = "200"
check "ultima pagina: $((dv_rows - 20 * dv_last_page)) voci, nessun «Avanti»" \
    test "$(dv_entries pu) $(dv_xml pu 'root.find("SoftKeyItem") is None')" = "$((dv_rows - 20 * dv_last_page)) True"
check "page=1000 (oltre 999) -> 404" test "$(dv_get tel p-oltre "$dv_mac_s" 'snom-dir-rubrica.xml?page=1000')" = "404"
check "snom-search-rubrica.xml -> 200" test "$(dv_get tel cerca "$dv_mac_s" snom-search-rubrica.xml)" = "200"
check "struttura dell'esempio snom-input.xml" dv_valid tel cerca snom-input.xml
check "maschera: Url verso snom-dir-rubrica.xml?q=__X__ e InputToken __X__" \
    test "$(dv_xml cerca '(root.find("Url").text, root.find("InputItem/InputToken").text)')" \
    = "('${dv_url}dir/$dv_mac_s/snom-dir-rubrica.xml?q=__X__', '__X__')"

echo "-- 10. Grandstream e Fanvil: phonebook.xml del GRP2614 con i gruppi e i numeri; fanvil.xml del X4U"
check "phonebook.xml -> 200" test "$(dv_get tel gs "$dv_mac_g" phonebook.xml)" = "200"
check "struttura dell'esempio grandstream.xml" dv_valid tel gs grandstream.xml
check "gruppi: 1 Interni e 3 Rubrica (162 non ha un utente: niente personali)" \
    test "$(dv_xml gs '" ".join(g.find("id").text + ":" + g.find("name").text for g in root.iter("pbgroup"))')" = "1:Interni 3:Rubrica"
check "«Centralino Bianchi»: Work 027654321, account 0, gruppo 3" \
    test "$(dv_xml gs 'next((c.find("FirstName").text, c.find("LastName").text, c.find("Phone").get("type"), c.find("Phone/phonenumber").text, c.find("Phone/accountindex").text, c.find("Group").text) for c in root.iter("Contact") if c.find("LastName").text == "Bianchi")')" \
    = "('Centralino', 'Bianchi', 'Work', '027654321', '0', '3')"
check "l'interno 162 nel gruppo 1 con il nome ostile" \
    test "$(dv_xml gs 'next(c.find("FirstName").text for c in root.iter("Contact") if c.find("Phone/phonenumber").text == "162" and c.find("Group").text == "1")')" = "$dv_hostile"
check "fanvil.xml -> 200" test "$(dv_get tel fv "$dv_mac_f" fanvil.xml)" = "200"
check "struttura dell'esempio fanvil.xml" dv_valid tel fv fanvil.xml
check "radice FanvilIPPhoneDirectory, «Centralino Bianchi» con Telephone 027654321" \
    test "$(dv_xml fv '(root.tag, next(e.find("Telephone").text for e in root.iter("DirectoryEntry") if e.find("Name").text == "Centralino Bianchi"))')" \
    = "('FanvilIPPhoneDirectory', '027654321')"
ui_status=$(dv_detail det-f2 "$dv_mac_f")
check "dopo fanvil.xml il Fanvil non ha più rubrica_mai_scaricata; last_directory fanvil (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-det-f2.body '("rubrica_mai_scaricata" in d["warnings"], d["last_directory"]["format"])')" = "200 (False, 'fanvil')"

echo "-- 11. Poly: <mac>-directory.xml valido con item_list; 000000000000-directory.xml -> 404 senza evento; PUT -> 405"
check "$dv_mac_p-directory.xml -> 200" test "$(dv_fetch tel poly "${dv_url}$dv_mac_p-directory.xml")" = "200"
check "struttura dell'esempio poly.xml" dv_valid tel poly poly.xml
check "item_list con «Centralino Bianchi» (fn Centralino, ln Bianchi, ct 027654321)" \
    test "$(dv_xml poly 'next((i.find("fn").text, i.find("ln").text) for i in root.iter("item") if i.find("ct").text == "027654321")')" = "('Centralino', 'Bianchi')"
check "un ct per numero, senza doppioni" test "$(dv_xml poly 'len([i.find("ct").text for i in root.iter("item")]) == len(set(i.find("ct").text for i in root.iter("item")))')" = "True"
dv_ev0=$(dv_events)
check "000000000000-directory.xml -> 404" test "$(dv_fetch tel poly-comune "${dv_url}000000000000-directory.xml")" = "404"
check "nessun evento prov_scan" test "$(dv_events)" = "$dv_ev0"
check "PUT di $dv_mac_p-directory.xml -> 405" test "$(http_status -X PUT --data x "https://127.0.0.1:8443/_prov/$dv_tok/$dv_mac_p-directory.xml")" = "405"
check "POST di dir/<mac>/yealink-interni.xml -> 405" test "$(http_status -X POST --data x "https://127.0.0.1:8443/_prov/$dv_tok/dir/$dv_mac_y/yealink-interni.xml")" = "405"

echo "-- 12. JSON: directory.json con lo schema di §7.8, version 1; list=interni, page=1, q; nessuna email né nota"
check "directory.json del T54W -> 200 application/json" \
    test "$(dv_get tel json "$dv_mac_y" directory.json) $(dv_header json content-type)" = "200 application/json; charset=utf-8"
check "struttura dell'esempio json.json" dv_valid tel json json.json
check "version 1, list tutte, page 0, page_size 200, non tagliato" \
    test "$(dv_json json '(d["version"], d["list"], d["page"], d["page_size"], d["truncated"])')" = "(1, 'tutte', 0, 200, False)"
check "total = voci = $dv_n_interni interni + 1 personale + 62 della rubrica, in quest'ordine" \
    test "$(dv_json json '(d["total"], len(d["entries"]), [e["list"] for e in d["entries"]] == sorted((e["list"] for e in d["entries"]), key=["interni", "personali", "rubrica"].index))')" \
    = "($((dv_n_interni + 63)), $((dv_n_interni + 63)), True)"
check "nessun campo email, notes o id" test "$(grep -cE '"(email|notes|id|_id)"' /root/dv-json.body || true)" = "0"
check "list=interni: solo interni, total $dv_n_interni" \
    test "$(dv_json j-interni '(d["list"], sorted(set(e["list"] for e in d["entries"])), d["total"])')" = "('interni', ['interni'], $dv_n_interni)"
check "directory.json?page=1 -> 200, pagina 1 vuota" \
    test "$(dv_get tel json-p1 "$dv_mac_y" 'directory.json?page=1') $(dv_json json-p1 '(d["page"], d["entries"], d["total"])')" = "200 (1, [], $((dv_n_interni + 63)))"
check "directory.json?q=Verdi -> 200 con il solo personale" \
    test "$(dv_get tel json-q "$dv_mac_y" 'directory.json?q=Verdi') $(dv_json json-q '[(e["list"], e["name"], e["numbers"]) for e in d["entries"]]')" \
    = "200 [('personali', 'Studio Verdi', [{'type': 'cellulare', 'dial': '$dv_personal_dial'}])]"
check "list=sconosciuta -> 404" test "$(dv_get tel json-lista "$dv_mac_y" 'directory.json?list=tutti')" = "404"

echo "-- 13. produttore sbagliato: il Yealink chiede snom-tbook.xml, phonebook.xml o un nome inventato -> 404 vuoto, senza evento"
dv_ev0=$(dv_events)
for dv_name in snom-tbook.xml phonebook.xml fanvil.xml inventato.xml yealink-INTERNI.xml yealink-tutte.xml; do
    check "Yealink $dv_mac_y: dir/<mac>/$dv_name -> 404 vuoto" \
        test "$(dv_get tel sbagliato "$dv_mac_y" "$dv_name")$(stat -c %s /root/dv-sbagliato.body)" = "4040"
done
check "il JSON va a tutti: directory.json del Grandstream -> 200" test "$(dv_get tel json-gs "$dv_mac_g" directory.json)" = "200"
check "nessun evento prov_scan" test "$(dv_events)" = "$dv_ev0"

echo "-- 14. token e MAC: token sconosciuto -> 404 ed evento prov_scan; MAC fuori inventario -> 404 fra gli sconosciuti; token di beta con il MAC di acme -> 404"
dv_ev_alt=$(pv_events "$SIPP_ALT_IP")
check "token sconosciuto da $SIPP_ALT_IP -> 404" \
    test "$(dv_fetch alt token-ignoto "$pv_https/_prov/$dv_fake_token/dir/$dv_mac_y/yealink-interni.xml")" = "404"
dv_scan_more() {
    [ "$(pv_events "$SIPP_ALT_IP")" -gt "$dv_ev_alt" ]
}
check "un evento prov_scan in più per $SIPP_ALT_IP entro 10 s" wait_for 10 dv_scan_more
check "MAC fuori inventario 80:5e:c0:aa:19:99 -> 404" test "$(dv_get tel mac-ignoto "$dv_mac_unknown" yealink-interni.xml)" = "404"
api dv-sconosciuti GET "/$tenant_slug/provisioning/unknown" "$acme_cookie" >/dev/null
check "80:5e:c0:aa:19:99 fra gli sconosciuti di acme con l'IP $SIPP_PHONE_IP" \
    test "$(json_get /root/ui-dv-sconosciuti.body "[u['ip'] for u in d if u['mac'] == '80:5e:c0:aa:19:99']")" = "['$SIPP_PHONE_IP']"
check "token di beta con il MAC del T54W di acme -> 404" \
    test "$(dv_fetch tel beta "${dv_url_beta}dir/$dv_mac_y/yealink-interni.xml")" = "404"
check "i 404 hanno tutti il corpo vuoto (nessun oracolo)" \
    test "$(cat /root/dv-token-ignoto.body /root/dv-mac-ignoto.body /root/dv-beta.body /root/dv-spenta.body | wc -c)" = "0"

echo "-- 18. postazione: 163 occupata da 161 con *11; il telefono della postazione riceve l'elenco personale vuoto e il suo file non ha «I miei contatti»"
check "endpoint di 163 caricato" wait_for 30 ca_endpoint_loaded "$dv_user163"
check "REGISTER di $dv_user163 (porta $dv_port163) -> 200" \
    sipp_relay tel run 30 -sf /sipp/register.xml -s "$dv_user163" -au "$dv_user163" -ap "$dv_pass163" \
    -key contact_port "$dv_port163" -p "$dv_port163" -m 1 "$pbx"
dv_time=$(date +%s)
ui_status=$(api dv-pin PUT "/$tenant_slug/extensions/161/pin" "$acme_cookie" "pin=$dv_pin")
check "PUT /extensions/161/pin -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo il PIN, entro 30 s" wait_for 30 reload_ok_since "$dv_time"
sleep 3
check "la postazione 163 compone *11, poi 161# e il PIN#" \
    sipp_relay tel run 40 -sf /sipp/call-desk-login.xml -s '*11' -key user 161 -key pin "$dv_pin" \
    -key caller "$dv_user163" -au "$dv_user163" -ap "$dv_pass163" -m 1 "$pbx"
check "la postazione 163 è occupata da 161 entro 10 s" wait_for 10 desk_occupant_is 163 161
check "yealink-personali.xml del telefono della postazione -> 200" test "$(dv_get tel desk "$dv_mac_d" yealink-personali.xml)" = "200"
check "elenco personale della postazione vuoto (pd161 ha la scelta accesa)" test "$(dv_entries desk)" = "0"
check "GET di $dv_mac_d.cfg -> 200" test "$(dv_conf d-occupata "$dv_mac_d.cfg")" = "200"
check "il file della postazione non ha «I miei contatti»" \
    test "$(dv_yl_names d-occupata) $(grep -c 'yealink-personali' /root/dv-d-occupata.body || true)" = "Interni|Rubrica 0"
check "la postazione 163 compone *12" sipp_relay tel run 20 -sf /sipp/call-closed-by-pbx.xml -s '*12' \
    -key caller "$dv_user163" -au "$dv_user163" -ap "$dv_pass163" -m 1 "$pbx"
check "la postazione 163 è libera entro 10 s" wait_for 10 desk_occupant_is 163 libera

echo "-- 15. HTTP in chiaro dalla rete fidata: interni e rubrica sì, personali vuoti anche con la scelta accesa, last_directory.scheme http; da un IP non fidato 403"
ui_status=$(pv_platform "$dv_platform_plain")
check "PUT /platform/provisioning allow_plain_http true -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "POST /platform/security/networks $SIPP_PHONE_IP/32 fidata -> 201" sec_add_network "$SIPP_PHONE_IP/32" fidata
dv_plain_ok() {
    [ "$(dv_plain tel chiaro-i "$dv_mac_y" yealink-interni.xml)" = "200" ]
}
check "HTTP dalla rete fidata: yealink-interni.xml -> 200 entro 15 s" wait_for 15 dv_plain_ok
check "in chiaro gli interni ci sono (161)" test "$(dv_dial chiaro-i "$dv_name161")" = "161"
check "HTTP: yealink-rubrica.xml -> 200 con «Centralino Bianchi»" \
    test "$(dv_plain tel chiaro-r "$dv_mac_y" yealink-rubrica.xml) $(dv_dial chiaro-r 'Centralino Bianchi')" = "200 027654321"
check "HTTP: yealink-personali.xml -> 200 senza voci (mai personali in chiaro)" \
    test "$(dv_plain tel chiaro-p "$dv_mac_y" yealink-personali.xml) $(dv_entries chiaro-p)" = "200 0"
dv_flip "$dv_mac_y" directory.json
check "HTTP: directory.json -> 200 senza personali" \
    test "$(dv_plain tel chiaro-j "$dv_mac_y" directory.json) $(dv_json chiaro-j '[e for e in d["entries"] if e["list"] == "personali"]')" = "200 []"
ui_status=$(dv_detail det-chiaro "$dv_mac_y")
check "last_directory: json in http da $SIPP_PHONE_IP (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-det-chiaro.body '(d["last_directory"]["format"], d["last_directory"]["scheme"], d["last_directory"]["ip"])')" \
    = "200 ('json', 'http', '$SIPP_PHONE_IP')"
check "HTTP da $SIPP_ALT_IP (non fidato) -> 403 «Provisioning solo in HTTPS»" \
    test "$(dv_plain alt chiaro-alt "$dv_mac_y" yealink-interni.xml) $(cat /root/dv-chiaro-alt.body)" = "403 Provisioning solo in HTTPS"

echo "-- 16. canale sicuro: 161 «obbligatoria» (SIP cifrato acceso): la directory in HTTP -> 403 SECURE_CONFIG_REFUSED e last_refused; in HTTPS 200"
dv_time=$(date +%s)
ui_status=$(api_json dv-tls-on PUT /platform/sip-tls "$platform_cookie" '{"enabled":true}')
check "PUT /platform/sip-tls enabled=true -> 200 (stato $ui_status: $(head -c 200 /root/ui-dv-tls-on.body))" test "$ui_status" = "200"
check "5061 in ascolto entro 20 s" wait_for 20 ts_tls_listening
check "reload riuscito dopo l'accensione del TLS, entro 30 s" wait_for 30 reload_ok_since "$dv_time"
ui_status=$(api dv-enc PUT "/$tenant_slug/extensions/161" "$acme_cookie" "display_name=$(dv_q "$dv_name161")&encryption=obbligatoria")
check "PUT 161 encryption=obbligatoria -> 200 (stato $ui_status: $(head -c 200 /root/ui-dv-enc.body))" test "$ui_status" = "200"
dv_secure_refused() {
    [ "$(dv_plain tel sicuro "$dv_mac_y" yealink-interni.xml) $(cat /root/dv-sicuro.body)" = "403 Configurazione cifrata: solo in HTTPS" ]
}
check "HTTP: yealink-interni.xml di 161 -> 403 «Configurazione cifrata: solo in HTTPS» entro 10 s" wait_for 10 dv_secure_refused
ui_status=$(dv_detail det-sicuro "$dv_mac_y")
check "last_refused secure_config_over_http da $SIPP_PHONE_IP (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-det-sicuro.body '(d["last_refused"]["reason"], d["last_refused"]["ip"])')" = "200 ('secure_config_over_http', '$SIPP_PHONE_IP')"
check "HTTPS: yealink-interni.xml di 161 -> 200" test "$(dv_get tel sicuro-https "$dv_mac_y" yealink-interni.xml)" = "200"
check "HTTP: il Grandstream di 162 (nessuna cifratura) -> 200" test "$(dv_plain tel sicuro-gs "$dv_mac_g" phonebook.xml)" = "200"
# Ultima richiesta della directory del Grandstream prima della raffica del
# caso 23: la finestra di un minuto del telefono parte al più qui.
dv_gs_last=$(date +%s)
ui_status=$(api dv-enc0 PUT "/$tenant_slug/extensions/161" "$acme_cookie" "display_name=$(dv_q "$dv_name161")&encryption=nessuna")
check "PUT 161 encryption=nessuna -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "tornato «nessuna», HTTP di nuovo 200 entro 10 s" wait_for 10 dv_plain_ok
dv_ast_pid=$(asterisk_pid)
ui_status=$(ts_tls_off)
check "PUT /platform/sip-tls enabled=false restart=true -> 200 (stato $ui_status: $(head -c 200 /root/ui-ts-tls-spegni.body))" test "$ui_status" = "200"
check "Asterisk riavviato: nuovo PID diverso da $dv_ast_pid entro 120 s" wait_for 120 new_asterisk_running "$dv_ast_pid"
check "ARI risponde 200 entro 60 s" wait_for 60 ari_info_is_200
check "5061 chiusa" not ts_tls_listening
for x in 161 162 163; do
    check "endpoint di $x caricato dopo il riavvio entro 60 s" wait_for 60 ca_endpoint_loaded "$tenant_slug-$x"
done

echo "-- 17. TFTP acceso: <token>/<mac>-directory.xml -> ERROR 1 senza evento; il file di configurazione via TFTP resta servito (stessi byte dell'HTTPS)"
ui_status=$(ts_put dv-accendi '{"enabled":true}')
check "PUT /platform/tftp enabled=true -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "la $ts_port UDP è in ascolto entro 20 s" wait_for 20 ts_on_port "$ts_port"
dv_ev0=$(dv_events)
check "TFTP: $dv_mac_p-directory.xml -> ERROR 1" ts_expect dv-poly '^ERROR 1 ' get "$PBX_IP" "$ts_port" "$dv_tok/$dv_mac_p-directory.xml"
check "TFTP: dir/$dv_mac_y/yealink-interni.xml -> ERROR 1" ts_expect dv-dir '^ERROR 1 ' get "$PBX_IP" "$ts_port" "$dv_tok/dir/$dv_mac_y/yealink-interni.xml"
check "nessun evento prov_scan" test "$(dv_events)" = "$dv_ev0"
dv_sha_y=$(dv_sha "$dv_mac_y.cfg")
check "tftp-hpa: <token>/$dv_mac_y.cfg uguale al file in HTTPS" ts_dl hpa dv-y "$dv_tok/$dv_mac_y.cfg" "$dv_sha_y"
ui_status=$(ts_put dv-spegni '{"enabled":false}')
check "PUT /platform/tftp enabled=false -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "DELETE della rete fidata $SIPP_PHONE_IP/32 -> 204" sec_remove_network "$SIPP_PHONE_IP/32"
ui_status=$(pv_platform "$dv_platform_on")
check "allow_plain_http di nuovo spento -> 200 (stato $ui_status)" test "$ui_status" = "200"

echo "-- 19. elenchi del tenant: personali spenti (404 e niente riga), rubrica spenta (niente riga «Rubrica»), tutti spenti con enabled -> 422"
ui_status=$(dv_put dv-senza-pers personal=false)
check "PUT personal false -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "yealink-personali.xml -> 404" test "$(dv_get tel np "$dv_mac_y" yealink-personali.xml)" = "404"
check "directory.json?list=personali -> 404" test "$(dv_get tel np-json "$dv_mac_y" 'directory.json?list=personali')" = "404"
check "snom-dir-personali.xml -> 404" test "$(dv_get tel np-snom "$dv_mac_s" snom-dir-personali.xml)" = "404"
check "GET di $dv_mac_y.cfg -> 200" test "$(dv_conf y-np "$dv_mac_y.cfg")" = "200"
check "Yealink: rubriche «Interni|Rubrica», nessuna riga 3" \
    test "$(dv_yl_names y-np) $(grep -c '^remote_phonebook\.data\.3\.' /root/dv-y-np.body || true)" = "Interni|Rubrica 0"
check "menu Snom senza «I miei contatti»" \
    test "$(dv_get tel menu-np "$dv_mac_s" snom-menu.xml) $(dv_xml menu-np '"|".join(m.get("name") for m in root.iter("MenuItem"))')" = "200 Interni|Rubrica|Cerca nella rubrica"
check "il tbook non ha il personale" \
    test "$(dv_get tel tb-np "$dv_mac_s" snom-tbook.xml) $(grep -c "$dv_personal_dial" /root/dv-tb-np.body || true)" = "200 0"
ui_status=$(dv_put dv-senza-rubrica shared=false)
check "PUT shared false -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "yealink-rubrica.xml -> 404" test "$(dv_get tel nr "$dv_mac_y" yealink-rubrica.xml)" = "404"
check "GET di $dv_mac_y.cfg -> 200" test "$(dv_conf y-nr "$dv_mac_y.cfg")" = "200"
check "Yealink: rubriche «Interni|I miei contatti», indici 1 e 2" \
    test "$(dv_yl_names y-nr) $(grep -cxF "remote_phonebook.data.2.url = ${dv_url}dir/$dv_mac_y/yealink-personali.xml" /root/dv-y-nr.body)" = "Interni|I miei contatti 1"
ui_status=$(dv_put dv-nessuno extensions=false shared=false personal=false)
check "tutti gli elenchi spenti con enabled -> 422 sul campo enabled «Scegli almeno un elenco» (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-nessuno.body '(d["field"], d["message"])')" = "422 ('enabled', 'Scegli almeno un elenco')"
ui_status=$(dv_put dv-tutti)
check "PUT con i tre elenchi -> 200 (stato $ui_status)" test "$ui_status" = "200"

echo "-- 20. ETag: due richieste uguali hanno lo stesso ETag; If-None-Match -> 304 senza corpo e last_directory.unchanged; una modifica della rubrica cambia l'ETag"
check "yealink-interni.xml (prima) -> 200" test "$(dv_get tel et1 "$dv_mac_y" yealink-interni.xml)" = "200"
check "yealink-interni.xml (seconda) -> 200" test "$(dv_get tel et2 "$dv_mac_y" yealink-interni.xml)" = "200"
dv_etag=$(dv_header et1 etag)
check "stesso ETag ($dv_etag)" test -n "$dv_etag" -a "$dv_etag" = "$(dv_header et2 etag)"
dv_flip "$dv_mac_y" yealink-interni.xml
fq_sum tel dv-304 GET "${dv_url}dir/$dv_mac_y/yealink-interni.xml" "" "If-None-Match: $dv_etag" || true
check "If-None-Match uguale -> 304 senza corpo, con l'ETag" \
    test "$(fq_sum_line dv-304 status) $(fq_sum_line dv-304 size) $(sed -n 's/^header etag: //p' /root/prov-dv-304.txt)" = "304 0 $dv_etag"
ui_status=$(dv_detail det-304 "$dv_mac_y")
check "last_directory.unchanged true, da $SIPP_PHONE_IP (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-det-304.body '(d["last_directory"]["unchanged"], d["last_directory"]["ip"])')" = "200 (True, '$SIPP_PHONE_IP')"
check "yealink-rubrica.xml (prima della modifica) -> 200" test "$(dv_get tel etr1 "$dv_mac_y" yealink-rubrica.xml)" = "200"
ui_status=$(ct_post dv-ponte "$(ct_json Ponte Sedici "" "" "" ufficio:"06 5551699")")
check "POST /api/v1/contacts «Ponte Sedici» -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "yealink-rubrica.xml (dopo la modifica) -> 200" test "$(dv_get tel etr2 "$dv_mac_y" yealink-rubrica.xml)" = "200"
check "l'ETag della rubrica è cambiato" test -n "$(dv_header etr1 etag)" -a "$(dv_header etr1 etag)" != "$(dv_header etr2 etag)"
ui_status=$(v1 dv-ponte-via DELETE "/api/v1/contacts/$(ct_id dv-ponte)" "$acme_cookie")
check "DELETE «Ponte Sedici» -> 204 (stato $ui_status)" test "$ui_status" = "204"

echo "-- 21. tasto «Rubrica» e template: modelli dei tasti con directory in posizione 3; Yealink linekey.3, Snom fkey col menu, Poly tasto_orfano; spenta, orfano; {{ directory.json_url }} nelle Aggiunte; anteprima con <token>"
dv_keys='{"keys":[{"module":0,"index":3,"kind":{"type":"directory"}}]}'
for dv_vm in yealink/T54W snom/D785 poly/VVX450; do
    ui_status=$(api_json dv-modello PUT "/$tenant_slug/phone-templates/$dv_vm" "$acme_cookie" "$dv_keys")
    check "PUT /phone-templates/$dv_vm con directory in posizione 3 -> 200 (stato $ui_status: $(head -c 200 /root/ui-dv-modello.body))" test "$ui_status" = "200"
done
check "GET di $dv_mac_y.cfg -> 200" test "$(dv_conf y-tasto "$dv_mac_y.cfg")" = "200"
check "Yealink: linekey.3 tipo 22, xml_phonebook 1 (la «Rubrica»), etichetta Rubrica" \
    test "$(grep -cxF -e 'linekey.3.type = 22' -e 'linekey.3.xml_phonebook = 1' -e 'linekey.3.label = Rubrica' /root/dv-y-tasto.body)" = "3"
check "GET di $dv_mac_s.xml -> 200" test "$(dv_conf s-tasto "$dv_mac_s.xml")" = "200"
check "Snom: fkey idx 2 «Rubrica» con url del menu" \
    test "$(dv_xml s-tasto 'next((k.get("idx"), k.get("label"), k.text) for k in root.iter("fkey") if k.text and "snom-menu" in k.text)')" \
    = "('2', 'Rubrica', 'url ${dv_url}dir/$dv_mac_s/snom-menu.xml')"
dv_orphans() {
    json_get "/root/ui-dv-$1.body" '[(w["index"], w["reason"]) for w in d["warnings"] if isinstance(w, dict) and w.get("type") == "tasto_orfano"]'
}
ui_status=$(dv_detail det-poly "$dv_mac_p")
check "Poly: avviso tasto_orfano in posizione 3, «tasto non disponibile su questo modello» (stato $ui_status)" \
    test "$ui_status $(dv_orphans det-poly)" = "200 [(3, 'tasto non disponibile su questo modello')]"
ui_status=$(dv_put dv-spenta-tasto enabled=false)
check "directory spenta -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(dv_detail det-orfano "$dv_mac_y")
check "Yealink: tasto_orfano in posizione 3, «rubrica per i telefoni spenta» (stato $ui_status)" \
    test "$ui_status $(dv_orphans det-orfano)" = "200 [(3, 'rubrica per i telefoni spenta')]"
check "GET di $dv_mac_y.cfg -> 200" test "$(dv_conf y-orfano "$dv_mac_y.cfg")" = "200"
check "Yealink: linekey.3 senza funzione" grep -qxF 'linekey.3.type = 0' /root/dv-y-orfano.body
ui_status=$(dv_put dv-riaccesa)
check "directory di nuovo accesa -> 200 (stato $ui_status)" test "$ui_status" = "200"
dv_src=$'# dv16v-aggiunte\nphone.dir_json = {{ directory.json_url }}\n'
ui_status=$(fq_put_template dv-aggiunte yealink/T54W extra "$dv_src")
check "PUT /phone-files/yealink/T54W extra con {{ directory.json_url }} -> 200 (stato $ui_status: $(head -c 200 /root/ui-dv-aggiunte.body))" test "$ui_status" = "200"
check "GET di $dv_mac_y.cfg -> 200" test "$(dv_conf y-agg "$dv_mac_y.cfg")" = "200"
check "il file finisce con phone.dir_json = l'URL JSON del telefono" \
    test "$(tail -n 1 /root/dv-y-agg.body)" = "phone.dir_json = ${dv_url}dir/$dv_mac_y/directory.json"
ui_status=$(api dv-anteprima GET "/$tenant_slug/phones/$dv_mac_y/preview" "$acme_cookie")
check "anteprima del T54W -> 200 con almeno 4 URL della directory (3 rubriche e le Aggiunte), tutti con <token> (stato $ui_status)" \
    test "$ui_status $(grep -c '/dir/' /root/ui-dv-anteprima.body) $(grep '/dir/' /root/ui-dv-anteprima.body | grep -vcF '/_prov/<token>/dir/' || true)" = "200 4 0"
check "l'anteprima non contiene il token" not grep -qF -- "$dv_tok" /root/ui-dv-anteprima.body
ui_status=$(api dv-agg-via DELETE "/$tenant_slug/phone-files/yealink/T54W" "$acme_cookie")
check "DELETE /phone-files/yealink/T54W -> 204 (stato $ui_status)" test "$ui_status" = "204"
for dv_vm in yealink/T54W snom/D785 poly/VVX450; do
    ui_status=$(api dv-modello-via DELETE "/$tenant_slug/phone-templates/$dv_vm" "$acme_cookie")
    check "DELETE /phone-templates/$dv_vm -> 204 (stato $ui_status)" test "$ui_status" = "204"
done

echo "-- 22. accesso registrato: dettaglio e pagina del telefono con last_directory e nessun campo personale; /me di pd161 con phone_directory_last, dell'amministratore null"
dv_flip "$dv_mac_y" directory.json
check "directory.json -> 200" test "$(dv_get tel acc "$dv_mac_y" directory.json)" = "200"
ui_status=$(dv_detail det-acc "$dv_mac_y")
check "last_directory: json, https, $SIPP_PHONE_IP, $((dv_n_interni + 62)) voci di interni e rubrica, chiavi di §11 (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-det-acc.body '(d["last_directory"]["format"], d["last_directory"]["scheme"], d["last_directory"]["ip"], d["last_directory"]["entries"], sorted(d["last_directory"]))')" \
    = "200 ('json', 'https', '$SIPP_PHONE_IP', $((dv_n_interni + 62)), ['at', 'entries', 'format', 'ip', 'scheme', 'search', 'truncated', 'unchanged'])"
check "nessun campo personale nel dettaglio (last_personal, id di pd161, «Studio Verdi», $dv_personal_dial)" \
    test "$(grep -cF -e last_personal -e "$dv_id_pd161" -e 'Studio Verdi' -e "$dv_personal_dial" /root/ui-dv-det-acc.body || true)" = "0"
api dv-elenco GET "/$tenant_slug/phones" "$acme_cookie" >/dev/null
check "l'elenco dei telefoni ha last_directory_at per il T54W" \
    test "$(json_get /root/ui-dv-elenco.body "[p['last_directory_at'] is not None for p in (d['items'] if isinstance(d, dict) else d) if p['mac'] == '80:5e:c0:aa:19:61']")" = "[True]"
ui_status=$(ui_request dv-pagina-tel -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/phones/$dv_mac_y")
check "pagina del telefono -> 200 con il riquadro «Rubrica», l'ultimo scaricamento e l'IP (stato $ui_status)" \
    test "$ui_status $(body_has dv-pagina-tel 'data-name="DirectoryPhoneCard"' 'Ultimo scaricamento della rubrica' 'data-name="DirectoryLast"' "$SIPP_PHONE_IP" && echo testi)" = "200 testi"
check "la pagina del telefono non contiene il token, «Studio Verdi» né $dv_personal_dial" \
    test "$(grep -cF -e "$dv_tok" -e 'Studio Verdi' -e "$dv_personal_dial" /root/ui-dv-pagina-tel.body || true)" = "0"
check "GET /api/v1/me/settings di pd161: phone_directory_last con l'IP $SIPP_PHONE_IP e l'istante" \
    test "$(dv_me dv-me-ultimo "$dv_cookie_pd" '(d["phone_directory_last"]["ip"], bool(d["phone_directory_last"]["at"]))')" = "('$SIPP_PHONE_IP', True)"
check "GET /api/v1/me/settings dell'amministratore: phone_directory_last null" test "$(dv_me dv-me-admin "$acme_cookie" 'd["phone_directory_last"]')" = "None"

echo "-- 23. limiti di risorse: 121 richieste in un minuto dallo stesso telefono, la 121ª -> 429 senza evento; reti del tenant che escludono l'IP -> 404 e last_refused"
# La finestra del telefono (120 richieste al minuto, PER_PHONE_PER_MIN) è
# fissa e parte dalla prima richiesta: oltre 60 s dall'ultima del Grandstream
# la raffica apre una finestra nuova.
dv_wait=$((61 - ($(date +%s) - dv_gs_last)))
[ "$dv_wait" -le 0 ] || sleep "$dv_wait"
dv_ev0=$(dv_events)
check "121 richieste di phonebook.xml del Grandstream da $SIPP_PHONE_IP" \
    pv_burst tel dv-raffica 121 "${dv_url}dir/$dv_mac_g/phonebook.xml"
check "le prime 120 -> 200 ($(head -n 120 /root/prov-dv-raffica.stati | sort | uniq -c | tr -s ' \n' ' '))" \
    test "$(head -n 120 /root/prov-dv-raffica.stati | sort -u)" = "200"
check "la 121ª -> 429 con Retry-After in secondi ($(sed -n 121p /root/prov-dv-raffica.retry))" \
    test "$(sed -n 121p /root/prov-dv-raffica.stati) $(sed -n 121p /root/prov-dv-raffica.retry | grep -cE '^[1-9][0-9]*$')" = "429 1"
check "nessun evento prov_scan per il 429" test "$(dv_events)" = "$dv_ev0"
ui_status=$(dv_networks dv-reti-alt "[\"$SIPP_ALT_IP/32\"]")
check "reti del provisioning di acme: solo $SIPP_ALT_IP/32 -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "dal container dei telefoni yealink-interni.xml -> 404" test "$(dv_get tel reti "$dv_mac_y" yealink-interni.xml)" = "404"
ui_status=$(dv_detail det-reti "$dv_mac_y")
check "last_refused da $SIPP_PHONE_IP (stato $ui_status)" \
    test "$ui_status $(json_get /root/ui-dv-det-reti.body 'd["last_refused"]["ip"]')" = "200 $SIPP_PHONE_IP"
check "nessun evento prov_scan" test "$(dv_events)" = "$dv_ev0"
ui_status=$(dv_networks dv-reti-via '[]')
check "reti del provisioning di nuovo vuote -> 200 (stato $ui_status)" test "$ui_status" = "200"

echo "-- 25. pannello e TUI: card «Rubrica sui telefoni», riquadro «Rubrica» del telefono, Switch di «I miei contatti»; directory_settings_get e directory_settings_set, negata senza Phones: Scrittura"
ui_status=$(ui_request dv-pagina-imp -H "Cookie: $acme_cookie" "$ui_base/$tenant_slug/admin/phones?scheda=impostazioni")
check "GET /$tenant_slug/admin/phones?scheda=impostazioni -> 200 con la card «Rubrica sui telefoni» e i suoi campi (stato $ui_status)" \
    test "$ui_status $(body_has dv-pagina-imp 'data-name="DirectoryCard"' 'Rubrica sui telefoni' 'Servi la rubrica ai telefoni' 'Voci al massimo' "Prefisso per l'esterno" 'Formati per produttore' && echo testi)" = "200 testi"
ui_status=$(ui_request dv-pagina-imp-l -H "Cookie: $dv_tecnico_cookie" "$ui_base/$tenant_slug/admin/phones?scheda=impostazioni")
check "la stessa pagina con Phones: Lettura -> 200 senza il token (stato $ui_status)" \
    test "$ui_status $(grep -cF -- "$dv_tok" /root/ui-dv-pagina-imp-l.body || true)" = "200 0"
ui_status=$(pc_page dv-pagina-pd "/$tenant_slug/admin/me/contacts" "$dv_cookie_pd")
check "«I miei contatti» di pd161 -> 200 con lo Switch e l'ultimo scaricamento da $SIPP_PHONE_IP (stato $ui_status)" \
    test "$ui_status $(body_has dv-pagina-pd 'data-name="PhoneDirectoryCard"' 'Mostra i miei contatti sul telefono' "Ultimo scaricamento sul telefono: " " da $SIPP_PHONE_IP" && echo testi)" = "200 testi"
check "directory_settings_get (mrossi): accesa, 1000 voci, URL in chiaro" \
    test "$(ct_tui dv-tui-get '{"op":"directory_settings_get"}' '(r["Ok"]["enabled"], r["Ok"]["max_entries"], r["Ok"]["url_masked"], len(r["Ok"]["formats"]))')" = "(True, 1000, False, 9)"
dv_form() {
    printf '{"op":"directory_settings_set","settings":{"enabled":"true","extensions":"true","shared":"true","personal":"true","max_entries":"%s","refresh_min":"60","outside_prefix":""}}' "$1"
}
check "directory_settings_set con 20 voci: errore «Le voci vanno da 50 a 5000»" \
    grep -qF 'Le voci vanno da 50 a 5000' < <(ct_tui dv-tui-422 "$(dv_form 20)" 'r')
check "directory_settings_set con 1000 voci: Ok, accesa" \
    test "$(ct_tui dv-tui-set "$(dv_form 1000)" '(r["Ok"]["enabled"], r["Ok"]["max_entries"])')" = "(True, 1000)"
tui_input dv-tui-tec "$dv_tecnico_login" '{"Call":{"id":1,"op":{"op":"directory_settings_get"}}}' \
    "{\"Call\":{\"id\":2,\"op\":$(dv_form 1000)}}"
check "tui --raw come dv16v-tecnico: codice 0" test "$(tui_raw dv-tui-tec "$tui_bin" tui --raw)" = "0"
check "dv16v-tecnico: directory_settings_get Ok con url_masked" test "$(tui_reply dv-tui-tec 1 'r["Ok"]["url_masked"]')" = "True"
check "dv16v-tecnico: directory_settings_set negata (nessun Ok)" test "$(tui_reply dv-tui-tec 2 '"Ok" in r')" = "False"
pc_tui_raw dv-tui-ignota '{"op":"phone_directory_set","enabled":true}'
check "un'operazione phone_directory_set non esiste: il canale chiude con «messaggio malformato»" \
    grep -qF 'messaggio malformato' /root/tui-dv-tui-ignota.out

echo "-- 26. backup: un backup manuale e il ripristino del tenant riportano impostazioni della directory, legame e scelta personale; «Studio Verdi» torna sul telefono"
ui_status=$(bk_send dv-esegui POST /platform/backup/esegui)
check "POST /platform/backup/esegui -> 202 (stato $ui_status)" test "$ui_status" = "202"
dv_backup=$(json_get /root/ui-bk-dv-esegui.body 'd["nome"]')
check "il backup $dv_backup finisce entro 60 s ed è leggibile" \
    wait_for 60 bk_state_is "[(f['leggibile']) for f in d['file'] if f['nome'] == '$dv_backup'] + [(d['ultimo_esito'] or {}).get('riuscito')]" "[True, True]"
ui_status=$(dv_put dv-dopo-backup max_entries=500 personal=false)
check "dopo il backup: max_entries 500 e personali spenti -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(v1 dv-scelta-off PATCH /api/v1/me/settings "$dv_cookie_pd" '{"phone_directory":false}')
check "dopo il backup pd161 spegne la scelta -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(pc_link dv-scollega 161 null)
check "dopo il backup 161 scollegato -> 200 (stato $ui_status)" test "$ui_status" = "200"
dv_time=$(date +%s)
ui_status=$(bk_send dv-ripristina POST "/platform/backup/file/$dv_backup/ripristina" '{"tenant":"acme"}')
check "POST /platform/backup/file/$dv_backup/ripristina {\"tenant\":\"acme\"} -> 200 (stato $ui_status: $(head -c 300 /root/ui-bk-dv-ripristina.body))" test "$ui_status" = "200"
dv_admin_ok() {
    bk_login_admin && [ "$(api dv-ripr GET "/$tenant_slug/provisioning/directory" "$acme_cookie")" = "200" ]
}
check "il tenant torna attivo e l'amministratore entra entro 60 s" wait_for 60 dv_admin_ok
check "reload riuscito dopo il ripristino, entro 60 s" wait_for 60 reload_ok_since "$dv_time"
check "impostazioni della directory di nuovo accese, 1000 voci, personali accesi" \
    test "$(json_get /root/ui-dv-ripr.body '(d["enabled"], d["max_entries"], d["personal"])')" = "(True, 1000, True)"
check "161 di nuovo legato a pd161" test "$(pc_ext_user 161)" = "pd161"
dv_login_pd_ok() {
    dv_cookie_pd=$(pc_login dv-login-pd2 pd161 || true)
    [ -n "$dv_cookie_pd" ]
}
check "pd161 entra dopo il ripristino, entro 30 s" wait_for 30 dv_login_pd_ok
check "GET /api/v1/me/settings di pd161: scelta phone_directory di nuovo accesa" test "$(dv_me dv-me-ripr "$dv_cookie_pd" 'd["phone_directory"]')" = "True"
check "yealink-personali.xml dopo il ripristino: «Studio Verdi»" \
    test "$(dv_get tel yp-ripr "$dv_mac_y" yealink-personali.xml) $(dv_xml yp-ripr '[e.find("Name").text for e in root.iter("DirectoryEntry")]')" = "200 ['Studio Verdi']"

echo "-- 27. spegnimento: enabled false, i sei file tornano agli SHA-256 dell'inizio; ogni URL dir/ -> 404"
ui_status=$(dv_put dv-fine enabled=false)
check "PUT /provisioning/directory enabled=false -> 200 (stato $ui_status)" test "$ui_status" = "200"
for dv_f in "${dv_files[@]}"; do
    check "$dv_f: di nuovo lo SHA-256 dell'inizio" test "$(dv_sha "$dv_f")" = "${dv_sha0[$dv_f]}"
done
for dv_pair in "$dv_mac_y yealink-interni.xml" "$dv_mac_y yealink-personali.xml" "$dv_mac_s snom-tbook.xml" "$dv_mac_s snom-menu.xml" \
    "$dv_mac_g phonebook.xml" "$dv_mac_f fanvil.xml" "$dv_mac_y directory.json"; do
    read -r dv_m dv_name <<<"$dv_pair"
    check "spenta: dir/$dv_m/$dv_name -> 404" test "$(dv_get tel fine "$dv_m" "$dv_name")" = "404"
done
check "spenta: $dv_mac_p-directory.xml -> 404" test "$(dv_fetch tel fine-poly "${dv_url}$dv_mac_p-directory.xml")" = "404"

echo "-- 24. riservatezza: nel log del servizio e in audit_log niente nomi e numeri dei personali, testo cercato (bianchi, 7654321) né token; nessun audit degli scaricamenti"
check "audit_log di acme e platform_audit letti da MongoDB" mongo_rec prov-registri
check "audit_log di acme: provisioning.directory.set" grep -q '^acme .*"action":"provisioning.directory.set"' "$rec_relay_file"
check "le sole azioni di audit con «directory» sono provisioning.directory.set (nessun audit degli scaricamenti)" \
    test "$(grep '^acme ' "$rec_relay_file" | grep -o '"action":"[^"]*"' | grep -i directory | sort -u)" = '"action":"provisioning.directory.set"'
dv_segreti=("Studio Verdi" "$dv_personal_dial" "333 7161161" "bianchi" "7654321" "$dv_tok")
dv_etichette=("nome personale «Studio Verdi»" "numero personale da comporre" "numero personale come scritto" "testo cercato «bianchi»" "testo cercato «7654321»" "token di acme")
for i in "${!dv_segreti[@]}"; do
    check "${dv_etichette[$i]}: assente da audit_log e platform_audit" not grep -qF -- "${dv_segreti[$i]}" "$rec_relay_file"
    check "${dv_etichette[$i]}: assente dal log del servizio" absent_from_logs "${dv_segreti[$i]}"
done
check "il log del servizio non ha query della directory (?q= o page=)" \
    test "$(grep -cE '/dir/[0-9a-fA-F]{12}/[^ ]*\?' /var/log/yggdrasil/yggdrasil.log || true)" = "0"

echo "-- pulizia della 16v: telefoni, interni, rubrica, utenti, impostazioni della directory, config.toml di nuovo direct_http su 127.0.0.1"
for dv_m in "$dv_mac_y" "$dv_mac_s" "$dv_mac_g" "$dv_mac_f" "$dv_mac_p" "$dv_mac_d"; do
    ui_status=$(api dv-x DELETE "/$tenant_slug/phones/$dv_m" "$acme_cookie")
    check "DELETE /$tenant_slug/phones/$dv_m (stato $ui_status)" test "$ui_status" = "204"
done
api dv-x DELETE "/$tenant_slug/provisioning/unknown/$dv_mac_unknown" "$acme_cookie" >/dev/null || true
ui_status=$(pc_link dv-x 161 null)
check "scollegamento di 161 (stato $ui_status)" test "$ui_status" = "200"
dv_time=$(date +%s)
for x in 161 162 163; do
    ui_status=$(api dv-x DELETE "/$tenant_slug/extensions/$x" "$acme_cookie")
    check "DELETE interno $x (stato $ui_status)" test "$ui_status" = "204" -o "$ui_status" = "200"
done
check "rubrica di acme svuotata" ct_delete_all "$acme_cookie"
check "nessun contatto condiviso in acme" test "$(ct_total)" = "0"
check "utenti, ruolo, contatti personali, scelte e impostazioni della directory della 16v tolti da MongoDB" mongo_rec directory-pulizia
sed 's/^/   | /' "$rec_relay_file"
check "reload riuscito dopo la pulizia, entro 30 s" wait_for 30 reload_ok_since "$dv_time"
ui_status=$(pv_platform '{"public_url":null,"sip_host":null,"allow_plain_http":false}')
check "provisioning di piattaforma di nuovo spento (stato $ui_status)" test "$ui_status" = "200"
cat /root/config.toml.16v >"$config_file"
check "config.toml di nuovo identico (direct_http su 127.0.0.1), root:yggdrasil 640" \
    test "$(cmp -s "$config_file" /root/config.toml.16v && echo identico) $(stat -c '%U:%G %a' "$config_file")" = "identico root:yggdrasil 640"
rm -f /root/config.toml.16v
restore_on_exit=""
ui_base="$dv_ui_base_saved"
health_url="$dv_health_saved"
pv_restart direct_http
check "l'HTTPS non ascolta più su $PBX_IP:8443" test "$(http_status "$pv_https/healthz")" = "000"
rm -rf "$dv_dir" "$dv_tmp"
rm -f "$tls_dir"/prov16v.* /root/dv-* /root/ui-dv-* /root/ui-bk-dv-* /root/prov-dv-* /root/tui-dv-* /root/tc-dv-* /root/tftp-dv-*
# Il servizio è stato riavviato: le sezioni successive confrontano con
# questi PID.
main_pid=$(svc_pid)
pid_before=$(asterisk_pid)

else
    skip_section 16v
fi
if want f4a; then
echo "== f4a. utenti e ruoli: OpenAPI, errore unico e tenant, ruoli e scalata, sessione limitata e cambio della password, paginazione, disattivazione, se stessi e ultimo gestore, piattaforma e privacy, cancellazione con interno e contatti personali, TUI, audit e riservatezza"
# Spec di utenti e ruoli (Fase 4, pezzo 1), §17 (sezione scritta dal Task 7
# del piano): gira dopo la 16v e prima dei controlli finali; chiede solo la
# 16c (tenant acme e beta, amministratore della piattaforma). Tutto passa
# dalla v1 (/api/v1, cookie ygg_session = <slug>.<token> dal login) salvo
# gli interni (REST di oggi), la TUI (caso 11) e due
# letture in MongoDB con mongo_rec (f4a-stato per la cancellazione del caso
# 9, f4a-audit per il caso 10). Login nuovi per l'amministratore di acme
# (mrossi) e per la piattaforma: le sezioni precedenti possono aver chiuso
# le sessioni (ripristino della 16n).
#
# Utenti operatore (ruolo centralinista: Extensions Lettura, Contacts
# Scrittura), legato-f4a (legato all'interno 147, un contatto personale
# «Studio F4a» e la scelta del nome personale) e riserbo-f4a (creato dalla
# piattaforma, poi privacy-admin). Verificati liberi nell'intero script:
# nessun'altra sezione usa l'interno 147, gli utenti operatore, legato-f4a,
# riserbo-f4a, i ruoli centralinista e privacy-f4a né il prefisso f4a_ delle
# variabili e dei file.
# Nessuna password né cookie nel log del test: f4a_show oscura
# generated_password nei corpi stampati, le password passano a curl e alla
# TUI senza essere stampate.
#
# Scostamenti dalla spec (§17) e dall'ordine:
# - caso 7: chi agisce con Users: Scrittura propria è lui stesso un gestore
#   attivo e su di sé riceve 403 (§6.4), quindi dal tenant non si arriva a
#   last_user_manager; il 409 si prova con la piattaforma (§6.5 vale anche
#   per lei) che toglie i ruoli all'unico gestore del tenant beta (mrossi:
#   l'altro utente di beta, privacy, non ha Users);
# - caso 8: la piattaforma reimposta la password di mrossi di acme con una
#   password scelta; mrossi rientra con la sessione limitata e la cambia di
#   nuovo in password123, che le sezioni successive e la TUI usano;
# - caso 9: «extensions.conf coerente» è lo SHA-256 (senza la riga della
#   data) uguale a quello di prima del legame;
# - ordine: 1-9, 11, pulizia (ruolo in uso 409 in_use, poi utenti e ruolo
#   cancellati) e per ultimo il 10, che cerca nell'audit e nei log tutto
#   quello che la sezione ha fatto.
f4a_ext=147
f4a_admin_password=password123
f4a_op_password2=Operatore-f4a-2
f4a_reset_password=Reimpostata-f4a-9
f4a_link_password1=Legato-f4a-1
f4a_link_password2=Legato-f4a-2
f4a_conf=/etc/yggdrasil/asterisk/extensions.conf
f4a_routes_expected='DELETE /api/v1/roles/{slug}|DELETE /api/v1/users/{id}|GET /api/v1/me|GET /api/v1/permissions/modules|GET /api/v1/platform/tenants/{slug}/roles|GET /api/v1/platform/tenants/{slug}/users|GET /api/v1/roles|GET /api/v1/roles/{slug}|GET /api/v1/users|GET /api/v1/users/{id}|PATCH /api/v1/roles/{slug}|PATCH /api/v1/users/{id}|POST /api/v1/me/password|POST /api/v1/platform/tenants/{slug}/users|POST /api/v1/platform/tenants/{slug}/users/{id}/password-reset|POST /api/v1/roles|POST /api/v1/users|POST /api/v1/users/{id}/password-reset|PUT /api/v1/platform/tenants/{slug}/users/{id}/roles|PUT /api/v1/users/{id}/roles'

# f4a_v1 <nome> <metodo> <percorso> <cookie|-> [JSON]: v1 con il nome
# prefissato da f4a-; stampa il codice HTTP, corpo in
# /root/ui-f4a-<nome>.body.
f4a_v1() {
    v1 "f4a-$1" "${@:2}"
}
# f4a_show <nome> <stato>: diagnostica prima di un controllo, il codice e
# l'inizio del corpo (generated_password e password oscurate).
f4a_show() {
    printf '   | f4a-%s: %s ' "$1" "$2"
    python3 -c '
import json, sys
raw = open(sys.argv[1], "rb").read()
def hide(x):
    if isinstance(x, dict):
        return {k: ("***" if k in ("generated_password", "password") else hide(v)) for k, v in x.items()}
    if isinstance(x, list):
        return [hide(v) for v in x]
    return x
try:
    text = json.dumps(hide(json.loads(raw)), ensure_ascii=False)
except Exception:
    text = raw.decode("utf-8", "replace")
print(text[:500].replace("\n", " "))
' "/root/ui-f4a-$1.body" 2>/dev/null || echo
}
# f4a_get <nome> <espressione Python su d>: valore dal corpo JSON.
f4a_get() {
    json_get "/root/ui-f4a-$1.body" "$2"
}
# f4a_code <nome>: il codice dell'errore unico, o nulla.
f4a_code() {
    f4a_get "$1" 'd["error"]["code"]'
}
# f4a_login <nome> <utente> <password>: login nel tenant acme (POST
# /api/tenant_login, come il form del pannello); stampa il cookie, o nulla
# se il login non riesce. Il codice va su stderr (nel log del test).
f4a_login() {
    local status
    status=$(ui_request "f4a-$1" "${login_form[@]}" --data-urlencode "tenant=$tenant_slug" \
        --data-urlencode "username=$2" --data-urlencode "password=$3" "$ui_base/api/tenant_login")
    echo "   | f4a-$1: login di $2 -> $status ($(header_values "f4a-$1" location))" >&2
    if [ "$status" = "303" ]; then
        session_cookie "f4a-$1"
    fi
    return 0
}
# f4a_platform_login: login della piattaforma; stampa il cookie.
f4a_platform_login() {
    ui_request f4a-login-piattaforma -X POST -H 'Content-Type: application/x-www-form-urlencoded' \
        --data 'username=root&password=password123' "$ui_base/platform/login" >/dev/null
    header_values f4a-login-piattaforma set-cookie | sed -n 's/^\(ygg_platform_session=[^;]*\).*/\1/p' | head -n 1
}
# f4a_json <chiave=valore JSON…>: un oggetto JSON (valori già in JSON).
f4a_json() {
    python3 -c '
import json, sys
print(json.dumps({k: json.loads(v) for k, v in (a.split("=", 1) for a in sys.argv[1:])}))
' "$@"
}
# f4a_str <testo>: il testo come stringa JSON.
f4a_str() {
    python3 -c 'import json, sys; print(json.dumps(sys.argv[1]))' "$1"
}
# f4a_tui <nome> <utente> <password> <JSON dell'operazione> <espressione
# Python su r>: login nel canale locale (password sullo stdin) e una
# chiamata; r è il result ({"Ok": …} oppure {"Err": …}).
f4a_tui() {
    tui_input "f4a-$1" "{\"Login\":{\"tenant\":\"$tenant_slug\",\"username\":\"$2\",\"password\":$(f4a_str "$3")}}" \
        "{\"Call\":{\"id\":1,\"op\":$4}}"
    [ "$(tui_raw "f4a-$1" "$tui_bin" tui --raw)" = "0" ] || { echo "canale non riuscito: $(head -c 300 "/root/tui-f4a-$1.err")"; return 0; }
    tui_reply "f4a-$1" 1 "$5"
}
# f4a_conf_sha: SHA-256 di extensions.conf senza la riga della data.
f4a_conf_sha() {
    grep -v '^; yggdrasil: generato il ' "$f4a_conf" | sha256sum | cut -d' ' -f1
}
f4a_conf_sha_is() {
    [ "$(f4a_conf_sha)" = "$1" ]
}
# f4a_state <id>: utente, ruoli, sessioni, contatti personali, scelte e
# interni legati dell'utente in MongoDB (una riga).
f4a_state() {
    mongo_rec f4a-stato "$1" && cat "$rec_relay_file"
}
# f4a_walk: tutte le pagine di GET /api/v1/users con limit=1 seguendo il
# cursore; gli username, uno per riga, in /root/f4a-pagine.txt.
f4a_walk() {
    local cursor="" page=0 path
    : >/root/f4a-pagine.txt
    while [ "$page" -lt 500 ]; do
        page=$((page + 1))
        path="/api/v1/users?limit=1"
        [ -z "$cursor" ] || path="$path&cursor=$cursor"
        if [ "$(f4a_v1 pagina GET "$path" "$f4a_admin")" != "200" ]; then
            echo "   pagina $page: $(head -c 300 /root/ui-f4a-pagina.body)"
            return 1
        fi
        if [ "$(f4a_get pagina 'len(d["items"])')" -gt 1 ]; then
            echo "   pagina $page: più di una voce"
            return 1
        fi
        f4a_get pagina '"\n".join(u["username"] for u in d["items"])' | sed '/^$/d' >>/root/f4a-pagine.txt
        cursor=$(f4a_get pagina 'd["next_cursor"] or ""')
        [ -n "$cursor" ] || return 0
    done
    echo "   più di 500 pagine"
    return 1
}

echo "-- 0. preparazione: login di mrossi e della piattaforma, id di mrossi"
f4a_admin=$(f4a_login login-admin mrossi "$f4a_admin_password")
check "login di mrossi in acme: cookie ygg_session" test -n "$f4a_admin"
check "il valore del cookie (firmato) porta <slug>.<token> ($tenant_slug.)" \
    test "${f4a_admin#ygg_session=}" != "${f4a_admin#ygg_session=*"$tenant_slug".}"
f4a_platform=$(f4a_platform_login)
check "login della piattaforma: cookie ygg_platform_session" test -n "$f4a_platform"
platform_cookie="$f4a_platform"
ui_status=$(f4a_v1 me-admin GET /api/v1/me "$f4a_admin")
f4a_show me-admin "$ui_status"
f4a_admin_id=$(f4a_get me-admin 'd["id"]')
check "GET /api/v1/me di mrossi -> 200, Users: Scrittura, nessun cambio obbligatorio (stato $ui_status)" \
    test "$ui_status $(f4a_get me-admin '(d["username"], d["permissions"]["Users"], d["must_change_password"])')" \
    = "200 ('mrossi', 'Scrittura', False)"

echo "-- 1. OpenAPI: GET /api/v1/openapi.json senza sessione, 3.1, versione del pacchetto, tutte le rotte di §10"
ui_status=$(f4a_v1 openapi GET /api/v1/openapi.json -)
printf '   | f4a-openapi: %s openapi=%s version=%s\n' "$ui_status" "$(f4a_get openapi 'd["openapi"]')" "$(f4a_get openapi 'd["info"]["version"]')"
check "GET /api/v1/openapi.json senza cookie -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "OpenAPI 3.1 con la versione del pacchetto ($YGGDRASIL_VERSION)" \
    test "$(f4a_get openapi 'd["openapi"].startswith("3.1") and d["info"]["version"]')" = "$YGGDRASIL_VERSION"
# Le rotte del pezzo 2 (applicazioni, credenziale, rubrica, personali,
# storico, chiamate attive) le prova la f4b: qui restano fuori dal confronto.
f4a_routes=$(f4a_get openapi '"|".join(sorted(m.upper() + " " + p for p, ops in d["paths"].items() for m in ops if m in ("get", "post", "put", "patch", "delete") and not p.startswith(("/api/v1/applications", "/api/v1/credential", "/api/v1/contacts", "/api/v1/me/contacts", "/api/v1/me/settings", "/api/v1/cdr", "/api/v1/calls", "/api/v1/platform/calls"))))')
echo "   | rotte: $f4a_routes"
check "le rotte dell'OpenAPI, tolte quelle del pezzo 2, sono esattamente le 20 di §10.2 e §10.3" test "$f4a_routes" = "$f4a_routes_expected"

echo "-- 2. errore unico: 401 senza sessione, 403 tenant_mismatch con Yggdrasil-Tenant sbagliato, 404 e 405 in JSON"
ui_status=$(f4a_v1 anonimo GET /api/v1/users -)
f4a_show anonimo "$ui_status"
check "GET /api/v1/users senza sessione -> 401 unauthenticated con messaggio (stato $ui_status)" \
    test "$ui_status $(f4a_code anonimo) $(f4a_get anonimo 'len(d["error"]["message"]) > 0')" = "401 unauthenticated True"
ui_status=$(ui_request f4a-mismatch -H "Cookie: $f4a_admin" -H 'Yggdrasil-Tenant: beta' "$ui_base/api/v1/users")
f4a_show mismatch "$ui_status"
check "GET /api/v1/users con Yggdrasil-Tenant: beta e la sessione di acme -> 403 tenant_mismatch (stato $ui_status)" \
    test "$ui_status $(f4a_code mismatch)" = "403 tenant_mismatch"
ui_status=$(ui_request f4a-match -H "Cookie: $f4a_admin" -H "Yggdrasil-Tenant: $tenant_slug" "$ui_base/api/v1/users")
f4a_show match "$ui_status"
check "con Yggdrasil-Tenant: $tenant_slug -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(f4a_v1 ignota GET /api/v1/inesistente "$f4a_admin")
f4a_show ignota "$ui_status"
check "GET /api/v1/inesistente -> 404 not_found in JSON (stato $ui_status)" test "$ui_status $(f4a_code ignota)" = "404 not_found"
ui_status=$(f4a_v1 metodo DELETE /api/v1/me "$f4a_admin")
f4a_show metodo "$ui_status"
check "DELETE /api/v1/me -> 405 in JSON con Allow (stato $ui_status, Allow: $(header_values f4a-metodo allow))" \
    test "$ui_status $(f4a_get metodo '"error" in d') $(header_values f4a-metodo allow | grep -c GET)" = "405 True 1"

echo "-- 3. ruoli: «Centralinista» (Extensions Lettura, Contacts Scrittura) creato e modificato; PersonalData: Lettura -> 403; catalogo dei moduli"
ui_status=$(f4a_v1 ruolo POST /api/v1/roles "$f4a_admin" \
    '{"slug":"centralinista","name":"Centralinista","grants":[{"module":"Extensions","level":"Lettura"},{"module":"Contacts","level":"Scrittura"}]}')
f4a_show ruolo "$ui_status"
check "POST /api/v1/roles centralinista -> 201, priorità 10, non di sistema, due voci (stato $ui_status)" \
    test "$ui_status $(f4a_get ruolo '(d["slug"], d["priority"], d["is_system"], sorted((g["module"], g["level"]) for g in d["grants"] if g["level"] != "Nessuno"))')" \
    = "201 ('centralinista', 10, False, [('Contacts', 'Scrittura'), ('Extensions', 'Lettura')])"
ui_status=$(f4a_v1 ruolo-doppio POST /api/v1/roles "$f4a_admin" '{"slug":"centralinista-due","name":"Centralinista"}')
f4a_show ruolo-doppio "$ui_status"
check "un secondo ruolo con lo stesso nome -> 409 duplicate su name (stato $ui_status)" \
    test "$ui_status $(f4a_code ruolo-doppio) $(f4a_get ruolo-doppio 'd["error"]["field"]')" = "409 duplicate name"
ui_status=$(f4a_v1 ruolo-modifica PATCH /api/v1/roles/centralinista "$f4a_admin" '{"description":"Risponde e legge gli interni"}')
f4a_show ruolo-modifica "$ui_status"
check "PATCH /api/v1/roles/centralinista con la descrizione -> 200 (stato $ui_status)" \
    test "$ui_status $(f4a_get ruolo-modifica 'd["description"]')" = "200 Risponde e legge gli interni"
ui_status=$(f4a_v1 scalata POST /api/v1/roles "$f4a_admin" \
    '{"slug":"privacy-f4a","name":"Privacy f4a","grants":[{"module":"PersonalData","level":"Lettura"}]}')
f4a_show scalata "$ui_status"
check "un ruolo con PersonalData: Lettura (sopra i livelli di mrossi) -> 403 forbidden (stato $ui_status)" \
    test "$ui_status $(f4a_code scalata)" = "403 forbidden"
ui_status=$(f4a_v1 scalata-assente GET /api/v1/roles/privacy-f4a "$f4a_admin")
f4a_show scalata-assente "$ui_status"
check "il ruolo privacy-f4a non esiste (404 not_found, stato $ui_status)" test "$ui_status $(f4a_code scalata-assente)" = "404 not_found"
ui_status=$(f4a_v1 sistema PATCH /api/v1/roles/tenant-admin "$f4a_admin" '{"description":"no"}')
f4a_show sistema "$ui_status"
check "PATCH del ruolo di sistema tenant-admin -> 403 forbidden (stato $ui_status)" test "$ui_status $(f4a_code sistema)" = "403 forbidden"
ui_status=$(f4a_v1 moduli GET /api/v1/permissions/modules "$f4a_admin")
f4a_show moduli "$ui_status"
check "GET /api/v1/permissions/modules -> 200, 20 moduli (con Applications del pezzo 2), Users «Utenti e ruoli» con i quattro livelli (stato $ui_status)" \
    test "$ui_status $(f4a_get moduli '(len(d["items"]), [(m["label"], m["levels"]) for m in d["items"] if m["module"] == "Users"])')" \
    = "200 (20, [('Utenti e ruoli', ['Nessuno', 'Elenco', 'Lettura', 'Scrittura'])])"

echo "-- 4. operatore: password generata e ruolo centralinista; sessione limitata (403 password_change_required altrove, anche nella REST e nella TUI); cambio; poi legge gli interni e non li scrive"
ui_status=$(f4a_v1 operatore POST /api/v1/users "$f4a_admin" \
    '{"username":"operatore","display_name":"Operatore f4a","email":"operatore@acme.example","roles":["centralinista"]}')
f4a_show operatore "$ui_status"
f4a_op_id=$(f4a_get operatore 'd["user"]["id"]')
f4a_op_password1=$(f4a_get operatore 'd["generated_password"]')
check "POST /api/v1/users operatore -> 201, attivo, locale, cambio obbligatorio, ruolo centralinista (stato $ui_status)" \
    test "$ui_status $(f4a_get operatore '(d["user"]["active"], d["user"]["auth_source"]["kind"], d["user"]["must_change_password"], d["user"]["roles"])')" \
    = "201 (True, 'local', True, ['centralinista'])"
check "password generata di 20 caratteri dell'alfabeto leggibile (non stampata)" \
    grep -qxE '[abcdefghjkmnpqrstuvwxyzABCDEFGHJKMNPQRSTUVWXYZ23456789]{20}' <<<"$f4a_op_password1"
ui_status=$(f4a_v1 operatore-doppio POST /api/v1/users "$f4a_admin" '{"username":"operatore","display_name":"Altro"}')
f4a_show operatore-doppio "$ui_status"
check "lo stesso username di nuovo -> 409 duplicate su username (stato $ui_status)" \
    test "$ui_status $(f4a_code operatore-doppio) $(f4a_get operatore-doppio 'd["error"]["field"]')" = "409 duplicate username"
f4a_op=$(f4a_login login-operatore operatore "$f4a_op_password1")
check "login di operatore con la password generata: cookie (sessione limitata)" test -n "$f4a_op"
f4a_landing=$(header_values f4a-login-operatore location)
ui_status=$(ui_request f4a-op-arrivo -H "Cookie: $f4a_op" -H 'Accept: text/html' "$ui_base$f4a_landing")
echo "   | f4a-op-arrivo: $f4a_landing -> $ui_status $(header_values f4a-op-arrivo location)"
check "la pagina d'arrivo del login limitato ($f4a_landing) porta a /$tenant_slug/password (stato $ui_status)" \
    test "$ui_status $(header_values f4a-op-arrivo location)" = "303 /$tenant_slug/password"
ui_status=$(f4a_v1 op-limitato-me GET /api/v1/me "$f4a_op")
f4a_show op-limitato-me "$ui_status"
check "sessione limitata: GET /api/v1/me -> 200 con must_change_password (stato $ui_status)" \
    test "$ui_status $(f4a_get op-limitato-me 'd["must_change_password"]')" = "200 True"
ui_status=$(f4a_v1 op-limitato-utenti GET /api/v1/users "$f4a_op")
f4a_show op-limitato-utenti "$ui_status"
check "sessione limitata: GET /api/v1/users -> 403 password_change_required (stato $ui_status)" \
    test "$ui_status $(f4a_code op-limitato-utenti)" = "403 password_change_required"
ui_status=$(f4a_v1 op-limitato-rest GET "/$tenant_slug/extensions" "$f4a_op")
f4a_show op-limitato-rest "$ui_status"
check "sessione limitata: GET /$tenant_slug/extensions (REST di oggi) -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(ui_request f4a-op-limitato-pagina -H "Cookie: $f4a_op" -H 'Accept: text/html' "$ui_base/$tenant_slug/admin/extensions")
echo "   | f4a-op-limitato-pagina: $ui_status $(header_values f4a-op-limitato-pagina location)"
check "sessione limitata: la pagina degli interni porta a /$tenant_slug/password (stato $ui_status)" \
    test "$ui_status $(header_values f4a-op-limitato-pagina location)" = "303 /$tenant_slug/password"
f4a_out=$(f4a_tui tui-limitato operatore "$f4a_op_password1" '{"op":"users_list","q":"","after":""}' '"Err" in r and r["Err"]["message"]')
echo "   | f4a-tui-limitato: $f4a_out"
check "sessione limitata nella TUI: users_list rifiutata con «Devi prima cambiare la password»" \
    test "$f4a_out" = "Devi prima cambiare la password"
ui_status=$(f4a_v1 op-uguale POST /api/v1/me/password "$f4a_op" \
    "$(f4a_json current_password="$(f4a_str "$f4a_op_password1")" new_password="$(f4a_str "$f4a_op_password1")")")
f4a_show op-uguale "$ui_status"
check "cambio con la nuova uguale alla vecchia -> 422 validation su new_password (stato $ui_status)" \
    test "$(f4a_code op-uguale) $(f4a_get op-uguale 'd["error"]["field"]')" = "validation new_password"
ui_status=$(f4a_v1 op-cambio POST /api/v1/me/password "$f4a_op" \
    "$(f4a_json current_password="$(f4a_str "$f4a_op_password1")" new_password="$(f4a_str "$f4a_op_password2")")")
f4a_show op-cambio "$ui_status"
check "POST /api/v1/me/password con la vecchia e la nuova -> 204 (stato $ui_status)" test "$ui_status" = "204"
ui_status=$(f4a_v1 op-me GET /api/v1/me "$f4a_op")
f4a_show op-me "$ui_status"
check "la stessa sessione resta e non è più limitata (Extensions Lettura, Contacts Scrittura, Users Nessuno; stato $ui_status)" \
    test "$ui_status $(f4a_get op-me '(d["must_change_password"], d["permissions"].get("Extensions"), d["permissions"].get("Contacts"), d["permissions"].get("Users", "Nessuno"))')" \
    = "200 (False, 'Lettura', 'Scrittura', 'Nessuno')"
ui_status=$(f4a_v1 op-interni GET "/$tenant_slug/extensions" "$f4a_op")
f4a_show op-interni "$ui_status"
check "operatore legge gli interni: GET /$tenant_slug/extensions -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(api f4a-op-scrive POST "/$tenant_slug/extensions" "$f4a_op" "number=$f4a_ext&display_name=Intruso")
echo "   | f4a-op-scrive: $ui_status $(head -c 200 /root/ui-f4a-op-scrive.body)"
check "operatore non scrive gli interni: POST /$tenant_slug/extensions -> 403 (stato $ui_status)" test "$ui_status" = "403"
ui_status=$(f4a_v1 op-utenti GET /api/v1/users "$f4a_op")
f4a_show op-utenti "$ui_status"
check "operatore senza Users: GET /api/v1/users -> 403 forbidden (stato $ui_status)" test "$ui_status $(f4a_code op-utenti)" = "403 forbidden"

echo "-- 5. paginazione: con limit=1 il cursore porta a tutti gli utenti senza ripetizioni; limite e cursore sbagliati -> 400"
ui_status=$(f4a_v1 tutti GET "/api/v1/users?limit=200" "$f4a_admin")
f4a_get tutti '"\n".join(sorted(u["username"] for u in d["items"]))' | LC_ALL=C sort >/root/f4a-tutti.txt
echo "   | f4a-tutti: $ui_status, $(wc -l </root/f4a-tutti.txt) utenti, next_cursor $(f4a_get tutti 'd["next_cursor"]')"
check "GET /api/v1/users?limit=200 -> 200, una pagina sola con operatore e mrossi (stato $ui_status)" \
    test "$ui_status $(f4a_get tutti 'd["next_cursor"] is None and {"operatore", "mrossi"} <= {u["username"] for u in d["items"]}')" = "200 True"
check "le pagine da una voce seguendo next_cursor finiscono" f4a_walk
echo "   | pagine: $(wc -l </root/f4a-pagine.txt), diverse: $(sort -u /root/f4a-pagine.txt | wc -l), tutti: $(wc -l </root/f4a-tutti.txt)"
check "le pagine hanno tutti gli utenti, ciascuno una volta sola" \
    test "$(LC_ALL=C sort /root/f4a-pagine.txt | uniq -d | wc -l) $(LC_ALL=C sort /root/f4a-pagine.txt | sha256sum)" = "0 $(sha256sum </root/f4a-tutti.txt)"
ui_status=$(f4a_v1 limite GET "/api/v1/users?limit=201" "$f4a_admin")
f4a_show limite "$ui_status"
check "limit=201 -> 400 validation su limit (stato $ui_status)" \
    test "$ui_status $(f4a_code limite) $(f4a_get limite 'd["error"]["field"]')" = "400 validation limit"
ui_status=$(f4a_v1 cursore GET "/api/v1/users?cursor=%21%21non-valido" "$f4a_admin")
f4a_show cursore "$ui_status"
check "cursore illeggibile -> 400 validation su cursor (stato $ui_status)" \
    test "$ui_status $(f4a_code cursore) $(f4a_get cursore 'd["error"]["field"]')" = "400 validation cursor"

echo "-- 6. disattivazione di operatore: la sua sessione aperta riceve 401 subito, il login fallisce come con la password sbagliata; riattivazione e login di nuovo"
ui_status=$(f4a_v1 modifica PATCH "/api/v1/users/$f4a_op_id" "$f4a_admin" '{"display_name":"Operatore centralino","email":null}')
f4a_show modifica "$ui_status"
check "PATCH del nome e dell'email di operatore -> 200 (stato $ui_status)" \
    test "$ui_status $(f4a_get modifica '(d["display_name"], d["email"], d["active"])')" = "200 ('Operatore centralino', None, True)"
ui_status=$(f4a_v1 disattiva PATCH "/api/v1/users/$f4a_op_id" "$f4a_admin" '{"active":false}')
f4a_show disattiva "$ui_status"
check "PATCH active=false -> 200 con active false (stato $ui_status)" test "$ui_status $(f4a_get disattiva 'd["active"]')" = "200 False"
ui_status=$(f4a_v1 op-chiusa GET /api/v1/me "$f4a_op")
f4a_show op-chiusa "$ui_status"
check "la sessione aperta di operatore -> 401 unauthenticated subito (stato $ui_status)" \
    test "$ui_status $(f4a_code op-chiusa)" = "401 unauthenticated"
ui_status=$(f4a_v1 op-chiusa-rest GET "/$tenant_slug/extensions" "$f4a_op")
f4a_show op-chiusa-rest "$ui_status"
check "anche sulla REST di oggi -> 401 (stato $ui_status)" test "$ui_status" = "401"
f4a_out=$(f4a_login login-disattivato operatore "$f4a_op_password2")
check "login di operatore disattivato con la password giusta: nessun cookie" test -z "$f4a_out"
f4a_out=$(f4a_login login-sbagliato operatore Sbagliata-f4a-0)
check "login con la password sbagliata: nessun cookie" test -z "$f4a_out"
check "disattivato e password sbagliata: stessa risposta (codice e corpo)" \
    test "$(cat /root/ui-f4a-login-disattivato.body | sha256sum) $(sed -n 1p /root/ui-f4a-login-disattivato.headers | tr -d '\r')" \
    = "$(cat /root/ui-f4a-login-sbagliato.body | sha256sum) $(sed -n 1p /root/ui-f4a-login-sbagliato.headers | tr -d '\r')"
ui_status=$(f4a_v1 riattiva PATCH "/api/v1/users/$f4a_op_id" "$f4a_admin" '{"active":true}')
f4a_show riattiva "$ui_status"
check "PATCH active=true -> 200 con active true (stato $ui_status)" test "$ui_status $(f4a_get riattiva 'd["active"]')" = "200 True"
f4a_op=$(f4a_login login-riattivato operatore "$f4a_op_password2")
check "login di operatore riattivato: cookie" test -n "$f4a_op"
ui_status=$(f4a_v1 op-riattivato GET /api/v1/me "$f4a_op")
f4a_show op-riattivato "$ui_status"
check "GET /api/v1/me di operatore riattivato -> 200 (stato $ui_status)" test "$ui_status" = "200"

echo "-- 7. mrossi non disattiva, non cancella e non cambia i ruoli di se stesso (403); nessuno lascia il tenant senza gestori (409 last_user_manager)"
ui_status=$(f4a_v1 se-disattiva PATCH "/api/v1/users/$f4a_admin_id" "$f4a_admin" '{"active":false}')
f4a_show se-disattiva "$ui_status"
check "mrossi disattiva se stesso -> 403 forbidden (stato $ui_status)" test "$ui_status $(f4a_code se-disattiva)" = "403 forbidden"
ui_status=$(f4a_v1 se-cancella DELETE "/api/v1/users/$f4a_admin_id" "$f4a_admin")
f4a_show se-cancella "$ui_status"
check "mrossi cancella se stesso -> 403 forbidden (stato $ui_status)" test "$ui_status $(f4a_code se-cancella)" = "403 forbidden"
ui_status=$(f4a_v1 se-ruoli PUT "/api/v1/users/$f4a_admin_id/roles" "$f4a_admin" '{"roles":[]}')
f4a_show se-ruoli "$ui_status"
check "mrossi si toglie i ruoli -> 403 forbidden (stato $ui_status)" test "$ui_status $(f4a_code se-ruoli)" = "403 forbidden"
ui_status=$(f4a_v1 se-attivo GET "/api/v1/users/$f4a_admin_id" "$f4a_admin")
f4a_show se-attivo "$ui_status"
check "mrossi resta attivo con tenant-admin (stato $ui_status)" \
    test "$ui_status $(f4a_get se-attivo '(d["active"], d["roles"])')" = "200 (True, ['tenant-admin'])"
ui_status=$(f4a_v1 beta-utenti GET /api/v1/platform/tenants/beta/users "$f4a_platform")
f4a_show beta-utenti "$ui_status"
f4a_beta_admin_id=$(f4a_get beta-utenti '[u["id"] for u in d["items"] if u["username"] == "mrossi"][0]')
check "utenti di beta letti dalla piattaforma: mrossi è l'unico con tenant-admin (stato $ui_status)" \
    test "$ui_status $(f4a_get beta-utenti '[u["username"] for u in d["items"] if "tenant-admin" in u["roles"] and u["active"]]')" = "200 ['mrossi']"
ui_status=$(f4a_v1 ultimo PUT "/api/v1/platform/tenants/beta/users/$f4a_beta_admin_id/roles" "$f4a_platform" '{"roles":[]}')
f4a_show ultimo "$ui_status"
check "la piattaforma toglie i ruoli all'unico gestore di beta -> 409 last_user_manager (stato $ui_status)" \
    test "$ui_status $(f4a_code ultimo)" = "409 last_user_manager"
ui_status=$(f4a_v1 beta-dopo GET "/api/v1/platform/tenants/beta/users?q=mrossi" "$f4a_platform")
f4a_show beta-dopo "$ui_status"
check "mrossi di beta tiene tenant-admin" \
    test "$(f4a_get beta-dopo '[u["roles"] for u in d["items"] if u["username"] == "mrossi"]')" = "[['tenant-admin']]"

echo "-- 8. piattaforma: crea riserbo-f4a e gli assegna privacy-admin; mrossi non lo modifica né ne reimposta la password (403); la piattaforma reimposta la password di mrossi, la sua sessione cade"
ui_status=$(f4a_v1 riserbo POST "/api/v1/platform/tenants/$tenant_slug/users" "$f4a_platform" '{"username":"riserbo-f4a","display_name":"Riserbo f4a"}')
f4a_show riserbo "$ui_status"
f4a_riserbo_id=$(f4a_get riserbo 'd["user"]["id"]')
f4a_riserbo_password=$(f4a_get riserbo 'd["generated_password"]')
check "POST /api/v1/platform/tenants/$tenant_slug/users riserbo-f4a -> 201 con la password generata (stato $ui_status)" \
    test "$ui_status $(f4a_get riserbo 'len(d["generated_password"])')" = "201 20"
ui_status=$(f4a_v1 riserbo-ruoli-piattaforma GET "/api/v1/platform/tenants/$tenant_slug/roles" "$f4a_platform")
f4a_show riserbo-ruoli-piattaforma "$ui_status"
check "la piattaforma legge i ruoli di acme (privacy-admin fra questi; stato $ui_status)" \
    test "$ui_status $(f4a_get riserbo-ruoli-piattaforma '"privacy-admin" in [r["slug"] for r in d["items"]]')" = "200 True"
ui_status=$(f4a_v1 riserbo-privacy PUT "/api/v1/platform/tenants/$tenant_slug/users/$f4a_riserbo_id/roles" "$f4a_platform" '{"roles":["privacy-admin"]}')
f4a_show riserbo-privacy "$ui_status"
check "la piattaforma assegna privacy-admin a riserbo-f4a -> 200 (stato $ui_status)" \
    test "$ui_status $(f4a_get riserbo-privacy 'd["roles"]')" = "200 ['privacy-admin']"
ui_status=$(f4a_v1 riserbo-modifica PATCH "/api/v1/users/$f4a_riserbo_id" "$f4a_admin" '{"display_name":"Cambiato da mrossi"}')
f4a_show riserbo-modifica "$ui_status"
check "mrossi modifica riserbo-f4a -> 403 forbidden (stato $ui_status)" test "$ui_status $(f4a_code riserbo-modifica)" = "403 forbidden"
ui_status=$(f4a_v1 riserbo-reset POST "/api/v1/users/$f4a_riserbo_id/password-reset" "$f4a_admin")
f4a_show riserbo-reset "$ui_status"
check "mrossi reimposta la password di riserbo-f4a -> 403 forbidden (stato $ui_status)" test "$ui_status $(f4a_code riserbo-reset)" = "403 forbidden"
ui_status=$(f4a_v1 riserbo-toglie PUT "/api/v1/users/$f4a_riserbo_id/roles" "$f4a_admin" '{"roles":[]}')
f4a_show riserbo-toglie "$ui_status"
check "mrossi toglie privacy-admin a riserbo-f4a -> 403 forbidden (stato $ui_status)" test "$ui_status $(f4a_code riserbo-toglie)" = "403 forbidden"
ui_status=$(f4a_v1 riserbo-dopo GET "/api/v1/users/$f4a_riserbo_id" "$f4a_admin")
f4a_show riserbo-dopo "$ui_status"
check "riserbo-f4a invariato (nome e privacy-admin)" \
    test "$(f4a_get riserbo-dopo '(d["display_name"], d["roles"])')" = "('Riserbo f4a', ['privacy-admin'])"
ui_status=$(f4a_v1 reset-admin POST "/api/v1/platform/tenants/$tenant_slug/users/$f4a_admin_id/password-reset" "$f4a_platform" \
    "$(f4a_json password="$(f4a_str "$f4a_reset_password")")")
f4a_show reset-admin "$ui_status"
check "la piattaforma reimposta la password di mrossi con una password scelta -> 200, cambio obbligatorio, nessuna password generata (stato $ui_status)" \
    test "$ui_status $(f4a_get reset-admin '(d["user"]["must_change_password"], "generated_password" in d)')" = "200 (True, False)"
ui_status=$(f4a_v1 admin-caduta GET /api/v1/me "$f4a_admin")
f4a_show admin-caduta "$ui_status"
check "la vecchia sessione di mrossi -> 401 (stato $ui_status)" test "$ui_status $(f4a_code admin-caduta)" = "401 unauthenticated"
f4a_out=$(f4a_login login-admin-vecchia mrossi "$f4a_admin_password")
check "la vecchia password di mrossi non entra più" test -z "$f4a_out"
f4a_admin=$(f4a_login login-admin-reimpostata mrossi "$f4a_reset_password")
check "mrossi entra con la password reimpostata (sessione limitata)" test -n "$f4a_admin"
ui_status=$(f4a_v1 admin-limitato GET /api/v1/users "$f4a_admin")
f4a_show admin-limitato "$ui_status"
check "mrossi limitato: GET /api/v1/users -> 403 password_change_required (stato $ui_status)" \
    test "$ui_status $(f4a_code admin-limitato)" = "403 password_change_required"
ui_status=$(f4a_v1 admin-cambio POST /api/v1/me/password "$f4a_admin" \
    "$(f4a_json current_password="$(f4a_str "$f4a_reset_password")" new_password="$(f4a_str "$f4a_admin_password")")")
f4a_show admin-cambio "$ui_status"
check "mrossi rimette la sua password -> 204 (stato $ui_status)" test "$ui_status" = "204"
ui_status=$(f4a_v1 admin-libero GET /api/v1/users "$f4a_admin")
f4a_show admin-libero "$ui_status"
check "la stessa sessione di mrossi legge di nuovo gli utenti (stato $ui_status)" test "$ui_status" = "200"

echo "-- 9. cancellazione di legato-f4a, legato all'interno $f4a_ext con un contatto personale: legame tolto, extensions.conf come prima del legame, contatti, scelte e sessioni spariti"
ui_status=$(f4a_v1 legato POST /api/v1/users "$f4a_admin" \
    "$(f4a_json username='"legato-f4a"' display_name='"Legato f4a"' password="$(f4a_str "$f4a_link_password1")")")
f4a_show legato "$ui_status"
f4a_link_id=$(f4a_get legato 'd["user"]["id"]')
check "POST /api/v1/users legato-f4a con la password scelta -> 201, senza password generata (stato $ui_status)" \
    test "$ui_status $(f4a_get legato '"generated_password" in d')" = "201 False"
f4a_link=$(f4a_login login-legato legato-f4a "$f4a_link_password1")
check "login di legato-f4a: cookie (sessione limitata)" test -n "$f4a_link"
ui_status=$(f4a_v1 legato-cambio POST /api/v1/me/password "$f4a_link" \
    "$(f4a_json current_password="$(f4a_str "$f4a_link_password1")" new_password="$(f4a_str "$f4a_link_password2")")")
f4a_show legato-cambio "$ui_status"
check "legato-f4a cambia la password -> 204 (stato $ui_status)" test "$ui_status" = "204"
f4a_t=$(date +%s)
ui_status=$(api f4a-interno POST "/$tenant_slug/extensions" "$f4a_admin" "number=$f4a_ext&display_name=Legato f4a")
echo "   | f4a-interno: $ui_status"
check "POST /$tenant_slug/extensions $f4a_ext -> 201 (stato $ui_status)" test "$ui_status" = "201"
check "reload riuscito dopo la creazione di $f4a_ext, entro 30 s" wait_for 30 reload_ok_since "$f4a_t"
f4a_sha1=$(f4a_conf_sha)
f4a_t=$(date +%s)
ui_status=$(api_json f4a-lega PUT "/$tenant_slug/extensions/$f4a_ext/user" "$f4a_admin" "{\"user_id\":\"$f4a_link_id\"}")
f4a_show lega "$ui_status"
check "PUT /$tenant_slug/extensions/$f4a_ext/user legato-f4a -> 200 (stato $ui_status)" \
    test "$ui_status $(f4a_get lega 'd["user"]["username"]')" = "200 legato-f4a"
check "reload riuscito dopo il legame, entro 30 s" wait_for 30 reload_ok_since "$f4a_t"
echo "   | SHA-256 di extensions.conf: prima del legame ${f4a_sha1:0:12}, dopo $(f4a_conf_sha | cut -c1-12)"
ui_status=$(f4a_v1 legato-contatto POST /api/v1/me/contacts "$f4a_link" \
    '{"first_name":"Studio","last_name":"F4a","company":"","email":"","notes":"","numbers":[{"type":"ufficio","number":"+39 02 4444147"}]}')
f4a_show legato-contatto "$ui_status"
check "legato-f4a crea un contatto personale -> 201 (stato $ui_status)" test "$ui_status" = "201"
ui_status=$(f4a_v1 legato-scelta PATCH /api/v1/me/settings "$f4a_link" '{"caller_name":true}')
f4a_show legato-scelta "$ui_status"
check "legato-f4a salva la scelta del nome personale -> 200 (stato $ui_status)" test "$ui_status" = "200"
f4a_out=$(f4a_state "$f4a_link_id")
echo "   | prima: $f4a_out"
check "in MongoDB prima: utente, un contatto, la scelta, l'interno $f4a_ext e una sessione" \
    grep -qE "^utenti=1 ruoli=[01] sessioni=1 contatti=1 impostazioni=1 interni=$f4a_ext\$" <<<"$f4a_out"
f4a_t=$(date +%s)
ui_status=$(f4a_v1 legato-cancella DELETE "/api/v1/users/$f4a_link_id" "$f4a_admin")
f4a_show legato-cancella "$ui_status"
check "DELETE /api/v1/users/<legato-f4a> -> 204 (stato $ui_status)" test "$ui_status" = "204"
ui_status=$(f4a_v1 legato-assente GET "/api/v1/users/$f4a_link_id" "$f4a_admin")
f4a_show legato-assente "$ui_status"
check "GET dell'utente cancellato -> 404 not_found (stato $ui_status)" test "$ui_status $(f4a_code legato-assente)" = "404 not_found"
ui_status=$(f4a_v1 legato-sessione GET /api/v1/me "$f4a_link")
f4a_show legato-sessione "$ui_status"
check "la sessione di legato-f4a -> 401 (stato $ui_status)" test "$ui_status" = "401"
ui_status=$(f4a_v1 interno-dopo GET "/$tenant_slug/extensions/$f4a_ext" "$f4a_admin")
f4a_show interno-dopo "$ui_status"
check "l'interno $f4a_ext resta, senza utente legato (stato $ui_status)" \
    test "$ui_status $(f4a_get interno-dopo 'd.get("user")')" = "200 None"
check "extensions.conf torna allo SHA-256 di prima del legame entro 30 s" wait_for 30 f4a_conf_sha_is "$f4a_sha1"
f4a_out=$(f4a_state "$f4a_link_id")
echo "   | dopo: $f4a_out"
check "in MongoDB dopo: nessun utente, ruolo, sessione, contatto personale, scelta né legame" \
    test "$f4a_out" = "utenti=0 ruoli=0 sessioni=0 contatti=0 impostazioni=0 interni=-"
f4a_t=$(date +%s)
ui_status=$(api f4a-interno-via DELETE "/$tenant_slug/extensions/$f4a_ext" "$f4a_admin")
echo "   | f4a-interno-via: $ui_status"
check "DELETE /$tenant_slug/extensions/$f4a_ext (pulizia) -> 200 (stato $ui_status)" test "$ui_status" = "200"
check "reload riuscito dopo la pulizia dell'interno, entro 30 s" wait_for 30 reload_ok_since "$f4a_t"

echo "-- 11. TUI: elenco di utenti e ruoli con lo stesso esito di permessi della v1"
f4a_out=$(f4a_tui tui-utenti mrossi "$f4a_admin_password" '{"op":"users_list","q":"operatore","after":""}' \
    '[(u["username"], u["roles"], u["actions"]["edit"], u["actions"]["reset_password"]) for u in r["Ok"]["users"]] if "Ok" in r else r')
echo "   | f4a-tui-utenti: $f4a_out"
check "TUI di mrossi: users_list mostra operatore con centralinista, modificabile" \
    test "$f4a_out" = "[('operatore', ['centralinista'], True, True)]"
f4a_out=$(f4a_tui tui-riserbo mrossi "$f4a_admin_password" '{"op":"users_list","q":"riserbo","after":""}' \
    '[(u["username"], u["roles"], u["actions"]["edit"], u["actions"]["reset_password"], u["actions"]["set_roles"]) for u in r["Ok"]["users"]] if "Ok" in r else r')
echo "   | f4a-tui-riserbo: $f4a_out"
check "TUI di mrossi: riserbo-f4a (privacy-admin) senza modifica, reimpostazione né ruoli, come i 403 della v1" \
    test "$f4a_out" = "[('riserbo-f4a', ['privacy-admin'], False, False, False)]"
f4a_out=$(f4a_tui tui-ruoli mrossi "$f4a_admin_password" '{"op":"roles_list"}' \
    'sorted((x["slug"], x["editable"]) + ((x["users"],) if x["slug"] == "centralinista" else ()) for x in r["Ok"]["roles"] if x["slug"] in ("centralinista", "tenant-admin")) if "Ok" in r else r')
echo "   | f4a-tui-ruoli: $f4a_out"
check "TUI di mrossi: roles_list con centralinista (modificabile, 1 utente) e tenant-admin (non modificabile)" \
    test "$f4a_out" = "[('centralinista', True, 1), ('tenant-admin', False)]"
f4a_out=$(f4a_tui tui-operatore operatore "$f4a_op_password2" '{"op":"users_list","q":"","after":""}' '"Err" in r')
echo "   | f4a-tui-operatore: $f4a_out $(tui_reply f4a-tui-operatore 1 'r.get("Err")')"
check "TUI di operatore (senza Users): users_list rifiutata, come il 403 della v1" test "$f4a_out" = "True"
f4a_out=$(f4a_tui tui-operatore-ruoli operatore "$f4a_op_password2" '{"op":"roles_list"}' '"Err" in r')
echo "   | f4a-tui-operatore-ruoli: $f4a_out"
check "TUI di operatore: roles_list rifiutata" test "$f4a_out" = "True"

echo "-- pulizia della f4a: centralinista in uso (409 in_use), poi operatore, il ruolo e riserbo-f4a cancellati"
ui_status=$(f4a_v1 ruolo-in-uso DELETE /api/v1/roles/centralinista "$f4a_admin")
f4a_show ruolo-in-uso "$ui_status"
check "DELETE del ruolo centralinista assegnato a operatore -> 409 in_use con l'elenco degli utenti (stato $ui_status)" \
    test "$ui_status $(f4a_code ruolo-in-uso) $(f4a_get ruolo-in-uso 'd["error"]["users"]')" = "409 in_use ['operatore']"
ui_status=$(f4a_v1 operatore-via DELETE "/api/v1/users/$f4a_op_id" "$f4a_admin")
f4a_show operatore-via "$ui_status"
check "DELETE di operatore -> 204 (stato $ui_status)" test "$ui_status" = "204"
ui_status=$(f4a_v1 ruolo-via DELETE /api/v1/roles/centralinista "$f4a_admin")
f4a_show ruolo-via "$ui_status"
check "DELETE del ruolo centralinista -> 204 (stato $ui_status)" test "$ui_status" = "204"
ui_status=$(f4a_v1 riserbo-libero PUT "/api/v1/platform/tenants/$tenant_slug/users/$f4a_riserbo_id/roles" "$f4a_platform" '{"roles":[]}')
f4a_show riserbo-libero "$ui_status"
check "la piattaforma toglie privacy-admin a riserbo-f4a -> 200 (stato $ui_status)" test "$ui_status" = "200"
ui_status=$(f4a_v1 riserbo-via DELETE "/api/v1/users/$f4a_riserbo_id" "$f4a_admin")
f4a_show riserbo-via "$ui_status"
check "ora mrossi cancella riserbo-f4a -> 204 (stato $ui_status)" test "$ui_status" = "204"

echo "-- 10. audit: tutte le azioni nell'audit del tenant e della piattaforma; nessuna password nel log del servizio né nell'audit"
check "audit letto da MongoDB" mongo_rec f4a-audit
cp "$rec_relay_file" /root/f4a-audit.txt
grep -v '^voce ' /root/f4a-audit.txt | sed 's/^/   | /'
for f4a_entry in "user.create operatore" "user.update operatore" "user.disable operatore" "user.enable operatore" \
    "user.roles riserbo-f4a" "user.password_change operatore" "user.password_change mrossi" \
    "user.password_reset mrossi" "user.create legato-f4a" "user.delete legato-f4a" "user.delete operatore" \
    "user.create riserbo-f4a" "user.delete riserbo-f4a" \
    "role.create centralinista" "role.update centralinista" "role.delete centralinista"; do
    check "audit di acme: $f4a_entry" grep -q "^acme ${f4a_entry%% *} ${f4a_entry#* }" /root/f4a-audit.txt
done
check "audit di acme: la reimpostazione di mrossi ha l'attore della piattaforma (piattaforma:<id>)" \
    grep -qE '^acme user\.password_reset mrossi.* piattaforma:[^ ]+$' /root/f4a-audit.txt
for f4a_entry in "tenant_user.create $tenant_slug/riserbo-f4a" "tenant_user.roles $tenant_slug/riserbo-f4a" \
    "tenant_user.password_reset $tenant_slug/mrossi"; do
    check "audit della piattaforma: $f4a_entry" grep -q "^piattaforma $f4a_entry" /root/f4a-audit.txt
done
check "la modifica rifiutata del ruolo di sistema e il ruolo privacy-f4a non sono nell'audit" \
    not grep -qE '^acme role\.[a-z]+ (tenant-admin|privacy-f4a)' /root/f4a-audit.txt
check "nessun hash di password nell'audit" not grep -qE 'password_hash|\$argon2' /root/f4a-audit.txt
for f4a_secret in "$f4a_op_password1" "$f4a_op_password2" "$f4a_reset_password" "$f4a_link_password1" \
    "$f4a_link_password2" "$f4a_riserbo_password"; do
    check "una password della sezione (${#f4a_secret} caratteri) assente dall'audit" \
        not grep -qF -- "$f4a_secret" /root/f4a-audit.txt
    check "la stessa password assente dal log del servizio e da quelli dell'init" absent_from_logs "$f4a_secret"
done
check "il token della sessione di mrossi assente dal log del servizio" absent_from_logs "${f4a_admin##*"$tenant_slug".}"
rm -f /root/ui-f4a-* /root/tui-f4a-* /root/f4a-*

else
    skip_section f4a
fi
if [ "$e2e_filtered" = 1 ]; then
    # Sezioni 16 saltate o riavvii di sezioni scelte: i PID di riferimento
    # della 17 sono quelli di adesso.
    main_pid=$(svc_pid)
    pid_before=$(asterisk_pid)
fi

if want 17; then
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
case "$init_system" in
systemd) restart_line='  systemctl restart yggdrasil' ;;
openrc) restart_line='  rc-service yggdrasil restart' ;;
esac
check "messaggio della seconda esecuzione: serve '${restart_line#  }'" \
    grep -qxF -- "$restart_line" /root/install-2.log
check "messaggio della seconda esecuzione: non ripete start, wizard e tunnel" \
    not grep -Eq 'systemctl start yggdrasil|rc-service yggdrasil start|wizard|ssh -L' /root/install-2.log
check "messaggio della seconda esecuzione: avviso che l'URI di MongoDB indicato NON è stato applicato, e come cambiarlo" \
    test "$(grep -cxE "Avviso: l'URI di MongoDB indicato NON è stato applicato, perché|cambiarlo: modificare MONGODB_URI in /etc/yggdrasil/yggdrasil.env e" /root/install-2.log)" = "2"
check "messaggio della seconda esecuzione: avviso che --asterisk-* sono ignorati" \
    grep -q 'i parametri --asterisk-\* sono stati ignorati' /root/install-2.log
check "install.sh non ha riavviato il servizio (PID di asterisk invariato: $pid_before)" \
    test "$(asterisk_pid)" = "$pid_before"
check "install.sh non ha riavviato il servizio (PID principale invariato: $main_pid)" \
    test "$(svc_pid)" = "$main_pid"
check "la seconda esecuzione non ha avviato alcun gestore di pacchetti" no_package_manager_run
check "elenco dei pacchetti installati identico dopo la seconda esecuzione" packages_unchanged
check "riavvio del servizio ($init_system)" svc_restart
check "/healthz risponde 200 entro 60 s dopo il riavvio" wait_for 60 health_is_200
check "ARI risponde 200 entro 60 s dopo il riavvio" wait_for 60 ari_info_is_200
# Con systemd /run/yggdrasil è ricreata a ogni avvio (RuntimeDirectory=); con
# OpenRC resta fra stop e start e checkpath ne riallinea proprietario e modo:
# in entrambi i casi il socket del nuovo processo c'è e risponde.
check "dopo il riavvio /run/yggdrasil è yggdrasil:yggdrasil 750 e il socket è ricreato, 660, entro 30 s" \
    wait_for 30 tui_socket_ready
check "dopo il riavvio la TUI legge di nuovo lo stato (Asterisk Running entro 60 s)" \
    wait_for 60 tui_state_is Running

else
    skip_section 17
fi
if want 18; then
echo "== 18. SIGKILL del processo principale con Asterisk in esecuzione, poi stop"
# Il caso che lo stop normale non prova: yggdrasil muore senza poter fermare
# Asterisk. Un Asterisk orfano continuerebbe a servire le chiamate con una
# configurazione che nessuno aggiorna più: non deve sopravvivere al riavvio.
main_pid=$(svc_pid)
old_asterisk=$(asterisk_pid)
check "prima della prova: il servizio ha un processo principale (PID: ${main_pid:-nessuno})" test -n "$main_pid"
check "prima della prova: Asterisk è in esecuzione (PID: ${old_asterisk:-nessuno})" test -n "$old_asterisk"
check "SIGKILL al processo principale" kill -KILL "$main_pid"
check "l'init riavvia il servizio: nuovo PID e /healthz a 200 entro 60 s" \
    wait_for 60 restarted_and_healthy "$main_pid"
# Chi termina l'Asterisk rimasto: systemd (tutto il cgroup, prima di
# riavviare); con OpenRC il lanciatore, come utente yggdrasil, prima di
# avviare il nuovo yggdrasil. Le asserzioni sono le stesse.
new_main_pid=$(svc_pid)
check "l'Asterisk rimasto dal processo ucciso (PID $old_asterisk) non esiste più entro 35 s" \
    wait_for 35 process_is_gone "$old_asterisk"
check "il nuovo processo principale avvia un nuovo Asterisk entro 120 s" \
    wait_for 120 new_asterisk_running "$old_asterisk"
new_asterisk=$(asterisk_pid)
check "c'è esattamente un processo Asterisk (PID: ${new_asterisk:-nessuno})" \
    test "$(any_asterisk_pids | tr '\n' ' ')" = "$new_asterisk "
check "il nuovo Asterisk è figlio del nuovo processo principale (PID $new_main_pid), che è ancora quello del servizio" \
    test "$(ps -o ppid= -p "$new_asterisk" | tr -d ' ') $(svc_pid)" = "$new_main_pid $new_main_pid"
check "ARI risponde 200 entro 60 s dopo il riavvio" wait_for 60 ari_info_is_200
check "dopo l'attesa c'è ancora esattamente quel processo Asterisk" \
    test "$(any_asterisk_pids | tr '\n' ' ')" = "$new_asterisk "
check "stop del servizio ($init_system)" svc_stop
check "nessun processo asterisk entro 35 s" wait_for 35 no_asterisk_process
check "nessun processo dell'utente yggdrasil dopo lo stop" wait_for 10 no_service_user_process
check "il servizio non è attivo e non è in stato di errore" \
    test "$(svc_is_active && echo attivo; svc_is_failed && echo fallito; echo fine)" = "fine"
# Servizio fermo: il socket non c'è più (lo rimuove il servizio uscendo; con
# systemd sparisce anche /run/yggdrasil), --raw lo dice con il codice 2 e i log
# si leggono comunque dal disco, senza servizio.
check "a servizio fermo il socket $tui_socket non esiste" test ! -e "$tui_socket"
case "$init_system" in
systemd) check "con systemd /run/yggdrasil è rimossa allo stop (RuntimeDirectory=)" test ! -e /run/yggdrasil ;;
openrc) check "con OpenRC /run/yggdrasil resta, yggdrasil:yggdrasil 750" owner_mode_is /run/yggdrasil "yggdrasil:yggdrasil 750" ;;
esac
tui_input fermo "$platform_login"
tui_status=$(tui_raw fermo "$tui_bin" tui --raw)
check "a servizio fermo yggdrasil tui --raw esce con 2 (servizio non raggiungibile, codice $tui_status)" \
    test "$tui_status $(grep -c 'Servizio non raggiungibile' /root/tui-fermo.err)" = "2 1"
tui_input log-fermo
tui_status=$(tui_raw log-fermo "$tui_bin" tui --logs yggdrasil)
check "a servizio fermo yggdrasil tui --logs yggdrasil da root: codice 0 e righe stampate (codice $tui_status)" \
    test "$tui_status $(test -s /root/tui-log-fermo.out && echo righe)" = "0 righe"
check "--logs yggdrasil stampa al più 50 righe (predefinito)" test "$(wc -l </root/tui-log-fermo.out)" -le 50

else
    skip_section 18
fi
if want 19; then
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

# Il testo dell'errore che `install -d` dà, come utente yggdrasil, su un
# symlink verso una directory di root dipende da chi fornisce `install`: GNU
# coreutils, uutils coreutils (Ubuntu 26.04) oppure BusyBox. L'asserzione è la
# stessa (root ristampa l'errore del comando dell'utente di servizio), il
# testo atteso è quello dello strumento presente.
install_version=$(install --version 2>/dev/null || true)
case "$install_version" in
*"GNU coreutils"*)
    install_chmod_error="^install: cannot change permissions of 'versions': Operation not permitted\$"
    ;;
*"uutils coreutils"*)
    install_chmod_error="^install: versions: chmod failed with error Operation not permitted (os error 1)\$"
    ;;
*)
    install_chmod_error="^install: can't change permissions of versions: Operation not permitted\$"
    ;;
esac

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
    grep -q "$install_chmod_error" /root/install-sicurezza-versions.log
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

else
    skip_section 19
fi
if want 19b; then
echo "== 19b. l'avviso sull'URI di MongoDB dipende da yggdrasil.env, non da config.toml"
# Il servizio è fermo. Due esecuzioni di install.sh con uno solo dei due file
# presente; alla fine i due file sono di nuovo quelli di prima.
# (a) yggdrasil.env c'è, config.toml no: per install.sh è una prima
# installazione, ma l'URI indicato NON viene applicato e il messaggio lo deve
# dire (e non deve dire che il servizio userà l'URI indicato).
mv "$config_file" /root/config.toml.vero
env_only_status=0
run_install "$PUBLIC_KEY_B64" /root/install-solo-env.log || env_only_status=$?
check "yggdrasil.env presente e config.toml assente: install.sh esce con codice 0 (codice $env_only_status)" \
    test "$env_only_status" -eq 0
check "yggdrasil.env presente e config.toml assente: messaggio di prima installazione con l'avviso che l'URI NON è stato applicato" \
    test "$(grep -cxE "Installazione completata \\(versione .*\\)\\.|Avviso: l'URI di MongoDB indicato NON è stato applicato, perché|cambiarlo: modificare MONGODB_URI in /etc/yggdrasil/yggdrasil.env e" /root/install-solo-env.log)" = "3"
check "yggdrasil.env presente e config.toml assente: il messaggio non dice che il servizio userà l'URI indicato" \
    not grep -q "il servizio userà l'URI indicato" /root/install-solo-env.log
check "yggdrasil.env presente e config.toml assente: yggdrasil.env invariato, config.toml ricreato identico (root:yggdrasil 640)" \
    test "$(sha256sum <"$env_file") $(cmp -s "$config_file" /root/config.toml.vero && echo identico) $(stat -c '%U:%G %a' "$config_file")" \
    = "$(sed -n 1p <<<"$sums_before" | cut -d' ' -f1)  - identico root:yggdrasil 640"
rm -f /root/config.toml.vero
# (b) config.toml c'è, yggdrasil.env no: per install.sh è un aggiornamento,
# ma yggdrasil.env viene creato con l'URI indicato: l'avviso sarebbe falso.
mv "$env_file" /root/yggdrasil.env.vero
config_only_status=0
run_install "$PUBLIC_KEY_B64" /root/install-solo-config.log || config_only_status=$?
check "config.toml presente e yggdrasil.env assente: install.sh esce con codice 0 (codice $config_only_status)" \
    test "$config_only_status" -eq 0
check "config.toml presente e yggdrasil.env assente: messaggio di aggiornamento, senza l'avviso sull'URI non applicato" \
    test "$(grep -c 'il binario è stato aggiornato alla versione' /root/install-solo-config.log) $(grep -c 'NON è stato applicato' /root/install-solo-config.log)" \
    = "1 0"
check "config.toml presente e yggdrasil.env assente: il messaggio dice che yggdrasil.env è stato creato" \
    grep -qxF '/etc/yggdrasil/yggdrasil.env mancava ed è stato creato: contiene l'"'"'URI di' /root/install-solo-config.log
check "config.toml presente e yggdrasil.env assente: il nuovo yggdrasil.env contiene l'URI passato, root:yggdrasil 640" \
    test "$(env_file_uri) $(stat -c '%U:%G %a' "$env_file")" = "$mongodb_uri root:yggdrasil 640"
mv -f /root/yggdrasil.env.vero "$env_file"
check "dopo le due prove yggdrasil.env e config.toml sono quelli di prima" \
    test "$(sha256sum "$env_file" "$config_file")" = "$sums_before"

check "stato ripristinato: avvio del servizio ($init_system)" svc_start
check "/healthz risponde 200 entro 60 s dopo il ripristino" wait_for 60 health_is_200
check "ARI risponde 200 entro 60 s dopo il ripristino" wait_for 60 ari_info_is_200
check "stop del servizio ($init_system)" svc_stop
check "nessun processo asterisk entro 35 s" wait_for 35 no_asterisk_process
check "a fine test tutto sotto /var/lib/yggdrasil è yggdrasil:yggdrasil" all_owned_by_service

else
    skip_section 19b
fi
if want 20; then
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
# Per la verifica dell'ambiente: install.sh riceve, oltre a MONGODB_URI, una
# variabile di root riconoscibile; nessuna delle due deve arrivare al
# processo dell'utente di servizio.
probe_env=/root/descrittori-ambiente.txt
: >"$probe_env"
root_marker_value="valore-di-root-$(head -c 12 /dev/urandom | base64 -w0 | tr -d '+/=')"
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
            # osservato cambia i propri descrittori mentre gira (dash e l'ash
            # di BusyBox, quando applicano una redirezione, ne salvano una
            # copia da 10 in su).
            # Prima l'ambiente del processo (non cambia finché vive: è quello
            # ricevuto all'avvio), letto senza avviare altri processi. Se la
            # lettura fallisce o è vuota il processo è già uscito: si riprova.
            environ=""
            while IFS= read -r -d '' entry; do
                environ+="$entry"$'\n'
            done 2>/dev/null <"/proc/$pid/environ" || true
            if [ -z "$environ" ]; then
                continue
            fi
            first=$(fd_snapshot "$pid")
            second=$(fd_snapshot "$pid")
            if [ -z "$first" ] || [ "$first" != "$second" ]; then
                continue
            fi
            {
                while IFS= read -r entry; do
                    [ -z "$entry" ] || echo "variabile ${entry%%=*}"
                    case "$entry" in
                    XDG_RUNTIME_DIR=* | XDG_SESSION_CLASS=* | MAIL=*) echo "valore $entry" ;;
                    esac
                    # Valori dell'identità dell'utente: verificati sotto,
                    # con un prefisso proprio (le righe "valore" hanno già
                    # la loro verifica a elenco chiuso).
                    case "$entry" in
                    HOME=* | USER=* | LOGNAME=* | XDG_SESSION_ID=*) echo "utente $entry" ;;
                    esac
                done <<<"$environ" | sort
                case "$environ" in
                *"$mongodb_uri"* | *"$mongo_password"* | *"$mongo_password_encoded"* | *"$root_marker_value"*)
                    echo "valore-di-root presente"
                    ;;
                *) echo "valore-di-root assente" ;;
                esac
            } >"$probe_env.parziale"
            printf '%s\n' "$first" >"$probe.parziale"
            # Il descrittore 2 della stessa fotografia, non una nuova lettura.
            out_dir=$(dirname "$(sed -n 's/^2 //p' "$probe.parziale" | grep . || echo /nessuno)")
            printf 'directory-di-stderr %s\n' "$(stat -c '%U:%G %a' "$out_dir" 2>/dev/null || echo sconosciuta)" \
                >>"$probe.parziale"
            if grep -q '^0 ' "$probe.parziale" && grep -q '^directory-di-stderr [a-z]*:' "$probe.parziale"; then
                mv "$probe_env.parziale" "$probe_env"
                mv "$probe.parziale" "$probe"
                break
            fi
        fi
    done
) &
probe_pid=$!
fd_status=0
YGGDRASIL_TEST_VARIABILE_DI_ROOT="$root_marker_value" \
    run_install "$PUBLIC_KEY_B64" /root/install-descrittori.log "" 7>>/root/descrittore-di-root || fd_status=$?
touch /root/sonda-ferma
wait "$probe_pid" 2>/dev/null || true
sed 's/^/   sonda: /' "$probe"
check "la sonda ha osservato il processo sh dell'utente yggdrasil durante install.sh" \
    grep -q '^0 ' "$probe"
# Ammessi: i due file della directory temporanea di root che il wrapper passa
# (binario sullo stdin, file di output) e il file che lo script stesso apre,
# come utente yggdrasil, sotto /var/lib/yggdrasil. dash (sh di Debian) e
# l'ash di BusyBox (sh di Alpine, dove `cat` è un applet eseguito nel processo
# della shell) applicano le redirezioni di un comando nel processo dello
# script e tengono una copia dello stdout originale su un descrittore da 10
# in su: per questo si controlla dove punta ogni descrittore, non solo il suo
# numero.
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
check "lo stdout ricevuto dal wrapper (descrittore 1, o la copia che la shell ne tiene) è lo stesso file di output" \
    test "$(grep -Ec "^[0-9]+ $tmp_re/service-output\$" "$probe")" = "2"
check "la directory temporanea è root:root 700 (l'utente di servizio non la attraversa)" \
    grep -qx 'directory-di-stderr root:root 700' "$probe"
check "nessun descrittore verso il log di root, il file di root, un terminale, una pipe o un socket" \
    not grep -Eq 'install-descrittori|descrittore-di-root|/dev/(pts|tty|console)|pipe:|socket:' "$probe"
# Ambiente dello stesso processo osservato dalla sonda (/proc/PID/environ):
# install.sh lo avvia con `env -i` e il solo PATH; runuser può aggiungere le
# variabili dell'utente di destinazione. Nulla dell'ambiente di root.
sed 's/^/   sonda, ambiente: /' "$probe_env"
check "la sonda ha letto l'ambiente del processo dell'utente yggdrasil (c'è PATH)" \
    grep -qx 'variabile PATH' "$probe_env"
check "l'ambiente del processo non contiene MONGODB_URI né la variabile di root passata a install.sh" \
    not grep -Eq '^variabile (MONGODB_URI|YGGDRASIL_TEST_VARIABILE_DI_ROOT)$' "$probe_env"
check "nessun valore dell'ambiente di root (URI e password di MongoDB, valore della variabile di root) fra i valori" \
    grep -qx 'valore-di-root assente' "$probe_env"
# Oltre a PATH, runuser imposta HOME, LOGNAME, SHELL e USER dell'utente di
# destinazione, e i moduli "session" della sua pila PAM (/etc/pam.d/runuser)
# possono aggiungerne altre, calcolate per QUELL'utente. La pila cambia da un
# sistema all'altro: su Arch runuser include system-login (pam_systemd,
# pam_mail, pam_motd, pam_env), su Debian, Ubuntu, Fedora e AlmaLinux no.
# L'elenco ammesso è ricavato dalla pila del sistema di test; i valori che
# riguardano l'utente sono verificati qui sotto.
pam_extra=""
pam_modules=$(pam_session_modules runuser | sort -u | tr '\n' ' ')
echo "   moduli PAM di sessione di runuser: ${pam_modules:-nessuno}"
case " $pam_modules " in
*" pam_systemd.so "*) pam_extra+="XDG_RUNTIME_DIR XDG_SESSION_CLASS XDG_SESSION_ID XDG_SESSION_TYPE " ;;
esac
case " $pam_modules " in
*" pam_mail.so "*) pam_extra+="MAIL " ;;
esac
case " $pam_modules " in
*" pam_motd.so "*) pam_extra+="MOTD_SHOWN " ;;
esac
case " $pam_modules " in
*" pam_env.so "*) pam_extra+="$(pam_env_names | tr '\n' ' ')" ;;
esac
allowed_env="PATH HOME LOGNAME SHELL USER $pam_extra"
check "l'ambiente contiene solo PATH e, al più, le variabili che runuser imposta per l'utente (ammesse qui: ${allowed_env% })" \
    test "$(grep '^variabile ' "$probe_env" | while read -r _ name; do case " $allowed_env " in *" $name "*) ;; *) echo "$name" ;; esac; done | wc -l)" = "0"
if grep -q '^valore ' "$probe_env"; then
    check "le variabili della sessione PAM riguardano l'utente yggdrasil (XDG_RUNTIME_DIR=/run/user/$(id -u yggdrasil), MAIL dell'utente, sessione 'background*' senza user manager)" \
        test "$(grep '^valore ' "$probe_env" | while IFS= read -r line; do
            line=${line#valore }
            case "$line" in
            "XDG_RUNTIME_DIR=/run/user/$(id -u yggdrasil)" | MAIL=*/yggdrasil | XDG_SESSION_CLASS=background*) ;;
            *) echo "$line" ;;
            esac
        done | wc -l)" = "0"
fi
# HOME, USER e LOGNAME sono quelli dell'utente yggdrasil (runuser li imposta
# sempre per l'utente di destinazione), non quelli di root. La home attesa è
# quella del database degli utenti (getent), non un percorso scritto qui.
service_home=$(getent passwd yggdrasil | cut -d: -f6)
check "HOME del processo è la home dell'utente yggdrasil secondo getent (${service_home:-vuota})" \
    test "$(grep '^utente HOME=' "$probe_env")" = "utente HOME=$service_home"
check "controllo: la home di yggdrasil secondo getent non è vuota" test -n "$service_home"
check "controllo: la home di yggdrasil secondo getent non è quella di root" \
    test "$service_home" != "$(getent passwd root | cut -d: -f6)"
check "USER del processo è yggdrasil" \
    test "$(grep '^utente USER=' "$probe_env")" = "utente USER=yggdrasil"
check "LOGNAME del processo è yggdrasil" \
    test "$(grep '^utente LOGNAME=' "$probe_env")" = "utente LOGNAME=yggdrasil"
# XDG_SESSION_ID, se c'è (pam_systemd, oggi solo su Arch), è la sessione
# transitoria aperta da runuser per yggdrasil: non deve essere quella di root,
# né come variabile dell'ambiente di root né come sessione di audit del
# processo di root (/proc/self/sessionid; 4294967295 vuol dire "nessuna").
root_session_env=${XDG_SESSION_ID:-}
root_session_audit=$(cat /proc/self/sessionid 2>/dev/null || true)
if [ "$root_session_audit" = "4294967295" ]; then
    root_session_audit=""
fi
echo "   sessione di root: ambiente ${root_session_env:-nessuna}, audit ${root_session_audit:-nessuna}"
if grep -q '^utente XDG_SESSION_ID=' "$probe_env"; then
    service_session=$(sed -n 's/^utente XDG_SESSION_ID=//p' "$probe_env")
    check "XDG_SESSION_ID del processo non è vuoto" test -n "$service_session"
    check "XDG_SESSION_ID del processo ($service_session) non è la sessione di root dell'ambiente (${root_session_env:-nessuna})" \
        test "$service_session" != "$root_session_env"
    check "XDG_SESSION_ID del processo ($service_session) non è la sessione di audit di root (${root_session_audit:-nessuna})" \
        test "$service_session" != "$root_session_audit"
fi
if [ "$init_system" = "systemd" ]; then
    check "nessun user manager di systemd avviato per l'utente yggdrasil (user@$(id -u yggdrasil).service non attivo)" \
        not systemctl -q is-active "user@$(id -u yggdrasil).service"
fi
check "install.sh esce con codice 0 (codice $fd_status)" test "$fd_status" -eq 0
check "il file di root del descrittore 7 è rimasto vuoto" test ! -s /root/descrittore-di-root
check "dopo la prova current -> versions/$YGGDRASIL_VERSION e tutto è di yggdrasil" \
    test "$(all_owned_by_service && readlink /var/lib/yggdrasil/current)" = "versions/$YGGDRASIL_VERSION"

else
    skip_section 20
fi
if want 21; then
echo "== 21. permessi e segreti"
env_mode=$(stat -c %a "$env_file")
check "yggdrasil.env non leggibile da 'other' (modo $env_mode)" test "${env_mode: -1}" = "0"
# Backup (16n): cartella, chiavi e file hanno solo i permessi dell'utente di
# servizio, e l'identità age non è nei log.
bk_dir_21=/var/lib/yggdrasil/backups
check "la cartella dei backup esiste (la 16n ha fatto dei backup)" test -d "$bk_dir_21"
check "cartella dei backup yggdrasil:yggdrasil 700" owner_mode_is "$bk_dir_21" "yggdrasil:yggdrasil 700"
check "file delle chiavi dei backup yggdrasil:yggdrasil 600" owner_mode_is "$bk_dir_21/chiavi.age-identity" "yggdrasil:yggdrasil 600"
check "almeno tre backup in cartella (manuale, prima del ripristino, pianificato)" \
    test "$(find "$bk_dir_21" -maxdepth 1 -type f -name 'yggdrasil-*.yggbak' | wc -l)" -ge 3
check "nessun file dei backup (archivi, riepiloghi, chiavi) leggibile da gruppo o altri" \
    test -z "$(find "$bk_dir_21" -maxdepth 1 -type f \( -name 'yggdrasil-*' -o -name 'chiavi.age-identity' \) -perm /077)"
check "tutto in $bk_dir_21 è dell'utente di servizio" test -z "$(find "$bk_dir_21" ! -user yggdrasil | head -n 1)"
# Esportazioni della rubrica dalla TUI (16t): cartelle solo dell'utente di
# servizio.
if want 16t; then
    check "cartella delle esportazioni della rubrica yggdrasil:yggdrasil 700" \
        owner_mode_is /var/lib/yggdrasil/exports "yggdrasil:yggdrasil 700"
    check "nessun file o cartella delle esportazioni leggibile da gruppo o altri" \
        test -z "$(find /var/lib/yggdrasil/exports -perm /077 | head -n 1)"
    check "tutto in /var/lib/yggdrasil/exports è dell'utente di servizio" \
        test -z "$(find /var/lib/yggdrasil/exports ! -user yggdrasil | head -n 1)"
fi
bk_identity_21=$(head -n 1 "$bk_dir_21/chiavi.age-identity")
check "l'identità dei backup è una chiave post-quantistica" grep -q '^AGE-SECRET-KEY-PQ-1' <<<"$bk_identity_21"
check "l'identità dei backup non compare nel log del servizio né in quelli dell'init" absent_from_logs "$bk_identity_21"
check "l'identità dei backup non compare negli archivi" \
    not grep -rqaF --include='yggdrasil-*' -- "$bk_identity_21" "$bk_dir_21"
svc_logs >/root/log-del-servizio.txt 2>&1
snapshot_cmdlines /root/argomenti-dei-processi-fine.txt
sleep 1
check "nessun segreto (chiave di sessione, password ARI, password di MongoDB) nei log del test, di install.sh, del servizio e raccolti dall'init" \
    secrets_absent "$test_log" /root/install-negativa.log /root/install-manomesso.log \
    /root/install-senza-uri.log /root/install-uri-vuoto.log /root/install-comandi-mancanti.log \
    /root/install-senza-init.log /root/install-1.log \
    "${optional_logs[@]}" \
    /root/install-2.log /root/install-sicurezza-versions.log /root/install-sicurezza-versione.log \
    /root/install-sicurezza-asterisk.log /root/install-sicurezza-current.log /root/install-descrittori.log \
    /root/install-symlink-etc.log /root/install-solo-env.log /root/install-solo-config.log \
    /root/log-del-servizio.txt /var/log/yggdrasil/yggdrasil.log /root/setup-config.body \
    /var/log/yggdrasil/asterisk.log /root/tui-piattaforma.out /root/tui-interno.out /root/tui-log-fermo.out \
    /root/argomenti-dei-processi.txt /root/argomenti-dei-processi-fine.txt
check "'mongodb://' non compare in nessun log di install.sh" \
    not grep -lq 'mongodb://' /root/install-negativa.log /root/install-manomesso.log \
    /root/install-senza-uri.log /root/install-uri-vuoto.log /root/install-comandi-mancanti.log \
    /root/install-senza-init.log /root/install-1.log /root/install-2.log \
    "${optional_logs[@]}" \
    /root/install-sicurezza-versions.log /root/install-sicurezza-versione.log \
    /root/install-sicurezza-asterisk.log /root/install-sicurezza-current.log /root/install-descrittori.log \
    /root/install-symlink-etc.log /root/install-solo-env.log /root/install-solo-config.log
check "in tutto il test install.sh non ha avviato alcun gestore di pacchetti" no_package_manager_run
check "a fine test l'elenco dei pacchetti installati è identico a quello iniziale" packages_unchanged

else
    skip_section 21
fi

echo "verifiche superate: $checks"
echo "test di installazione superato"
