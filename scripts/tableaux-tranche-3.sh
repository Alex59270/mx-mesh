#!/usr/bin/env bash
# Tableaux Markdown de la mesure d'insertion de la tranche 3 (D-119) à partir de insertion.txt.
# Usage : tableaux-tranche-3.sh [insertion.txt] (défaut : target/mesures/tranche-3/insertion.txt).
set -euo pipefail
cd "$(dirname "$0")/.."
file="${1:-target/mesures/tranche-3/insertion.txt}"
parse='match($0, /^(obs|state) forme [0-9] N=[0-9]+ (base|decode\+base|moteur) +médiane/) {
  split($0, w, " "); key = w[1] " " w[3] " " w[4]; variant = w[5]
  s = $0; sub(/ \|.*$/, "", s)
  med = s; sub(/^.*médiane +/, "", med); sub(/ us.*/, "", med)
  p99 = s; sub(/^.*p99 +/, "", p99); sub(/ us.*/, "", p99)
  m[key SUBSEP variant] = med; p[key SUBSEP variant] = p99
  if (!(key in seen)) { seen[key] = 1; order[++n] = key }
}'
echo "Temps par opération (us) et débit d'insertion (ops/s = 1 / temps), médiane et p99 sur les mesures regroupées de toutes les graines"
echo
echo "| classe | forme | N | base méd | moteur méd | écart méd | base p99 | moteur p99 | ops/s base (méd) | ops/s moteur (méd) | ops/s moteur (p99) |"
echo "|---|---|---|---|---|---|---|---|---|---|---|"
awk "$parse"'
END { for (i = 1; i <= n; i++) { k = order[i]; split(k, f, " ")
  bm = m[k SUBSEP "base"]; em = m[k SUBSEP "moteur"]; bp = p[k SUBSEP "base"]; ep = p[k SUBSEP "moteur"]
  sub(/N=/, "", f[3])
  printf "| %s | %s | %s | %.2f | %.2f | %+.2f (%+.0f %%) | %.2f | %.2f | %.0f | %.0f | %.0f |\n", f[1], f[2], f[3], bm, em, em - bm, (em - bm) / bm * 100, bp, ep, 1e6 / bm, 1e6 / em, 1e6 / ep } }' "$file"
echo
echo "Écart moteur / base, décomposé (médianes, us par opération)"
echo
echo "| classe | forme | N | base | + décodage de la trame | + moteur (reste) | moteur |"
echo "|---|---|---|---|---|---|---|"
awk "$parse"'
END { for (i = 1; i <= n; i++) { k = order[i]; split(k, f, " ")
  b = m[k SUBSEP "base"]; d = m[k SUBSEP "decode+base"]; e = m[k SUBSEP "moteur"]
  sub(/N=/, "", f[3])
  printf "| %s | %s | %s | %.2f | %+.2f | %+.2f | %.2f |\n", f[1], f[2], f[3], b, d - b, e - d, e } }' "$file"
