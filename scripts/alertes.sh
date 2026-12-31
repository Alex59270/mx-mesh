#!/usr/bin/env sh
# Alertes de sécurité RustSec de chaque `Cargo.lock` suivi par git (cargo-deny, à la version de
# .github/workflows/alertes.yml). Les exceptions de `deny.toml` valent pour le `Cargo.lock` racine
# seul : les autres sont contrôlés avec une configuration vide, donc sans exception.
# Usage : sh scripts/alertes.sh
set -eu
cd "$(dirname "$0")/.."

locks=$(git ls-files -- Cargo.lock '*/Cargo.lock')
if [ -z "$locks" ]; then
    echo "alertes.sh : aucun Cargo.lock suivi" >&2
    exit 1
fi
status=0
for lock in $locks; do
    config=/dev/null
    [ "$lock" != Cargo.lock ] || config=deny.toml
    printf '\n==> %s\n' "$lock"
    cargo deny --manifest-path "${lock%lock}toml" --locked --all-features --config "$config" \
        check advisories || status=1
done
exit "$status"
