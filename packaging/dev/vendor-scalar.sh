#!/usr/bin/env bash
# Vendoring di Scalar (`@scalar/api-reference`) per la pagina della
# documentazione della v1 (spec Fase 4, pezzo 8b, §11.2).
#
#   packaging/dev/vendor-scalar.sh <versione> <sha256 del tarball>
#
# Scarica il tarball di npm in una cartella temporanea vuota, ne verifica lo
# SHA-256 prima di estrarre (si ferma se diverso), estrae solo i file
# dell'elenco senza eseguire nulla del pacchetto (nessun `npm`, nessuno
# script), verifica `"license": "MIT"`, il nome e la versione nel
# `package.json` e scrive `vendor/scalar/` con `VERSION` e `SHA256SUMS`.
# È l'unico punto in cui il prodotto tocca la rete per Scalar, e solo sulla
# macchina di sviluppo.
#
# `EXTERNAL_HOSTS` non lo scrive lo script: lo aggiorna a mano chi aggiorna
# il bundle, con il motivo per cui ogni host non si carica (§11.7). Alla
# fine lo script elenca gli host del bundle che il file non ha ancora.

set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "uso: $0 <versione> <sha256 del tarball>" >&2
    exit 2
fi
version=$1
expected_sha=$2

if [[ ! $version =~ ^1\.[0-9]+\.[0-9]+$ ]]; then
    echo "versione non valida (serve una 1.x stabile): $version" >&2
    exit 2
fi
if [[ ! $expected_sha =~ ^[0-9a-f]{64}$ ]]; then
    echo "SHA-256 non valido: $expected_sha" >&2
    exit 2
fi

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
dest="$repo/crates/yggdrasil-server/vendor/scalar"
tarball="api-reference-$version.tgz"
url="https://registry.npmjs.org/@scalar/api-reference/-/$tarball"

# File del pacchetto da vendorizzare (percorsi nel tarball) e nome locale.
required=(
    "package/dist/browser/standalone.js:standalone.js"
    "package/package.json:package.json"
    "package/LICENSE:LICENSE"
)
# Note di licenza delle dipendenze incluse nel bundle, se il pacchetto le ha.
optional=(
    "package/THIRD_PARTY_NOTICES:THIRD_PARTY_NOTICES"
)

work=$(mktemp -d)
cleanup() { rm -rf -- "$work"; }
trap cleanup EXIT

echo "scarico $url"
curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 \
    --max-time 300 --output "$work/$tarball" "$url"

actual_sha=$(sha256sum "$work/$tarball" | cut -d' ' -f1)
if [[ $actual_sha != "$expected_sha" ]]; then
    echo "SHA-256 del tarball diverso: atteso $expected_sha, trovato $actual_sha" >&2
    exit 1
fi
echo "SHA-256 del tarball verificato"

listing=$(tar -tzf "$work/$tarball")
members=()
for entry in "${required[@]}"; do
    member=${entry%%:*}
    if ! grep -qxF -- "$member" <<<"$listing"; then
        echo "file mancante nel pacchetto: $member" >&2
        exit 1
    fi
    members+=("$member")
done
present_optional=()
for entry in "${optional[@]}"; do
    member=${entry%%:*}
    if grep -qxF -- "$member" <<<"$listing"; then
        members+=("$member")
        present_optional+=("$entry")
    fi
done

mkdir "$work/x"
tar -xzf "$work/$tarball" -C "$work/x" --no-same-owner --no-same-permissions \
    -- "${members[@]}"
for member in "${members[@]}"; do
    if [[ -L $work/x/$member || ! -f $work/x/$member ]]; then
        echo "non è un file regolare: $member" >&2
        exit 1
    fi
done

# Lettura del package.json come dato: python3 isolato (-I), nessun codice
# del pacchetto.
read -r name license pkg_version < <(python3 -I -c '
import json, sys
with open(sys.argv[1], encoding="utf-8") as f:
    d = json.load(f)
print(d.get("name", ""), d.get("license", ""), d.get("version", ""))
' "$work/x/package/package.json")
if [[ $name != "@scalar/api-reference" ]]; then
    echo "nome del pacchetto inatteso: $name" >&2
    exit 1
fi
if [[ $license != "MIT" ]]; then
    echo "licenza non MIT: $license (ripiego del §11.3)" >&2
    exit 1
fi
if [[ $pkg_version != "$version" ]]; then
    echo "versione nel package.json diversa: $pkg_version" >&2
    exit 1
fi

mkdir -p "$dest"
# I file di una versione precedente che questa non ha più.
for entry in "${optional[@]}"; do
    rm -f -- "$dest/${entry##*:}"
done
names=()
for entry in "${required[@]}" "${present_optional[@]}"; do
    member=${entry%%:*}
    local_name=${entry##*:}
    install -m 0644 -- "$work/x/$member" "$dest/$local_name"
    names+=("$local_name")
done
printf '%s\n' "$version" >"$dest/VERSION"
{
    printf '%s  %s\n' "$actual_sha" "$tarball"
    (cd "$dest" && sha256sum -- "${names[@]}")
} >"$dest/SHA256SUMS"

echo "vendorizzato @scalar/api-reference $version in $dest"
echo "ricordarsi: SCALAR_VERSION in crates/yggdrasil-server/src/api_v1/docs.rs"

# Host del bundle non ancora elencati in EXTERNAL_HOSTS (stessa estrazione
# del test `bundle_hosts_are_listed`).
known=""
if [[ -f $dest/EXTERNAL_HOSTS ]]; then
    known=$(grep -v '^#' "$dest/EXTERNAL_HOSTS" | cut -d' ' -f1 | sed '/^$/d' || true)
fi
missing=$(grep -aoE 'https?://[A-Za-z0-9.-]+' "$dest/standalone.js" |
    sed -E 's#^https?://##' | sort -u |
    while IFS= read -r host; do
        if ! grep -qxF -- "$host" <<<"$known"; then
            printf '%s\n' "$host"
        fi
    done)
if [[ -n $missing ]]; then
    echo "host del bundle da aggiungere a EXTERNAL_HOSTS, con il motivo:" >&2
    sed 's/^/  /' <<<"$missing" >&2
fi
