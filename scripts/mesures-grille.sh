#!/usr/bin/env bash
# Rejoue la grille du chiffre clé n° 2 sur Reconciler pur (D-056, D-181, D-188, #394) :
# Range contre NaiveHeads et NaiveIds, 10k / 100k / 1M x 0,1 / 1 / 10 %, profils d'écarts
# récents, éparpillés et un seul pair (uncote), budgets de trame 200 o et 1 200 o, puis l'effet de la forme du DAG.
# Sortie : $1 (défaut : target/mesures/grille) ; écrit resultats.txt (une ligne par mesure,
# lisible par `xtask compare-sessions`), journal.txt (progression, stderr) et tableaux.md.
# Déterministe en octets et en RTT pour une graine ; seuls les temps varient d'une séance à l'autre.
# Plusieurs séances : MX_COMMANDE=scripts/mesures-grille.sh MX_FICHIER=resultats.txt \
#   scripts/mesures-seances.sh
# Variables : MX_RAPIDE=1 (essai à blanc : 10k, 1 % seulement, 2 graines), MX_SEEDS_10K (11),
# MX_SEEDS_100K (7), MX_SEEDS_1M (3), MX_SEEDS_FORMES (5), MX_BUDGETS_1M (200,1200),
# MX_OP_BYTES (160 : octets modélisés par opération transférée), MX_CAP_SECS (900 par session).
set -euo pipefail
export MX_OP_BYTES="${MX_OP_BYTES:-160}"
cd "$(dirname "$0")/.."
out="${1:-target/mesures/grille}"
mkdir -p "$out"
: > "$out/resultats.txt"
: > "$out/journal.txt"
cargo bench -q -p mx-sync --bench grille --no-run

part() { # taille graines budgets écarts formes profils
    echo "== $*" | tee -a "$out/journal.txt" >&2
    MX_SIZES="$1" MX_SEEDS="$2" MX_BUDGETS="$3" MX_PCTS="$4" MX_SHAPES="$5" \
        MX_PROFILES="${6:-recents,eparpilles,uncote}" cargo bench -q -p mx-sync --bench grille \
        2>> "$out/journal.txt" | tee -a "$out/resultats.txt" > /dev/null
}

if [ "${MX_RAPIDE:-0}" = 1 ]; then
    part 10000 2 200,1200 10 moyenne
else
    part 10000 "${MX_SEEDS_10K:-11}" 200,1200 1,10,100 moyenne
    part 100000 "${MX_SEEDS_100K:-7}" 200,1200 1,10,100 moyenne
    part 1000000 "${MX_SEEDS_1M:-3}" "${MX_BUDGETS_1M:-200,1200}" 1,10,100 moyenne
    part 100000 "${MX_SEEDS_FORMES:-5}" 200,1200 10,100 courte,longue,obs,etat recents,eparpilles
    part 10000 "${MX_SEEDS_10K:-11}" 200,1200 200 moyenne uncote
    part 100000 "${MX_SEEDS_100K:-7}" 200,1200 200 moyenne uncote
fi
parts=$(grep -c '^fin : ' "$out/resultats.txt" || true)
expected=$([ "${MX_RAPIDE:-0}" = 1 ] && echo 1 || echo 6)
[ "$parts" = "$expected" ] || { echo "mesures-grille : $parts parties sur $expected terminées" >&2; exit 1; }

# Tableaux : médiane (p99) par cellule, une ligne par (taille, écart, profil, forme, budget).
awk '
function cell(key, method, metric,   k) { k = key SUBSEP method SUBSEP metric; return (k in v) ? v[k] : "" }
{
    if (match($0, / (Range|NaiveHeads|NaiveIds) /) == 0) next
    key = substr($0, 1, RSTART - 1); rest = substr($0, RSTART + 1)
    split(rest, w, " "); method = w[1]
    if (w[2] == "non") { v[key SUBSEP method SUBSEP "octets_total"] = "non convergé"; fail[key SUBSEP method] = 1; if (!(key in seen)) { seen[key] = 1; order[++n] = key } ; next }
    metric = w[2]
    if (w[3] != ":") next
    if (!(key in seen)) { seen[key] = 1; order[++n] = key }
    m = w[5]; p = w[8]
    v[key SUBSEP method SUBSEP metric] = m " (" p ")"
    med[key SUBSEP method SUBSEP metric] = m
}
END {
    print "| cellule | Range o | NaiveHeads o | NaiveIds o | Heads/Range | Ids/Range | RTT Range | RTT Heads | RTT Ids |"
    print "|---|---|---|---|---|---|---|---|---|"
    for (i = 1; i <= n; i++) {
        k = order[i]; split("Range NaiveHeads NaiveIds", ms, " ")
        r = med[k SUBSEP "Range" SUBSEP "octets_total"]; h = med[k SUBSEP "NaiveHeads" SUBSEP "octets_total"]; d = med[k SUBSEP "NaiveIds" SUBSEP "octets_total"]
        rh = (r > 0 && h != "") ? sprintf("%.2f", h / r) : "-"; rd = (r > 0 && d != "") ? sprintf("%.2f", d / r) : "-"
        printf "| %s | %s | %s | %s | %s | %s | %s | %s | %s |\n", k, cell(k, ms[1], "octets_total"), cell(k, ms[2], "octets_total"), cell(k, ms[3], "octets_total"), rh, rd, cell(k, ms[1], "rtt_total"), cell(k, ms[2], "rtt_total"), cell(k, ms[3], "rtt_total")
    }
}' "$out/resultats.txt" > "$out/tableaux.md"
echo "mesures-grille : $out/resultats.txt, $out/tableaux.md" >&2
