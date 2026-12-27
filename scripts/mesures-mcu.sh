#!/usr/bin/env bash
# Rejoue la mesure du profil de classe 0 sur émulateur Cortex-M4F (Renode nRF52840, #324).
# Hors scripts/ci.sh : requiert la cible Rust `thumbv7em-none-eabihf` et Docker (`antmicro/renode`).
# Usage : sh scripts/mesures-mcu.sh [dossier_sortie]
# Grille du budget de recalcul (#409) :
#   MX_CASES="8x20 12x20 16x14 20x12 24x10 32x7" MX_BUDGETS="1 2 4 8" MX_SEED="1 2 3" \
#     sh scripts/mesures-mcu.sh target/mesures/mcu-409
#   puis sh scripts/tableaux-mcu-409.sh target/mesures/mcu-409
# Variables :
#   MX_BUDGETS (vide : `max_recalc_per_tick` de `class_0()`, firmware inchangé ; sinon liste de
#     budgets, un firmware par budget), MX_DETAIL (1 avec MX_BUDGETS, sinon 0 : une ligne EVENT par
#     événement de la révocation, feature `detail`),
#   MX_SHA (vide : arbre courant ; sinon commit mesuré, extrait par `git archive` sous
#     target/mcu-src/<12 caractères> et mesuré avec ce script-ci),
#   MX_CASES (ex. "8x20 12x20 13x20 64x1 64x20 256x2 256x20"), MX_SEED (1 ; ou une liste),
#   MX_HEAP_BYTES (229376), MX_RENODE_IMAGE (antmicro/renode:latest),
#   MX_RENODE_BIN (vide : Docker ; sinon Renode de l'hôte, hors Docker, POSIX seulement),
#   MX_SANS (vide ; ligne de base seulement : "sha2", "icf" ou "sha2,icf" retire ces réglages),
#   MX_FEATURES (vide ; "garde" : scénario de garde active à la place de la passe classe 0 ;
#     "cle" : banc isolé du contrôle de clé publique, à lancer avec MX_CASES=8x1 ;
#     "profondeur" : pic de pile trame par trame sur les trames les plus imbriquées, MX_CASES=8x1),
#   CARGO_TARGET_DIR (dossier de construction de mcu-gen et du firmware).
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
out="${1:-target/mesures/mcu}"

if ! command -v cargo >/dev/null 2>&1 && [ -x "$HOME/.cargo/bin/cargo" ]; then
    PATH="$HOME/.cargo/bin:$PATH"
fi

if [ -n "${MX_SHA:-}" ]; then
    sha="$(git rev-parse --verify "$MX_SHA^{commit}")"
    short="$(printf '%.12s' "$sha")"
    src="$root/target/mcu-src/$short"
    mkdir -p "$src" "${1:-target/mesures/mcu/$short}"
    out_dir="$(cd "${1:-target/mesures/mcu/$short}" && pwd)"
    git archive "$sha" | tar -x -C "$src"
    # Dans un dossier de construction commun, Cargo prendrait une copie des sources pour l'autre.
    if [ -n "${CARGO_TARGET_DIR:-}" ]; then
        mkdir -p "$CARGO_TARGET_DIR/$short"
        CARGO_TARGET_DIR="$(cd "$CARGO_TARGET_DIR/$short" && pwd)"
        export CARGO_TARGET_DIR
    fi
    cp scripts/mesures-mcu.sh "$src/scripts/mesures-mcu.sh"
    MX_SHA="" MX_COMMIT="$sha" exec bash "$src/scripts/mesures-mcu.sh" "$out_dir"
fi

seeds="${MX_SEED:-1}"
budgets="${MX_BUDGETS:-}"
detail="${MX_DETAIL:-}"
if [ -z "$detail" ]; then
    if [ -n "$budgets" ]; then detail=1; else detail=0; fi
fi
# Seul MX_BUDGETS fixe le budget : une valeur héritée de l'appelant changerait le firmware.
unset MX_RECALC_BUDGET
for budget in $budgets; do
    case "$budget" in
        "" | *[!0-9]* | 0*) echo "MX_BUDGETS : entier strictement positif attendu ($budget)" >&2; exit 2 ;;
    esac
done
if [ -n "$budgets" ] && ! grep -q MX_RECALC_BUDGET tools/mesure-mcu/mcu-core/src/runner.rs; then
    echo "MX_BUDGETS : le commit mesuré ne lit pas MX_RECALC_BUDGET" >&2
    exit 2
fi
heap_bytes="${MX_HEAP_BYTES:-229376}"
renode_image="${MX_RENODE_IMAGE:-antmicro/renode:latest}"
renode_bin="${MX_RENODE_BIN:-}"
sans="${MX_SANS:-}"
features="${MX_FEATURES:-}"
if [ "$detail" = 1 ]; then
    features="${features:+$features,}detail"
fi
cases="${MX_CASES:-8x20 11x20 12x20 13x20 64x1 64x20 256x1 256x20}"

host_target="$root/tools/mesure-mcu/target"
fw_target="$root/tools/mesure-mcu/firmware/target"
if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    mkdir -p "$CARGO_TARGET_DIR"
    CARGO_TARGET_DIR="$(cd "$CARGO_TARGET_DIR" && pwd)"
    host_target="$CARGO_TARGET_DIR"
    fw_target="$CARGO_TARGET_DIR"
fi

