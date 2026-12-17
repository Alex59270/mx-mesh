#!/usr/bin/env sh
# Mutation sur le diff d'une PR, limitée aux crates mutés (CORE et MUTATION_EXTRA de xtask/src/rules.rs).
# Un mutant survivant fait échouer le script. Sans changement dans un crate muté, il ne teste rien.
# Usage : sh scripts/mutants-diff.sh [base]   (base : origin/main par défaut)
set -eu
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
    PATH="$HOME/.cargo/bin:$PATH"
fi

base="${1:-origin/main}"
diff_file="$(mktemp)"
trap 'rm -f "$diff_file"' EXIT
git diff "$base"...HEAD >"$diff_file"

packages=$(cargo run -q -p xtask -- mutated-packages)
if [ -z "$packages" ]; then
    echo "mutants-diff : aucun crate à muter (xtask mutated-packages)" >&2
    exit 1
fi
set --
for name in $packages; do
    set -- "$@" --package "$name"
done

cargo mutants --in-diff "$diff_file" "$@"
