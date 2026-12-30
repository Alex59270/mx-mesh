#!/usr/bin/env sh
# Mutation complète en fin de tranche (CORE et MUTATION_EXTRA de xtask/src/rules.rs ; les crates de
# MUTATION_DIFF_ONLY n'y sont pas).
# Un crate à la fois ; un mutant survivant ou un dépassement de temps fait échouer le script à la fin.
# Usage : sh scripts/mutants-full.sh [--jobs N] [--output DOSSIER] [--dry-run]
#   --jobs N    : 4 par défaut.
#   --output D  : target/mutants-full-<date>/ par défaut. Relancer avec le même dossier, sur le même
#                 commit, reprend après une coupure : les crates finis sont sautés. Le mettre hors
#                 d'un worktree jetable. Avancement : D/suivi.txt.
#   --dry-run   : affiche les commandes sans les lancer.
set -eu
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
    PATH="$HOME/.cargo/bin:$PATH"
fi

jobs=4
dry_run=0
out="target/mutants-full-$(date +%Y%m%d-%H%M%S)"
while [ $# -gt 0 ]; do
    case "$1" in
    --jobs)
        [ $# -ge 2 ] || { echo "mutants-full : --jobs attend un entier" >&2; exit 2; }
        jobs="$2"
        shift 2
        ;;
    --output)
        [ $# -ge 2 ] || { echo "mutants-full : --output attend un dossier" >&2; exit 2; }
        out="$2"
        shift 2
        ;;
    --dry-run)
        dry_run=1
        shift
        ;;
    *)
        echo "mutants-full : argument inconnu : $1" >&2
        exit 2
        ;;
    esac
done
case "$jobs" in
'' | *[!0-9]* | 0)
    echo "mutants-full : --jobs attend un entier positif, reçu '$jobs'" >&2
    exit 2
    ;;
esac

packages=$(cargo run -q -p xtask -- mutated-packages)
if [ -z "$packages" ]; then
    echo "mutants-full : aucun crate à muter (xtask mutated-packages)" >&2
    exit 1
fi

if [ "$dry_run" = 1 ]; then
    for name in $packages; do
        echo "cargo mutants --jobs $jobs --output $out/$name --package $name"
    done
    exit 0
fi

commit=$(git rev-parse HEAD)
# Chaque crate recopie l'arbre : il doit rester propre et sur le même commit du début à la fin.
same_tree() { [ "$(git rev-parse HEAD)" = "$commit" ] && [ -z "$(git status --porcelain)" ]; }
if ! same_tree; then
    echo "mutants-full : arbre modifié, le résultat ne vaudrait pour aucun commit" >&2
    exit 1
fi
mkdir -p "$out"
if [ -f "$out/commit.txt" ] && [ "$(cat "$out/commit.txt")" != "$commit" ]; then
    echo "mutants-full : $out porte sur $(cat "$out/commit.txt"), pas sur $commit" >&2
    exit 1
fi
echo "$commit" >"$out/commit.txt"
if ! same_tree; then
    rm -f "$out/commit.txt"
    echo "mutants-full : --output $out est dans l'arbre et non ignoré, choisir un autre dossier" >&2
    exit 1
fi

# Recompiler est l'essentiel du coût d'un mutant, et les informations de débogage n'y servent pas.
export CARGO_PROFILE_DEV_DEBUG=none
for name in $packages; do
    [ -f "$out/$name.fini" ] && continue
    set --
    [ -d "$out/$name/mutants.out" ] && set -- --iterate
    echo "$name : début $(date '+%F %T')" >>"$out/suivi.txt"
    code=0
    cargo mutants --jobs "$jobs" "$@" --output "$out/$name" --package "$name" || code=$?
    echo "$name : code $code $(date '+%F %T')" >>"$out/suivi.txt"
    if ! same_tree; then
        rm -rf "${out:?}/$name/mutants.out"
        echo "mutants-full : arbre changé pendant $name, résultat de ce crate écarté" >&2
        exit 1
    fi
    # 0 : tout détecté ; 2 : survivant ; 3 : dépassement de temps. Tout autre code est une panne.
    case $code in
    0 | 2 | 3) echo "$code" >"$out/$name.fini" ;;
    *)
        echo "mutants-full : panne sur $name (code $code), relancer avec --output $out" >&2
        exit "$code"
        ;;
    esac
done

failed=0
for name in $packages; do
    for kind in missed timeout; do
        list="$out/$name/mutants.out/$kind.txt"
        if [ -s "$list" ]; then
            echo "== $name, $kind :"
            cat "$list"
            failed=1
        fi
    done
    [ "$(cat "$out/$name.fini")" = 0 ] || failed=1
done
echo "mutants-full : terminé sur $commit, résultats dans $out"
exit "$failed"
