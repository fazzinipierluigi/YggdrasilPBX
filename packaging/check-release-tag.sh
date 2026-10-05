#!/usr/bin/env bash
# Controlla che un tag di release sia ammesso per il commit HEAD del
# repository git in cui viene eseguito (la directory corrente).
#   packaging/check-release-tag.sh <tag>
# Tag stabile MAJOR.MINOR.PATCH: HEAD deve stare nel ramo stabile.
# Tag canary MAJOR.MINOR.PATCH-canary.N: HEAD deve stare nel ramo canary.
# In entrambi i casi MAJOR.MINOR.PATCH è la versione del crate yggdrasil-server.
# Variabili facoltative: RELEASE_STABLE_BRANCH (default origin/master),
# RELEASE_CANARY_BRANCH (default origin/develop).
# Uscita: 0 tag ammesso, 1 tag rifiutato (con il motivo), 2 uso errato.
# Il tag è solo un dato: viene confrontato, mai valutato dalla shell.
set -euo pipefail

if [ $# -ne 1 ]; then
    echo "uso: check-release-tag.sh <tag>" >&2
    exit 2
fi
tag="$1"

die() {
    echo "errore: $*" >&2
    exit 1
}

stable_branch="${RELEASE_STABLE_BRANCH:-origin/master}"
canary_branch="${RELEASE_CANARY_BRANCH:-origin/develop}"

# 1. Forma del tag.
if [[ "$tag" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    kind="stabile"
    branch="$stable_branch"
elif [[ "$tag" =~ ^[0-9]+\.[0-9]+\.[0-9]+-canary\.[0-9]+$ ]]; then
    kind="canary"
    branch="$canary_branch"
else
    die "tag non valido (${tag@Q}): ammessi MAJOR.MINOR.PATCH (stabile) e MAJOR.MINOR.PATCH-canary.N (canary)"
fi

root=$(git rev-parse --show-toplevel 2>/dev/null) ||
    die "la directory corrente non è in un repository git"

# 2. Versione del crate. Stessa estrazione di build-release.sh: solo la
# sezione [package].
manifest="$root/crates/yggdrasil-server/Cargo.toml"
[ -f "$manifest" ] || die "manca $manifest"
crate_version=$(sed -n '/^\[package\]/,/^\[/{s/^version = "\(.*\)"$/\1/p}' "$manifest" | head -n1)
[ -n "$crate_version" ] || die "versione di yggdrasil-server non trovata in $manifest"
tag_version="${tag%%-*}"
if [ "$tag_version" != "$crate_version" ]; then
    die "la versione del tag ($tag_version) è diversa da quella del crate yggdrasil-server ($crate_version)"
fi

# 3. Il commit deve essere raggiungibile dal ramo previsto per il tipo di tag.
branch_commit=$(git -C "$root" rev-parse --verify --quiet --end-of-options "${branch}^{commit}") ||
    die "il ramo ${branch@Q} non esiste: un tag $kind richiede un commit di quel ramo"
if ! git -C "$root" merge-base --is-ancestor HEAD "$branch_commit"; then
    die "il commit $(git -C "$root" rev-parse --short HEAD) non è raggiungibile dal ramo ${branch@Q}: un tag $kind è ammesso solo su un commit di quel ramo"
fi

echo "tag $tag ammesso ($kind, ramo $branch)"
