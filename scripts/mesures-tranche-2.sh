#!/usr/bin/env bash
# Rejoue la mesure de fin de tranche 2 (D-080, D-096) : tailles, temps de la tranche 2, puis temps
# de la tranche 1 (commit de BASE) relevés dans la même session, sur la même machine.
# Ne rien lancer d'autre en parallèle. Sortie : $1 (défaut : target/mesures/tranche-2).
# Écrit tailles.txt, temps.txt et temps-tranche-1.txt.
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-target/mesures/tranche-2}"
base="${BASE:-264e3f51cb0bb540783f851d779864d6d2a7e866}"
mkdir -p "$out"
cargo run --release -p mx-crypto --example surcout | tee "$out/tailles.txt"
cargo bench -p mx-crypto --bench surcout | tee "$out/temps.txt"
tree="target/base-tranche-1"
rm -rf "$tree"
git worktree prune
git worktree add --detach "$tree" "$base"
trap 'git worktree remove --force "$tree"' EXIT
(cd "$tree" && CARGO_TARGET_DIR="$PWD/../base-tranche-1-target" cargo bench -p mx-crypto --bench surcout) | tee "$out/temps-tranche-1.txt"
