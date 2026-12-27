#!/usr/bin/env bash
# Grille du budget de recalcul en classe 0 sur Renode (#409) : une séance complète, puis le
# résumé `resume.txt` que lit `xtask compare-sessions`.
# Usage : mesures-mcu-grille.sh <dossier_séance>
# Deux séances archivées et comparées :
#   MX_COMMANDE=scripts/mesures-mcu-grille.sh MX_FICHIER=resume.txt bash scripts/mesures-seances.sh
# Variables : MX_CASES, MX_BUDGETS, MX_SEED (listes ; défauts ci-dessous), MX_PREFIXE (commande
# placée devant chaque lot d'un cas et d'une graine, ex. "nice -n 19"), et celles de
# mesures-mcu.sh. Un dossier de lot déjà terminé est gardé tel quel, ce qui permet de reprendre.
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:?usage : mesures-mcu-grille.sh <dossier_séance>}"
cases="${MX_CASES:-8x20 12x20 16x14 20x12 24x10 32x7}"
budgets="${MX_BUDGETS:-1 2 4 8}"
seeds="${MX_SEED:-1 2 3}"

for seed in $seeds; do
    for case_spec in $cases; do
        lot="$out/$case_spec-g$seed"
        if grep -q '^fin : ' "$lot/resultats.txt" 2>/dev/null; then
            continue
        fi
        # shellcheck disable=SC2086
        MX_CASES="$case_spec" MX_SEED="$seed" MX_BUDGETS="$budgets" \
            ${MX_PREFIXE:-} sh scripts/mesures-mcu.sh "$lot"
    done
done

bash scripts/tableaux-mcu-409.sh --resume "$out" > "$out/resume.txt"
