#!/usr/bin/env bash
# Installa Yggdrasil PBX come servizio systemd su Debian 12 x86_64.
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
# Serie di MongoDB Community. Valori verificati con curl: il Release del
# repository esiste per bookworm e la chiave è su pgp.mongodb.com
# (www.mongodb.org/static/pgp/server-8.0.asc risponde con un 301 verso lì).
MONGODB_SERIES="8.0"
MONGODB_KEY_URL="https://www.mongodb.org/static/pgp/server-${MONGODB_SERIES}.asc"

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
tmp=""
# File parziale in /etc/yggdrasil in corso di scrittura (può contenere segreti):
# la trap lo rimuove se la scrittura o il rename falliscono.
partial_file=""

usage() {
    cat <<'EOF'
Uso: install.sh [opzioni]

Installa Yggdrasil PBX come servizio systemd su Debian 12 x86_64 (da root).

Opzioni:
  --tarball <percorso|URL>          tarball firmato della release
  --verify-tool <percorso|URL>      strumento yggdrasil-sign
  --verify-tool-sha256 <hex>        SHA-256 dello strumento di verifica
  --public-key <base64>             chiave pubblica di firma della release
  --asterisk-url <URL>              URL del tarball di Asterisk
  --asterisk-version <versione>     versione di Asterisk
  --asterisk-public-key <base64>    chiave pubblica di firma di Asterisk
  --mongodb-uri <URI>               MongoDB esistente (altrimenti viene
                                    installato MongoDB locale). Attenzione:
                                    un argomento è visibile in `ps`: meglio
                                    la variabile d'ambiente MONGODB_URI.
  --help                            mostra questo testo

Ambiente:
  MONGODB_URI                       come --mongodb-uri, ma non visibile in
                                    `ps`. Se ci sono entrambi vince
                                    l'argomento. Un valore vuoto è rifiutato.

Un parametro con default vuoto nello script è obbligatorio.
Prima di verificare la firma lo script installa, se mancanti, i pacchetti
Debian curl e ca-certificates: è l'unica modifica al sistema fatta prima
della verifica.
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
    if [ "$mongodb_uri_given" -eq 1 ] && [ -z "$mongodb_uri" ]; then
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

check_platform() {
    step "controllo della piattaforma"
    if [ "$(id -u)" -ne 0 ]; then
        die "serve root: eseguire lo script come root"
    fi
    if [ ! -r /etc/os-release ]; then
        die "/etc/os-release non leggibile: sistema non supportato (serve Debian 12)"
    fi
    local os_id version_id
    os_id=$(. /etc/os-release && printf '%s' "${ID:-}")
    version_id=$(. /etc/os-release && printf '%s' "${VERSION_ID:-}")
    if [ "$os_id" != "debian" ] || [ "$version_id" != "12" ]; then
        die "sistema non supportato: serve Debian 12 (trovato ID=$os_id VERSION_ID=$version_id)"
    fi
    if [ "$(uname -m)" != "x86_64" ]; then
        die "architettura non supportata: serve x86_64 (trovata $(uname -m))"
    fi
}

apt_install() {
    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends "$@"
}

package_installed() {
    [ "$(dpkg-query -W -f='${db:Status-Status}' "$1" 2>/dev/null || true)" = "installed" ]
}

# Unica modifica al sistema fatta PRIMA della verifica della firma: senza
# curl nulla è scaricabile, e senza ca-certificates nessun download HTTPS è
# verificabile. Sono pacchetti Debian, firmati da apt. ca-certificates serve
# anche a runtime: l'updater scarica Asterisk in HTTPS con le radici di sistema.
install_download_tools() {
    local missing=() package
    for package in curl ca-certificates; do
        package_installed "$package" || missing+=("$package")
    done
    if [ ${#missing[@]} -eq 0 ]; then
        step "curl e ca-certificates già presenti: nessuna modifica al sistema prima della verifica della firma"
        return 0
    fi
    step "installazione di ${missing[*]} (pacchetti Debian): unica modifica al sistema prima della verifica della firma"
    DEBIAN_FRONTEND=noninteractive apt-get update
    apt_install "${missing[@]}"
}

# Messaggio comune dei rifiuti di check_install_paths.
refuse_path() {
    die "$1: rifiuto di proseguire, root non scrive attraverso un percorso che l'utente di servizio può aver sostituito. Controllare il percorso e rimuoverlo a mano."
}

# Le directory di installazione non devono essere symlink (né altro che una
# directory): root vi scrive con install/ln, e un symlink piazzato dall'utente
# di servizio porterebbe quelle scritture altrove. `current` è l'unico symlink
# ammesso e deve puntare a una voce diretta di versions/. Non modifica nulla.
check_install_paths() {
    local path
    for path in /var/lib/yggdrasil /var/lib/yggdrasil/versions /var/lib/yggdrasil/asterisk \
        /etc/yggdrasil /etc/yggdrasil/asterisk /var/log/yggdrasil "$@"; do
        if [ -L "$path" ]; then
            refuse_path "$path è un symlink dove è attesa una directory"
        fi
        if [ -e "$path" ] && [ ! -d "$path" ]; then
            refuse_path "$path esiste ma non è una directory"
        fi
    done

    local current=/var/lib/yggdrasil/current target
    if [ -L "$current" ]; then
        target=$(readlink "$current")
        if ! [[ "$target" =~ ^versions/[0-9A-Za-z+-][0-9A-Za-z.+-]*$ ]]; then
            refuse_path "$current è un symlink che non punta dentro versions/"
        fi
    elif [ -e "$current" ]; then
        refuse_path "$current esiste ma non è un symlink"
    fi
    # Residuo di un'esecuzione interrotta: ammesso solo come symlink (viene
    # sostituito); una directory farebbe creare a ln il link al suo interno.
    if [ -e "$current.new" ] && [ ! -L "$current.new" ]; then
        refuse_path "$current.new esiste ma non è un symlink"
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
        tar -x --no-same-owner --no-same-permissions -C "$tmp/extract"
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
    for f in yggdrasil yggdrasil.service runtime-deps.txt VERSION; do
        if [ ! -f "$tmp/extract/$f" ] || [ -L "$tmp/extract/$f" ]; then
            die "il tarball non contiene il file regolare $f"
        fi
    done

    version=$(head -n 1 "$tmp/extract/VERSION")
    if ! [[ "$version" =~ ^[0-9A-Za-z.+-]+$ ]] || [[ "$version" == .* ]]; then
        die "VERSION non valida nel tarball"
    fi
}

install_packages() {
    step "installazione dei pacchetti di runtime"
    local packages=() line
    while IFS= read -r line || [ -n "$line" ]; do
        case "$line" in
        '' | '#'*) continue ;;
        esac
        if ! [[ "$line" =~ ^[a-z0-9][a-z0-9.+-]*$ ]]; then
            die "nome di pacchetto non valido in runtime-deps.txt: $line"
        fi
        packages+=("$line")
    done <"$tmp/extract/runtime-deps.txt"
    DEBIAN_FRONTEND=noninteractive apt-get update
    if [ ${#packages[@]} -gt 0 ]; then
        apt_install "${packages[@]}"
    fi
}

install_mongodb() {
    if [ "$mongodb_uri_given" -eq 1 ]; then
        step "MongoDB: uso l'URI indicato ($mongodb_uri_source), nessuna installazione locale"
        return 0
    fi
    mongodb_uri="mongodb://localhost:27017/"
    if command -v mongod >/dev/null 2>&1; then
        step "MongoDB: mongod è già installato, nessuna reinstallazione"
    else
        step "installazione di MongoDB $MONGODB_SERIES"
        local keyring="/usr/share/keyrings/mongodb-server-$MONGODB_SERIES.gpg"
        if ! command -v gpg >/dev/null 2>&1; then
            apt_install gnupg
        fi
        local sources_list="/etc/apt/sources.list.d/mongodb-org-$MONGODB_SERIES.list"
        curl -fsSL --connect-timeout 30 --max-time 600 "$MONGODB_KEY_URL" -o "$tmp/mongodb.asc" ||
            die "download della chiave di MongoDB fallito"
        gpg --batch --yes --dearmor -o "$keyring" "$tmp/mongodb.asc" || die "gpg --dearmor fallito"
        printf 'deb [ signed-by=%s ] http://repo.mongodb.org/apt/debian bookworm/mongodb-org/%s main\n' \
            "$keyring" "$MONGODB_SERIES" >"$sources_list"
        # Permessi espliciti: con una umask restrittiva di root (077) l'utente
        # _apt non leggerebbe la chiave e `apt-get update` fallirebbe.
        chmod 0644 "$keyring" "$sources_list"
        DEBIAN_FRONTEND=noninteractive apt-get update
        apt_install mongodb-org
    fi
    step "avvio di mongod"
    systemctl enable --now mongod || die "avvio di mongod fallito"
}

create_user() {
    step "utente di servizio yggdrasil"
    if getent passwd yggdrasil >/dev/null; then
        return 0
    fi
    useradd --system --user-group --no-create-home --home-dir /var/lib/yggdrasil \
        --shell /usr/sbin/nologin yggdrasil || die "creazione dell'utente yggdrasil fallita"
}

install_files() {
    step "directory e binario"
    # /var/lib/yggdrasil è di root: il servizio scrive solo in asterisk/, quindi
    # non può sostituire versions, current o asterisk. Su un'installazione
    # precedente (yggdrasil:yggdrasil 0750) proprietario e modo vengono corretti
    # qui; da questo momento l'utente di servizio non può più cambiare le voci
    # della directory, e il controllo che segue vale fino alla fine.
    if [ -L /var/lib/yggdrasil ]; then
        refuse_path "/var/lib/yggdrasil è un symlink dove è attesa una directory"
    fi
    install -d -o root -g root -m 0755 /var/lib/yggdrasil
    check_install_paths "/var/lib/yggdrasil/versions/$version"
    # Una directory delle versioni non di root (residuo di un layout
    # precedente) può essere stata manipolata dall'utente di servizio: root non
    # ci scrive dentro.
    local owned
    for owned in /var/lib/yggdrasil/versions "/var/lib/yggdrasil/versions/$version"; do
        if [ -e "$owned" ] && [ "$(stat -c %u "$owned")" != "0" ]; then
            refuse_path "$owned non appartiene a root"
        fi
    done
    install -d -o root -g root -m 0755 /var/lib/yggdrasil/versions
    install -d -o root -g root -m 0755 "/var/lib/yggdrasil/versions/$version"
    install -o root -g root -m 0755 "$tmp/extract/yggdrasil" "/var/lib/yggdrasil/versions/$version/yggdrasil"
    ln -sfn "versions/$version" /var/lib/yggdrasil/current.new
    mv -T /var/lib/yggdrasil/current.new /var/lib/yggdrasil/current
    install -d -o yggdrasil -g yggdrasil -m 0750 /var/lib/yggdrasil/asterisk
    install -d -o root -g yggdrasil -m 0750 /etc/yggdrasil
    # Devono esistere prima del primo avvio: la unit li elenca in ReadWritePaths.
    install -d -o yggdrasil -g yggdrasil -m 0700 /etc/yggdrasil/asterisk
    install -d -o yggdrasil -g yggdrasil -m 0750 /var/log/yggdrasil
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

install_unit() {
    step "unit systemd"
    install -o root -g root -m 0644 "$tmp/extract/yggdrasil.service" /etc/systemd/system/yggdrasil.service
    systemctl daemon-reload
    systemctl enable yggdrasil
}

final_message() {
    if [ "$config_existed" -eq 1 ]; then
        cat <<EOF

Aggiornamento completato: il binario è stato aggiornato alla versione $version.
Il servizio NON è stato riavviato (possono esserci chiamate in corso).
Per usare la nuova versione:
  systemctl restart yggdrasil
EOF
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
  1. systemctl start yggdrasil
  2. completare il wizard su http://127.0.0.1:8080/setup
  3. systemctl restart yggdrasil

Il wizard ascolta solo su 127.0.0.1:8080. Da un server senza desktop si
raggiunge con un tunnel SSH, dal proprio computer:
  ssh -L 8080:127.0.0.1:8080 utente@server
poi si apre http://127.0.0.1:8080/setup nel proprio browser.
Avviso: non cambiare bind_addr in /etc/yggdrasil/config.toml prima di aver
completato il wizard, che è senza autenticazione.
EOF
}

main() {
    parse_args "$@"
    check_platform
    # Prima di qualunque modifica: un percorso sospetto ferma tutto subito.
    check_install_paths
    if [ -e /etc/yggdrasil/config.toml ]; then
        config_existed=1
    fi
    tmp=$(mktemp -d) || die "mktemp -d fallito"
    trap cleanup EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    chmod 0700 "$tmp"

    install_download_tools
    verify_release
    extract_release
    install_packages
    install_mongodb
    create_user
    install_files
    write_env
    write_config
    install_unit
    final_message
}

version=""
main "$@"
