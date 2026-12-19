#!/usr/bin/env bash
# Installa Yggdrasil PBX come servizio (systemd oppure OpenRC) su Linux x86_64.
# Non installa nulla dal gestore di pacchetti del sistema: ciò che gli serve
# deve esserci già (lo controlla check_requirements), MongoDB compreso, che
# va installato e configurato a parte.
# Uso: install.sh [opzioni] — vedi `install.sh --help`.
set -euo pipefail

# Default della release: vuoti finché il workflow di release non li compila.
# Con un default vuoto il parametro corrispondente è obbligatorio.
DEFAULT_TARBALL=""
DEFAULT_VERIFY_TOOL=""
DEFAULT_VERIFY_TOOL_SHA256=""
DEFAULT_PUBLIC_KEY=""
DEFAULT_ASTERISK_URL=""
DEFAULT_ASTERISK_VERSION=""
DEFAULT_ASTERISK_PUBLIC_KEY=""
# Comandi che lo script esegue da root, cercati nel PATH di chi lo lancia.
# L'elenco è ricavato dal testo dello script: ogni comando esterno che root
# esegue sta qui, oppure fra quelli che dipendono dall'init (systemctl;
# rc-service e rc-update) o dallo strumento per creare l'utente (groupadd e
# useradd; addgroup, adduser e delgroup), controllati in check_requirements.
ROOT_COMMANDS="base64 cat chmod chown cp curl env getent gzip head id install mkdir mktemp mv realpath rm sha256sum stat tar tr uname"
# Comandi eseguiti come utente yggdrasil (vedi as_service_user): il loro PATH
# è fisso, non quello di chi lancia lo script, e lì vengono cercati.
SERVICE_PATH=/usr/sbin:/usr/bin:/sbin:/bin
SERVICE_COMMANDS="setsid runuser sh install rm cat chmod mv ln"
# Archivio dei certificati CA: basta uno di questi percorsi. Serve a curl e,
# a runtime, all'updater che scarica Asterisk in HTTPS.
CA_BUNDLES="/etc/ssl/certs/ca-certificates.crt /etc/pki/tls/certs/ca-bundle.crt /etc/ssl/cert.pem /etc/ssl/ca-bundle.pem"

tarball="$DEFAULT_TARBALL"
verify_tool="$DEFAULT_VERIFY_TOOL"
verify_tool_sha256="$DEFAULT_VERIFY_TOOL_SHA256"
public_key="$DEFAULT_PUBLIC_KEY"
asterisk_url="$DEFAULT_ASTERISK_URL"
asterisk_version="$DEFAULT_ASTERISK_VERSION"
asterisk_public_key="$DEFAULT_ASTERISK_PUBLIC_KEY"
mongodb_uri=""
mongodb_uri_given=0
# Da dove arriva l'URI di MongoDB: "argomento" o "ambiente" (per i messaggi).
mongodb_uri_source=""
# 1 se è stato passato almeno un parametro --asterisk-*.
asterisk_args_given=0
# 1 se /etc/yggdrasil/config.toml esisteva già all'inizio: è un aggiornamento.
config_existed=0
# 1 se /etc/yggdrasil/yggdrasil.env esisteva già all'inizio: non viene
# modificato, e l'URI di MongoDB indicato non viene applicato.
env_existed=0
# Rilevati da check_requirements: "systemd" oppure "openrc"; "shadow"
# (groupadd/useradd) oppure "busybox" (addgroup/adduser); la shell senza login.
init_system=""
user_tool=""
nologin_shell=""
tmp=""
# File parziale in /etc/yggdrasil in corso di scrittura (può contenere segreti):
# la trap lo rimuove se la scrittura o il rename falliscono.
partial_file=""

