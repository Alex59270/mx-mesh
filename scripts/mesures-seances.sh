#!/usr/bin/env bash
# Lance au moins 2 séances d'une même mesure, archive les sorties de chacune et produit le
# tableau comparatif entre séances (médiane et p99 par séance, écart entre séances).
# Usage : mesures-seances.sh [dossier] (défaut : target/mesures/seances-<AAAAMMJJ-HHMMSS>).
# Les sorties de la séance N sont sous <dossier>/seance-N/, le tableau est <dossier>/comparatif.md.
# Variables : MX_SEANCES (2, minimum 2), MX_COMMANDE (scripts/mesures-tranche-3.sh : reçoit le
# dossier de la séance en $1), MX_FICHIER (insertion.txt : sortie comparée, dans ce dossier).
# Mode à blanc : MX_COMMANDE=<script factice> ; rien d'autre ne lance de banc.
# La règle de jugement du tableau est dans .claude/agents/mesures.md.
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-target/mesures/seances-$(date +%Y%m%d-%H%M%S)}"
seances="${MX_SEANCES:-2}"
commande="${MX_COMMANDE:-scripts/mesures-tranche-3.sh}"
fichier="${MX_FICHIER:-insertion.txt}"

if [ "$seances" -lt 2 ] 2>/dev/null; then
    echo "mesures-seances : MX_SEANCES doit valoir au moins 2 (reçu : $seances)" >&2
    exit 2
fi
if [ -e "$out" ] && [ -n "$(ls -A "$out" 2>/dev/null)" ]; then
    echo "mesures-seances : $out existe et n'est pas vide, rien n'est écrasé" >&2
    exit 2
fi

fichiers=()
for n in $(seq 1 "$seances"); do
    dossier="$out/seance-$n"
    mkdir -p "$dossier"
    echo "== séance $n/$seances -> $dossier" >&2
    "$commande" "$dossier"
    fichiers+=("$dossier/$fichier")
done

cargo run -q -p xtask -- compare-sessions "${fichiers[@]}" | tee "$out/comparatif.md"
echo "Archive : $out" >&2
