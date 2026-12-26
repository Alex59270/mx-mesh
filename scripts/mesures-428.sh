#!/usr/bin/env bash
# Validation de #428 : une référence contre une méthode, graines appariées, `Range` seul,
# plafond par défaut. S2 à 9,6 kbit/s (300 graines), S2 à 1 Mbit/s en rafales (200), S1 (120),
# `4-clock-jump-and-sleep` (60), écart éparpillé de 10 % sous rafales (1 000 opérations, 12).
#
# Usage : mesures-428.sh <référence> <méthode> [dossier] (défaut : target/mesures/428).
# Chaque version est extraite (`git archive`) et construite dans son propre dossier de compilation ;
# le script s'arrête si les binaires des deux versions sont identiques.
set -euo pipefail
cd "$(dirname "$0")/.."
ref="$(git rev-parse --short=7 "${1:?référence}")"
method="$(git rev-parse --short=7 "${2:?méthode}")"
work="$(realpath -m "${3:-target/mesures/428}")"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-3}" CARGO_INCREMENTAL=0
jobs=3
mkdir -p "$work"

for sha in "$ref" "$method"; do
    mkdir -p "$work/src-$sha" "$work/out-$sha"
    git archive "$sha" | tar -x -C "$work/src-$sha"
    CARGO_TARGET_DIR="$work/target-$sha" cargo build -q --release \
        --manifest-path "$work/src-$sha/Cargo.toml" -p mx-sim --example series --example cle2_perte
done
for bin in series cle2_perte; do
    a="$(md5sum < "$work/target-$ref/release/examples/$bin")"
    b="$(md5sum < "$work/target-$method/release/examples/$bin")"
    echo "md5 $bin : $ref ${a%% *} ; $method ${b%% *}"
    [ "$a" != "$b" ] || { echo "binaires identiques : $bin" >&2; exit 1; }
done

# Écrit les scénarios d'un cas, un fichier par paquet de graines.
chunks() { # <version> <cas> <scénario> <graines> <taille de paquet>
    local first last
    for first in $(seq 1 "$5" "$4"); do
        last=$((first + $5 - 1))
        [ "$last" -le "$4" ] || last="$4"
        sed "s/^seeds = .*/seeds = [$(seq -s ', ' "$first" "$last")]/" "$3" \
            > "$work/out-$1/$2-$first.toml"
    done
}

for sha in "$ref" "$method"; do
    scenarios="$work/src-$sha/crates/mx-sim/scenarios"
    s2="$scenarios/S2-perte-30pct-burst.toml"
    sed 's/rate_bps = 9_600/rate_bps = 1_000_000/g' "$s2" > "$work/out-$sha/s2m.base"
    rm -f "$work/out-$sha/"*.toml
    chunks "$sha" s2 "$s2" 300 10
    chunks "$sha" s2m "$work/out-$sha/s2m.base" 200 10
    chunks "$sha" s1 "$scenarios/S1-partition-10m-1kbps.toml" 120 10
    chunks "$sha" c4 "$scenarios/revue-externe/4-clock-jump-and-sleep.toml" 60 5
    # `series` rejoue ensuite avec un plafond non limitant : arrêté à sa première ligne.
    printf '%s\n' "$work/out-$sha/"*.toml | BIN="$work/target-$sha/release/examples/series" \
        xargs -P "$jobs" -I {} bash -c \
        'MX_METHODS=Range "$BIN" "$1" 2>/dev/null | sed "/plafond 100000/Q" > "${1%.toml}.log"; true' _ {}
    MX_METHODS=Range MX_N=1000 MX_SEEDS=12 MX_GAPS=eparpilles MX_PERMILLES=100 MX_LOSSES=burst30 \
        MX_THREADS="$jobs" "$work/target-$sha/release/examples/cle2_perte" > "$work/out-$sha/ep-1.log"
done

python3 -I - "$work" "$ref" "$method" <<'PY' | tee "$work/synthese.md"
import glob, math, random, re, sys

work, ref, method = sys.argv[1:]
cases = [("s2", "S2 9,6 kbit/s", 300), ("s2m", "S2 à 1 Mbit/s, rafales", 200), ("s1", "S1", 120),
         ("c4", "4-clock-jump", 60), ("ep", "éparpillé 10 %, rafales", 12)]
line = re.compile(r" graine (\d+) convergee (\w+) t_converge_ms (?:Some\((\d+)\)|None).* refusees (\d+) ")


def read(sha, case, count):
    rows = {}
    for path in glob.glob(f"{work}/out-{sha}/{case}-*.log"):
        for found in map(line.search, open(path, encoding="utf-8")):
            if found:
                seed, ok, t, dropped = found.groups()
                value = int(t) / 1000 if ok == "true" else math.inf
                if int(seed) in rows:
                    sys.exit(f"{sha} {case} : graine {seed} lue deux fois")
                rows[int(seed)] = (value, int(dropped), ok == "true")
    if sorted(rows) != list(range(1, count + 1)):
        sys.exit(f"{sha} {case} : {len(rows)} graines lues sur {count}")
    return [rows[seed] for seed in range(1, count + 1)]


def median(values):
    return sorted(values)[len(values) // 2]


def summary(rows):
    values = sorted(row[0] for row in rows)
    p90 = values[math.ceil(len(values) * 0.9) - 1]
    return f"{median(values):.0f} / {p90:.0f} / {values[-1]:.0f}"


print("| cas | graines | référence, méd. / p90 / max (s) | méthode (s) | écart de médiane [IC 95 %] "
      "| graines où t ou refus diffèrent | trames refusées | non convergées |")
print("|---|---:|---:|---:|---:|---:|---:|---:|")
for case, label, count in cases:
    a, b = read(ref, case, count), read(method, case, count)
    base = [row[0] for row in a]
    new = [row[0] for row in b]
    draw = random.Random(428)
    gaps = []
    for _ in range(10_000):
        picked = [draw.randrange(count) for _ in range(count)]
        old = median([base[i] for i in picked])
        gaps.append((median([new[i] for i in picked]) - old) / old * 100)
    gaps.sort()
    gap = (median(new) - median(base)) / median(base) * 100
    different = sum(x[:2] != y[:2] for x, y in zip(a, b))
    print(f"| {label} | {count} | {summary(a)} | {summary(b)} "
          f"| {gap:+.1f} % [{gaps[249]:+.1f} ; {gaps[9749]:+.1f}] | {different} "
          f"| {sum(r[1] for r in a)} / {sum(r[1] for r in b)} "
          f"| {sum(not r[2] for r in a)} / {sum(not r[2] for r in b)} |")
PY
