#!/usr/bin/env sh
# Écrit la version de `[workspace.package]` de `Cargo.toml`, celle que porte un paquet.
# Usage : sh scripts/version-du-depot.sh
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
version=$(sed -n '/^\[workspace.package\]/,/^\[workspace.dependencies\]/s/^version *= *"\([0-9A-Za-z.+-]*\)".*/\1/p' "$root/Cargo.toml")
[ -n "$version" ] || { echo "version absente de Cargo.toml" >&2; exit 1; }
printf '%s\n' "$version"
