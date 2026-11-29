#!/usr/bin/env sh
# Campagne de fuzzing courte (nightly, hors CI : la CI reste sur la stable épinglée).
# Prérequis : rustup toolchain install nightly ; cargo install cargo-fuzz --locked
# Windows (MSVC) : le dossier de VC\Tools\MSVC\<version>\bin\Hostx64\x64 de Visual Studio
# doit figurer dans le PATH (clang_rt.asan_dynamic-x86_64.dll ; sinon STATUS_DLL_NOT_FOUND).
# Usage : sh scripts/fuzz.sh [cible] [secondes]
#   sans cible : toutes les cibles de fuzz/fuzz_targets, 60 s chacune par défaut.
set -eu
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
    PATH="$HOME/.cargo/bin:$PATH"
fi

seconds="${2:-60}"
if [ $# -ge 1 ]; then
    targets="$1"
else
    targets="$(cargo +nightly fuzz list)"
fi

for target in $targets; do
    printf '\n==> fuzz %s (%s s)\n' "$target" "$seconds"
    cargo +nightly fuzz run "$target" -- "-max_total_time=$seconds"
done
