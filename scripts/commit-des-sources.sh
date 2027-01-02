#!/usr/bin/env sh
# Commit des sources d'un paquet : écrit le SHA de `HEAD` sur la sortie standard. Refus si
# `git status` n'est pas vide, ou si `MX_COMMIT` est donné et n'est pas ce SHA.
# Les fichiers passés en argument, entrées et sorties de l'appelant, peuvent être non suivis : un
# dossier de sortie dans le dépôt ne fait donc pas refuser. Tout autre fichier non suivi, même
# dans ce dossier, fait refuser.
# Hors d'un dépôt git dont la racine est le sommet : n'écrit rien.
# Usage : sh scripts/commit-des-sources.sh [fichier…]
set -eu
export LC_ALL=C

root=$(cd "$(dirname "$0")/.." && pwd -P)
cdup=$(git -C "$root" rev-parse --show-cdup 2>/dev/null) || exit 0
[ -z "$cdup" ] || exit 0
head=$(git -C "$root" rev-parse --verify HEAD)
if [ -n "${MX_COMMIT:-}" ] && [ "$MX_COMMIT" != "$head" ]; then
    echo "sources : MX_COMMIT=$MX_COMMIT n'est pas le commit de HEAD, $head" >&2
    exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
: >"$work/admis"
for file in "$@"; do
    [ -f "$file" ] || continue
    full=$(cd "$(dirname "$file")" && pwd -P)/$(basename "$file")
    case "$full" in
        "$root"/*) printf '?? %s\n' "${full#"$root"/}" >>"$work/admis" ;;
    esac
done
# `??` : non suivi. Un fichier suivi et modifié ne s'écrit jamais ainsi, il n'est donc pas admis.
git -C "$root" status --porcelain -z --untracked-files=all >"$work/etat"
tr '\0' '\n' <"$work/etat" | grep -vxF -f "$work/admis" >"$work/changes" || true
if [ -s "$work/changes" ]; then
    echo "sources : l'arbre n'est pas celui du commit $head :" >&2
    cat "$work/changes" >&2
    exit 1
fi
printf '%s\n' "$head"
