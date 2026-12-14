#!/usr/bin/env bash
# Rejoue la mesure d'insertion de la tranche 3 (D-060, D-119) : ops/s, vérification comprise,
# sur le chemin FrameReceived -> store mémoire, formes 0, 1 et 2, N = 1, 10, 50, contre
# l'ouverture mx-crypto seule ; puis l'étude de l'anomalie « state2 N=1 en ~340 us » (PR #164).
# Ne rien lancer d'autre en parallèle. Sortie : $1 (défaut : target/mesures/tranche-3) ; écrit
# insertion.txt, anomalie.txt et, sous Windows, anomalie-phases-*.txt.
# Sous Windows les bancs sont lancés par scripts/pin-windows.ps1 (priorité haute, coeurs de masque
# MX_AFFINITY, défaut 21845 = 0x5555) : sans cela, un ralentissement d'un facteur 6 en cours
# d'exécution a été observé aux tranches 2 et 3, non reproduit à 3c2a70b (voir docs/RESULTATS.md). Variables : MX_RUNS (5), MX_MEASURES (1000), MX_SECONDS
# (30, durée des relevés par seconde).
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
out="${1:-target/mesures/tranche-3}"
affinity="${MX_AFFINITY:-21845}"
mkdir -p "$out"

windows=false
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) windows=true ;; esac

executable() {
    cargo bench -p mx-sim --bench "$1" --no-run 2>&1 |
        sed -n 's/^ *Executable .*(\(.*\))$/\1/p' | head -1
}

pinned() {
    if $windows; then
        exe=$(cygpath -w "$root/$(executable "$1")")
        powershell -NoProfile -File "$(cygpath -w "$root/scripts/pin-windows.ps1")" "$exe" "$affinity"
    else
        cargo bench -p mx-sim --bench "$1"
    fi
}

pinned insertion | tee "$out/insertion.txt"
pinned anomalie | tee "$out/anomalie.txt"

# Le ralentissement en cours d'exécution : médiane par seconde, épinglé puis sans réglage.
export MX_SECONDS="${MX_SECONDS:-30}"
MX_PHASES=1 pinned anomalie | tee "$out/anomalie-phases-epingle.txt"
if $windows; then
    MX_PHASES=1 "$root/$(executable anomalie)" | tee "$out/anomalie-phases-libre.txt"
fi
