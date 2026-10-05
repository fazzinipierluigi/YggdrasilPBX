#!/usr/bin/env bash
# Assembla in una directory i file di una release: i due tarball firmati, i
# prerequisiti di runtime di Asterisk, lo strumento di verifica con il suo
# SHA-256, l'install.sh generato con i default e SHA256SUMS.
#   packaging/assemble-release.sh --tag <tag> --base-url <URL> \
#       --public-key-file <file .b64> --output <directory>
# Gli artefatti devono già esistere in packaging/dist/ (build-release.sh con
# YGGDRASIL_RELEASE_VERSION=<tag>) e in asterisk-build/dist/ (build.sh).
# <directory> deve essere nuova o vuota.
# Uscita: 0 successo, 1 errore, 2 uso errato.
set -euo pipefail
# Ordine alfabetico dei file indipendente dalla lingua di chi lancia lo script.
export LC_ALL=C

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)

usage_error() {
    echo "errore: $*" >&2
    echo "uso: assemble-release.sh --tag <tag> --base-url <URL> --public-key-file <file .b64> --output <directory>" >&2
    exit 2
}

die() {
    echo "errore: $*" >&2
    exit 1
}

tag=""
base_url=""
public_key_file=""
output=""

while [ $# -gt 0 ]; do
    case "$1" in
    --tag | --base-url | --public-key-file | --output)
        if [ $# -lt 2 ]; then
            usage_error "manca il valore di $1"
        fi
        case "$1" in
        --tag) tag="$2" ;;
        --base-url) base_url="$2" ;;
        --public-key-file) public_key_file="$2" ;;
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
[ -n "$tag" ] || missing="$missing --tag"
[ -n "$base_url" ] || missing="$missing --base-url"
[ -n "$public_key_file" ] || missing="$missing --public-key-file"
[ -n "$output" ] || missing="$missing --output"
if [ -n "$missing" ]; then
    usage_error "parametri obbligatori mancanti:$missing"
fi
# Il tag entra nei nomi dei file: stessa regola che install.sh applica a VERSION.
if ! [[ "$tag" =~ ^[0-9A-Za-z.+-]+$ ]] || [[ "$tag" == .* ]]; then
    usage_error "--tag non valido: ammessi lettere, cifre, '.', '+' e '-', non può iniziare con '.'"
fi

# shellcheck source=../asterisk-build/versions.env
. "$repo/asterisk-build/versions.env"

tarball_name="yggdrasil-${tag}-linux-x86_64.tar.gz"
tool_name="yggdrasil-sign-linux-x86_64"
asterisk_name="asterisk-${ASTERISK_VERSION}-linux-x86_64.tar.gz"
deps_name="asterisk-${ASTERISK_VERSION}-linux-x86_64.runtime-deps.txt"

missing_files=0
for f in "$here/dist/$tarball_name" "$here/dist/$tool_name" "$here/dist/$tool_name.sha256"; do
    if [ ! -f "$f" ]; then
        echo "artefatto mancante: $f (eseguire prima packaging/build-release.sh con YGGDRASIL_RELEASE_VERSION=$tag)" >&2
        missing_files=1
    fi
done
for f in "$repo/asterisk-build/dist/$asterisk_name" "$repo/asterisk-build/dist/$deps_name"; do
    if [ ! -f "$f" ]; then
        echo "artefatto mancante: $f (eseguire prima asterisk-build/build.sh)" >&2
        missing_files=1
    fi
done
if [ ! -f "$public_key_file" ]; then
    echo "file della chiave pubblica mancante: $public_key_file" >&2
    missing_files=1
fi
if [ "$missing_files" -ne 0 ]; then
    exit 1
fi

# Chiave pubblica: una sola riga, base64 di 32 byte.
mapfile -t key_lines <"$public_key_file"
if [ "${#key_lines[@]}" -ne 1 ] || ! [[ "${key_lines[0]}" =~ ^[A-Za-z0-9+/]{43}=$ ]]; then
    die "$public_key_file non contiene una chiave pubblica valida: attesa una sola riga, base64 di 32 byte"
fi
public_key="${key_lines[0]}"

verify_tool_sha256=$(awk 'NR == 1 { print $1 }' "$here/dist/$tool_name.sha256")
if ! [[ "$verify_tool_sha256" =~ ^[0-9a-f]{64}$ ]]; then
    die "SHA-256 non valido in $here/dist/$tool_name.sha256"
fi

# Directory di destinazione: nuova o vuota. In caso di errore non resta una
# release a metà: ciò che questo script vi ha scritto viene rimosso.
created=0
if [ -e "$output" ] || [ -L "$output" ]; then
    [ -d "$output" ] && [ ! -L "$output" ] || die "--output esiste e non è una directory: $output"
    if [ -n "$(find "$output" -mindepth 1 -maxdepth 1 -print -quit)" ]; then
        die "--output non è vuota: $output"
    fi
else
    mkdir -p -- "$output"
    created=1
fi
output=$(cd -- "$output" && pwd)

cleanup() {
    local status=$?
    if [ "$status" -ne 0 ]; then
        if [ "$created" -eq 1 ]; then
            rm -rf -- "$output"
        else
            find "$output" -mindepth 1 -delete
        fi
    fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

install -m 0644 "$here/dist/$tarball_name" "$output/$tarball_name"
install -m 0644 "$repo/asterisk-build/dist/$asterisk_name" "$output/$asterisk_name"
install -m 0644 "$repo/asterisk-build/dist/$deps_name" "$output/$deps_name"
install -m 0755 "$here/dist/$tool_name" "$output/$tool_name"
install -m 0644 "$here/dist/$tool_name.sha256" "$output/$tool_name.sha256"

# Lo SHA-256 che finisce in install.sh deve essere quello dello strumento
# che viene pubblicato.
(cd "$output" && sha256sum -c --quiet "$tool_name.sha256") ||
    die "$tool_name.sha256 non corrisponde a $tool_name"

"$here/render-install.sh" \
    --base-url "$base_url" \
    --version "$tag" \
    --verify-tool-sha256 "$verify_tool_sha256" \
    --public-key "$public_key" \
    --asterisk-version "$ASTERISK_VERSION" \
    --output "$output/install.sh" >/dev/null

# SHA256SUMS: tutti i file della directory, in ordine alfabetico, con i nomi
# senza percorso.
# (Comandi concatenati con &&: in un contesto `||` set -e non vale.)
(
    cd "$output" &&
        files=(*) &&
        sha256sum -- "${files[@]}" >.SHA256SUMS.partial &&
        mv -f .SHA256SUMS.partial SHA256SUMS &&
        sha256sum -c --quiet SHA256SUMS
) || die "generazione o verifica di SHA256SUMS fallita"

echo "release assemblata in $output:"
(cd "$output" && ls -1)
