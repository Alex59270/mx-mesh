#!/usr/bin/env bash
# Rejoue les mesures CRDT de la tranche 4 (#240, D-140) : taille d'un delta (payload_bytes) vs état
# publié sur 1 000 entités, puis courbe de croissance (état matérialisé, journal) sur 30 graines.
# Déterministe : mêmes graines, mêmes chiffres à chaque séance. Sortie : $1 (défaut :
# target/mesures/crdt) ; écrit mesures.txt, lisible par `xtask compare-sessions`.
# Variables : MX_SEEDS (30), MX_PART (delta | croissance | les deux).
# Plusieurs séances : MX_COMMANDE=scripts/mesures-crdt.sh MX_FICHIER=mesures.txt scripts/mesures-seances.sh
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-target/mesures/crdt}"
mkdir -p "$out"
cargo run --release -q -p mx-sim --example mesures_crdt | tee "$out/mesures.txt"
