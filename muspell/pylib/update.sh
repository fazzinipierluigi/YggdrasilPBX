#!/usr/bin/env bash
# Libreria Python congelata in `muspell` (Fase 5, pezzo 5, §13.1 della spec, P2).
#
#   muspell/pylib/update.sh <percorso di rustpython-pylib-0.6.0/Lib>
#       copia i sorgenti dell'elenco qui sotto e `PSF-LICENSE`, poi rigenera
#       `MANIFEST`;
#   muspell/pylib/update.sh --manifest
#       rigenera solo `MANIFEST` (dopo una modifica di `_muspell_prelude.py`).
#
# Non scarica nulla: la cartella `Lib` viene dal registro di cargo, per
# esempio `~/.cargo/registry/src/index.crates.io-*/rustpython-pylib-0.6.0/Lib`
# (prima `cargo fetch` della versione voluta). `MANIFEST` ha una riga
# `sha256  percorso` per file, ordinata per percorso (LC_ALL=C); il test
# `pylib_files_are_the_documented_ones` di `muspell/tests/it/python.rs` la
# confronta con l'elenco e con i file.
#
# Per aggiornare RustPython (P1 del piano 2026-12-19-phase5-python):
#   1. cambiare `=0.6.0` di `rustpython-vm` e `rustpython-stdlib` in
#      `muspell/Cargo.toml` e fare `cargo fetch`;
#   2. allineare il `Cargo.lock` del workspace a quello pubblicato nel crate
#      `rustpython` della stessa versione (`~/.cargo/registry/src/*/
#      rustpython-<versione>/Cargo.lock`): `cargo update -p <crate>@<attuale>
#      --precise <pubblicata>` crate per crate, in particolare i cinque
#      `rustpython-ruff_*` e i `malachite-*`; una risoluzione fresca della
#      0.6.0 non compila;
#   3. `cargo tree -p muspell -d`: nessun doppione di `malachite-*` né di
#      `rustpython-*`; aggiornare `rustpython_lock_is_pinned`;
#   4. rilanciare questo script sulla `Lib` della versione nuova.
set -euo pipefail
export LC_ALL=C

here=$(cd "$(dirname "$0")" && pwd)

# Sorgenti congelati (chiusura transitiva dei 14 moduli ammessi agli script).
files=(
    abc.py
    base64.py
    collections/__init__.py
    _collections_abc.py
    datetime.py
    _pydatetime.py
    enum.py
    functools.py
    hashlib.py
    json/__init__.py
    json/decoder.py
    json/encoder.py
    json/scanner.py
    keyword.py
    linecache.py
    operator.py
    re/__init__.py
    re/_casefix.py
    re/_compiler.py
    re/_constants.py
    re/_parser.py
    reprlib.py
    string/__init__.py
    string/templatelib.py
    struct.py
    types.py
)

usage() {
    echo "uso: $0 <percorso di rustpython-pylib-0.6.0/Lib> | --manifest" >&2
    exit 2
}

manifest() {
    (
        cd "$here"
        find . -name '*.py' -type f | sed 's|^\./||' | sort | while IFS= read -r f; do
            printf '%s  %s\n' "$(sha256sum "$f" | cut -d' ' -f1)" "$f"
        done
    ) >"$here/MANIFEST.tmp"
    mv "$here/MANIFEST.tmp" "$here/MANIFEST"
}

[ "$#" -eq 1 ] || usage
if [ "$1" = "--manifest" ]; then
    manifest
    exit 0
fi

lib=$1
[ -d "$lib" ] || usage
[ -f "$lib/PSF-LICENSE" ] || {
    echo "manca $lib/PSF-LICENSE: non è la Lib di rustpython-pylib" >&2
    exit 1
}

# Via i sorgenti copiati prima (il prelude resta: è di muspell).
find "$here" -name '*.py' -type f ! -name '_muspell_prelude.py' -delete
find "$here" -mindepth 1 -type d -empty -delete
for f in "${files[@]}"; do
    install -D -m 0644 "$lib/$f" "$here/$f"
done
install -m 0644 "$lib/PSF-LICENSE" "$here/PSF-LICENSE"
find "$here" -name __pycache__ -type d -prune -exec rm -r {} +
manifest
