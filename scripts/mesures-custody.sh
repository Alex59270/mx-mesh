#!/usr/bin/env bash
# Rejoue la mesure 38 : octets d'accusé de garde par opération sécurisée, k = 2.
# Sortie : $1 (défaut : target/mesures/custody/resultats.txt).
# 30 graines : MX_SEEDS=30 (défaut). Mesure en octets, déterministe par graine.
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-target/mesures/custody/resultats.txt}"
mkdir -p "$(dirname "$out")"
cargo run --release -q -p mx-sim --example mesures_custody | tee "$out"
grep -q '^fin : ' "$out" || { echo "mesures-custody : l'exemple n'est pas allé au bout" >&2; exit 1; }
