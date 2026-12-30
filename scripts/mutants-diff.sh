#!/usr/bin/env sh
# Mutation sur le diff d'une PR, limitée aux crates mutés (CORE, MUTATION_EXTRA et MUTATION_DIFF_ONLY
# de xtask/src/rules.rs).
# Un mutant survivant fait échouer le script. Sans changement dans un crate muté, il ne teste rien
# et reste vert ; si du code Rust change, il l'annonce (avertissement GitHub, première part seulement).
# Usage : sh scripts/mutants-diff.sh [base] [k/n]   (base : origin/main par défaut ; k/n : la part k,
# comptée depuis 0, des mutants découpés en n ; tous par défaut)
set -eu
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
    PATH="$HOME/.cargo/bin:$PATH"
fi

base="${1:-origin/main}"
shard="${2:-}"
diff_file="$(mktemp)"
trap 'rm -f "$diff_file"' EXIT
git diff "$base"...HEAD >"$diff_file"

packages=$(cargo run -q -p xtask -- mutated-packages --diff)
if [ -z "$packages" ]; then
    echo "mutants-diff : aucun crate à muter (xtask mutated-packages --diff)" >&2
    exit 1
fi
set --
for name in $packages; do
    set -- "$@" --package "$name"
done

# cargo-mutants sort vert sans rien essayer : le dire, en comptant sur tout le diff, car une part
# peut être vide quand les autres ne le sont pas.
rust_files=$(git diff --name-only "$base"...HEAD -- '*.rs' | wc -l | tr -d ' ')
if [ "$rust_files" -gt 0 ]; then
    listed=$(cargo mutants --list --in-diff "$diff_file" "$@")
    if [ -z "$listed" ]; then
        message="aucun mutant essayé alors que $rust_files fichier(s) Rust changent : ce job vert ne dit rien des tests de ce diff (crates mutés : $(echo $packages))."
        case "$shard" in
            '' | 0/*) echo "::warning title=mutants::$message" ;;
            *) echo "mutants-diff : $message" ;;
        esac
    fi
fi

if [ -n "$shard" ]; then
    set -- "$@" --shard "$shard" --sharding round-robin
fi

# Recompiler est l'essentiel du coût d'un mutant, et les informations de débogage n'y servent pas.
export CARGO_PROFILE_DEV_DEBUG=none
cargo mutants --in-diff "$diff_file" "$@"
