#!/usr/bin/env bash
# Rejoue la mesure de fin de tranche 2 (D-080, D-096) : tailles, temps de la tranche 2, puis temps
# de la tranche 1 (commit BASE) relevés dans la même session, sur la même machine.
# Ne rien lancer d'autre en parallèle. Sortie : $1 (défaut : target/mesures/tranche-2) ;
# écrit tailles.txt, temps.txt et temps-tranche-1.txt.
# Sous Windows le banc est lancé par scripts/pin-windows.ps1, en priorité haute et épinglé sur
# les coeurs de masque MX_AFFINITY (défaut 21845 = 0x5555 : un fil par coeur performant des 8
# coeurs d'un i7/i9 hybride) ; ailleurs, `cargo bench` direct.
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
out="${1:-target/mesures/tranche-2}"
base="${BASE:-264e3f51cb0bb540783f851d779864d6d2a7e866}"
affinity="${MX_AFFINITY:-21845}"
mkdir -p "$out"

bench() {
    case "$(uname -s)" in
    MINGW* | MSYS* | CYGWIN*)
        exe=$(cargo bench -p mx-crypto --bench surcout --no-run 2>&1 |
            sed -n 's/^ *Executable .*(\(.*\))$/\1/p' | head -1)
        exe=$(cygpath -w "$(cd "$root" && cygpath -u "$exe" 2>/dev/null || echo "$exe")")
        powershell -NoProfile -File "$(cygpath -w "$root/scripts/pin-windows.ps1")" "$exe" "$affinity"
        ;;
    *) cargo bench -p mx-crypto --bench surcout ;;
    esac
}

cargo run --release -p mx-crypto --example surcout | tee "$out/tailles.txt"
bench | tee "$out/temps.txt"

tree="$root/target/base-tranche-1"
git worktree prune
rm -rf "$tree"
git worktree add --detach "$tree" "$base"
trap 'cd "$root"; git worktree remove --force "$tree"' EXIT
cd "$tree"
CARGO_TARGET_DIR="$root/target/base-tranche-1-target" bench | tee "$root/$out/temps-tranche-1.txt"
