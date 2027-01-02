#!/usr/bin/env sh
# Le programme livré doit annoncer la version et le commit du `LISEZMOI` de son paquet. Lance ce
# programme : seulement sur un paquet qu'on vient de faire, sur son architecture.
# Usage : sh scripts/verifier-version.sh <paquet>
set -eu

[ $# -eq 1 ] || { echo "usage : sh scripts/verifier-version.sh <paquet>" >&2; exit 2; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar -xzf "$1" -C "$work"
readme=$(echo "$work"/mx-node-*/LISEZMOI)
version=$(sed -n '1s/^mx-node \([^ ]*\) .*/\1/p' "$readme")
commit=$(sed -n 's/^Commit : //p' "$readme")
expected="mx-node $version (commit $(printf '%.12s' "$commit"))"
said=$("${readme%/*}/mx-node" --version)
[ "$said" = "$expected" ] || {
    echo "version : le programme dit « $said », le LISEZMOI annonce « $expected »" >&2
    exit 1
}
echo "version : $said"
