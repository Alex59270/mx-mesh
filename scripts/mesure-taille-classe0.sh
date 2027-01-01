#!/usr/bin/env sh
# Mesure la Flash du moteur en classe 0 : firmware de tools/mesure-mcu avec la vraie signature
# Ed25519, taille ELF moins le corpus `12x20` de graine 1. Ni Renode ni Docker. Informatif : un
# dépassement du plafond est signalé sans échec ; une construction ou une lecture ratée échoue,
# comme une image qui embarque un tri de `core`.
# Prérequis : cible thumbv7em-none-eabihf (ajoutée par rustup si elle manque).
# Usage : sh scripts/mesure-taille-classe0.sh
set -eu
cd "$(dirname "$0")/.."

if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
    PATH="$HOME/.cargo/bin:$PATH"
fi

# Plafond de la Flash du moteur, en octets.
plafond=450000

# Sous MSYS, les programmes Windows ne comprennent pas les chemins POSIX.
root="$(pwd -W 2>/dev/null || pwd)"
host="$root/tools/mesure-mcu/target"
firmware="$root/tools/mesure-mcu/firmware/target"
corpus="$host/taille-classe0/corpus.bin"

rustc -V
rustup target add thumbv7em-none-eabihf
cargo build --release --locked --manifest-path tools/mesure-mcu/Cargo.toml --target-dir "$host" \
    -p mcu-gen
"$host/release/mcu-gen" gen-corpus --entities 12 --ops 20 --seed 1 --out "$corpus"
# Construit depuis le dossier du firmware : Cargo ne lit sa configuration que là.
(
    cd tools/mesure-mcu/firmware
    MX_CORPUS_PATH="$corpus" MX_HEAP_BYTES=229376 MX_SANS="" \
        cargo build --release --locked --target thumbv7em-none-eabihf --target-dir "$firmware" \
        --features signature
)
elf="$firmware/thumbv7em-none-eabihf/release/mesure-mcu-firmware"
rapport="$("$host/release/mcu-gen" taille-moteur --plafond "$plafond" --corpus "$corpus" \
    --elf "$elf")"
printf '%s\n' "$rapport"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
    printf '```\n%s\n```\n' "$rapport" >>"$GITHUB_STEP_SUMMARY"
fi
"$host/release/mcu-gen" sans-tri-core --elf "$elf"