usage() {
    cat <<'EOF'
Uso: install.sh [opzioni]

Installa Yggdrasil PBX come servizio su Linux x86_64 (da root), con systemd
oppure OpenRC.

Opzioni:
  --tarball <percorso|URL>          tarball firmato della release
  --verify-tool <percorso|URL>      strumento yggdrasil-sign
  --verify-tool-sha256 <hex>        SHA-256 dello strumento di verifica
  --public-key <base64>             chiave pubblica di firma della release
  --asterisk-url <URL>              URL del tarball di Asterisk
  --asterisk-version <versione>     versione di Asterisk
  --asterisk-public-key <base64>    chiave pubblica di firma di Asterisk
  --mongodb-uri <URI>               URI di MongoDB (obbligatorio, qui o
                                    nell'ambiente). Attenzione: un argomento
                                    è visibile in `ps`: meglio la variabile
                                    d'ambiente MONGODB_URI.
  --help                            mostra questo testo

Ambiente:
  MONGODB_URI                       come --mongodb-uri, ma non visibile in
                                    `ps`. Se ci sono entrambi vince
                                    l'argomento. Un valore vuoto è rifiutato.

Un parametro con default vuoto nello script è obbligatorio.
MongoDB va installato e configurato a parte (vedi docs/mongodb.md): lo
script riceve il suo URI, lo scrive in /etc/yggdrasil/yggdrasil.env e non
contatta MongoDB.
Lo script non installa nulla dal sistema: se manca un comando che gli serve
(curl, runuser, setsid di util-linux, ...) o l'archivio dei certificati CA,
li elenca ed esce prima di qualunque modifica.
Uscita: 0 successo, 1 errore, 2 uso errato.
EOF
}

die() {
    echo "errore: $*" >&2
    exit 1
}

usage_error() {
    echo "errore: $*" >&2
    usage >&2
    exit 2
}

step() {
    echo "==> $*"
}

cleanup() {
    if [ -n "$partial_file" ]; then
        rm -f -- "$partial_file"
    fi
    if [ -n "$tmp" ] && [ -d "$tmp" ]; then
        rm -rf "$tmp"
    fi
}

parse_args() {
    # MONGODB_URI dall'ambiente: preferito, non compare in `ps`.
    if [ -n "${MONGODB_URI+impostata}" ]; then
        mongodb_uri="$MONGODB_URI"
        mongodb_uri_given=1
        mongodb_uri_source="ambiente"
    fi
    while [ $# -gt 0 ]; do
        case "$1" in
        --help)
            usage
            exit 0
            ;;
        --tarball | --verify-tool | --verify-tool-sha256 | --public-key | \
            --asterisk-url | --asterisk-version | --asterisk-public-key | --mongodb-uri)
            if [ $# -lt 2 ]; then
                usage_error "manca il valore di $1"
            fi
            case "$1" in
            --tarball) tarball="$2" ;;
            --verify-tool) verify_tool="$2" ;;
            --verify-tool-sha256) verify_tool_sha256="$2" ;;
            --public-key) public_key="$2" ;;
            --asterisk-url)
                asterisk_url="$2"
                asterisk_args_given=1
                ;;
            --asterisk-version)
                asterisk_version="$2"
                asterisk_args_given=1
                ;;
            --asterisk-public-key)
                asterisk_public_key="$2"
                asterisk_args_given=1
                ;;
            --mongodb-uri)
                # L'argomento vince sulla variabile d'ambiente.
                mongodb_uri="$2"
                mongodb_uri_given=1
                mongodb_uri_source="argomento"
                ;;
            esac
            shift 2
            ;;
        *)
            usage_error "opzione sconosciuta: $1"
            ;;
        esac
    done

    local missing=""
    [ -n "$tarball" ] || missing="$missing --tarball"
    [ -n "$verify_tool" ] || missing="$missing --verify-tool"
    [ -n "$verify_tool_sha256" ] || missing="$missing --verify-tool-sha256"
    [ -n "$public_key" ] || missing="$missing --public-key"
    [ -n "$asterisk_url" ] || missing="$missing --asterisk-url"
    [ -n "$asterisk_version" ] || missing="$missing --asterisk-version"
    [ -n "$asterisk_public_key" ] || missing="$missing --asterisk-public-key"
    if [ -n "$missing" ]; then
        usage_error "parametri obbligatori mancanti:$missing"
    fi

    if ! [[ "$verify_tool_sha256" =~ ^[0-9a-fA-F]{64}$ ]]; then
        usage_error "--verify-tool-sha256 deve essere di 64 cifre esadecimali"
    fi
    if [ "$mongodb_uri_given" -ne 1 ]; then
        usage_error "manca l'URI di MongoDB: indicarlo con la variabile d'ambiente MONGODB_URI oppure con --mongodb-uri. MongoDB va installato e configurato a parte: vedi docs/mongodb.md"
    fi
    if [ -z "$mongodb_uri" ]; then
        if [ "$mongodb_uri_source" = "ambiente" ]; then
            usage_error "la variabile d'ambiente MONGODB_URI non può essere vuota"
        fi
        usage_error "--mongodb-uri non può essere vuoto"
    fi

    # I tre valori finiscono nel TOML tra virgolette, l'URI nel file env tra
    # virgolette: caratteri di controllo (a-capo compresi), '"' e '\' nel TOML
    # produrrebbero file malformati o permetterebbero di iniettare altre chiavi.
    local name value
    for name in asterisk_url asterisk_version asterisk_public_key; do
        value="${!name}"
        case "$value" in
        *\"* | *\\*) usage_error "$name contiene un carattere non ammesso (virgolette o backslash)" ;;
        esac
        if [[ "$value" == *[[:cntrl:]]* ]]; then
            usage_error "$name contiene caratteri di controllo (a-capo compresi)"
        fi
    done
    if [[ "$mongodb_uri" == *[[:cntrl:]]* ]]; then
        usage_error "l'URI di MongoDB contiene caratteri di controllo (a-capo compresi)"
    fi
}

# in_path <PATH> <comando>: il comando è un file eseguibile in una directory
# dell'elenco. Non usa `command -v`, che troverebbe anche funzioni e builtin
# e guarda solo il PATH corrente. Una voce vuota (directory corrente) non conta.
in_path() {
    local dirs dir
    IFS=: read -ra dirs <<<"$1"
    for dir in "${dirs[@]}"; do
        if [ -n "$dir" ] && [ -f "$dir/$2" ] && [ -x "$dir/$2" ]; then
            return 0
        fi
    done
    return 1
}

