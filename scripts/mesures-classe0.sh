#!/usr/bin/env bash
# Rejoue la mesure du profil de classe 0 sur l'hôte (#241, D-142) : T_recalc (pire événement du
# recalcul de révocation, étalé sur des Tick en classe 0, #275), N_attente, T_adm, T_tick, D_adm
# et le balayage du cache d'états (exemple mx-sim `mesures_classe0`), puis M_pic et M_moteur
# (outil `tools/mesure-alloc`, hors workspace, qui ajoute M_recalc, pic du seul recalcul).
# scripts/ci.sh ne lance aucune de ces mesures, seulement les tests de l'outil de mémoire.
# Ne rien lancer d'autre en parallèle. Sortie : $1 (défaut : target/mesures/classe0) ; écrit
# temps.txt (lisible par `xtask compare-sessions`) et memoire.txt.
# Sous Windows le banc de temps est lancé par scripts/pin-windows.ps1 (priorité haute, coeurs de
# masque MX_AFFINITY, défaut 21845 = 0x5555) : sans cela, le planificateur déplace le banc sur un
# coeur lent en cours d'exécution et les temps changent d'un facteur 3 à 6 (docs/RESULTATS.md).
# Variables : MX_SEEDS (10), MX_PART (recalc | admission | cache : temps seulement), MX_MEMOIRE
# (1 par défaut ; 0 saute l'outil de mémoire).
# Plusieurs séances : MX_COMMANDE=scripts/mesures-classe0.sh MX_FICHIER=temps.txt MX_SEANCES=3 \
#   scripts/mesures-seances.sh
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
out="${1:-target/mesures/classe0}"
affinity="${MX_AFFINITY:-21845}"
mkdir -p "$out"

windows=false
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) windows=true ;; esac

cargo build --release -q -p mx-sim --example mesures_classe0
exe="$root/target/release/examples/mesures_classe0"
if $windows; then
    exe_win=$(cygpath -w "$exe.exe")
    powershell -NoProfile -File "$(cygpath -w "$root/scripts/pin-windows.ps1")" "$exe_win" "$affinity" |
        tee "$out/temps.txt"
else
    "$exe" | tee "$out/temps.txt"
fi

# Le code de sortie ne traverse pas toujours powershell : le banc écrit « fin » en dernier, et son
# absence (panique, arrêt) arrête le script.
if ! grep -q '^fin : ' "$out/temps.txt"; then
    echo "mesures-classe0 : le banc de temps n'est pas allé au bout (voir $out/temps.txt)" >&2
    exit 1
fi

if [ "${MX_MEMOIRE:-1}" != 0 ]; then
    cargo run --release -q --manifest-path tools/mesure-alloc/Cargo.toml | tee "$out/memoire.txt"
    grep -q '^fin : ' "$out/memoire.txt" || { echo "mesures-classe0 : l'outil de mémoire n'est pas allé au bout" >&2; exit 1; }
fi
