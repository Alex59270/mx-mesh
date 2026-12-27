#!/usr/bin/env sh
# Campagne de fuzzing courte (nightly, hors CI : la CI reste sur la stable et vérifie seulement
# que le crate fuzz compile, job fuzz-build).
# Prérequis : rustup toolchain install nightly ; cargo install cargo-fuzz --locked
# Windows (MSVC) : le dossier de VC\Tools\MSVC\<version>\bin\Hostx64\x64 de Visual Studio
# doit figurer dans le PATH (clang_rt.asan_dynamic-x86_64.dll ; sinon STATUS_DLL_NOT_FOUND).
# Usage : sh scripts/fuzz.sh [cible] [secondes]
#   sans cible : les cibles déclarées dans fuzz/Cargo.toml, 60 s chacune par défaut.
# Le corpus de travail est fuzz/corpus/<cible> (ignoré par git). Les graines commitées de
# fuzz/seeds/<cible> sont lues en corpus supplémentaire : libFuzzer n'écrit que dans le
# premier dossier, donc fuzz/seeds n'est jamais modifié. Les cibles engine_* partagent
# fuzz/seeds/engine, produit par `cargo run --manifest-path fuzz/Cargo.toml --example
# engine_seeds`.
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
    corpus="fuzz/corpus/$target"
    case "$target" in
        engine_*) seeds="fuzz/seeds/engine" ;;
        *) seeds="fuzz/seeds/$target" ;;
    esac
    mkdir -p "$corpus"
    if [ -d "$seeds" ]; then
        cargo +nightly fuzz run "$target" "$corpus" "$seeds" -- "-max_total_time=$seconds"
    else
        cargo +nightly fuzz run "$target" "$corpus" -- "-max_total_time=$seconds"
    fi
done
