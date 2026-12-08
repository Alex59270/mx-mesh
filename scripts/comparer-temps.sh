#!/usr/bin/env bash
# Tableaux Markdown des temps de la tranche 2, comparés à ceux de la tranche 1 (D-096).
# Usage : comparer-temps.sh [dossier] (défaut : target/mesures/tranche-2).
set -euo pipefail
cd "$(dirname "$0")/.."
dir="${1:-target/mesures/tranche-2}"
parse='match($0, /^.* : .*médiane +[0-9.]+ us +p99 +[0-9.]+ us/) {
  s = $0; sub(/ \|.*$/, "", s)
  label = s; sub(/ +médiane.*/, "", label)
  med = s; sub(/^.*médiane +/, "", med); sub(/ us.*/, "", med)
  p99 = s; sub(/^.*p99 +/, "", p99); sub(/ us.*/, "", p99)
  print label "	" med "	" p99
}'
awk "$parse" "$dir/temps-tranche-1.txt" | sort -t$'\t' -k1,1 >"$dir/.t1.tsv"
awk "$parse" "$dir/temps.txt" | sort -t$'\t' -k1,1 >"$dir/.t2.tsv"
echo "Opérations de la tranche 1, rejouées : médiane et p99 en us (tranche 1 -> tranche 2, rapport tranche 2 / tranche 1)"
echo
echo "| opération | médiane T1 | médiane T2 | rapport | p99 T1 | p99 T2 | rapport |"
echo "|---|---|---|---|---|---|---|"
join -t$'\t' "$dir/.t1.tsv" "$dir/.t2.tsv" | awk -F'\t' '{
  printf "| %s | %.2f | %.2f | %.2f | %.2f | %.2f | %.2f |\n", $1, $2, $4, $4/$2, $3, $5, $5/$3 }'
echo
echo "Lignes de la tranche 2 sans équivalent dans la tranche 1 (state2) : médiane et p99 en us"
echo
echo "| opération | médiane | p99 |"
echo "|---|---|---|"
join -t$'\t' -v 2 "$dir/.t1.tsv" "$dir/.t2.tsv" | grep -vi compress | awk -F'\t' '{ printf "| %s | %.2f | %.2f |\n", $1, $2, $3 }'
echo
echo "Formes compressées (tranche 2 seule) : médiane et p99 en us"
echo
echo "| opération | médiane | p99 |"
echo "|---|---|---|"
grep -i compress "$dir/.t2.tsv" | awk -F'\t' '{ printf "| %s | %.2f | %.2f |\n", $1, $2, $3 }'
rm -f "$dir/.t1.tsv" "$dir/.t2.tsv"
