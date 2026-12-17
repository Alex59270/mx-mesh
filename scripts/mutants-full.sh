#!/usr/bin/env sh
# Mutation complète des crates mutés (CORE et MUTATION_EXTRA de xtask/src/rules.rs), en fin de tranche.
# Un mutant survivant fait échouer le script. Sorties dans target/mutants-full-<date>/.
# Usage : sh scripts/mutants-full.sh [--jobs N] [--dry-run]   (N : 4 par défaut)
#   --dry-run : affiche la commande sans la lancer.
set -eu
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
    PATH="$HOME/.cargo/bin:$PATH"
fi

jobs=4
dry_run=0
while [ $# -gt 0 ]; do
    case "$1" in
    --jobs)
        [ $# -ge 2 ] || { echo "mutants-full : --jobs attend un entier" >&2; exit 2; }
        jobs="$2"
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
set --
for name in $packages; do
    set -- "$@" --package "$name"
done

out="target/mutants-full-$(date +%Y%m%d-%H%M%S)"
if [ "$dry_run" = 1 ]; then
    echo "cargo mutants --jobs $jobs --output $out $*"
    exit 0
fi
mkdir -p "$out"
cargo mutants --jobs "$jobs" --output "$out" "$@"
