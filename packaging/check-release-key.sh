#!/usr/bin/env bash
# Controlla che la chiave privata di firma corrisponda alla chiave pubblica di
# release committata nel repository (packaging/release-signing.pub.b64: una
# riga, base64 di 32 byte).
#   packaging/check-release-key.sh <file-privata>
# Variabile facoltativa: RELEASE_PUBLIC_KEY_FILE, un altro file della chiave
# pubblica (usata nei test).
# Uscita: 0 le chiavi corrispondono, 1 errore (con il motivo), 2 uso errato.
# Della chiave privata si usa solo il percorso: il contenuto non viene mai
# stampato. La chiave pubblica non è un segreto.
set -euo pipefail
# Classi di caratteri ([A-Za-z], [0-9]) uguali per tutti: con una lingua come
# it_IT.UTF-8 un intervallo accetterebbe anche lettere accentate.
export LC_ALL=C

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/.." && pwd)

if [ $# -ne 1 ]; then
    echo "uso: check-release-key.sh <file-privata>" >&2
    exit 2
fi
private_key="$1"

die() {
    echo "errore: $*" >&2
    exit 1
}

public_key_file="${RELEASE_PUBLIC_KEY_FILE:-$repo/packaging/release-signing.pub.b64}"

if [ ! -f "$private_key" ]; then
    die "file della chiave privata inesistente: $private_key"
fi
if [ ! -f "$public_key_file" ]; then
    die "manca $public_key_file: generare la coppia di chiavi di release e committare la chiave pubblica (vedi packaging/README.md)"
fi

# Una sola riga, base64 di 32 byte (43 caratteri e un '=').
mapfile -t lines <"$public_key_file"
if [ "${#lines[@]}" -ne 1 ] || ! [[ "${lines[0]}" =~ ^[A-Za-z0-9+/]{43}=$ ]]; then
    die "$public_key_file non contiene una chiave pubblica valida: attesa una sola riga, base64 di 32 byte"
fi
expected="${lines[0]}"
decoded_length=$(printf '%s' "$expected" | base64 -d 2>/dev/null | wc -c) || decoded_length=0
if [ "$decoded_length" -ne 32 ]; then
    die "$public_key_file non contiene una chiave pubblica valida: attesa una sola riga, base64 di 32 byte"
fi

derived=$(cargo run --quiet --locked --manifest-path "$repo/Cargo.toml" -p yggdrasil-tools --bin yggdrasil-sign -- \
    public-key "$private_key") ||
    die "impossibile derivare la chiave pubblica da $private_key"

if [ "$derived" != "$expected" ]; then
    die "la chiave privata non corrisponde a $public_key_file: il secret di firma e la chiave committata non sono la stessa coppia: aggiornare l'uno o l'altra (vedi packaging/README.md)"
fi

echo "la chiave privata corrisponde a $public_key_file"
