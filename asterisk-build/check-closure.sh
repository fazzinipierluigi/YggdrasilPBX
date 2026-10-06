#!/bin/sh
# Verifica di chiusura del tarball estratto in <radice>: ogni ELF (binario,
# moduli, librerie) deve risolvere TUTTE le proprie dipendenze dentro
# <radice>, usando il loader incluso. Fallisce con il nome del file.
#   check-closure.sh <radice>
# Usato dalla build (container-build.sh) e dallo smoke test, sul sistema di
# prova (container-smoke.sh). POSIX sh: gira anche con dash e busybox.
set -eu

if [ "$#" -ne 1 ] || [ ! -d "$1" ]; then
    echo "uso: check-closure.sh <radice del tarball estratto>" >&2
    exit 2
fi
# shellcheck disable=SC1007  # `CDPATH=` vuoto è voluto
root=$(CDPATH= cd -- "$1" && pwd -P)
loader="$root/lib/ld-linux-x86-64.so.2"
if [ ! -x "$loader" ]; then
    echo "loader incluso assente o non eseguibile: $loader" >&2
    exit 1
fi
if [ ! -f "$root/asterisk.bin" ]; then
    echo "binario assente: $root/asterisk.bin" >&2
    exit 1
fi

list=$(mktemp)
trap 'rm -f "$list"' EXIT
{
    echo "$root/asterisk.bin"
    find "$root/modules" -type f -name '*.so'
    # Il loader non si elenca: è l'interprete, non ha dipendenze
    # (`--list` su se stesso risponde "statically linked"). Non sono ELF:
    # i file `.chk` (le firme che NSS verifica in modalità FIPS) e, in
    # lib/gconv/, `gconv-modules` e i file di `gconv-modules.d/`.
    find "$root/lib" -type f ! -path "$loader" ! -name '*.chk' \
        ! -name 'gconv-modules' ! -path "$root/lib/gconv/gconv-modules.d/*"
} | sort > "$list"

checked=0
failed=0
while IFS= read -r elf; do
    checked=$((checked + 1))
    if ! resolved=$("$loader" --inhibit-cache --library-path "$root/lib" --list "$elf" 2>&1); then
        echo "chiusura: il loader incluso non elenca $elf:" >&2
        printf '%s\n' "$resolved" >&2
        failed=$((failed + 1))
        continue
    fi
    # Righe ammesse:
    #   nome => <radice>/...  (0x...)   risolta dentro il tarball
    #   linux-vdso.so.1 (0x...)         fornita dal kernel, nessun file
    #   /lib64/ld-linux-x86-64.so.2 (0x...)  senza `=>`: è il loader già in
    #       memoria, cioè quello incluso che sta eseguendo l'elenco (il nome
    #       stampato è quello con cui glibc lo identifica, non un file aperto)
    #   statically linked               libreria senza dipendenze
    bad=$(printf '%s\n' "$resolved" | awk -v root="$root/" '
        /not found/ { print; next }
        /statically linked/ { next }
        {
            path = ""
            for (i = 1; i <= NF; i++) if ($i == "=>") path = $(i + 1)
            if (path == "") {
                if ($1 !~ /\//) next
                if ($1 == "/lib64/ld-linux-x86-64.so.2") next
                path = $1
            }
            if (index(path, root) != 1) print
        }')
    if [ -n "$bad" ]; then
        echo "chiusura: $elf ha dipendenze non risolte dentro $root:" >&2
        printf '%s\n' "$bad" >&2
        failed=$((failed + 1))
    fi
done < "$list"

if [ "$failed" -ne 0 ]; then
    echo "chiusura: $failed file su $checked con dipendenze fuori dal tarball o mancanti" >&2
    exit 1
fi
if [ "$checked" -lt 3 ]; then
    echo "chiusura: solo $checked file controllati in $root, struttura inattesa" >&2
    exit 1
fi
echo "chiusura verificata: $checked file ELF, tutte le dipendenze dentro $root"
