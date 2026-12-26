#!/usr/bin/env sh
# Attend la fin de la CI d'une PR, puis affiche chaque contrôle. `code-review` est ignoré : il reste
# rouge tant que le verdict n'est pas posté.
# Usage : sh scripts/attendre-ci.sh <PR> [sha attendu]
# Sortie : 0 tout vert ; 1 un contrôle a échoué ; 2 usage ; 3 la tête a changé ; 4 abandon (délai
# dépassé : `gh` en panne, CI jamais lancée ou trop longue).
# Variables : MX_ATTENTE_MAX (7200 s par défaut), MX_ATTENTE_PAUSE (30 s par défaut).
set -eu

pr="${1:-}"
want="${2:-}"
case "$pr" in
'' | *[!0-9]*)
    echo "attendre-ci : numéro de PR attendu, reçu '$pr'" >&2
    exit 2
    ;;
esac

max="${MX_ATTENTE_MAX:-7200}"
pause="${MX_ATTENTE_PAUSE:-30}"
errors=$(mktemp)
trap 'rm -f "$errors"' EXIT
start=$(date +%s)

while :; do
    now=$(gh pr view "$pr" --json headRefOid --jq .headRefOid 2>"$errors") || now=""
    [ -n "$want" ] || want="$now"
    if [ -n "$now" ] && [ "$now" != "$want" ]; then
        echo "attendre-ci : la tête est $now, pas $want" >&2
        exit 3
    fi
    # `gh` sort en erreur quand un contrôle est en attente ou rouge : seule sa sortie compte.
    checks=$(gh pr checks "$pr" --json name,bucket \
        --jq '.[] | select(.name != "code-review") | "\(.bucket) \(.name)"' 2>/dev/null) || true
    # Sans tête lue, ou sans le job `check`, rien ne prouve que ces contrôles sont ceux de $want.
    if [ -n "$now" ] && printf '%s\n' "$checks" | grep -q ' check' &&
        ! printf '%s\n' "$checks" | grep -q '^pending '; then
        break
    fi
    if [ $(($(date +%s) - start)) -ge "$max" ]; then
        echo "attendre-ci : abandon après $max s sur la PR $pr" >&2
        cat "$errors" >&2
        printf '%s\n' "$checks"
        exit 4
    fi
    sleep "$pause"
done

last=$(gh pr view "$pr" --json headRefOid --jq .headRefOid 2>/dev/null) || last="$want"
if [ "$last" != "$want" ]; then
    echo "attendre-ci : la tête est $last, pas $want" >&2
    exit 3
fi
printf '%s\n' "$checks"
echo "tête : $want"
if printf '%s\n' "$checks" | grep -qvE '^(pass|skipping) '; then
    exit 1
fi
