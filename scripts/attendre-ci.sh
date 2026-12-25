#!/usr/bin/env sh
# Attend la fin de la CI d'une PR, puis affiche chaque contrôle. `code-review` est ignoré : il reste
# rouge tant que le verdict n'est pas posté.
# Usage : sh scripts/attendre-ci.sh <PR> [sha attendu]
# Sortie : 0 tout vert ; 1 un contrôle a échoué ; 2 usage ; 3 la tête a changé.
set -eu

pr="${1:-}"
want="${2:-}"
case "$pr" in
'' | *[!0-9]*)
    echo "attendre-ci : numéro de PR attendu, reçu '$pr'" >&2
    exit 2
    ;;
esac

head_of() { gh pr view "$pr" --json headRefOid --jq .headRefOid 2>/dev/null || true; }

[ -n "$want" ] || want=$(head_of)
[ -n "$want" ] || { echo "attendre-ci : PR $pr illisible" >&2; exit 2; }
while :; do
    now=$(head_of)
    if [ -n "$now" ] && [ "$now" != "$want" ]; then
        echo "attendre-ci : la tête est $now, pas $want" >&2
        exit 3
    fi
    # `gh` sort en erreur quand un contrôle est en attente ou rouge : seule sa sortie compte.
    checks=$(gh pr checks "$pr" --json name,bucket \
        --jq '.[] | select(.name != "code-review") | "\(.bucket) \(.name)"' 2>/dev/null) || true
    # Sans le job `check`, la CI n'est pas encore lancée.
    if printf '%s\n' "$checks" | grep -q ' check' &&
        ! printf '%s\n' "$checks" | grep -q '^pending '; then
        break
    fi
    sleep 30
done

printf '%s\n' "$checks"
echo "tête : $want"
if printf '%s\n' "$checks" | grep -qvE '^(pass|skipping) '; then
    exit 1
fi
