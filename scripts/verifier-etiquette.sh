#!/usr/bin/env sh
# Refuse une étiquette qui ne dit pas la version du dépôt, ou posée hors de `main`. Lit
# `origin/main` tel qu'il est : le récupérer avant.
# Usage : sh scripts/verifier-etiquette.sh <étiquette>
set -eu

[ $# -eq 1 ] || { echo "usage : sh scripts/verifier-etiquette.sh <étiquette>" >&2; exit 2; }
root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sh "$root/scripts/version-du-depot.sh")
[ "$1" = "v$version" ] ||
    { echo "étiquette : $1 n'est pas v$version, la version de Cargo.toml" >&2; exit 1; }
git -C "$root" merge-base --is-ancestor HEAD refs/remotes/origin/main ||
    { echo "étiquette : le commit de $1 n'est pas dans main" >&2; exit 1; }
