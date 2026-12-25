#!/usr/bin/env bash
# Rejoue le chiffre clé n° 2 dans le moteur réel sous perte (D-056, D-181, D-188, #373) :
# `Range` contre `NaiveHeads` sur 10k opérations indépendantes préchargées, perte en rafales de S2
# (30 %) et perte uniforme de 10 %, écarts 0,1 / 1 / 10 %, récents et éparpillés, puis un seul
# côté (0,1 / 1 / 10 / 20 %) (exemple `cle2_perte`), le cas principal à 101 graines, le témoin sans
# perte, les 4 compteurs d'énergie bruts sur S1 et S2 (exemple `series`), et, sur demande, la
# chaîne de `state` dépendants de L-24 et le diagnostic de session de `NaiveHeads`.
# Usage : bash scripts/mesures-cle2-perte.sh [dossier]  (bash : le script utilise `pipefail`).
# Sortie : $1 (défaut : target/mesures/cle2-perte) ; écrit resultats.txt (une ligne par grandeur,
# lisible par `xtask compare-sessions`), brut-*.txt (une ligne par graine) et journal.txt.
# Octets, temps simulé et compteurs sont déterministes pour une graine : seul le temps de calcul
# varie d'une séance à l'autre, et il n'est pas publié. Plusieurs séances :
#   MX_COMMANDE=scripts/mesures-cle2-perte.sh MX_FICHIER=resultats.txt scripts/mesures-seances.sh
# Variables :
#   MX_SEEDS (13 graines par cellule du 10k), MX_N (10000), MX_DURATION_S (21600),
#   MX_PROBE_MS (5000 : résolution de t_converge), MX_TAIL_S (600 : simulé après l'accord),
#   MX_THREADS (8 graines en parallèle),
#   MX_LOSSES (burst30,bernoulli10), MX_GAPS (recents,eparpilles), MX_PERMILLES (1,10,100),
#   MX_METHODS (Range,NaiveHeads),
#   MX_CAPS (defaut,libre : plafond sync_messages_per_tick),
#   MX_LIBRE_PERMILLES (= MX_PERMILLES : écarts rejoués avec le plafond libre),
#   MX_UNCOTE (1 : profil un seul côté), MX_UNCOTE_PERMILLES (1,10,100,200),
#   MX_MAIN_SEEDS (101 : cas principal, récents 1 % sous rafales ; 0 pour le sauter),
#   MX_WITNESS_SEEDS (3 : témoin sans perte ; 0 pour le sauter),
#   MX_CLE2 (1 : le 10k sous perte), MX_SERIES (1 : S1 et S2), MX_CHAINES (0 : chaîne de L-24),
#   MX_DIAG (0 : 1 compte les messages de session de NaiveHeads, écrit brut-diag.txt),
#   MX_RAPIDE=1 (essai à blanc : N=500, 1 graine, 1 %).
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
cargo build -q --release -p mx-sim --example cle2_perte --example series --example diag_session
bin=target/release/examples
mesures=0

cle2() { # étiquette fichier ; variables d'environnement déjà posées
    echo "== cle2_perte $1" | tee -a "$out/journal.txt" >&2
    "$bin/cle2_perte" 2>> "$out/journal.txt" | tee "$out/brut-cle2-$2.txt" \
        | grep ' : médiane ' >> "$out/resultats.txt"
    mesures=1
}

if [ "${MX_CLE2:-1}" = 1 ]; then
    for cap in $(echo "${MX_CAPS:-defaut,libre}" | tr ',' ' '); do
        permilles="$MX_PERMILLES"
        [ "$cap" = libre ] && permilles="${MX_LIBRE_PERMILLES:-$MX_PERMILLES}"
        MX_CAP="$cap" MX_PERMILLES="$permilles" cle2 "plafond=$cap" "$cap"
    done
    if [ "${MX_UNCOTE:-1}" = 1 ] && [ "${MX_RAPIDE:-0}" != 1 ]; then
        MX_GAPS=uncote MX_PERMILLES="${MX_UNCOTE_PERMILLES:-1,10,100,200}" MX_CAP=defaut \
            cle2 "un seul côté a écrit" uncote
    fi
    if [ "${MX_MAIN_SEEDS:-101}" -gt 0 ] && [ "${MX_RAPIDE:-0}" != 1 ]; then
        MX_SEEDS="${MX_MAIN_SEEDS:-101}" MX_LOSSES=burst30 MX_GAPS=recents MX_PERMILLES=10 \
            MX_CAP=defaut cle2 "cas principal (${MX_MAIN_SEEDS:-101} graines)" principal
    fi
    if [ "${MX_WITNESS_SEEDS:-3}" -gt 0 ] && [ "${MX_RAPIDE:-0}" != 1 ]; then
        MX_SEEDS="${MX_WITNESS_SEEDS:-3}" MX_LOSSES=aucune MX_CAP=defaut MX_DURATION_S=43200 \
            cle2 "témoin sans perte" temoin
    fi
fi

series() { # scénario
    echo "== series $1" | tee -a "$out/journal.txt" >&2
    "$bin/series" "crates/mx-sim/scenarios/$1.toml" 2>> "$out/journal.txt" \
        | tee "$out/brut-$1.txt" | grep ' : médiane ' >> "$out/resultats.txt"
    mesures=1
}

if [ "${MX_SERIES:-1}" = 1 ] && [ "${MX_RAPIDE:-0}" != 1 ]; then
    series S1-partition-10m-1kbps
    series S2-perte-30pct-burst
fi
if [ "${MX_CHAINES:-0}" = 1 ]; then
    series L24-chaine-state-200
    series L24-chaine-state-2000
fi

if [ "${MX_DIAG:-0}" = 1 ]; then
    : > "$out/brut-diag.txt"
    for cfg in "10000 0 43200 H" "10000 0 43200 R" "1000 0 43200 H" "300 100 21600 H" \
        "1000 100 259200 H" "3000 100 21600 H" "10000 20 86400 H" "10000 100 21600 H"; do
        # shellcheck disable=SC2086
        "$bin/diag_session" $cfg | tee -a "$out/brut-diag.txt" >&2
    done
    echo "mesures-cle2-perte : $out/brut-diag.txt" >&2
fi

if [ "$mesures" = 1 ]; then
    lignes=$(wc -l < "$out/resultats.txt")
    [ "$lignes" -gt 0 ] || { echo "mesures-cle2-perte : aucune ligne de résultat" >&2; exit 1; }
    echo "mesures-cle2-perte : $out/resultats.txt ($lignes lignes)" >&2
fi