# Tutto ciò che serve allo script, controllato PRIMA di qualunque modifica al
# sistema: le mancanze vengono raccolte e stampate insieme. Qui non si crea e
# non si scrive nulla.
check_requirements() {
    step "controllo dei requisiti"
    local problems=() command bundle found shell
    # Comandi cercati nel PATH e non trovati: servono alla nota finale.
    local not_in_path=() misplaced=()

    if [ "$EUID" -ne 0 ]; then
        problems+=("serve root: eseguire lo script come root")
    fi
    if in_path "$PATH" uname; then
        local kernel machine
        kernel=$(uname -s)
        machine=$(uname -m)
        if [ "$kernel" != "Linux" ]; then
            problems+=("sistema non supportato: serve Linux (trovato $kernel)")
        fi
        if [ "$machine" != "x86_64" ]; then
            problems+=("architettura non supportata: serve x86_64 (trovata $machine)")
        fi
    fi

    for command in $ROOT_COMMANDS; do
        if ! in_path "$PATH" "$command"; then
            problems+=("comando non trovato: $command")
            not_in_path+=("$command")
        fi
    done
    for command in $SERVICE_COMMANDS; do
        in_path "$SERVICE_PATH" "$command" ||
            problems+=("comando non trovato in $SERVICE_PATH: $command")
    done
    # setsid deve accettare -w (attendere il comando e riportarne il codice
    # d'uscita): quello di BusyBox non lo fa. La prova esegue solo `sh -c :`.
    if in_path "$SERVICE_PATH" setsid && in_path "$SERVICE_PATH" sh &&
        ! PATH="$SERVICE_PATH" setsid -w sh -c : >/dev/null 2>&1; then
        problems+=("setsid non accetta l'opzione -w: serve il setsid di util-linux, quello di BusyBox non basta")
    fi

    if [ -d /run/systemd/system ] && in_path "$PATH" systemctl; then
        init_system=systemd
    elif in_path "$PATH" rc-service && { [ -e /run/openrc ] || [ -e /sbin/openrc ]; }; then
        init_system=openrc
        if ! in_path "$PATH" rc-update; then
            problems+=("comando non trovato: rc-update")
            not_in_path+=(rc-update)
        fi
    else
        problems+=("init non supportato: servono systemd oppure OpenRC")
        # Solo i comandi che nel PATH non ci sono davvero: dove /usr/sbin
        # coincide con /usr/bin, o dove systemctl c'è ma systemd non è l'init
        # in esecuzione, la nota finale direbbe il falso.
        for command in systemctl rc-service rc-update; do
            in_path "$PATH" "$command" || not_in_path+=("$command")
        done
    fi

    # Strumenti per creare utente e gruppo: servono solo se l'utente manca.
    if in_path "$PATH" getent && ! getent passwd yggdrasil >/dev/null; then
        if getent group yggdrasil >/dev/null; then
            problems+=("il gruppo yggdrasil esiste già ma l'utente yggdrasil no: rimuovere il gruppo, oppure creare a mano l'utente di sistema yggdrasil con quel gruppo primario")
        fi
        if in_path "$PATH" groupadd && in_path "$PATH" useradd; then
            user_tool=shadow
        elif in_path "$PATH" addgroup && in_path "$PATH" adduser; then
            user_tool=busybox
            # Usato da create_user per non lasciare il gruppo senza utente.
            if ! in_path "$PATH" delgroup; then
                problems+=("comando non trovato: delgroup")
                not_in_path+=(delgroup)
            fi
        else
            problems+=("comandi per creare utente e gruppo non trovati: servono groupadd e useradd, oppure addgroup e adduser (con delgroup)")
            for command in groupadd useradd addgroup adduser; do
                in_path "$PATH" "$command" || not_in_path+=("$command")
            done
        fi
        for shell in /usr/sbin/nologin /sbin/nologin /usr/bin/nologin /bin/false /usr/bin/false; do
            if [ -x "$shell" ]; then
                nologin_shell="$shell"
                break
            fi
        done
        [ -n "$nologin_shell" ] || problems+=("comando non trovato: nologin (né false) come shell dell'utente di servizio")
    fi

    found=0
    for bundle in $CA_BUNDLES; do
        if [ -s "$bundle" ]; then
            found=1
            break
        fi
    done
    if [ "$found" -ne 1 ]; then
        problems+=("archivio dei certificati CA non trovato (cercato in: $CA_BUNDLES): installare i certificati CA del sistema")
    fi

    # Fusi orari del sistema: Asterisk valuta gli orari delle rotte
    # (GotoIfTime) con i file di /usr/share/zoneinfo e, se il fuso del
    # tenant manca, usa UTC senza dirlo. Europe/Rome è il fuso predefinito
    # dei tenant; il pacchetto tzdata porta tutti gli altri.
    if [ ! -f /usr/share/zoneinfo/Europe/Rome ]; then
        problems+=("fusi orari non trovati (/usr/share/zoneinfo/Europe/Rome): installare il pacchetto tzdata")
    fi

    if [ ${#problems[@]} -gt 0 ]; then
        # Un comando che manca dal PATH ma esiste in una directory di sistema
        # di root: il PATH è incompleto (succede con `su` senza `-`).
        for command in "${not_in_path[@]}"; do
            if in_path /usr/local/sbin:/usr/sbin:/sbin "$command"; then
                misplaced+=("$command")
            fi
        done
        {
            echo "errore: requisiti mancanti, nessuna modifica è stata fatta al sistema:"
            printf '  - %s\n' "${problems[@]}"
            if [ ${#misplaced[@]} -gt 0 ]; then
                echo "Nota: comandi presenti in /usr/local/sbin, /usr/sbin o /sbin ma non nel PATH: ${misplaced[*]}. Controllare il PATH di root (succede con \`su\` senza \`-\`) e rieseguire lo script da una shell di login di root."
            fi
        } >&2
        exit 1
    fi
}

# Messaggio comune dei rifiuti di check_install_paths.
refuse_path() {
    die "$1: rifiuto di proseguire, root non agisce su un percorso che non è una directory reale. Controllare il percorso e rimuoverlo a mano."
}

# Le directory su cui root agisce ancora con install/chown/chmod non devono
# essere symlink (né altro che una directory). Non modifica nulla.
# Ciò che sta DENTRO /var/lib/yggdrasil (versions, current, asterisk) qui non
# è controllato: lì root non scrive, opera l'utente di servizio (vedi
# install_files), e un controllo "non è un symlink" seguito da una scrittura
# di root sarebbe comunque una race.
check_install_paths() {
    local path
    for path in /var/lib/yggdrasil /etc/yggdrasil /etc/yggdrasil/asterisk /var/log/yggdrasil; do
        if [ -L "$path" ]; then
            refuse_path "$path è un symlink dove è attesa una directory"
        fi
        if [ -e "$path" ] && [ ! -d "$path" ]; then
            refuse_path "$path esiste ma non è una directory"
        fi
    done
}

# Quanto output di un comando dell'utente di servizio root ristampa, al massimo.
SERVICE_OUTPUT_MAX=65536

# print_service_output <file>: ristampa su stderr l'output di un comando
# eseguito come utente yggdrasil. Quell'output non è fidato: passano solo
# ASCII stampabile, tabulazione e a-capo (nessuna sequenza di escape arriva al
# terminale di root) e al massimo SERVICE_OUTPUT_MAX byte.
print_service_output() {
    [ -s "$1" ] || return 0
    head -c "$SERVICE_OUTPUT_MAX" -- "$1" | LC_ALL=C tr -cd '\11\12\40-\176' >&2 || true
    if [ "$(stat -c %s -- "$1")" -gt "$SERVICE_OUTPUT_MAX" ]; then
        echo "  (output del comando dell'utente yggdrasil troncato a $SERVICE_OUTPUT_MAX byte)" >&2
    fi
}

# as_service_user <file per lo stdin> <comando…>: esegue il comando come
# utente yggdrasil. Un processo dell'utente yggdrasil può essere agganciato da
# un altro processo dello stesso utente (ptrace, pidfd_getfd), quindi tutto ciò
# che gli si passa va considerato in mano a un servizio compromesso:
# - runuser -u e non su: l'utente ha shell nologin;
# - cd /: la directory corrente di root può non essere leggibile da yggdrasil;
# - env -i: l'ambiente di root (MONGODB_URI compreso) non passa al comando;
# - setsid: il comando non ha il terminale di root come terminale di
#   CONTROLLO. Non chiude i descrittori aperti: a quelli pensano i punti sotto;
# - descrittori: il comando riceve solo 0, 1 e 2, e nessuno è di root salvo
#   questi due file. Lo stdin è il file indicato, aperto da root in sola
#   lettura (/dev/null se non serve). Stdout e stderr vanno su un file nella
#   directory temporanea di root (0700): è aperto da root e passato già
#   aperto, quindi il processo di yggdrasil ottiene un descrittore in
#   scrittura su QUEL file soltanto, in una directory che non può
#   attraversare; mai il terminale, il file o la pipe su cui scrive root. Un
#   file e non una pipe: un processo superstite terrebbe aperta la pipe e
#   bloccherebbe lo script. Tutti i descrittori da 3 in su ereditati da chi ha
#   lanciato install.sh vengono chiusi.
# Dopo l'uscita del comando root ristampa quel file, filtrato e limitato.
as_service_user() {
    local stdin_file="$1" out="$tmp/service-output" status=0 fd_path fd
    shift
    : >"$out"
    (
        cd / || exit 1
        for fd_path in "/proc/$BASHPID/fd"/*; do
            fd=${fd_path##*/}
            if [[ "$fd" =~ ^[0-9]+$ ]] && [ "$fd" -gt 2 ]; then
                eval "exec $fd>&-"
            fi
        done
        exec env -i PATH="$SERVICE_PATH" setsid -w runuser -u yggdrasil -- "$@"
    ) <"$stdin_file" >"$out" 2>&1 || status=$?
    print_service_output "$out"
    return "$status"
}

# require_root_parent <directory>: la directory deve essere di root e non
# scrivibile dall'utente yggdrasil. È la condizione che rende sicuri
# install/chown/chmod di root su una sua voce: l'utente di servizio non può
# sostituire quella voce (con un symlink o altro) né prima né dopo il
# controllo. Il controllo è fatto da root sui permessi (proprietario, bit di
# scrittura, gruppi dell'utente), senza chiedere nulla a un processo
# dell'utente yggdrasil, la cui risposta non sarebbe affidabile. Le ACL non
# sono considerate.
require_root_parent() {
    local dir="$1" uid gid mode perm
    if [ ! -d "$dir" ]; then
        die "$dir non è una directory"
    fi
    read -r uid gid mode < <(stat -c '%u %g %a' "$dir") || die "stat di $dir fallito"
    perm=$((8#$mode))
    if [ "$uid" != "0" ]; then
        die "$dir non appartiene a root: rifiuto di proseguire"
    fi
    if [ $((perm & 8#002)) -ne 0 ]; then
        die "$dir è scrivibile da tutti: rifiuto di proseguire, root non agisce su voci che l'utente di servizio può sostituire"
    fi
    if [ $((perm & 8#020)) -ne 0 ] && [[ " $(id -G yggdrasil) " == *" $gid "* ]]; then
        die "$dir è scrivibile da un gruppo dell'utente yggdrasil: rifiuto di proseguire, root non agisce su voci che l'utente di servizio può sostituire"
    fi
}

# fetch <percorso|URL> <destinazione>
fetch() {
    local source="$1" dest="$2"
    case "$source" in
    http://* | https://*)
        curl -fsSL --connect-timeout 30 --max-time 600 -o "$dest" "$source" ||
            die "download fallito: $source"
        ;;
    *)
        [ -f "$source" ] || die "file non trovato: $source"
        cp -- "$source" "$dest" || die "copia fallita: $source"
        ;;
    esac
}

verify_release() {
    step "scarico e verifico lo strumento di verifica"
    fetch "$verify_tool" "$tmp/yggdrasil-sign"
    # sha256sum -c vuole le cifre minuscole.
    if ! printf '%s  %s\n' "${verify_tool_sha256,,}" "$tmp/yggdrasil-sign" | sha256sum -c - >/dev/null 2>&1; then
        die "SHA-256 dello strumento di verifica non corrispondente"
    fi
    chmod +x "$tmp/yggdrasil-sign"

    step "scarico il tarball e verifico la firma"
    fetch "$tarball" "$tmp/release.tar.gz"
    printf '%s' "$public_key" | base64 -d >"$tmp/release.pub" 2>/dev/null ||
        die "--public-key non è base64 valido"
    local verify_status=0
    "$tmp/yggdrasil-sign" verify "$tmp/release.pub" "$tmp/release.tar.gz" >/dev/null || verify_status=$?
    # 126/127: lo strumento non è stato eseguito affatto (per esempio
    # directory temporanea su un filesystem montato noexec): non è una firma
    # sbagliata, e il messaggio lo dice.
    if [ "$verify_status" -eq 126 ] || [ "$verify_status" -eq 127 ]; then
        die "impossibile eseguire lo strumento di verifica in $tmp (codice $verify_status): la directory temporanea è su un filesystem noexec? Riprovare con TMPDIR su un filesystem eseguibile"
    fi
    if [ "$verify_status" -ne 0 ]; then
        die "verifica della firma del tarball fallita"
    fi
}

extract_release() {
    step "estrazione del tarball"
    mkdir "$tmp/extract"
    # Il tarball è seguito dalla firma: gzip lo segnala con il codice 2
    # ("trailing garbage ignored"), l'unico codice non zero tollerato.
    # --no-same-owner: il proprietario scritto nel tarball non conta mai.
    local gz_status tar_status
    set +e
    gzip -dc "$tmp/release.tar.gz" 2>"$tmp/gzip.err" |
        tar -x -f - --no-same-owner --no-same-permissions -C "$tmp/extract"
    local statuses=("${PIPESTATUS[@]}")
    gz_status=${statuses[0]}
    tar_status=${statuses[1]}
    set -e
    if [ "$gz_status" -ne 0 ] && [ "$gz_status" -ne 2 ]; then
        cat "$tmp/gzip.err" >&2
        die "decompressione del tarball fallita (gzip: $gz_status)"
    fi
    [ "$tar_status" -eq 0 ] || die "estrazione del tarball fallita (tar: $tar_status)"

    local f
    for f in yggdrasil muspell yggdrasil.service yggdrasil.openrc yggdrasil-openrc-launcher.sh VERSION; do
        if [ ! -f "$tmp/extract/$f" ] || [ -L "$tmp/extract/$f" ]; then
            die "il tarball non contiene il file regolare $f"
        fi
    done

    # Le licenze dei componenti incorporati in muspell (PSF, LGPL-3.0, GPL-3.0)
    # e l'elenco delle terze parti.
    for f in PSF-LICENSE LGPL-3.0 GPL-3.0 THIRD-PARTY.md; do
        if [ ! -f "$tmp/extract/licenses/$f" ] || [ -L "$tmp/extract/licenses/$f" ] ||
            [ -L "$tmp/extract/licenses" ]; then
            die "il tarball non contiene il file regolare licenses/$f"
        fi
    done

    version=$(head -n 1 "$tmp/extract/VERSION")
    if ! [[ "$version" =~ ^[0-9A-Za-z.+-]+$ ]] || [[ "$version" == .* ]]; then
        die "VERSION non valida nel tarball"
    fi
}

create_user() {
    step "utente di servizio yggdrasil"
    if getent passwd yggdrasil >/dev/null; then
        return 0
    fi
    # Stessi attributi con i due strumenti: utente di sistema, gruppo omonimo,
    # nessuna shell di login, home /var/lib/yggdrasil non creata qui.
    case "$user_tool" in
    shadow)
        useradd --system --user-group --no-create-home --home-dir /var/lib/yggdrasil \
            --shell "$nologin_shell" yggdrasil || die "creazione dell'utente yggdrasil fallita"
        ;;
    busybox)
        addgroup -S yggdrasil || die "creazione del gruppo yggdrasil fallita"
        if ! adduser -S -D -H -h /var/lib/yggdrasil -s "$nologin_shell" -G yggdrasil yggdrasil; then
            # Il gruppo appena creato non resta senza il suo utente.
            delgroup yggdrasil >/dev/null 2>&1 || true
            die "creazione dell'utente yggdrasil fallita"
        fi
        ;;
    *)
        die "strumento per creare l'utente non determinato"
        ;;
    esac
}

# Eseguito da sh COME UTENTE yggdrasil (mai da root), con la versione in $1 e
# il binario sullo stdin. Tutto ciò che sta sotto /var/lib/yggdrasil viene
# creato qui. Prima le directory, così un percorso sbagliato ferma tutto prima
# di qualunque modifica; il binario e current sono sostituiti con rename (il
# binario in esecuzione non viene mai aperto in scrittura). -T: la
# destinazione non è mai trattata come directory in cui entrare.
# shellcheck disable=SC2016 # È il testo di uno script: lo espande sh, non bash.
SERVICE_INSTALL_SCRIPT='
set -eu
umask 022
cd /var/lib/yggdrasil
install -d -m 0755 versions "versions/$1"
install -d -m 0750 asterisk
rm -f "versions/$1/.yggdrasil.new"
cat >"versions/$1/.yggdrasil.new"
chmod 0755 "versions/$1/.yggdrasil.new"
mv -fT "versions/$1/.yggdrasil.new" "versions/$1/yggdrasil"
ln -sfnT "versions/$1" current.new
mv -fT current.new current
'

# Come SERVICE_INSTALL_SCRIPT, per muspell (l'esecutore isolato degli script,
# ADR-0008), ed eseguito PRIMA di lui: quando current passa alla nuova
# versione, versions/<ver>/muspell è già al suo posto. Stesso proprietario
# (yggdrasil) e stesso modo (0755) di yggdrasil.
# shellcheck disable=SC2016 # È il testo di uno script: lo espande sh, non bash.
MUSPELL_INSTALL_SCRIPT='
set -eu
umask 022
cd /var/lib/yggdrasil
install -d -m 0755 versions "versions/$1"
rm -f "versions/$1/.muspell.new"
cat >"versions/$1/.muspell.new"
chmod 0755 "versions/$1/.muspell.new"
mv -fT "versions/$1/.muspell.new" "versions/$1/muspell"
'

# Come MUSPELL_INSTALL_SCRIPT, per licenses/<nome> ($2: PSF-LICENSE, LGPL-3.0,
# GPL-3.0, THIRD-PARTY.md): versions/<ver>/licenses accanto ai binari (modo
# 0644).
# shellcheck disable=SC2016 # È il testo di uno script: lo espande sh, non bash.
LICENSE_INSTALL_SCRIPT='
set -eu
umask 022
cd /var/lib/yggdrasil
install -d -m 0755 versions "versions/$1" "versions/$1/licenses"
rm -f "versions/$1/licenses/.$2.new"
cat >"versions/$1/licenses/.$2.new"
chmod 0644 "versions/$1/licenses/.$2.new"
mv -fT "versions/$1/licenses/.$2.new" "versions/$1/licenses/$2"
'

# Solo diagnosi, dopo un fallimento dello script qui sopra: dice quale voce
# sotto /var/lib/yggdrasil non è come attesa. Legge soltanto (lstat/stat): non
# è una protezione, root lì non scrive comunque.
diagnose_service_paths() {
    local data=/var/lib/yggdrasil path
    for path in "$data/versions" "$data/versions/$version" "$data/asterisk"; do
        if [ -L "$path" ]; then
            echo "  $path è un symlink dove è attesa una directory" >&2
        elif [ -e "$path" ] && [ ! -d "$path" ]; then
            echo "  $path esiste ma non è una directory" >&2
        elif [ -e "$path" ] && [ "$(stat -c %U "$path" 2>/dev/null || true)" != "yggdrasil" ]; then
            echo "  $path non appartiene all'utente yggdrasil" >&2
        fi
    done
    if [ -e "$data/current" ] && [ ! -L "$data/current" ]; then
        echo "  $data/current esiste ma non è un symlink" >&2
    fi
    if [ -e "$data/current.new" ] && [ ! -L "$data/current.new" ]; then
        echo "  $data/current.new esiste ma non è un symlink" >&2
    fi
}

# Root controlla (in sola lettura) il percorso che il servizio eseguirà: deve
# essere un file regolare eseguibile che risolve dentro versions/.
verify_current() {
    local exe=/var/lib/yggdrasil/current/yggdrasil resolved
    # Senza opzioni: il realpath di BusyBox non conosce -e né "--" (il
    # percorso è una costante). L'esistenza è controllata subito dopo.
    resolved=$(realpath "$exe" 2>/dev/null) ||
        die "$exe non esiste dopo l'installazione"
    [ -e "$resolved" ] || die "$exe non esiste dopo l'installazione"
    case "$resolved" in
    /var/lib/yggdrasil/versions/*) ;;
    *) die "$exe risolve fuori da /var/lib/yggdrasil/versions/ (${resolved@Q}): non è il binario installato" ;;
    esac
    if [ ! -f "$resolved" ] || [ ! -x "$resolved" ]; then
        die "$exe (${resolved@Q}) non è un file regolare eseguibile"
    fi
    # muspell sta nella stessa directory della versione: senza, i passi
    # Script fallirebbero tutti con «sandbox».
    local muspell="${resolved%/*}/muspell"
    if [ -L "$muspell" ] || [ ! -f "$muspell" ] || [ ! -x "$muspell" ]; then
        die "$muspell non è un file regolare eseguibile"
    fi
}

install_files() {
    step "directory e binario"
    local data=/var/lib/yggdrasil
    # I genitori delle directory su cui root agisce: di root, non scrivibili
    # dall'utente di servizio. Da qui in poi le voci /var/lib/yggdrasil,
    # /etc/yggdrasil e /var/log/yggdrasil non possono essere sostituite da lui.
    require_root_parent /var/lib
    require_root_parent /etc
    require_root_parent /var/log
    check_install_paths

    # /var/lib/yggdrasil è dell'utente di servizio, che la deve poter
    # scrivere per il self-update (ADR-0004: staging in versions/ e rename di
    # current, che sta proprio in questa directory). Scelta dell'utente.
    # Una directory scrivibile dall'utente di servizio è ostile per root:
    # root qui crea la directory se manca, oppure ne corregge proprietario e
    # modo (solo l'inode della directory: la voce sta in /var/lib, che è di
    # root, quindi non è sostituibile; mai chown -R). Sotto /var/lib/yggdrasil
    # root non crea, non scrive, non fa chown/chmod e non rinomina NULLA.
    if [ -d "$data" ]; then
        chown -h yggdrasil:yggdrasil "$data"
        chmod 0750 "$data"
    else
        install -d -o yggdrasil -g yggdrasil -m 0750 "$data"
    fi

    # Tutto il resto lo fa l'utente yggdrasil: se ha piazzato un symlink,
    # l'operazione fallisce o agisce con i suoi soli privilegi, mai con quelli
    # di root. Il binario estratto è in una directory temporanea di root
    # (0700): passa sullo stdin, già aperto da root, senza esporre la
    # directory. (Non /dev/stdin come percorso: riaprirlo richiederebbe a
    # yggdrasil il permesso di lettura sul file di root.)
    if ! as_service_user "$tmp/extract/muspell" sh -c "$MUSPELL_INSTALL_SCRIPT" sh "$version" ||
        ! as_service_user "$tmp/extract/licenses/PSF-LICENSE" sh -c "$LICENSE_INSTALL_SCRIPT" sh "$version" PSF-LICENSE ||
        ! as_service_user "$tmp/extract/licenses/LGPL-3.0" sh -c "$LICENSE_INSTALL_SCRIPT" sh "$version" LGPL-3.0 ||
        ! as_service_user "$tmp/extract/licenses/GPL-3.0" sh -c "$LICENSE_INSTALL_SCRIPT" sh "$version" GPL-3.0 ||
        ! as_service_user "$tmp/extract/licenses/THIRD-PARTY.md" sh -c "$LICENSE_INSTALL_SCRIPT" sh "$version" THIRD-PARTY.md ||
        ! as_service_user "$tmp/extract/yggdrasil" sh -c "$SERVICE_INSTALL_SCRIPT" sh "$version"; then
        diagnose_service_paths
        die "installazione del binario come utente yggdrasil fallita sotto $data: root lì non scrive. Controllare le voci indicate e correggerle a mano."
    fi
    verify_current

    # /etc/yggdrasil è di root e l'utente di servizio (gruppo, r-x) non può
    # scriverci: dopo questo comando la voce /etc/yggdrasil/asterisk non è più
    # sostituibile, e il controllo che segue vale fino alla fine.
    install -d -o root -g yggdrasil -m 0750 /etc/yggdrasil
    check_install_paths
    # Devono esistere prima del primo avvio: la unit systemd li elenca in
    # ReadWritePaths, e con OpenRC supervise-daemon apre in /var/log/yggdrasil,
    # già come utente yggdrasil, i file di stdout e stderr del servizio. Sono dell'utente di servizio, ma root tocca solo l'inode
    # della directory (mkdir, chown, chmod), mai il contenuto, e i genitori
    # (/etc/yggdrasil, /var/log) sono di root.
    install -d -o yggdrasil -g yggdrasil -m 0700 /etc/yggdrasil/asterisk
    install -d -o yggdrasil -g yggdrasil -m 0750 /var/log/yggdrasil
    # Importazione degli audio dalla TUI: una sottocartella per tenant, creata
    # da chi amministra il server. Di root e leggibile dal servizio, con
    # systemd (ProtectSystem=strict lascia /srv in sola lettura) e con OpenRC.
    install -d -o root -g yggdrasil -m 0750 /srv/yggdrasil-import
}

# finalize_file <file temporaneo> <destinazione>: proprietario, modo, rename atomico
finalize_file() {
    chown root:yggdrasil "$1"
    chmod 0640 "$1"
    mv "$1" "$2"
    partial_file=""
}

write_env() {
    local env_file=/etc/yggdrasil/yggdrasil.env
    if [ -e "$env_file" ]; then
        step "$env_file esiste già: non modificato"
        return 0
    fi
    step "creazione di $env_file"
    local session_key quoted_uri partial
    session_key=$(head -c 64 /dev/urandom | base64 -w0) || die "generazione della chiave di sessione fallita"
    # Quoting per systemd EnvironmentFile: valore tra virgolette doppie, dentro
    # cui '\' e '"' vanno preceduti da '\'. Systemd non espande '$' né '%' nei
    # file env, quindi nient'altro richiede escape. A-capo già esclusi.
    # Lo script OpenRC legge lo stesso file, come testo e con la stessa regola
    # (non lo esegue come shell).
    quoted_uri=${mongodb_uri//\\/\\\\}
    quoted_uri=${quoted_uri//\"/\\\"}
    partial=$(umask 027 && mktemp /etc/yggdrasil/.yggdrasil.env.XXXXXX) || die "mktemp fallito"
    partial_file="$partial"
    cat >"$partial" <<EOF
YGGDRASIL_SESSION_KEY="$session_key"
MONGODB_URI="$quoted_uri"
EOF
    finalize_file "$partial" "$env_file"
}

write_config() {
    local config_file=/etc/yggdrasil/config.toml
    if [ -e "$config_file" ]; then
        step "$config_file esiste già: non modificato"
        return 0
    fi
    step "creazione di $config_file"
    local partial
    partial=$(umask 027 && mktemp /etc/yggdrasil/.config.toml.XXXXXX) || die "mktemp fallito"
    partial_file="$partial"
    cat >"$partial" <<EOF
[server]
mode = "direct_http"
bind_addr = "127.0.0.1"
http_port = 8080
tenant_routing = "segment"

[logging]
path = "/var/log/yggdrasil/yggdrasil.log"

[asterisk]
download_url = "$asterisk_url"
version = "$asterisk_version"
public_keys = ["$asterisk_public_key"]
EOF
    finalize_file "$partial" "$config_file"
}

install_service() {
    case "$init_system" in
    systemd)
        step "unit systemd"
        install -o root -g root -m 0644 "$tmp/extract/yggdrasil.service" /etc/systemd/system/yggdrasil.service
        systemctl daemon-reload
        systemctl enable yggdrasil
        ;;
    openrc)
        step "servizio OpenRC"
        # Il lanciatore che lo script di init esegue come utente yggdrasil
        # (vedi il suo commento di testa). Sta in /etc/yggdrasil: directory di
        # root già gestita da questo script, che il servizio attraversa e
        # legge ma non può scrivere; non in /etc/init.d, dove OpenRC lo
        # elencherebbe fra i servizi, e mai sotto /var/lib/yggdrasil, che è
        # del servizio. File temporaneo e rename: un riavvio di
        # supervise-daemon durante un aggiornamento non trova mai uno script
        # scritto a metà.
        local launcher=/etc/yggdrasil/yggdrasil-openrc-launcher.sh partial
        partial=$(mktemp /etc/yggdrasil/.yggdrasil-openrc-launcher.XXXXXX) || die "mktemp fallito"
        partial_file="$partial"
        cat "$tmp/extract/yggdrasil-openrc-launcher.sh" >"$partial"
        chown root:root "$partial"
        chmod 0755 "$partial"
        mv -f "$partial" "$launcher"
        partial_file=""
        install -o root -g root -m 0755 "$tmp/extract/yggdrasil.openrc" /etc/init.d/yggdrasil
        rc-update add yggdrasil default
        ;;
    *)
        die "init non determinato"
        ;;
    esac
}

# L'avviso dipende dal file env, non da config.toml: è yggdrasil.env, se
# esisteva già, a non essere stato toccato.
uri_not_applied_warning() {
    cat <<EOF

Avviso: l'URI di MongoDB indicato NON è stato applicato, perché
/etc/yggdrasil/yggdrasil.env esiste già e non viene modificato. Per
cambiarlo: modificare MONGODB_URI in /etc/yggdrasil/yggdrasil.env e
riavviare il servizio.
EOF
}

final_message() {
    local start_cmd restart_cmd status_cmd logs_hint
    case "$init_system" in
    systemd)
        start_cmd="systemctl start yggdrasil"
        restart_cmd="systemctl restart yggdrasil"
        status_cmd="systemctl status yggdrasil"
        logs_hint="journalctl -u yggdrasil"
        ;;
    *)
        start_cmd="rc-service yggdrasil start"
        restart_cmd="rc-service yggdrasil restart"
        status_cmd="rc-service yggdrasil status"
        logs_hint="/var/log/yggdrasil/openrc.err.log e openrc.out.log"
        ;;
    esac
    if [ "$config_existed" -eq 1 ]; then
        cat <<EOF

Aggiornamento completato: il binario è stato aggiornato alla versione $version.
Il servizio NON è stato riavviato (possono esserci chiamate in corso).
Per usare la nuova versione:
  $restart_cmd
EOF
        if [ "$env_existed" -eq 1 ]; then
            uri_not_applied_warning
        else
            cat <<EOF

/etc/yggdrasil/yggdrasil.env mancava ed è stato creato: contiene l'URI di
MongoDB indicato e una chiave di sessione nuova.
EOF
        fi
        if [ "$asterisk_args_given" -eq 1 ]; then
            cat <<EOF

Avviso: i parametri --asterisk-* sono stati ignorati perché
/etc/yggdrasil/config.toml esiste già; dopo il setup vale platform_config
(MongoDB), non la sezione [asterisk] del file. Se il setup iniziale non è
ancora stato completato, correggere a mano la sezione [asterisk] di
/etc/yggdrasil/config.toml.
EOF
        fi
        return 0
    fi
    cat <<EOF

Installazione completata (versione $version).
Passi successivi:
  1. $start_cmd
  2. completare il wizard su http://127.0.0.1:8080/setup
  3. $restart_cmd

Stato del servizio: $status_cmd
Log del servizio:   $logs_hint
                    /var/log/yggdrasil/yggdrasil.log
EOF
    if [ "$env_existed" -eq 1 ]; then
        uri_not_applied_warning
    else
        cat <<EOF
MongoDB: il servizio userà l'URI indicato, scritto in
/etc/yggdrasil/yggdrasil.env.
EOF
    fi
    cat <<EOF
Questo script non ha contattato MongoDB: se non è raggiungibile, il servizio
esce e viene riavviato finché non lo diventa.

Il wizard ascolta solo su 127.0.0.1:8080. Da un server senza desktop si
raggiunge con un tunnel SSH, dal proprio computer:
  ssh -L 8080:127.0.0.1:8080 utente@server
poi si apre http://127.0.0.1:8080/setup nel proprio browser.
Avviso: non cambiare bind_addr in /etc/yggdrasil/config.toml prima di aver
completato il wizard, che è senza autenticazione.
EOF
    if [ "$init_system" = "openrc" ]; then
        cat <<EOF

OpenRC: il servizio gira senza l'isolamento che la unit systemd applica
(ProtectSystem, ProtectHome, PrivateTmp, ReadWritePaths): lo proteggono solo
l'utente dedicato e i permessi dei file. NoNewPrivileges c'è solo dove
supervise-daemon conosce no_new_privs (una versione che non lo conosce lo
ignora, senza errori). Al termine del wizard
supervise-daemon riavvia il servizio da solo: il passo 3 serve solo se non
è ripartito.
EOF
    fi
}

main() {
    parse_args "$@"
    check_requirements
    # Prima di qualunque modifica: un percorso sospetto ferma tutto subito.
    check_install_paths
    if [ -e /etc/yggdrasil/config.toml ]; then
        config_existed=1
    fi
    # Rilevato qui, prima di write_env: dopo, il file esiste comunque.
    if [ -e /etc/yggdrasil/yggdrasil.env ]; then
        env_existed=1
    fi
    tmp=$(mktemp -d) || die "mktemp -d fallito"
    trap cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    chmod 0700 "$tmp"

    verify_release
    extract_release
    create_user
    install_files
    write_env
    write_config
    install_service
    final_message
}

version=""
main "$@"
