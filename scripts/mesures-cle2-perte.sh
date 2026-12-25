#!/usr/bin/env bash
# Rejoue le chiffre clé n° 2 dans le moteur réel sous perte (D-056, D-181, D-188, #373) :
# `Range` contre `NaiveHeads` sur 10k opérations indépendantes préchargées, perte en rafales de S2
# (30 %) et perte uniforme de 10 %, écarts 0,1 / 1 / 10 %, récents et éparpillés
# (exemple `cle2_perte`), puis les 4 compteurs d'énergie bruts sur S1 et S2 (exemple `series`),
# puis, avec MX_CHAINES=1, la chaîne de `state` dépendants de L-24 (200 et 2 000 opérations).
# Sortie : $1 (défaut : target/mesures/cle2-perte) ; écrit resultats.txt (une ligne par grandeur,
# lisible par `xtask compare-sessions`), brut-*.txt (une ligne par graine) et journal.txt.
# Octets, temps simulé et compteurs sont déterministes pour une graine : seul le temps de calcul
# varie d'une séance à l'autre, et il n'est pas publié. Plusieurs séances :
#   MX_COMMANDE=scripts/mesures-cle2-perte.sh MX_FICHIER=resultats.txt scripts/mesures-seances.sh
# Variables : MX_SEEDS (13 graines par cellule du 10k), MX_N (10000), MX_DURATION_S (21600),
# MX_PROBE_MS (5000 : résolution de t_converge), MX_THREADS (8 graines en parallèle), MX_MAIN_SEEDS (101 : cas principal, récents 1 % sous rafales ; 0 pour le sauter), MX_WITNESS_SEEDS (3 : témoin sans perte ; 0 pour le sauter), MX_TAIL_S (600 : simulé après l'accord),
# MX_LOSSES (burst30,bernoulli10), MX_GAPS (recents,eparpilles), MX_PERMILLES (1,10,100),
# MX_METHODS (Range,NaiveHeads), MX_CAPS (defaut,libre : plafond sync_messages_per_tick),
# MX_LIBRE_PERMILLES (= MX_PERMILLES : écarts rejoués avec le plafond libre), MX_UNCOTE (1 : profil un seul côté, MX_UNCOTE_PERMILLES 1,10,100,200), MX_CLE2 (1 : le 10k sous perte), MX_SERIES (1 : S1 et S2), MX_CHAINES (0), MX_RAPIDE=1 (essai à blanc : N=500, 1 graine, 1 %).
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-target/mesures/cle2-perte}"
mkdir -p "$out"
: > "$out/resultats.txt"
: > "$out/journal.txt"
export MX_SEEDS="${MX_SEEDS:-13}" MX_N="${MX_N:-10000}" MX_DURATION_S="${MX_DURATION_S:-21600}"
export MX_THREADS="${MX_THREADS:-8}" MX_PROBE_MS="${MX_PROBE_MS:-5000}" MX_TAIL_S="${MX_TAIL_S:-600}"
export MX_LOSSES="${MX_LOSSES:-burst30,bernoulli10}" MX_GAPS="${MX_GAPS:-recents,eparpilles}"
export MX_PERMILLES="${MX_PERMILLES:-1,10,100}" MX_METHODS="${MX_METHODS:-Range,NaiveHeads}"
if [ "${MX_RAPIDE:-0}" = 1 ]; then
    export MX_SEEDS=1 MX_N=500 MX_PERMILLES=10 MX_DURATION_S=7200
fi
cargo build -q --release -p mx-sim --example cle2_perte --example series
bin=target/release/examples

for cap in $([ "${MX_CLE2:-1}" = 1 ] && echo "${MX_CAPS:-defaut,libre}" | tr ',' ' '); do
    echo "== cle2_perte plafond=$cap" | tee -a "$out/journal.txt" >&2
    permilles="$MX_PERMILLES"
    [ "$cap" = libre ] && permilles="${MX_LIBRE_PERMILLES:-$MX_PERMILLES}"
    MX_CAP="$cap" MX_PERMILLES="$permilles" "$bin/cle2_perte" 2>> "$out/journal.txt" | tee "$out/brut-cle2-$cap.txt" \
        | grep ' : médiane ' >> "$out/resultats.txt"
