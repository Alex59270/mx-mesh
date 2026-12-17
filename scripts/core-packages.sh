#!/usr/bin/env sh
# Noms des crates du cœur, un par ligne, lus dans CORE de xtask/src/rules.rs (source unique, D-111).
# Utilisé par mutants-diff.sh et mutants-full.sh.
set -eu
cd "$(dirname "$0")/.."
sed -n '/^pub(crate) const CORE/,/^];/p' xtask/src/rules.rs | grep -o '"mx-[a-z0-9-]*"' | tr -d '"'
