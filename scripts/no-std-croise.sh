#!/usr/bin/env sh
# Compilation croisée no_std des crates du cœur (#241, D-142) : chaque crate est construit seul,
# sans feature par défaut, pour des cibles de microcontrôleur sans `std` (une dépendance ou un
# `use std::...` fait échouer la construction). Aucune exécution : la mesure sur carte réelle est
# hors périmètre.
# Cibles : thumbv7em-none-eabihf (Cortex-M4F, CAS atomique) et thumbv6m-none-eabi (Cortex-M0,
# sans CAS atomique : cas le plus étroit ; le cœur exige `alloc`, voir D-158 et L-18).
# Le script lance `rustup target add` pour chaque cible.
# Variables : MX_CIBLES (les deux ci-dessus), MX_CRATES (les crates du cœur, CORE de
# xtask/src/rules.rs). Hors scripts/ci.sh : la CI vérifie le cœur no_std sur l'hôte.
# Usage : sh scripts/no-std-croise.sh
set -eu
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
    PATH="$HOME/.cargo/bin:$PATH"
fi

cibles="${MX_CIBLES:-thumbv7em-none-eabihf thumbv6m-none-eabi}"
crates="${MX_CRATES:-mx-core mx-ports mx-crypto mx-registry mx-dag mx-crdt mx-sched mx-custody mx-sync mx-metrics mx-engine mx-crypto-link}"

# shellcheck disable=SC2086
rustup target add $cibles

echecs=0
for cible in $cibles; do
    for crate in $crates; do
        if cargo build --release -q --target "$cible" -p "$crate" --no-default-features; then
            printf 'OK      %s %s\n' "$cible" "$crate"
        else
            printf 'ECHEC   %s %s\n' "$cible" "$crate"
            echecs=$((echecs + 1))
        fi
    done
done

if [ "$echecs" -ne 0 ]; then
    printf '\nCompilation croisée no_std : %s échec(s)\n' "$echecs"
    exit 1
fi
printf '\nCompilation croisée no_std : OK\n'
