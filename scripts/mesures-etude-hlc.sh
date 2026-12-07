#!/usr/bin/env bash
# Rejoue l'étude HLC des faux rejets (L-4, D-090). Déterministe : graines 0..1000 fixées dans
# crates/mx-core/examples/etude_hlc/main.rs. Sortie : $1 (défaut : target/mesures/etude-hlc).
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-target/mesures/etude-hlc}"
mkdir -p "$out"
cargo run --release -q -p mx-core --example etude_hlc | tee "$out/etude.txt"
