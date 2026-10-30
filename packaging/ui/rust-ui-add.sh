#!/usr/bin/env bash
# Installa i componenti rust-ui dal registro Leptos funzionante
# (https://leptos.rust-ui.com/registry) in crates/yggdrasil-ui, come farebbe
# `ui add`: ui-cli 0.3.16 punta a https://www.rust-ui.com/registry, che per i
# componenti Leptos risponde 404, e quindi non si usa.
#
#   packaging/ui/rust-ui-add.sh [--force] <nome>...       installa (con le dipendenze)
#   packaging/ui/rust-ui-add.sh --check [--offline]       verifica registro, lock e file
#   packaging/ui/rust-ui-add.sh --declare <nome> <nota>   dichiara una modifica locale
#
# Per ogni nome: risolve le dipendenze `(ui)`, `(hooks)` e le utilità di
# registry/tree.md, scarica styles/default/<nome>.md, estrae il primo blocco
# ```rust (come extract_rust_code_from_markdown di ui-cli), lo scrive in
# src/components/ui/, src/components/hooks/ o src/utils/ (dal campo `path:`
# del front matter), aggiunge `pub mod` ai mod.rs e aggiorna
# crates/yggdrasil-ui/rust-ui.lock. Le dipendenze cargo e gli script JS che il
# registro dichiara si stampano come promemoria: vanno nei Cargo.toml a mano.
#
# Un file con un commento `// yggdrasil:` (modifica locale dichiarata nel
# lock) non si sovrascrive, salvo --force. --declare ricalcola lo sha256 del
# file installato dopo una modifica a mano e ne registra la nota.
#
# --check riscarica il registro e confronta registro, lock e file; esce con 1
# se qualcosa diverge senza essere dichiarato. Con --offline confronta solo
# lock e file (usato dai test della UI, senza rete).
#
# Eccezione: `pagination` nel registro Leptos è un file di costanti
# (constants/pagination.rs) e non il componente. Il componente si prende dal
# commit di GitHub rust-ui/ui che contiene ancora il sito Leptos, con i
# percorsi `crate::` riscritti come fa ui-cli; è dichiarato nel lock.
set -euo pipefail
export LC_ALL=C

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
crate="$repo/crates/yggdrasil-ui"
lock="$crate/rust-ui.lock"
base="https://leptos.rust-ui.com/registry"
# Ultimo commit di rust-ui/ui prima della rimozione del sito Leptos.
pagination_url="https://raw.githubusercontent.com/rust-ui/ui/34c3013238f4819ab462830078d9271f59b31bb6/app_crates/registry/src/ui/pagination.rs"
marker="// yggdrasil:"

die() {
    echo "rust-ui-add.sh: $*" >&2
    exit 1
}

