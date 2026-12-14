#!/usr/bin/env bash
# Vendoring di JsSIP per il telefono nel browser (spec Fase 4, pezzo 12b,
# §14.2 e Ruling 1 del piano).
#
#   packaging/dev/vendor-jssip.sh <versione> <sha256 del bundle>
#
# Nessun tarball di npm da 3.9.4 a 3.14.2 contiene un bundle per il browser
# valido (3.12.0 ne ha uno che dichiara 3.11.1): la fonte è il tag git
# `<versione>` di `versatica/JsSIP`, che per la 3.10.10 ha `dist/jssip.min.js`
# (UMD di browserify). Lo script scarica i tre file in una cartella
# temporanea vuota con `curl` solo HTTPS, verifica lo SHA-256 del bundle
# **prima** di copiare (si ferma se diverso), controlla nell'intestazione del
# bundle `JsSIP v<versione>` e `License: MIT`, nel `package.json` nome,
# versione e licenza, e scrive `crates/yggdrasil-ui/assets/webphone/` con
# `VERSION` e `SHA256SUMS`. Non esegue nulla di quanto scaricato (nessun
# `npm`, nessuno script) e legge il `package.json` come dato. È l'unico punto
# in cui il prodotto tocca la rete per JsSIP, e solo sulla macchina di
# sviluppo.
#
# `EXTERNAL_HOSTS` non lo scrive lo script: lo aggiorna a mano chi aggiorna
# il bundle, con il motivo per cui ogni host non si carica (§14.2). Alla fine
# lo script elenca gli host del bundle che il file non ha ancora.

set -euo pipefail

if [[ $# -ne 2 ]]; then
    echo "uso: $0 <versione> <sha256 del bundle>" >&2
    exit 2
fi
version=$1
expected_sha=$2

if [[ ! $version =~ ^3\.[0-9]+\.[0-9]+$ ]]; then
    echo "versione non valida (serve una 3.x stabile): $version" >&2
    exit 2
fi
if [[ ! $expected_sha =~ ^[0-9a-f]{64}$ ]]; then
    echo "SHA-256 non valido: $expected_sha" >&2
    exit 2
fi

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
dest="$repo/crates/yggdrasil-ui/assets/webphone"
base="https://raw.githubusercontent.com/versatica/JsSIP/$version"
bundle_name="jssip-$version.min.js"

work=$(mktemp -d)
cleanup() { rm -rf -- "$work"; }
trap cleanup EXIT

fetch() {
    local remote=$1 local_name=$2
    echo "scarico $base/$remote"
    curl --fail --silent --show-error --location --proto '=https' --tlsv1.2 \
        --max-time 300 --output "$work/$local_name" "$base/$remote"
}
fetch dist/jssip.min.js "$bundle_name"
fetch LICENSE LICENSE-jssip
fetch package.json package.json

actual_sha=$(sha256sum "$work/$bundle_name" | cut -d' ' -f1)
if [[ $actual_sha != "$expected_sha" ]]; then
    echo "SHA-256 del bundle diverso: atteso $expected_sha, trovato $actual_sha" >&2
    exit 1
fi
echo "SHA-256 del bundle verificato"

for name in "$bundle_name" LICENSE-jssip package.json; do
    if [[ -L $work/$name || ! -f $work/$name ]]; then
        echo "non è un file regolare: $name" >&2
        exit 1
    fi
done

# Intestazione del bundle: versione e licenza.
header=$(head -c 512 "$work/$bundle_name")
if ! grep -qF -- "JsSIP v$version" <<<"$header"; then
    echo "intestazione del bundle senza «JsSIP v$version»" >&2
    exit 1
fi
if ! grep -qF -- "License: MIT" <<<"$header"; then
    echo "intestazione del bundle senza «License: MIT» (ripiego del Dubbio J1)" >&2
    exit 1
fi

# Lettura del package.json come dato: python3 isolato (-I), nessun codice
# scaricato.
read -r name license pkg_version < <(python3 -I -c '
import json, sys
with open(sys.argv[1], encoding="utf-8") as f:
    d = json.load(f)
print(d.get("name", ""), d.get("license", ""), d.get("version", ""))
' "$work/package.json")
if [[ $name != "jssip" ]]; then
    echo "nome del pacchetto inatteso: $name" >&2
    exit 1
fi
if [[ $license != "MIT" ]]; then
    echo "licenza non MIT: $license (ripiego del Dubbio J1)" >&2
    exit 1
fi
if [[ $pkg_version != "$version" ]]; then
    echo "versione nel package.json diversa: $pkg_version" >&2
    exit 1
fi

mkdir -p "$dest"
# Il bundle di una versione precedente che questa non ha più.
for old in "$dest"/jssip-*.min.js; do
    if [[ -e $old && $(basename "$old") != "$bundle_name" ]]; then
        rm -f -- "$old"
    fi
done
names=("$bundle_name" LICENSE-jssip package.json)
for n in "${names[@]}"; do
    install -m 0644 -- "$work/$n" "$dest/$n"
done
printf '%s\n' "$version" >"$dest/VERSION"
(cd "$dest" && sha256sum -- "${names[@]}") >"$dest/SHA256SUMS"

echo "vendorizzato jssip $version in $dest"
echo "ricordarsi: JSSIP_VERSION e JSSIP_SCRIPT in crates/yggdrasil-ui/src/webphone.rs"

# Host del bundle non ancora elencati in EXTERNAL_HOSTS.
known=""
if [[ -f $dest/EXTERNAL_HOSTS ]]; then
    known=$(grep -v '^#' "$dest/EXTERNAL_HOSTS" | cut -d' ' -f1 | sed '/^$/d' || true)
fi
missing=$(grep -aoE 'https?://[A-Za-z0-9.-]+' "$dest/$bundle_name" |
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
if grep -qaF 'import(' "$dest/$bundle_name"; then
    echo "il bundle contiene «import(»: da verificare" >&2
fi
