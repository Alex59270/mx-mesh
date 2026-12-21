#!/usr/bin/env bash
# Rejoue les mesures de clôture de la tranche 5b (#333) : tailles filaires en forme 3 des
# opérations _mx et de la preuve d'équivoque, latence du registre, recalcul de classe 0 après
# retrait ACL et après révocation d'un administrateur au seuil k_admin = 2 (exemple mx-sim
# `mesures_5b`), puis pic de tas M_pic, M_stable et M_recalc (outil `tools/mesure-alloc`,
# MX_MODE=5b), et synthèse du scénario de gouvernance sur 30 graines. Ni l'un ni l'autre n'est
# dans scripts/ci.sh.
# Ne rien lancer d'autre en parallèle pour la partie temps. Sortie : $1 (défaut :
# target/mesures/5b) ; écrit temps.txt (lisible par `xtask compare-sessions`), tailles.txt,
# gouvernance.txt et memoire.txt.
# Sous Windows le banc de temps est lancé par scripts/pin-windows.ps1 (priorité haute, coeurs de
# masque MX_AFFINITY, défaut 21845 = 0x5555) : sans cela, le planificateur déplace le banc sur un
# coeur lent en cours d'exécution et les temps changent d'un facteur 3 à 6 (docs/RESULTATS.md).
# Variables : MX_SEEDS (10), MX_MEMOIRE (1 par défaut ; 0 saute l'outil de mémoire).
# MX_PART (tailles | temps | gouvernance, tout par défaut) ne s'applique qu'au binaire
# `mesures_5b` lancé à la main : ce script exécute les parties en séquence.
# Plusieurs séances : MX_COMMANDE=scripts/mesures-5b.sh MX_FICHIER=temps.txt MX_SEANCES=3 \
#   scripts/mesures-seances.sh
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
out="${1:-target/mesures/5b}"
affinity="${MX_AFFINITY:-21845}"
mkdir -p "$out"

windows=false
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) windows=true ;; esac

cargo build --release -q -p mx-sim --example mesures_5b
exe="$root/target/release/examples/mesures_5b"
if $windows; then
    exe="$exe.exe"
    exe_win=$(cygpath -w "$exe")
    MX_PART=temps powershell -NoProfile -ExecutionPolicy Bypass \
        -File "$(cygpath -w "$root/scripts/pin-windows.ps1")" \
        "$exe_win" "$affinity" | tee "$out/temps.txt"
else
    MX_PART=temps "$exe" | tee "$out/temps.txt"
fi
# Le code de sortie ne traverse pas toujours powershell : le banc écrit « fin » en dernier, et
# son absence (panique, arrêt) arrête le script.
if ! grep -q '^fin : ' "$out/temps.txt"; then
    echo "mesures-5b : le banc de temps n'est pas allé au bout (voir $out/temps.txt)" >&2
    exit 1
fi

MX_PART=tailles "$exe" | tee "$out/tailles.txt"
if ! grep -q '^fin : ' "$out/tailles.txt"; then
    echo "mesures-5b : la mesure des tailles n'est pas allée au bout (voir $out/tailles.txt)" >&2
    exit 1
fi

MX_PART=gouvernance "$exe" | tee "$out/gouvernance.txt"
if ! grep -q '^fin : ' "$out/gouvernance.txt"; then
    echo "mesures-5b : la synthèse de gouvernance n'est pas allée au bout (voir $out/gouvernance.txt)" >&2
    exit 1
fi

if [ "${MX_MEMOIRE:-1}" != 0 ]; then
    MX_MODE=5b cargo run --release -q --manifest-path tools/mesure-alloc/Cargo.toml |
        tee "$out/memoire.txt"
    grep -q '^fin : ' "$out/memoire.txt" || {
        echo "mesures-5b : l'outil de mémoire n'est pas allé au bout" >&2
        exit 1
    }
fi
