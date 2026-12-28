#!/usr/bin/env bash
# Mesure de #638 : une référence contre une méthode, passage après passage en alternance
# (référence puis méthode, ensuite l'inverse), la charge de la machine relevée à chacun. Linux.
#
# Usage : mesures-638.sh <référence> <méthode> [dossier] (défaut : target/mesures/638).
# Le banc (`latence_sortie`) est celui de l'arbre de travail, copié dans les deux versions.
# Chaque version a son dossier de compilation : partagé, cargo donne aux deux les mêmes noms et
# garde le binaire de l'autre. Le script s'arrête si les deux binaires sont identiques.
# `CONSTRUIRE_SEULEMENT=1` s'arrête après la compilation. Une référence égale à la méthode mesure
# le bruit du banc. Réglages : PASSES (5), PASSES_REPOS (3), SECONDES (60), PERIODE_MS (5).
set -euo pipefail
cd "$(dirname "$0")/.."
ref="$(git rev-parse --short=7 "${1:?référence}")"
method="$(git rev-parse --short=7 "${2:?méthode}")"
work="$(realpath -m "${3:-target/mesures/638}")"
passes="${PASSES:-5}" idle_passes="${PASSES_REPOS:-3}" seconds="${SECONDES:-60}"
period="${PERIODE_MS:-5}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-3}" CARGO_INCREMENTAL=0
mkdir -p "$work/journaux"

for sha in "$ref" "$method"; do
    if [ ! -d "$work/src-$sha" ]; then
        mkdir -p "$work/src-$sha"
        git archive "$sha" | tar -x -C "$work/src-$sha"
    fi
    mkdir -p "$work/src-$sha/crates/mx-adapter-cot/examples"
    cp -p crates/mx-adapter-cot/examples/latence_sortie.rs \
        "$work/src-$sha/crates/mx-adapter-cot/examples/"
    CARGO_TARGET_DIR="$work/target-$sha" cargo build -q --release --locked \
        --manifest-path "$work/src-$sha/Cargo.toml" -p mx-adapter-cot --example latence_sortie
    cp "$work/target-$sha/release/examples/latence_sortie" "$work/banc-$sha"
done
echo "md5 : $(cd "$work" && md5sum "banc-$ref" "banc-$method" | tr '\n' ' ')"
if [ "$ref" != "$method" ] && cmp -s "$work/banc-$ref" "$work/banc-$method"; then
    echo "binaires identiques pour deux commits différents" >&2
    exit 1
fi
[ -z "${CONSTRUIRE_SEULEMENT:-}" ] || exit 0

# Un passage : <étiquette> <version> <mode> <secondes> <dernier argument>
pass() {
    local log="$work/journaux/$3-$5-$1.log"
    {
        echo "DEBUT $(date '+%H:%M:%S') charge $(cat /proc/loadavg)"
        ps -eo pcpu,comm --sort=-pcpu | sed -n '2,4p' | tr '\n' ';'
        echo
        "$work/banc-$2" "$3" "$4" "$5"
        echo "FIN $(date '+%H:%M:%S') charge $(cat /proc/loadavg)"
    } > "$log"
    echo "$log"
}

# <mode> <dernier argument> <passages>
series() {
    local index first second
    for index in $(seq 1 "$3"); do
        first=ref second=meth
        [ $((index % 2)) -eq 1 ] || first=meth second=ref
        for side in "$first" "$second"; do
            local sha="$ref" last="$2"
            [ "$side" = ref ] || sha="$method"
            [ "$1" != latence ] || last="$index"
            pass "$side-$index" "$sha" "$1" "$seconds" "$last"
        done
    done
}

for mode in ${MODES:-latence charge repos-avec repos-sans}; do
    case "$mode" in
        latence) series latence graine "$passes" ;;
        charge) series charge "$period" "$idle_passes" ;;
        repos-avec) series repos avec "$idle_passes" ;;
        repos-sans) series repos sans "$idle_passes" ;;
    esac
done

python3 -I - "$work/journaux" <<'PY' | tee "$work/synthese.md"
import glob, math, os, re, sys

groups = {}
for path in sorted(glob.glob(f"{sys.argv[1]}/*.log")):
    mode, argument, side, index = os.path.basename(path)[:-4].split("-")
    name = mode if mode != "repos" else f"repos {argument}"
    text = open(path, encoding="utf-8").read()
    delays = sorted(int(v) / 1000 for v in re.findall(r"^ECH (\d+)$", text, re.M))
    thread = re.search(r"cpu_us_par_s=([\d.]+) reveils_par_s=([\d.]+)", text)
    stop = re.search(r"^ARRET us=(\d+)$", text, re.M)
    loads = re.findall(r"charge ([\d.]+)", text)
    if not thread or not stop:
        sys.exit(f"passage incomplet : {path}")
    groups.setdefault((name, side), []).append(
        (int(index), delays, float(thread[1]), float(thread[2]), int(stop[1]) / 1000, loads))


def rank(values, share):
    return values[max(0, math.ceil(len(values) * share) - 1)]


def cells(delays):
    if not delays:
        return "- | - | - | -"
    return (f"{len(delays)} | {rank(delays, 0.5):.2f} | {rank(delays, 0.99):.2f} "
            f"| {delays[-1]:.2f}")


print("| série | version | passage | n | médiane (ms) | p99 (ms) | max (ms) | CPU du fil (us/s) "
      "| réveils/s | arrêt (ms) | charge 1 min, début / fin |")
print("|---|---|---|---:|---:|---:|---:|---:|---:|---:|---|")
for (name, side), rows in sorted(groups.items()):
    rows.sort()
    for index, delays, cpu, wakes, stop, loads in rows:
        print(f"| {name} | {side} | {index} | {cells(delays)} | {cpu:.1f} | {wakes:.1f} "
              f"| {stop:.1f} | {' / '.join(loads)} |")
    pooled = sorted(v for row in rows for v in row[1])
    cpu = sorted(row[2] for row in rows)[len(rows) // 2]
    wakes = sorted(row[3] for row in rows)[len(rows) // 2]
    stop = max(row[4] for row in rows)
    print(f"| {name} | {side} | **tous** | {cells(pooled)} | {cpu:.1f} | {wakes:.1f} "
          f"| {stop:.1f} | |")
PY
