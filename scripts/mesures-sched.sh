#!/usr/bin/env bash
# Rejoue les mesures 35 et 36 à la couture du port Scheduler : délai Flash sous
# saturation Routine (octets avant la Flash, convertis à 1 kbit/s) et octets économisés
# par la coalescence des obs. Sortie : $1 (défaut : target/mesures/sched/resultats.txt).
# 30 graines : MX_SEEDS=30 (défaut). Ne rien lancer d'autre en parallèle n'est pas requis
# (mesure en octets, déterministe par graine).
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-target/mesures/sched/resultats.txt}"
mkdir -p "$(dirname "$out")"
cargo run --release -q -p mx-sim --example mesures_sched | tee "$out"
grep -q '^fin : ' "$out" || { echo "mesures-sched : l'exemple n'est pas allé au bout" >&2; exit 1; }