# Un commit antérieur aux réglages (MX_SHA) n'a rien à contrôler.
controle=true
if [ -n "${MX_COMMIT:-}" ] && ! grep -q MX_SANS tools/mesure-mcu/firmware/build.rs; then
    controle=false
    sans="sans objet (commit antérieur aux réglages)"
fi

mkdir -p "$out"
out_abs="$(cd "$out" && pwd)"
resc_dir="$root/tools/mesure-mcu/renode"
summary="$out_abs/resultats.txt"

windows=false
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) windows=true ;; esac

docker_path() {
    if $windows; then
        cygpath -w "$1"
    else
        printf '%s' "$1"
    fi
}

echo "==> Construction de mcu-gen (hôte)"
cargo build --release -q --manifest-path tools/mesure-mcu/Cargo.toml -p mcu-gen
mcu_gen="$host_target/release/mcu-gen"
if $windows && [ -x "${mcu_gen}.exe" ]; then
    mcu_gen="${mcu_gen}.exe"
fi

{
    echo "## Mesure classe 0 sur émulateur Renode nRF52840 (Cortex-M4F, 1 Mo Flash, 256 Ko RAM)"
    echo "seed=$seeds budgets=${budgets:-class_0} heap_bytes=$heap_bytes image=${renode_bin:-$renode_image} commit=${MX_COMMIT:-arbre courant} sans=$sans features=$features"
    echo ""
} > "$summary"

for seed in $seeds; do
for case_spec in $cases; do
for budget in ${budgets:-class_0}; do
    entities="${case_spec%x*}"
    ops="${case_spec#*x}"
    case_dir="$out_abs/$case_spec"
    label="$case_spec"
    if [ -n "$budgets" ] || [ "$seeds" != "${seeds%% *}" ]; then
        case_dir="$out_abs/g$seed/$case_spec/b$budget"
        label="$case_spec budget=$budget seed=$seed"
    fi
    mkdir -p "$case_dir"

    printf '\n==> Cas %s (seed=%s, budget=%s)\n' "$case_spec" "$seed" "$budget"
    corpus_path="$case_dir/corpus.bin"
    gen_out="$("$mcu_gen" gen-corpus --entities "$entities" --ops "$ops" --seed "$seed" --out "$corpus_path")"
    corpus_len="$(wc -c < "$corpus_path" | tr -d ' ')"
    echo "    $gen_out"

    {
        echo "### $label"
        echo "$gen_out"
    } >> "$summary"

    build_log="$case_dir/build.log"
    # Construit depuis le dossier du firmware : Cargo ne lit sa configuration que là.
    if ! (
        cd tools/mesure-mcu/firmware
        case ",$sans," in *,sha2,*) export RUSTFLAGS="" ;; esac
        if [ "$budget" != class_0 ]; then export MX_RECALC_BUDGET="$budget"; fi
        MX_CORPUS_PATH="$corpus_path" MX_HEAP_BYTES="$heap_bytes" \
            cargo build --release --target thumbv7em-none-eabihf --features "$features"
    ) >"$build_log" 2>&1; then
        if grep -qE "region .FLASH.:? overflowed" "$build_log"; then
            overflow="$(sed -n "s/.*region .FLASH.:\{0,1\} overflowed by \([0-9]*\) bytes.*/\1/p" "$build_log" | head -n 1)"
            msg="RESULT status=flash_overflow entities=$entities ops=$ops seed=$seed corpus_flash_bytes=$corpus_len overflow_bytes=${overflow:-unknown}"
            echo "    $msg"
            printf '%s\n\n' "$msg" >> "$summary"
            continue
        fi
        echo "Échec de compilation pour $case_spec (voir $build_log)" >&2
        cat "$build_log" >&2
        exit 1
    fi

    elf_src="$fw_target/thumbv7em-none-eabihf/release/mesure-mcu-firmware"
    elf_dst="$case_dir/firmware.elf"
    cp "$elf_src" "$elf_dst"

    if $controle; then
        reglages="$("$mcu_gen" elf-reglages --elf "$elf_dst" --sans "$sans")"
        echo "    $reglages"
        echo "$reglages" >> "$summary"
    fi

    elf_out="$("$mcu_gen" elf-size --elf "$elf_dst")"
    echo "    $elf_out"
    echo "$elf_out" >> "$summary"

    uart_log="$case_dir/uart.log"
    rm -f "$uart_log"
    renode_log="$case_dir/renode.log"
    if [ -n "$renode_bin" ]; then
        "$renode_bin" --disable-xwt --plain --console \
            -e "\$bin=@$elf_dst; \$uart_log=\"$uart_log\"; include @$resc_dir/nrf52840.resc" \
            >"$renode_log" 2>&1 || true
    else
        MSYS_NO_PATHCONV=1 docker run --rm \
            -v "$(docker_path "$case_dir"):/work" \
            -v "$(docker_path "$resc_dir"):/resc:ro" \
            "$renode_image" renode --disable-xwt --plain --console -e 'include @/resc/nrf52840.resc' \
            >"$renode_log" 2>&1 || true
    fi

    if [ ! -f "$uart_log" ] || ! grep -q '^END_BENCH' "$uart_log"; then
        echo "END_BENCH absent pour $case_spec (voir $uart_log et $renode_log)" >&2
        exit 1
    fi
    while IFS= read -r line; do
        line="${line%$'\r'}"
        echo "    $line"
        echo "$line" >> "$summary"
    done < "$uart_log"
    echo "" >> "$summary"
done
done
done

echo "fin : mesures mcu terminées" >> "$summary"
echo "Résultats écrits dans $summary"