done

if [ "${MX_CLE2:-1}" = 1 ] && [ "${MX_UNCOTE:-1}" = 1 ] && [ "${MX_RAPIDE:-0}" != 1 ]; then
    echo "== cle2_perte un seul côté a écrit (0,1 / 1 / 10 / 20 %)" | tee -a "$out/journal.txt" >&2
    MX_GAPS=uncote MX_PERMILLES="${MX_UNCOTE_PERMILLES:-1,10,100,200}" MX_CAP=defaut         "$bin/cle2_perte" 2>> "$out/journal.txt" | tee "$out/brut-cle2-uncote.txt"         | grep ' : médiane ' >> "$out/resultats.txt"
fi

if [ "${MX_CLE2:-1}" = 1 ] && [ "${MX_MAIN_SEEDS:-101}" -gt 0 ] && [ "${MX_RAPIDE:-0}" != 1 ]; then
    echo "== cle2_perte cas principal (${MX_MAIN_SEEDS:-101} graines)" | tee -a "$out/journal.txt" >&2
    MX_SEEDS="${MX_MAIN_SEEDS:-101}" MX_LOSSES=burst30 MX_GAPS=recents MX_PERMILLES=10 MX_CAP=defaut         "$bin/cle2_perte" 2>> "$out/journal.txt" | tee "$out/brut-cle2-principal.txt"         | grep ' : médiane ' >> "$out/resultats.txt"
fi

if [ "${MX_CLE2:-1}" = 1 ] && [ "${MX_WITNESS_SEEDS:-3}" -gt 0 ] && [ "${MX_RAPIDE:-0}" != 1 ]; then
    echo "== cle2_perte témoin sans perte" | tee -a "$out/journal.txt" >&2
    MX_SEEDS="${MX_WITNESS_SEEDS:-3}" MX_LOSSES=aucune MX_CAP=defaut MX_DURATION_S=43200         "$bin/cle2_perte" 2>> "$out/journal.txt" | tee "$out/brut-cle2-temoin.txt"         | grep ' : médiane ' >> "$out/resultats.txt"
fi

if [ "${MX_SERIES:-1}" = 1 ] && [ "${MX_RAPIDE:-0}" != 1 ]; then
    for scenario in S1-partition-10m-1kbps S2-perte-30pct-burst; do
        echo "== series $scenario" | tee -a "$out/journal.txt" >&2
        "$bin/series" "crates/mx-sim/scenarios/$scenario.toml" 2>> "$out/journal.txt" \
            | tee "$out/brut-$scenario.txt" | grep ' : médiane ' >> "$out/resultats.txt"
    done
fi

if [ "${MX_CHAINES:-0}" = 1 ]; then
    for scenario in L24-chaine-state-200 L24-chaine-state-2000; do
        echo "== series $scenario" | tee -a "$out/journal.txt" >&2
        "$bin/series" "crates/mx-sim/scenarios/$scenario.toml" 2>> "$out/journal.txt" \
            | tee "$out/brut-$scenario.txt" | grep ' : médiane ' >> "$out/resultats.txt"
    done
fi
if [ "${MX_DIAG:-0}" = 1 ]; then
    cargo build -q --release -p mx-sim --example diag_session
    : > "$out/brut-diag.txt"
    for cfg in "10000 0 43200 H" "10000 0 43200 R" "1000 0 43200 H" "300 100 21600 H" "1000 100 259200 H" "3000 100 21600 H" "10000 20 86400 H" "10000 100 21600 H"; do
        # shellcheck disable=SC2086
        "$bin/diag_session" $cfg | tee -a "$out/brut-diag.txt" >&2
    done
fi
lignes=$(wc -l < "$out/resultats.txt")
[ "$lignes" -gt 0 ] || { echo "mesures-cle2-perte : aucune ligne de résultat" >&2; exit 1; }
echo "mesures-cle2-perte : $out/resultats.txt ($lignes lignes)" >&2
