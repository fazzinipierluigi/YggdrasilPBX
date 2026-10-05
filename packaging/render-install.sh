#!/usr/bin/env bash
# Genera l'install.sh di una release: copia packaging/install.sh compilando i
# sette default (DEFAULT_*), così lo script pubblicato si esegue senza
# parametri. Il sorgente nel repository resta con i default vuoti.
#   packaging/render-install.sh --base-url <URL> --version <versione> \
#       --verify-tool-sha256 <hex> --public-key <base64> \
#       --asterisk-version <versione> --output <file>
# Tutti i parametri sono obbligatori. <URL> è l'indirizzo sotto cui stanno gli
# artefatti della release, senza barra finale.
# Variabile facoltativa: INSTALL_SOURCE, un altro sorgente al posto di
# packaging/install.sh (usata nei test).
# Uscita: 0 successo, 1 errore, 2 uso errato o valore non ammesso.
set -euo pipefail
# Classi di caratteri ([A-Za-z], [0-9]) uguali per tutti: con una lingua come
# it_IT.UTF-8 un intervallo accetterebbe anche lettere accentate.
export LC_ALL=C

here=$(cd "$(dirname "$0")" && pwd)

usage_error() {
    echo "errore: $*" >&2
    echo "uso: render-install.sh --base-url <URL> --version <versione> --verify-tool-sha256 <hex> --public-key <base64> --asterisk-version <versione> --output <file>" >&2
    exit 2
}

die() {
    echo "errore: $*" >&2
    exit 1
}

base_url=""
version=""
verify_tool_sha256=""
public_key=""
asterisk_version=""
output=""

while [ $# -gt 0 ]; do
    case "$1" in
    --base-url | --version | --verify-tool-sha256 | --public-key | --asterisk-version | --output)
        if [ $# -lt 2 ]; then
            usage_error "manca il valore di $1"
        fi
        case "$1" in
        --base-url) base_url="$2" ;;
        --version) version="$2" ;;
        --verify-tool-sha256) verify_tool_sha256="$2" ;;
        --public-key) public_key="$2" ;;
        --asterisk-version) asterisk_version="$2" ;;
        --output) output="$2" ;;
        esac
        shift 2
        ;;
    *)
        usage_error "opzione sconosciuta: ${1@Q}"
        ;;
    esac
done

missing=""
[ -n "$base_url" ] || missing="$missing --base-url"
[ -n "$version" ] || missing="$missing --version"
[ -n "$verify_tool_sha256" ] || missing="$missing --verify-tool-sha256"
[ -n "$public_key" ] || missing="$missing --public-key"
[ -n "$asterisk_version" ] || missing="$missing --asterisk-version"
[ -n "$output" ] || missing="$missing --output"
if [ -n "$missing" ]; then
    usage_error "parametri obbligatori mancanti:$missing"
fi

# I valori finiscono tra virgolette doppie in uno script eseguito da root:
# passa solo ciò che corrisponde per intero a un insieme di caratteri senza
# apici, '$', backtick, backslash, ';', spazi e a-capo.
is_version() {
    [[ "$1" =~ ^[0-9A-Za-z.+-]+$ ]] && [[ "$1" != .* ]]
}
base_url_re='^https?://[A-Za-z0-9._~:/?#@!&=+,%-]+$'
if ! [[ "$base_url" =~ $base_url_re ]] || [[ "$base_url" == */ ]]; then
    usage_error "--base-url non valido: deve iniziare con https:// o http://, contenere solo caratteri di un URL e non terminare con '/'"
fi
# Stessa regola che install.sh applica a VERSION.
if ! is_version "$version"; then
    usage_error "--version non valida: ammessi lettere, cifre, '.', '+' e '-', non può iniziare con '.'"
fi
if ! [[ "$verify_tool_sha256" =~ ^[0-9a-f]{64}$ ]]; then
    usage_error "--verify-tool-sha256 non valido: servono 64 cifre esadecimali minuscole"
fi
if ! [[ "$public_key" =~ ^[A-Za-z0-9+/]{43}=$ ]]; then
    usage_error "--public-key non valida: serve il base64 di 32 byte"
fi
if ! is_version "$asterisk_version"; then
    usage_error "--asterisk-version non valida: ammessi lettere, cifre, '.', '+' e '-', non può iniziare con '.'"
fi

source_file="${INSTALL_SOURCE:-$here/install.sh}"
[ -f "$source_file" ] || die "sorgente non trovato: $source_file"
if [ -d "$output" ]; then
    die "--output è una directory: $output"
fi
output_dir=$(dirname -- "$output")
[ -d "$output_dir" ] || die "la directory di destinazione non esiste: $output_dir"

names=(DEFAULT_TARBALL DEFAULT_VERIFY_TOOL DEFAULT_VERIFY_TOOL_SHA256 DEFAULT_PUBLIC_KEY
    DEFAULT_ASTERISK_URL DEFAULT_ASTERISK_VERSION DEFAULT_ASTERISK_PUBLIC_KEY)
declare -A values=(
    [DEFAULT_TARBALL]="$base_url/yggdrasil-$version-linux-x86_64.tar.gz"
    [DEFAULT_VERIFY_TOOL]="$base_url/yggdrasil-sign-linux-x86_64"
    [DEFAULT_VERIFY_TOOL_SHA256]="$verify_tool_sha256"
    [DEFAULT_PUBLIC_KEY]="$public_key"
    [DEFAULT_ASTERISK_URL]="$base_url/asterisk-$asterisk_version-linux-x86_64.tar.gz"
    [DEFAULT_ASTERISK_VERSION]="$asterisk_version"
    [DEFAULT_ASTERISK_PUBLIC_KEY]="$public_key"
)

# Ogni riga NOME="" deve comparire esattamente una volta nel sorgente: se
# install.sh cambia forma, la generazione si ferma invece di pubblicare uno
# script con un default rimasto vuoto.
for name in "${names[@]}"; do
    # Confronto fra stringhe: se grep fallisce (file illeggibile) il conteggio
    # è vuoto, e un confronto numerico darebbe un errore scambiato per "falso".
    count=$(grep -cxF -- "$name=\"\"" "$source_file" || true)
    [ "$count" = "1" ] ||
        die "nel sorgente $source_file la riga $name=\"\" compare ${count:-un numero non leggibile di} volte: ne serve esattamente una"
done

partial=""
cleanup() {
    if [ -n "$partial" ]; then
        rm -f -- "$partial"
    fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# File temporaneo accanto alla destinazione, poi rename: la destinazione non
# è mai uno script scritto a metà.
partial=$(mktemp "$output_dir/.render-install.XXXXXX") || die "mktemp fallito in $output_dir"

# Sostituzione riga per riga: i valori (già validati) sono dati per printf,
# mai un'espressione di sed.
while IFS= read -r line || [ -n "$line" ]; do
    replaced=0
    for name in "${names[@]}"; do
        if [ "$line" = "$name=\"\"" ]; then
            printf '%s="%s"\n' "$name" "${values[$name]}"
            replaced=1
            break
        fi
    done
    if [ "$replaced" -eq 0 ]; then
        printf '%s\n' "$line"
    fi
done <"$source_file" >"$partial"

chmod 0755 "$partial"
# Il controllo di sintassi precede il rename: uno script non valido viene
# rimosso e non arriva mai alla destinazione.
if ! bash -n "$partial"; then
    die "lo script generato non supera bash -n: rimosso"
fi
mv -f -- "$partial" "$output"
partial=""

echo "install.sh generato: $output"