usage() {
    sed -n '2,/^set -euo/{/^set -euo/d;s/^# \{0,1\}//;p}' "$0"
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

sha() { sha256sum "$1" | cut -d' ' -f1; }

fetch() { curl -fsSL "$1" -o "$2" || die "download fallito: $1"; }

# Primo blocco ```rust del .md, senza le righe di apertura e chiusura.
extract_rust() {
    awk '
        !inside && /^```rust[[:space:]]*$/ { inside = 1; next }
        inside && /^```[[:space:]]*$/ { exit }
        inside { print }
    ' "$1"
}

# Valore di un campo del front matter, senza virgolette.
front_field() {
    awk -v key="$2" '
        NR == 1 && $0 == "---" { fm = 1; next }
        fm && $0 == "---" { exit }
        fm && index($0, key ": ") == 1 { v = substr($0, length(key) + 3); gsub(/"/, "", v); print v; exit }
    ' "$1"
}

# Dipendenze dirette di un elemento nel tree.md (righe `  ** ...`).
tree_deps() {
    awk -v n="$1" '
        /^\* / { f = ($2 == n); next }
        f && /^  \*\* / { sub(/^  \*\* /, ""); print }
    ' "$work/tree.md"
}

# Percorso (relativo al crate) in cui va un elemento del registro.
dest_of() {
    case "$1" in
    ui/*) echo "src/components/$1" ;;
    hooks/*) echo "src/components/$1" ;;
    utils/*) echo "src/$1" ;;
    *) die "tipo di componente non gestito: $1" ;;
    esac
}

# Scrive un'intestazione di lock (se manca) e sostituisce la riga di un file.
lock_set() {
    local path=$1 url=$2 sum=$3 regsum=$4 note=$5 tmp="$work/lock.new"
    [ -f "$lock" ] || printf '%s\n' \
        '# Componenti rust-ui installati da packaging/ui/rust-ui-add.sh.' \
        '# path	registry_url	sha256	registry_sha256	nota' \
        '# sha256: file installato; registry_sha256: file nel registro; nota: motivo della' \
        '# modifica locale (vuota se il file è quello del registro).' >"$lock"
    {
        grep '^#' "$lock" || true
        {
            grep -v '^#' "$lock" | awk -F'\t' -v p="$path" '$1 != p' || true
            printf '%s\t%s\t%s\t%s\t%s\n' "$path" "$url" "$sum" "$regsum" "$note"
        } | sort
    } >"$tmp"
    mv "$tmp" "$lock"
}

# Aggiunge `pub mod <nome>;` al mod.rs della cartella, tenendolo in ordine.
add_mod() {
    local dir=$1 name=$2 mod
    mod="$crate/$dir/mod.rs"
    mkdir -p "$crate/$dir"
    touch "$mod"
    { cat "$mod"; echo "pub mod $name;"; } | grep -v '^$' | sort -u >"$work/mod.new"
    mv "$work/mod.new" "$mod"
}

declare -A seen=()
order=()
reminders=()

# Risolve ricorsivamente le dipendenze di registro; le registra in `order`
# prima dell'elemento che le richiede.
resolve() {
    local name=$1 dep
    [ -z "${seen[$name]:-}" ] || return 0
    seen[$name]=1
    while IFS= read -r dep; do
        [ -n "$dep" ] || continue
        case "$dep" in
        cargo:*) reminders+=("cargo: ${dep#cargo: } (per $name)") ;;
        js:*) reminders+=("js: ${dep#js: } (per $name)") ;;
        *) resolve "${dep%% *}" ;;
        esac
    done < <(tree_deps "$name")
    order+=("$name")
}

# Sorgente di un elemento: scrive in $work/<nome>.rs il codice del registro
# (esattamente come sta nel registro) e imposta src_url, src_path.
get_source() {
    local name=$1
    if [ "$name" = pagination ]; then
        src_url=$pagination_url
        src_path=ui/pagination.rs
        fetch "$src_url" "$work/$name.upstream"
        cp "$work/$name.upstream" "$work/$name.rs"
        return
    fi
    src_url="$base/styles/default/$name.md"
    fetch "$src_url" "$work/$name.md"
    src_path=$(front_field "$work/$name.md" path)
    [ -n "$src_path" ] || die "$name: campo path mancante nel front matter"
    extract_rust "$work/$name.md" >"$work/$name.rs"
    [ -s "$work/$name.rs" ] || die "$name: nessun blocco rust nel .md"
}

# Adatta il file di `pagination` del repository GitHub: percorsi come ui-cli,
# più il commento che dichiara l'origine. Il sorgente del registro resta in
# $name.upstream (da lì il registry_sha256).
adapt_pagination() {
    {
        echo "$marker il registro Leptos serve per \`pagination\` un file di costanti; componente da GitHub rust-ui/ui, percorsi crate:: riscritti."
        sed -e 's/crate::hooks::/crate::components::hooks::/' -e 's/crate::ui::/crate::components::ui::/' "$work/pagination.rs"
    } >"$work/pagination.out"
    mv "$work/pagination.out" "$work/pagination.rs"
}

install_one() {
    local name=$1 dest rel dir mod note="" regsum
    get_source "$name"
    rel=$(dest_of "$src_path")
    dest="$crate/$rel"
    if [ -f "$dest" ] && grep -q "$marker" "$dest" && [ "$force" -eq 0 ] && [ "$name" != pagination ]; then
        echo "saltato: $rel ha una modifica locale dichiarata ($marker); usare --force per sovrascriverlo" >&2
        return 0
    fi
    if [ "$name" = pagination ]; then
        regsum=$(sha "$work/pagination.upstream")
        adapt_pagination
        note="componente da GitHub rust-ui/ui@34c3013 perché il registro Leptos serve costanti con questo nome; percorsi crate:: riscritti come fa ui-cli"
    else
        regsum=$(sha "$work/$name.rs")
    fi
    mkdir -p "$(dirname "$dest")"
    cp "$work/$name.rs" "$dest"
    dir=$(dirname "$rel")
    mod=$(basename "$rel" .rs)
    add_mod "$dir" "$mod"
    lock_set "$rel" "$src_url" "$(sha "$dest")" "$regsum" "$note"
    echo "installato: $rel"
}

check() {
    local errors=0 path url sum regsum note file cache
    [ -f "$lock" ] || die "lock mancante: $lock"
    if [ "$offline" -eq 0 ]; then
        fetch "$base/tree.md" "$work/tree.md" # raggiungibilità del registro
    fi
    while IFS=$'\t' read -r path url sum regsum note; do
        file="$crate/$path"
        if [ ! -f "$file" ]; then
            echo "manca il file: $path" >&2
            errors=$((errors + 1))
            continue
        fi
        if [ "$(sha "$file")" != "$sum" ]; then
            echo "$path non coincide con il lock (modificato senza --declare?)" >&2
            errors=$((errors + 1))
        fi
        if [ "$sum" != "$regsum" ]; then
            if [ -z "$note" ] || ! grep -q "$marker" "$file"; then
                echo "$path diverge dal registro senza nota nel lock e commento $marker" >&2
                errors=$((errors + 1))
            fi
        fi
        if [ "$offline" -eq 0 ]; then
            cache="$work/check.$(basename "$path")"
            fetch "$url" "$cache.dl"
            case "$url" in
            *.md) extract_rust "$cache.dl" >"$cache" ;;
            *) cp "$cache.dl" "$cache" ;;
            esac
            if [ "$(sha "$cache")" != "$regsum" ]; then
                echo "$path: il registro è cambiato rispetto al lock ($url)" >&2
                errors=$((errors + 1))
            fi
        fi
    done < <(grep -v '^#' "$lock" || true)
    if [ "$errors" -ne 0 ]; then
        echo "rust-ui-add.sh --check: $errors divergenze" >&2
        exit 1
    fi
    echo "rust-ui-add.sh --check: ok"
}

declare_local() {
    local name=$1 note=$2 row path url regsum
    row=$(awk -F'\t' -v n="/$name.rs" '!/^#/ && substr($1, length($1) - length(n) + 1) == n' "$lock" 2>/dev/null || true)
    [ -n "$row" ] || die "$name non è nel lock"
    IFS=$'\t' read -r path url _ regsum _ <<<"$row"
    [ -n "$note" ] || die "la nota è obbligatoria"
    grep -q "$marker" "$crate/$path" || die "$path non contiene il commento $marker"
    lock_set "$path" "$url" "$(sha "$crate/$path")" "$regsum" "$note"
    echo "dichiarato: $path"
}

mode=install
force=0
offline=0
names=()
while [ $# -gt 0 ]; do
    case "$1" in
    -h | --help) usage; exit 0 ;;
    --check) mode=check ;;
    --offline) offline=1 ;;
    --force) force=1 ;;
    --declare) mode=declare ;;
    -*) die "opzione sconosciuta: $1 (vedi --help)" ;;
    *) names+=("$1") ;;
    esac
    shift
done

command -v curl >/dev/null || die "curl non trovato"
command -v sha256sum >/dev/null || die "sha256sum non trovato"

case "$mode" in
check)
    [ ${#names[@]} -eq 0 ] || die "--check non prende nomi"
    check
    ;;
declare)
    [ ${#names[@]} -eq 2 ] || die "uso: --declare <nome> <nota>"
    declare_local "${names[0]}" "${names[1]}"
    ;;
install)
    [ "$offline" -eq 0 ] || die "--offline vale solo con --check"
    [ ${#names[@]} -gt 0 ] || { usage; exit 1; }
    fetch "$base/tree.md" "$work/tree.md"
    for n in "${names[@]}"; do resolve "$n"; done
    for n in "${order[@]}"; do install_one "$n"; done
    if [ ${#reminders[@]} -gt 0 ]; then
        echo "dipendenze dichiarate dal registro (da verificare nei Cargo.toml):"
        printf '  %s\n' "${reminders[@]}" | sort -u
    fi
    ;;
esac
