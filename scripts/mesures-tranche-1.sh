#!/usr/bin/env bash
# Rejoue les mesures de la tranche 1 (D-033, D-037, D-075) : tailles puis temps.
# Ne rien lancer d'autre en parallèle. Sortie : $1 (défaut : target/mesures/tranche-1).
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-target/mesures/tranche-1}"
mkdir -p "$out"
cargo run --release -p mx-crypto --example surcout | tee "$out/tailles.txt"
cargo bench -p mx-crypto --bench surcout | tee "$out/temps.txt"
