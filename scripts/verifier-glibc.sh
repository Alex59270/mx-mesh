#!/usr/bin/env sh
# Le programme ne doit réclamer aucune version de glibc au-dessus de 2.35 (Ubuntu 22.04).
# Usage : sh scripts/verifier-glibc.sh <programme>
set -eu
export LC_ALL=C

[ $# -eq 1 ] || { echo "usage : sh scripts/verifier-glibc.sh <programme>" >&2; exit 2; }
floor=2.35
symbols=$(objdump -T "$1")
highest=$(printf '%s\n' "$symbols" | grep -o 'GLIBC_[0-9][0-9.]*' | sed 's/GLIBC_//' | sort -V | tail -n 1)
[ -n "$highest" ] || { echo "glibc : aucune version réclamée par $1, rien à juger" >&2; exit 1; }
if [ "$(printf '%s\n%s\n' "$highest" "$floor" | sort -V | tail -n 1)" != "$floor" ]; then
    echo "glibc : $1 réclame GLIBC_$highest, au-dessus de $floor" >&2
    exit 1
fi
echo "glibc : $1 réclame au plus GLIBC_$highest"
